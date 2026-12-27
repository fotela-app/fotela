//! What the backups in a folder say of the copies of originals beside restic's files, and whether
//! those are there: for pruning, for looking after them, and for whether a backup still counts as
//! complete. None of it needs the passphrase.

use super::tool_error;
use crate::{Error, Result};
use fotela_protocol::backup::{BackupTags, Part};
use fotela_protocol::{CopyState, LibraryId, ORIGINALS_LIST, OriginalsList};
use fotela_store::backup::{Busy, Copies, Have, Repo, Snapshot, Taken, ToolError};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// A copy that no backup names stays this long.
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);
/// So many names are told of the copies that a backup lacks.
const TOLD: usize = 10;

type Snapshots = [(Snapshot, Option<BackupTags>)];
/// The library, and the name of the copy.
type Key = (LibraryId, String);
type There = BTreeMap<LibraryId, BTreeMap<String, Have>>;

/// What was found of one backup's list.
enum Read {
    /// Its originals are in restic.
    None,
    Unreadable,
    /// Its number among the lists.
    Whole(u32),
}

/// What the lists say of one name.
#[derive(Default)]
struct Named {
    /// Every length and BLAKE3 that a list calls whole, and which lists. A photo that was put back
    /// has other bytes under its old name.
    whole: Vec<(u64, [u8; 32], Vec<u32>)>,
    /// The lists that name it as damaged or absent.
    other: Vec<u32>,
}

/// The lists of all backups in a folder, folded together: thirty of a large library would not
/// fit into memory one beside the other.
pub(super) struct Lists {
    /// By the snapshot of the cut.
    read: BTreeMap<String, Read>,
    named: BTreeMap<Key, Named>,
}

/// Reads one backup's list. The error is for a list that is there and cannot be read.
pub(super) fn list(repo: &Repo, cut: &str, stop: &AtomicBool) -> std::result::Result<Option<OriginalsList>, ToolError> {
    let sizes = repo.list_sizes(cut, &[format!("/{ORIGINALS_LIST}")], stop)?;
    let Some((_, size)) = sizes.first() else {
        return Ok(None);
    };
    let unreadable = |message: String| ToolError::Failed { what: "dump", message };
    let bytes = repo.read(cut, ORIGINALS_LIST, stop)?;
    // One that was cut off would say of the copies it does not name that nobody needs them.
    if bytes.len() as u64 != *size {
        return Err(unreadable(format!("{ORIGINALS_LIST} came out with another length")));
    }
    OriginalsList::parse(&bytes).map(Some).map_err(|e| unreadable(e.to_string()))
}

impl Lists {
    pub fn read(repo: &Repo, dir: &Path, snapshots: &Snapshots) -> Result<Lists> {
        let stop = AtomicBool::new(false);
        let has_copies = Copies::is_there(dir)?;
        let mut lists = Lists {
            read: BTreeMap::new(),
            named: BTreeMap::new(),
        };
        for (n, (snapshot, tags)) in (0u32..).zip(snapshots) {
            let Some(tags) = tags.as_ref().filter(|tags| tags.part == Part::Cut) else {
                continue;
            };
            let read = match (has_copies || tags.copies.is_some()).then(|| list(repo, &snapshot.id, &stop)) {
                // It says that it has one.
                Some(Ok(None)) if tags.copies.is_some() => Read::Unreadable,
                None | Some(Ok(None)) => Read::None,
                Some(Err(ToolError::Failed { .. })) => Read::Unreadable,
                Some(Err(e)) => return Err(tool_error(&dir.display().to_string(), e)),
                Some(Ok(Some(list))) => {
                    lists.fold(n, list);
                    Read::Whole(n)
                }
            };
            lists.read.insert(snapshot.id.clone(), read);
        }
        Ok(lists)
    }

    fn fold(&mut self, n: u32, list: OriginalsList) {
        for line in list.0 {
            let named = self.named.entry((line.library, line.name)).or_default();
            let CopyState::Whole(blake3) = line.state else {
                named.other.push(n);
                continue;
            };
            match named
                .whole
                .iter_mut()
                .find(|(len, had, _)| (*len, *had) == (line.len, blake3))
            {
                Some((.., lists)) => lists.push(n),
                None => named.whole.push((line.len, blake3, vec![n])),
            }
        }
    }

    /// Why it is not known which copies all of these name, and with which bytes.
    fn unknown(&self, snapshots: &Snapshots) -> Option<String> {
        snapshots.iter().find_map(|(snapshot, tags)| {
            let Some(tags) = tags else {
                // One of a newer fotela, or with tags that were changed, may have a list. What somebody
                // else keeps in the folder has none.
                let is_fotelas = snapshot.tags.iter().any(|tag| tag.starts_with("fotela-"));
                return is_fotelas.then(|| format!("the tags of snapshot {} cannot be read", snapshot.id));
            };
            let is_known = tags.part != Part::Cut
                || match self.read.get(&snapshot.id) {
                    Some(Read::None | Read::Whole(_)) => true,
                    Some(Read::Unreadable) => false,
                    None => tags.copies.is_none(),
                };
            (!is_known).then(|| format!("the list of originals of backup {} cannot be read", tags.backup))
        })
    }

    pub fn is_empty(&self) -> bool {
        self.read.values().all(|read| matches!(read, Read::None))
    }

    /// The whole copies that each list names and the folder does not have, by the list's number:
    /// how many, and the first of them.
    fn lacking(&self, there: &There) -> BTreeMap<u32, (usize, Vec<&str>)> {
        let mut lacking: BTreeMap<u32, (usize, Vec<&str>)> = BTreeMap::new();
        for ((library, name), named) in &self.named {
            let have = there.get(library).and_then(|lib| lib.get(name)).and_then(|have| have.whole);
            for (len, _, lists) in &named.whole {
                if have == Some(*len) {
                    continue;
                }
                for n in lists {
                    let (count, first) = lacking.entry(*n).or_default();
                    *count += 1;
                    if first.len() < TOLD {
                        first.push(name);
                    }
                }
            }
        }
        lacking
    }

    /// Takes "complete" from every backup whose copies are not all there, or whose list cannot be
    /// read. Its tag in restic stays as it is.
    pub fn judge(&self, copies: &Copies, snapshots: &mut Snapshots) -> Result<()> {
        if self.is_empty() {
            return Ok(());
        }
        let there = there(copies)?;
        let lacking = self.lacking(&there);
        for (snapshot, tags) in snapshots {
            let Some(tags) = tags.as_mut().filter(|tags| tags.part == Part::Cut) else {
                continue;
            };
            let is_whole = match self.read.get(&snapshot.id) {
                Some(Read::None) => true,
                Some(Read::Whole(n)) => !lacking.contains_key(n),
                Some(Read::Unreadable) => false,
                // Made since the lists were read.
                None => tags.copies.is_none(),
            };
            if !is_whole {
                tags.complete = Some(false);
            }
        }
        Ok(())
    }

    /// A line for each backup that does not have every copy it calls whole.
    fn problems(&self, there: &There, snapshots: &Snapshots) -> Vec<String> {
        let lacking = self.lacking(there);
        let mut out = Vec::new();
        for (snapshot, tags) in snapshots {
            let Some(tags) = tags else { continue };
            match self.read.get(&snapshot.id) {
                Some(Read::Unreadable) => out.push(format!("backup {}: its list of originals cannot be read", tags.backup)),
                Some(Read::Whole(n)) => out.extend(lacking.get(n).map(|(count, first)| {
                    format!(
                        "backup {}: {count} of its copies of originals are missing, too short or put aside as damaged: {}{}",
                        tags.backup,
                        first.join(", "),
                        if *count > first.len() { ", ..." } else { "" }
                    )
                })),
                Some(Read::None) | None => {}
            }
        }
        out
    }
}

fn there(copies: &Copies) -> Result<There> {
    let libraries = copies.libraries()?.into_iter();
    libraries.map(|lib| Ok((lib.clone(), copies.have(&lib)?))).collect()
}

/// The claim on the folder's copies; none where it has none.
pub(super) fn take(dir: &Path, what: &str) -> Result<Option<Busy>> {
    if !Copies::is_there(dir)? {
        return Ok(None);
    }
    match Busy::take(dir, what)? {
        Taken::Got(busy) => Ok(Some(busy)),
        Taken::Held(held) => Err(super::held(&dir.display().to_string(), &held)),
    }
}

/// The copies that went with a pruning, or would.
#[derive(Debug, Default)]
pub(super) struct Gone {
    pub copies: u64,
    pub bytes: u64,
    /// Why none was looked at.
    pub kept: Option<String>,
}

/// Removes the copies that none of the backups in `left` names and that were written more than
/// thirty days ago; without `busy` it only counts them.
pub(super) fn remove_unnamed(dir: &Path, copies: &Copies, lists: &Lists, left: &Snapshots, busy: Option<&Busy>) -> Result<Gone> {
    let mut gone = Gone::default();
    if !Copies::is_there(dir)? {
        return Ok(gone);
    }
    if let Some(why) = lists.unknown(left) {
        gone.kept = Some(format!("{why}, so it is not known which copies are still needed"));
        return Ok(gone);
    }
    let stay: Vec<u32> = (left.iter())
        .filter_map(|(snapshot, _)| match lists.read.get(&snapshot.id) {
            Some(Read::Whole(n)) => Some(*n),
            _ => None,
        })
        .collect();
    let is_named = |key: &Key| {
        let Some(named) = lists.named.get(key) else { return false };
        let mut by = named.other.iter().chain(named.whole.iter().flat_map(|(.., lists)| lists));
        by.any(|n| stay.contains(n))
    };
    let now = match busy {
        Some(busy) => busy.now()?,
        None => std::time::SystemTime::now(),
    };
    let still_ours = |busy: &Busy, removed: u64| match busy.is_ours()? {
        true => Ok(()),
        false => Err(Error::Environment(format!(
            "backup folder {}: this pruning stood still for so long that another program took the folder over; it ended after {removed} copies of originals",
            dir.display()
        ))),
    };
    for library in copies.libraries()? {
        if let Some(busy) = busy {
            // A `.part` may be what whoever took the folder over is writing.
            still_ours(busy, gone.copies)?;
            copies.tidy(&library)?;
        }
        for one in copies.found(&library)? {
            let age = one.written.and_then(|at| now.duration_since(at).ok());
            let key = (library.clone(), one.name);
            if age.is_none_or(|age| age <= KEEP) || is_named(&key) {
                continue;
            }
            if let Some(busy) = busy {
                still_ours(busy, gone.copies)?;
                copies.remove(&library, &key.1, one.damaged)?;
            }
            gone.copies += 1;
            gone.bytes += one.len;
        }
    }
    copies.sync()?;
    Ok(gone)
}

/// What is wrong with the copies. With `busy` each is read, one that is not what any list says is
/// put aside, and one that was put aside and is whole gets its name back.
pub(super) fn look_after(copies: &Copies, lists: &Lists, snapshots: &Snapshots, busy: Option<&Busy>) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    if lists.is_empty() {
        return Ok(problems);
    }
    let mut there = there(copies)?;
    if let Some(busy) = busy {
        for ((library, name), named) in &lists.named {
            let Some(have) = there.get_mut(library).and_then(|lib| lib.get_mut(name)) else {
                continue;
            };
            let damaged = have.whole.is_none();
            if named.whole.is_empty() {
                continue;
            }
            let fits = || {
                copies
                    .blake3(library, name, damaged)
                    .map(|is| named.whole.iter().any(|(_, was, _)| *was == is))
            };
            // Read twice before it is held against the copy.
            let fits = match fits() {
                Ok(false) if !damaged => fits(),
                first => first,
            };
            let fits = match fits {
                Ok(fits) => fits,
                Err(e) => {
                    problems.push(format!("the copy {name} cannot be read: {e}"));
                    continue;
                }
            };
            if fits != damaged {
                continue;
            }
            if !busy.is_ours()? {
                return Err(Error::Environment(
                    "this look at the backup stood still for so long that another program took the folder over; start it again"
                        .into(),
                ));
            }
            copies.call(library, name, !damaged)?;
            if damaged {
                have.whole = have.damaged.take();
            } else {
                have.damaged = have.whole.take();
                problems.push(format!(
                    "the copy {name} is damaged and was put aside: make a backup, which copies the original again; that of a photo which was purged since cannot be had again"
                ));
            }
        }
        copies.sync()?;
    }
    problems.extend(lists.problems(&there, snapshots));
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::time::SystemTime;

    #[test]
    fn a_pruning_that_lost_its_claim_removes_nothing_more() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let copies = dir.join("originals").join(LibraryId::from_u128(7).as_str());
        for digit in ["a", "b"] {
            fs::create_dir_all(copies.join(digit.repeat(2))).unwrap();
            let file = File::create(copies.join(digit.repeat(2)).join(digit.repeat(64))).unwrap();
            file.set_modified(SystemTime::now() - 2 * KEEP).unwrap();
        }
        // What the other one is writing.
        File::create(copies.join("aa").join(format!("{}.part", "a".repeat(64)))).unwrap();
        let left = || files_below(&copies);
        let (lists, all) = (
            Lists {
                read: BTreeMap::new(),
                named: BTreeMap::new(),
            },
            Copies::at(dir, false),
        );
        let busy = take(dir, "prune").unwrap().unwrap();
        // Another computer took the folder over while this one slept.
        fs::write(dir.join("originals/.busy/9"), "another\nbackup\n1\n").unwrap();
        let lost = remove_unnamed(dir, &all, &lists, &[], Some(&busy));
        assert!(matches!(lost, Err(Error::Environment(_))), "{lost:?}");
        assert_eq!(left(), 3);
        fs::remove_file(dir.join("originals/.busy/9")).unwrap();
        assert_eq!(remove_unnamed(dir, &all, &lists, &[], Some(&busy)).unwrap().copies, 2);
        assert_eq!(left(), 0);
    }

    fn files_below(dir: &Path) -> usize {
        let folders = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path());
        folders.map(|folder| fs::read_dir(folder).unwrap().count()).sum()
    }
}
