//! What is in a backup folder, whether it is whole, and what may go
//! (design decisions 7, 7a and 8). Brief 07.
//!
//! Pruning deletes backups, so every doubt resolves to keeping: a time that
//! cannot be read, tags that are not clear, a second data directory in the
//! folder, a newest backup that cannot be placed. [`plan`] is a pure function
//! of what the repository says; everything that runs restic is below it.

use super::lists::{self, Gone, Lists};
use super::{no_restic, tool_error};
use crate::{Error, Result};
use fotela_protocol::backup::{BackupTags, Part};
use fotela_store::backup::{BackupTool, Copies, Repo, Snapshot};
use jiff::Timestamp;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A backup older than this, counted from the newest, may go.
const KEEP_NANOS: i128 = 30 * 24 * 3600 * 1_000_000_000;

/// A backup that has its cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Backup {
    pub backup_id: String,
    /// The time of its cut, as restic wrote it.
    pub time: String,
    pub complete: bool,
    /// The ids of all its snapshots.
    pub snapshots: Vec<String>,
}

/// Why a backup or a snapshot stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Newest,
    NewestComplete,
    /// The newest backup is incomplete, so nothing from the newest complete one onward may go.
    AfterNewestComplete,
    /// The newest backup is incomplete and no backup is complete.
    NoCompleteBackup,
    Recent,
    /// Its time or its tags are not clear.
    Unclear,
    /// The newest backup cannot be placed in time, so nothing can be told to be old.
    NewestUnclear,
    /// The folder holds backups of more than one data directory.
    MoreThanOneInstance,
    /// There is no backup with a cut.
    NoBackup,
    /// A snapshot is dated before the one it was made after: the clock went
    /// back, so neither times nor ids (which are times) say what is newest.
    ClockWentBack,
}

impl Reason {
    pub fn words(self) -> &'static str {
        match self {
            Reason::Newest => "the newest backup",
            Reason::NewestComplete => "the newest complete backup",
            Reason::AfterNewestComplete => {
                "the newest backup is incomplete, so this one and everything after the newest complete one stays"
            }
            Reason::NoCompleteBackup => "no backup is complete, so none may go",
            Reason::Recent => "not more than 30 days older than the newest backup",
            Reason::Unclear => "its time or tags are not clear",
            Reason::NewestUnclear => "the time of the newest backup is not clear",
            Reason::MoreThanOneInstance => "the folder holds backups of more than one data directory",
            Reason::ClockWentBack => "this computer's clock went back between two backups, so none can be told to be old",
            Reason::NoBackup => "there is no complete backup record yet",
        }
    }
}

/// What a prune would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Whole backups, newest first.
    pub remove: Vec<Backup>,
    /// Snapshots without a cut, by id.
    pub orphans: Vec<String>,
    /// Newest first.
    pub keep: Vec<(Backup, Reason)>,
    /// Snapshots without a cut that stay.
    pub kept_orphans: usize,
    /// Snapshots that are not fotela's, or whose tags cannot be read.
    pub foreign: usize,
    /// Backups of more than one data directory are in the folder; nothing is planned.
    pub mixed: bool,
}

struct Group<'a> {
    snapshots: Vec<(&'a Snapshot, &'a BackupTags)>,
}

impl Group<'_> {
    fn cuts(&self) -> Vec<&Snapshot> {
        self.snapshots
            .iter()
            .filter(|(_, t)| t.part == Part::Cut)
            .map(|(s, _)| *s)
            .collect()
    }
}

fn nanos(time: &str) -> Option<i128> {
    time.parse::<Timestamp>().ok().map(|t| t.as_nanosecond())
}

/// Whether a snapshot of fotela's is dated before its parent, or its backup's
/// id before its parent's.
fn clock_went_back(snapshots: &[(Snapshot, Option<BackupTags>)]) -> bool {
    let by_id: BTreeMap<&str, (&Snapshot, &BackupTags)> = snapshots
        .iter()
        .filter_map(|(s, t)| Some((s.id.as_str(), (s, t.as_ref()?))))
        .collect();
    by_id.values().any(|(s, t)| {
        let Some((parent, parent_tags)) = s.parent.as_deref().and_then(|p| by_id.get(p)) else {
            return false;
        };
        let back = match (nanos(&s.time), nanos(&parent.time)) {
            (Some(own), Some(before)) => own < before,
            _ => false,
        };
        back || t.backup < parent_tags.backup
    })
}

/// What may go. `now` bounds the reference time, so that a clock that was
/// once wrong cannot make everything look old.
pub fn plan(snapshots: &[(Snapshot, Option<BackupTags>)], now: Timestamp) -> Plan {
    let foreign = snapshots.iter().filter(|(_, t)| t.is_none()).count();
    let instances: BTreeSet<_> = snapshots
        .iter()
        .filter_map(|(_, t)| t.as_ref().map(|t| t.instance.to_string()))
        .collect();
    let mut groups: BTreeMap<&str, Group> = BTreeMap::new();
    for (snapshot, tags) in snapshots {
        if let Some(tags) = tags {
            groups
                .entry(tags.backup.as_str())
                .or_insert_with(|| Group { snapshots: Vec::new() })
                .snapshots
                .push((snapshot, tags));
        }
    }

    // Backups with a cut, newest (highest id) first.
    let mut backups: Vec<(Backup, Option<i128>)> = Vec::new();
    let mut cutless: Vec<(&str, &Snapshot)> = Vec::new();
    for (id, group) in groups.iter().rev() {
        let cuts = group.cuts();
        if cuts.is_empty() {
            cutless.extend(group.snapshots.iter().map(|(s, _)| (*id, *s)));
            continue;
        }
        // Two cuts, or a snapshot of the backup with a time that cannot be read, make it unclear.
        let times: Vec<Option<i128>> = group.snapshots.iter().map(|(s, _)| nanos(&s.time)).collect();
        let clear = cuts.len() == 1 && times.iter().all(Option::is_some);
        let cut = cuts[0];
        let complete = group
            .snapshots
            .iter()
            .filter(|(_, t)| t.part == Part::Cut)
            .all(|(_, t)| t.complete == Some(true));
        backups.push((
            Backup {
                backup_id: (*id).to_owned(),
                time: cut.time.clone(),
                complete,
                snapshots: group.snapshots.iter().map(|(s, _)| s.id.clone()).collect(),
            },
            if clear { nanos(&cut.time) } else { None },
        ));
    }

    let keep_all = |backups: Vec<(Backup, Option<i128>)>, reason: Reason, mixed: bool, cutless: usize| Plan {
        remove: Vec::new(),
        orphans: Vec::new(),
        keep: backups.into_iter().map(|(b, _)| (b, reason)).collect(),
        kept_orphans: cutless,
        foreign,
        mixed,
    };
    if instances.len() > 1 {
        return keep_all(backups, Reason::MoreThanOneInstance, true, cutless.len());
    }
    if clock_went_back(snapshots) {
        return keep_all(backups, Reason::ClockWentBack, false, cutless.len());
    }
    let Some((newest, newest_time)) = backups.first().map(|(b, t)| (b.backup_id.clone(), *t)) else {
        return keep_all(backups, Reason::NoBackup, false, cutless.len());
    };
    let Some(newest_time) = newest_time else {
        return keep_all(backups, Reason::NewestUnclear, false, cutless.len());
    };
    let newest_complete = backups.iter().find(|(b, _)| b.complete);
    let newest_complete_id = newest_complete.map(|(b, _)| b.backup_id.clone());
    // The newest by time as well as by id: a clock that went back must not cost the later one.
    let latest = backups.iter().filter_map(|(_, t)| *t).max().unwrap_or(newest_time);
    let latest_complete = backups.iter().filter(|(b, _)| b.complete).filter_map(|(_, t)| *t).max();

    // While the newest is incomplete, nothing from the newest complete one onward may go.
    // Newest by id or by time: either being incomplete is enough.
    let newest_is_complete = backups
        .iter()
        .filter(|(b, t)| b.backup_id == newest || *t == Some(latest))
        .all(|(b, _)| b.complete);
    let floor: Option<Option<(String, i128)>> = if newest_is_complete {
        None
    } else {
        Some(match newest_complete {
            // When none is complete, `None` holds everything.
            None => None,
            Some((b, Some(t))) => Some((b.backup_id.clone(), *t)),
            // The newest complete one cannot be placed: nothing can be told to come before it.
            Some((_, None)) => return keep_all(backups, Reason::Unclear, false, cutless.len()),
        })
    };
    let held = |id: &str, time: Option<i128>| match &floor {
        None => None,
        Some(None) => Some(Reason::NoCompleteBackup),
        Some(Some((floor_id, floor_time))) => {
            (id >= floor_id.as_str() || time.is_some_and(|t| t >= *floor_time)).then_some(Reason::AfterNewestComplete)
        }
    };

    let reference = newest_time.min(latest).min(now.as_nanosecond());
    let cutoff = reference - KEEP_NANOS;

    let mut plan = Plan {
        remove: Vec::new(),
        orphans: Vec::new(),
        keep: Vec::new(),
        kept_orphans: 0,
        foreign,
        mixed: false,
    };
    for (backup, time) in backups {
        let reason = if backup.backup_id == newest || time == Some(latest) {
            Some(Reason::Newest)
        } else if Some(&backup.backup_id) == newest_complete_id.as_ref()
            || backup.complete && time.is_some() && time == latest_complete
        {
            Some(Reason::NewestComplete)
        } else if let Some(reason) = held(&backup.backup_id, time) {
            Some(reason)
        } else if time.is_none() {
            Some(Reason::Unclear)
        } else if time.is_some_and(|t| t >= cutoff) {
            Some(Reason::Recent)
        } else {
            None
        };
        match reason {
            Some(reason) => plan.keep.push((backup, reason)),
            None => plan.remove.push(backup),
        }
    }
    for (id, snapshot) in cutless {
        let time = nanos(&snapshot.time);
        let stays = held(id, time).is_some() || time.is_none_or(|t| t >= cutoff);
        if stays {
            plan.kept_orphans += 1;
        } else {
            plan.orphans.push(snapshot.id.clone());
        }
    }
    plan
}

/// One backup as `list` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listed {
    pub backup_id: String,
    /// The data directory it is of.
    pub instance: String,
    pub time: String,
    pub complete: bool,
    /// Absent when restic noted none for one of its parts.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub figures: Option<Figures>,
    /// The bytes of its originals, where they lie as copies beside restic's files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub originals_bytes: Option<u64>,
    pub parts: Vec<ListedPart>,
}

/// What restic noted when a backup was made, over all its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Figures {
    /// Originals, sidecars and the rest alike: never a number of photos.
    pub files: u64,
    /// What it holds, which is not the room it takes: most was stored before.
    pub bytes: u64,
    /// What it added to the backup folder.
    pub added: u64,
    /// From the start of its first part to the end of its last.
    pub seconds: u64,
}

impl Figures {
    fn of<'a>(parts: impl Iterator<Item = &'a Snapshot>) -> Option<Figures> {
        let mut sum = Figures {
            files: 0,
            bytes: 0,
            added: 0,
            seconds: 0,
        };
        let mut span: Option<(i128, i128)> = None;
        for part in parts {
            let s = part.summary.as_ref()?;
            let (from, to) = (nanos(&s.started)?, nanos(&s.ended)?);
            span = Some(span.map_or((from, to), |(a, b)| (a.min(from), b.max(to))));
            sum.files += s.files;
            sum.bytes += s.bytes;
            sum.added += s.added;
        }
        let (from, to) = span?;
        // A clock that went back meanwhile says nothing of how long it took.
        sum.seconds = u64::try_from((to - from) / 1_000_000_000).unwrap_or(0);
        Some(sum)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListedPart {
    pub part: String,
    pub snapshot: String,
    /// What it holds, when restic noted it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// `fotela backup list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listing {
    /// Newest first.
    pub backups: Vec<Listed>,
    /// Snapshots of backups that have no cut (a backup that was not finished).
    pub without_cut: usize,
    /// Snapshots that are not fotela's.
    pub foreign: usize,
}

/// `fotela backup verify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Verified {
    pub full: bool,
    pub ok: bool,
    pub problems: Vec<String>,
}

/// `fotela backup prune`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pruned {
    pub applied: bool,
    pub remove: Vec<Backup>,
    /// Snapshots of unfinished backups that go.
    pub orphans: Vec<String>,
    pub keep: Vec<Kept>,
    pub kept_orphans: usize,
    pub foreign: usize,
    /// The snapshots removed: none unless applied.
    pub removed_snapshots: usize,
    /// Copies of originals beside restic's files that no backup needs, and their bytes.
    pub copies: u64,
    pub copies_bytes: u64,
    /// Why none of them was looked at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copies_kept: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    #[serde(flatten)]
    pub backup: Backup,
    pub reason: Reason,
    pub why: String,
}

/// Where the repository is and how to open it; none of this opens the data directory.
fn open(tool_dir: Option<&Path>, dir: &Path, password: Option<&str>) -> Result<(Repo, String)> {
    let tool = BackupTool::find(tool_dir).ok_or_else(no_restic)?;
    Ok((Repo::new(tool, dir, password), dir.display().to_string()))
}

fn all_snapshots(repo: &Repo, shown: &str) -> Result<Vec<(Snapshot, Option<BackupTags>)>> {
    Ok(repo
        .snapshots()
        .map_err(|e| tool_error(shown, e))?
        .into_iter()
        .map(|s| {
            let tags = BackupTags::parse(&s.tags);
            (s, tags)
        })
        .collect())
}

fn part_name(part: &Part) -> String {
    match part {
        Part::Files => "files".into(),
        Part::Cut => "cut".into(),
        Part::External(slug) => format!("external:{}", slug.as_str()),
    }
}

/// The backups in a folder, newest first, of every data directory.
pub fn list(tool_dir: Option<&Path>, dir: &Path, password: Option<&str>) -> Result<Listing> {
    let (repo, shown) = open(tool_dir, dir, password)?;
    listing(&repo, &shown)
}

pub(super) fn listing(repo: &Repo, shown: &str) -> Result<Listing> {
    let snapshots = all_snapshots(repo, shown)?;
    let mut by_backup: BTreeMap<&str, Vec<(&Snapshot, &BackupTags)>> = BTreeMap::new();
    let mut foreign = 0;
    for (snapshot, tags) in &snapshots {
        match tags {
            Some(tags) => by_backup.entry(tags.backup.as_str()).or_default().push((snapshot, tags)),
            None => foreign += 1,
        }
    }
    let mut listing = Listing {
        backups: Vec::new(),
        without_cut: 0,
        foreign,
    };
    for (id, parts) in by_backup.iter().rev() {
        let Some((cut, cut_tags)) = parts.iter().find(|(_, t)| t.part == Part::Cut) else {
            listing.without_cut += parts.len();
            continue;
        };
        let mut parts_sorted: Vec<_> = parts.iter().collect();
        parts_sorted.sort_by(|a, b| a.1.part.cmp(&b.1.part));
        listing.backups.push(Listed {
            backup_id: (*id).to_owned(),
            instance: cut_tags.instance.to_string(),
            time: cut.time.clone(),
            complete: parts
                .iter()
                .filter(|(_, t)| t.part == Part::Cut)
                .all(|(_, t)| t.complete == Some(true)),
            figures: Figures::of(parts.iter().map(|(s, _)| *s)).map(|mut figures| {
                figures.bytes += cut_tags.copies.unwrap_or(0);
                figures
            }),
            originals_bytes: cut_tags.copies,
            parts: parts_sorted
                .into_iter()
                .map(|(s, t)| ListedPart {
                    part: part_name(&t.part),
                    snapshot: s.id.clone(),
                    bytes: s.summary.as_ref().map(|s| s.bytes),
                })
                .collect(),
        });
    }
    Ok(listing)
}

/// `restic check`, with `full` reading every stored byte, and the same for the copies of originals
/// beside its files.
pub fn verify(tool_dir: Option<&Path>, dir: &Path, password: Option<&str>, full: bool) -> Result<Verified> {
    let (repo, shown) = open(tool_dir, dir, password)?;
    let busy = if full { lists::take(dir, "verify")? } else { None };
    let mut problems = repo.check(full).map_err(|e| tool_error(&shown, e))?;
    // Listed with the claim held: a copy that a backup made anew is not judged by older lists.
    let looked = all_snapshots(&repo, &shown).and_then(|snapshots| {
        let lists = Lists::read(&repo, dir, &snapshots)?;
        lists::look_after(&Copies::at(dir, true), &lists, &snapshots, busy.as_ref())
    });
    match looked {
        Ok(more) => problems.extend(more),
        // What restic found is still told: a repository it finds fault with may not be listed.
        Err(e) if !problems.is_empty() => problems.push(e.to_string()),
        Err(e) => return Err(e),
    }
    Ok(Verified {
        full,
        ok: problems.is_empty(),
        problems,
    })
}

fn pruned(plan: &Plan, applied: bool, removed_snapshots: usize, gone: Gone) -> Pruned {
    Pruned {
        applied,
        remove: plan.remove.clone(),
        orphans: plan.orphans.clone(),
        keep: plan
            .keep
            .iter()
            .map(|(backup, reason)| Kept {
                backup: backup.clone(),
                reason: *reason,
                why: reason.words().to_owned(),
            })
            .collect(),
        kept_orphans: plan.kept_orphans,
        foreign: plan.foreign,
        removed_snapshots,
        copies: gone.copies,
        copies_bytes: gone.bytes,
        copies_kept: gone.kept,
    }
}

fn planned(snapshots: &[(Snapshot, Option<BackupTags>)], shown: &str) -> Result<Plan> {
    let plan = plan(snapshots, Timestamp::now());
    if plan.mixed {
        return Err(Error::Rejected(format!(
            "backup folder {shown} holds backups of more than one data directory, so nothing is pruned from it"
        )));
    }
    Ok(plan)
}

/// What would go, or with `apply` what goes. The plan is made from a fresh
/// listing right before anything is removed.
pub fn prune(tool_dir: Option<&Path>, dir: &Path, password: Option<&str>, apply: bool) -> Result<Pruned> {
    let (repo, shown) = open(tool_dir, dir, password)?;
    let mut snapshots = all_snapshots(&repo, &shown)?;
    planned(&snapshots, &shown)?;
    let copies = Copies::at(dir, true);
    let busy = if apply { lists::take(dir, "prune")? } else { None };
    if apply {
        // Listed again, now that nobody else makes a backup with copies.
        snapshots = all_snapshots(&repo, &shown)?;
    }
    let lists = Lists::read(&repo, dir, &snapshots)?;
    if apply && !lists.is_empty() {
        // Reading them takes long, and the plan is made from what is there right before.
        snapshots = all_snapshots(&repo, &shown)?;
    }
    lists.judge(&copies, &mut snapshots)?;
    let now = planned(&snapshots, &shown)?;
    let ids: Vec<String> = now
        .remove
        .iter()
        .flat_map(|b| b.snapshots.iter().cloned())
        .chain(now.orphans.iter().cloned())
        .collect();
    if !apply {
        snapshots.retain(|(s, _)| !ids.contains(&s.id));
        let gone = lists::remove_unnamed(dir, &copies, &lists, &snapshots, None)?;
        return Ok(pruned(&now, false, 0, gone));
    }
    // Reading the lists takes long: whoever has the folder by now may have found copies damaged.
    if let Some(busy) = &busy
        && !busy.is_ours()?
    {
        return Err(Error::Environment(format!(
            "backup folder {shown}: this pruning stood still for so long that another program took the folder over; nothing was removed"
        )));
    }
    // Either way what no snapshot uses goes too: an interrupted push leaves such data.
    match ids.is_empty() {
        true => repo.prune(),
        false => repo.forget(&ids),
    }
    .map_err(|e| tool_error(&shown, e))?;
    let gone = match &busy {
        Some(busy) => lists::remove_unnamed(dir, &copies, &lists, &all_snapshots(&repo, &shown)?, Some(busy))?,
        None => Gone::default(),
    };
    Ok(pruned(&now, true, ids.len(), gone))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_protocol::InstanceId;

    const DAY: i64 = 86_400;
    /// A time as `restic snapshots --json` writes it.
    const NEWEST: &str = "2026-12-01T10:20:30.123456789+01:00";

    fn base() -> Timestamp {
        NEWEST.parse().unwrap()
    }

    fn at(days_before: i64) -> String {
        Timestamp::from_second(base().as_second() - days_before * DAY)
            .unwrap()
            .to_string()
    }

    fn id(n: u128) -> String {
        InstanceId::from_u128(n).to_string()
    }

    fn snap(
        snapshot: &str,
        time: &str,
        backup: u128,
        part: Part,
        complete: Option<bool>,
        instance: u128,
    ) -> (Snapshot, Option<BackupTags>) {
        let tags = BackupTags {
            instance: InstanceId::from_u128(instance),
            backup: id(backup),
            part,
            complete,
            copies: None,
        };
        (
            Snapshot {
                id: snapshot.to_owned(),
                time: time.to_owned(),
                tags: tags.to_tags(),
                parent: None,
                summary: None,
            },
            Some(tags),
        )
    }

    /// A whole backup: files and cut, `days` before the newest time.
    fn backup(n: u128, time: &str, complete: bool) -> Vec<(Snapshot, Option<BackupTags>)> {
        vec![
            snap(&format!("f{n}"), time, n, Part::Files, None, 1),
            snap(&format!("c{n}"), time, n, Part::Cut, Some(complete), 1),
        ]
    }

    fn all(parts: Vec<Vec<(Snapshot, Option<BackupTags>)>>) -> Vec<(Snapshot, Option<BackupTags>)> {
        parts.into_iter().flatten().collect()
    }

    fn removed(plan: &Plan) -> Vec<String> {
        plan.remove.iter().map(|b| b.backup_id.clone()).collect()
    }

    fn kept(plan: &Plan, n: u128) -> Option<Reason> {
        plan.keep.iter().find(|(b, _)| b.backup_id == id(n)).map(|(_, r)| *r)
    }

    #[test]
    fn a_backup_is_removed_only_when_strictly_more_than_30_days_older_than_the_newest() {
        for (days, goes) in [(29, false), (30, false), (31, true)] {
            let snapshots = all(vec![backup(1, &at(days), true), backup(2, &at(0), true)]);
            let plan = plan(&snapshots, base());
            assert_eq!(removed(&plan), if goes { vec![id(1)] } else { vec![] }, "{days} days");
            assert_eq!(kept(&plan, 2), Some(Reason::Newest));
            if !goes {
                assert_eq!(kept(&plan, 1), Some(Reason::Recent), "{days} days");
            }
        }
    }

    #[test]
    fn nothing_goes_when_a_snapshot_is_dated_before_the_one_it_was_made_after() {
        // The clock of a computer without a battery: the last backup says it is from long ago.
        let mut snapshots = all(vec![
            backup(5, &at(40), true),
            backup(7, &at(0), true),
            backup(2, "1970-01-01T00:05:00Z", false),
        ]);
        snapshots[4].0.parent = Some("f7".into());
        let plan = plan(&snapshots, base());
        assert!(plan.remove.is_empty() && plan.orphans.is_empty(), "{plan:?}");
        assert!(plan.keep.iter().all(|(_, r)| *r == Reason::ClockWentBack));
        // A parent that is older, or not there any more, says nothing.
        for parent in ["f5", "nowhere"] {
            let mut steady = all(vec![backup(5, &at(40), true), backup(7, &at(0), true)]);
            steady[2].0.parent = Some(parent.into());
            assert_eq!(removed(&super::plan(&steady, base())), vec![id(5)], "{parent}");
        }
    }

    #[test]
    fn the_newest_by_time_being_incomplete_is_enough_to_keep_everything_since_the_last_complete_one() {
        let snapshots = all(vec![
            backup(1, &at(60), true),
            backup(3, &at(45), true),
            backup(2, &at(0), false),
        ]);
        let plan = plan(&snapshots, base());
        assert!(!removed(&plan).contains(&id(3)), "{plan:?}");
        assert!(!removed(&plan).contains(&id(2)), "{plan:?}");
    }

    #[test]
    fn a_removed_backup_names_both_its_snapshots() {
        let snapshots = all(vec![backup(1, &at(40), true), backup(2, &at(0), true)]);
        let plan = plan(&snapshots, base());
        assert_eq!(plan.remove[0].snapshots, vec!["f1".to_owned(), "c1".to_owned()]);
        assert!(plan.orphans.is_empty());
    }

    #[test]
    fn a_time_with_a_different_offset_is_compared_as_the_same_moment() {
        let old = "2026-10-22T09:20:30.123456789Z";
        let snapshots = all(vec![backup(1, old, true), backup(2, NEWEST, true)]);
        // 40 days earlier, in another offset.
        assert_eq!(removed(&plan(&snapshots, base())), vec![id(1)]);
        // Exactly 30 days earlier: it stays.
        let near = "2026-11-01T09:20:30.123456789Z";
        let snapshots = all(vec![backup(1, near, true), backup(2, NEWEST, true)]);
        assert!(plan(&snapshots, base()).remove.is_empty());
    }

    #[test]
    fn the_reference_is_the_newest_backup_and_not_the_clock() {
        // Everything is far older than 30 days from now, but the newest stays and the reference is it.
        let snapshots = all(vec![backup(1, &at(440), true), backup(2, &at(399), true)]);
        let later = Timestamp::from_second(base().as_second() + 1000 * DAY).unwrap();
        let plan = plan(&snapshots, later);
        assert_eq!(removed(&plan), vec![id(1)]);
        assert_eq!(kept(&plan, 2), Some(Reason::Newest));
    }

    #[test]
    fn a_newest_backup_in_the_future_does_not_make_the_rest_look_old() {
        // The clock was once a year ahead: its backup is the highest id but not yet "now".
        let future = at(-365);
        let snapshots = all(vec![
            backup(1, &at(20), true),
            backup(2, &at(10), true),
            backup(3, &future, true),
        ]);
        let plan = plan(&snapshots, base());
        assert!(plan.remove.is_empty(), "{:?}", removed(&plan));
    }

    #[test]
    fn a_later_backup_stamped_earlier_than_an_old_one_is_still_kept_as_the_newest_by_id() {
        // Highest id, but the clock went back: it is the newest, and the one stamped latest stays too.
        let snapshots = all(vec![backup(1, &at(0), true), backup(2, &at(60), true)]);
        let plan = plan(&snapshots, base());
        assert!(plan.remove.is_empty());
        assert_eq!(kept(&plan, 2), Some(Reason::Newest));
        assert_eq!(kept(&plan, 1), Some(Reason::Newest));
    }

    #[test]
    fn while_the_newest_is_incomplete_the_newest_complete_and_everything_after_it_stay() {
        // 1 old complete, 2 old incomplete (before), 3 newest complete before the incomplete, 4 incomplete between, 5 newest incomplete.
        let snapshots = all(vec![
            backup(1, &at(100), true),
            backup(2, &at(95), false),
            backup(3, &at(90), true),
            backup(4, &at(85), false),
            backup(5, &at(0), false),
        ]);
        let plan = plan(&snapshots, base());
        assert_eq!(removed(&plan), vec![id(2), id(1)]);
        assert_eq!(kept(&plan, 5), Some(Reason::Newest));
        assert_eq!(kept(&plan, 4), Some(Reason::AfterNewestComplete));
        assert_eq!(kept(&plan, 3), Some(Reason::NewestComplete));
    }

    #[test]
    fn a_backup_after_the_newest_complete_one_stays_by_time_when_its_id_is_lower() {
        let snapshots = all(vec![
            backup(1, &at(100), true),
            backup(5, &at(60), true),
            backup(3, &at(55), false),
            backup(6, &at(0), false),
        ]);
        let plan = plan(&snapshots, base());
        // 5 is the newest complete by id; 3 is stamped after it, though its id is lower.
        assert_eq!(removed(&plan), vec![id(1)]);
        assert_eq!(kept(&plan, 3), Some(Reason::AfterNewestComplete));
    }

    #[test]
    fn nothing_goes_when_no_backup_is_complete() {
        let snapshots = all(vec![
            backup(1, &at(100), false),
            backup(2, &at(60), false),
            backup(3, &at(0), false),
        ]);
        let mut snapshots = snapshots;
        snapshots.push(snap("o", &at(200), 0, Part::Files, None, 1));
        let plan = plan(&snapshots, base());
        assert!(plan.remove.is_empty() && plan.orphans.is_empty());
        assert_eq!(kept(&plan, 1), Some(Reason::NoCompleteBackup));
        assert_eq!(plan.kept_orphans, 1);
    }

    #[test]
    fn a_newest_incomplete_backup_does_not_stop_removing_what_is_older_than_the_newest_complete_one() {
        let snapshots = all(vec![
            backup(1, &at(100), true),
            backup(2, &at(50), true),
            backup(3, &at(0), false),
        ]);
        let plan = plan(&snapshots, base());
        assert_eq!(removed(&plan), vec![id(1)]);
        assert_eq!(kept(&plan, 2), Some(Reason::NewestComplete));
    }

    #[test]
    fn halves_without_a_cut_go_when_old_and_stay_when_recent() {
        let mut snapshots = all(vec![backup(1, &at(0), true)]);
        snapshots.push(snap("old", &at(31), 0, Part::Files, None, 1));
        snapshots.push(snap("edge", &at(30), 0, Part::Files, None, 1));
        snapshots.push(snap("new", &at(5), 9, Part::Files, None, 1));
        let plan = plan(&snapshots, base());
        assert_eq!(plan.orphans, vec!["old".to_owned()]);
        assert_eq!(plan.kept_orphans, 2);
        assert!(plan.remove.is_empty());
    }

    #[test]
    fn halves_without_a_cut_from_the_newest_complete_one_onward_stay_while_the_newest_is_incomplete() {
        let mut snapshots = all(vec![backup(1, &at(100), true), backup(5, &at(0), false)]);
        // Older than 30 days, but its id is after the newest complete backup's.
        snapshots.push(snap("later", &at(60), 3, Part::Files, None, 1));
        snapshots.push(snap("before", &at(200), 0, Part::Files, None, 1));
        let plan = plan(&snapshots, base());
        assert_eq!(plan.orphans, vec!["before".to_owned()]);
        assert_eq!(plan.kept_orphans, 1);
    }

    #[test]
    fn halves_without_a_cut_never_go_while_nothing_is_complete_or_no_backup_exists() {
        let mut snapshots = vec![snap("old", &at(400), 3, Part::Files, None, 1)];
        let plan_none = plan(&snapshots, base());
        assert!(plan_none.orphans.is_empty() && plan_none.kept_orphans == 1);
        snapshots.extend(backup(9, &at(0), false));
        let plan_incomplete = plan(&snapshots, base());
        assert!(plan_incomplete.orphans.is_empty() && plan_incomplete.remove.is_empty());
    }

    #[test]
    fn foreign_snapshots_are_left_alone_and_counted() {
        let mut snapshots = all(vec![backup(1, &at(40), true), backup(2, &at(0), true)]);
        for (n, tags) in [
            vec![],
            vec!["holiday".to_owned()],
            vec!["fotela-1".to_owned(), "backup=nonsense".to_owned()],
        ]
        .into_iter()
        .enumerate()
        {
            snapshots.push((
                Snapshot {
                    id: format!("x{n}"),
                    time: at(400),
                    tags,
                    parent: None,
                    summary: None,
                },
                None,
            ));
        }
        let plan = plan(&snapshots, base());
        assert_eq!(plan.foreign, 3);
        assert_eq!(removed(&plan), vec![id(1)]);
        assert!(!plan.orphans.iter().any(|o| o.starts_with('x')));
        assert!(plan.remove.iter().all(|b| b.snapshots.iter().all(|s| !s.starts_with('x'))));
    }

    #[test]
    fn a_folder_with_backups_of_two_data_directories_plans_nothing() {
        let mut snapshots = all(vec![backup(1, &at(400), true), backup(2, &at(0), true)]);
        snapshots.push(snap("other", &at(0), 3, Part::Cut, Some(true), 2));
        let plan = plan(&snapshots, base());
        assert!(plan.mixed);
        assert!(plan.remove.is_empty() && plan.orphans.is_empty());
        assert_eq!(kept(&plan, 1), Some(Reason::MoreThanOneInstance));
    }

    #[test]
    fn a_snapshot_whose_time_cannot_be_read_keeps_its_backup() {
        let mut snapshots = all(vec![backup(9, &at(0), true)]);
        snapshots.extend(backup(1, "last tuesday", true));
        snapshots.extend([
            snap("fx", &at(60), 0, Part::Files, None, 1),
            snap("bad", "", 5, Part::Files, None, 1),
        ]);
        snapshots.extend(vec![
            snap("f3", &at(60), 3, Part::Files, None, 1),
            snap("c3", "yesterday-ish", 3, Part::Cut, Some(true), 1),
        ]);
        // A half of backup 4 has no readable time, its cut has one.
        snapshots.push(snap("f4", "", 4, Part::Files, None, 1));
        snapshots.push(snap("c4", &at(70), 4, Part::Cut, Some(true), 1));
        let plan = plan(&snapshots, base());
        assert_eq!(removed(&plan), Vec::<String>::new());
        assert_eq!(plan.orphans, vec!["fx".to_owned()]);
        assert_eq!(kept(&plan, 1), Some(Reason::Unclear));
        assert_eq!(kept(&plan, 3), Some(Reason::Unclear));
        assert_eq!(kept(&plan, 4), Some(Reason::Unclear));
    }

    #[test]
    fn nothing_goes_while_the_time_of_the_newest_backup_cannot_be_read() {
        let snapshots = all(vec![backup(1, &at(400), true), backup(2, "not a time", true)]);
        let mut snapshots = snapshots;
        snapshots.push(snap("o", &at(500), 0, Part::Files, None, 1));
        let plan = plan(&snapshots, base());
        assert!(plan.remove.is_empty() && plan.orphans.is_empty());
        assert_eq!(kept(&plan, 1), Some(Reason::NewestUnclear));
    }

    #[test]
    fn a_backup_with_two_cuts_is_not_removed() {
        let mut snapshots = all(vec![backup(1, &at(400), true), backup(2, &at(0), true)]);
        snapshots.push(snap("c1b", &at(399), 1, Part::Cut, Some(true), 1));
        let plan = plan(&snapshots, base());
        assert!(plan.remove.is_empty());
        assert_eq!(kept(&plan, 1), Some(Reason::Unclear));
    }

    #[test]
    fn an_empty_folder_and_one_without_a_cut_plan_nothing() {
        assert_eq!(plan(&[], base()).remove.len(), 0);
        let snapshots = vec![snap("f", &at(400), 1, Part::Files, None, 1)];
        let plan = plan(&snapshots, base());
        assert!(plan.orphans.is_empty() && plan.keep.is_empty());
    }

    #[test]
    fn a_backup_whose_files_are_external_snapshots_goes_whole() {
        let mut snapshots = all(vec![backup(1, &at(40), true), backup(2, &at(0), true)]);
        snapshots.push(snap(
            "e1",
            &at(40),
            1,
            Part::External(fotela_protocol::Slug::parse("trips").unwrap()),
            None,
            1,
        ));
        let plan = plan(&snapshots, base());
        assert_eq!(plan.remove[0].snapshots.len(), 3);
    }
}
