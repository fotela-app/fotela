//! Taking a library in from another photo service: any [`Source`] of `fotela-sources` into a
//! library, or the check that says beforehand what would come.
//!
//! A source only describes. Everything that holds for every service is here: a photo arrives once,
//! only what fotela lacks is recorded, what a person undid stays undone, the trash stays the trash.
//!
//! [`bring`] lists the source, brings its files in batch by batch, then records what the source says
//! about them. It runs on a thread of its own and asks for the library through [`Hands`], for one
//! batch at a time, so that a server goes on with everything else in between. Trouble with a source
//! or a full disk is a line of the report and never an error in the hands: that would stop a
//! server's writer for good.

mod decisions;
mod files;
mod folder;
mod report;

pub use decisions::{Counts, Decided};
pub use folder::ExportRules;
pub use report::{Albums, BringReport, Files, LeftOut};

use crate::takeout::month_hints;
use crate::writer::Writer;
use crate::{Error, GroupItem, Instance, Result};
use files::{Ended, Pass, Place};
use fotela_protocol::LibraryId;
use fotela_sources::{Found, Given, Item, Source, Stop};
use fotela_store::{Stores, UploadArea};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Photos whose values are recorded in one go.
const PHOTOS_AT_ONCE: usize = 200;

/// Where the library is: the instance itself in a command, the writer thread in `serve`.
pub trait Hands {
    /// Run `f` on the instance. An error other than [`Error::Rejected`] stops a server's writer.
    fn run<T: Send + 'static>(&self, f: impl FnOnce(&Instance) -> Result<T> + Send + 'static) -> Result<T>;
    /// Whether originals are moved to their storage meanwhile, so that waiting for it helps.
    fn are_moved(&self) -> bool;
}

impl Hands for Instance {
    fn run<T: Send + 'static>(&self, f: impl FnOnce(&Instance) -> Result<T> + Send + 'static) -> Result<T> {
        f(self)
    }
    fn are_moved(&self) -> bool {
        false
    }
}

impl Hands for Writer {
    fn run<T: Send + 'static>(&self, f: impl FnOnce(&Instance) -> Result<T> + Send + 'static) -> Result<T> {
        Writer::run(self, f)
    }
    fn are_moved(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Asking the source what it has; how much that is, is not known yet.
    Listing,
    Files,
    Decisions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Progress {
    pub step: Step,
    /// Photos.
    pub done: u64,
    /// 0 while it is not known.
    pub total: u64,
}

/// What an import needs to know of the library and may use beside its writer.
struct Setup {
    lib: LibraryId,
    area: UploadArea,
    stores: Stores,
    batch_files: usize,
    batch_bytes: u64,
    room: u64,
}

impl Setup {
    /// Why this many bytes are not written: with them the disk would have less left than is kept
    /// free for the journal, the index and everybody else. Where free space is not known, never.
    fn no_room_for(&self, bytes: u64) -> Result<Option<String>> {
        let free = self.area.free_space(&self.lib)?;
        Ok(free
            .filter(|free| *free < bytes.saturating_add(self.room))
            .map(|free| format!("there is not enough room on the library's disk: {free} bytes are free")))
    }
}

/// Said in the report of an import that was asked to stop.
pub const STOPPED: &str = "stopped before it was through";

/// Import `source` into the library `slug`, or with `apply` false only say what would come.
///
/// `go_on` is asked before every batch; once it answers false the run ends, with what was brought
/// kept. An error is trouble with the library itself, or a library nothing can be imported into.
pub fn bring(
    hands: &impl Hands,
    source: &mut dyn Source,
    slug: &str,
    apply: bool,
    go_on: &mut dyn FnMut(Progress) -> bool,
) -> Result<BringReport> {
    let setup = {
        let slug = slug.to_owned();
        hands.run(move |inst| setup(inst, &slug, apply))?
    };
    let mut report = BringReport {
        applied: apply,
        ..Default::default()
    };

    let photos = match list(source, &mut report.notes, go_on) {
        Ok(photos) => photos,
        Err(Stop(why)) => {
            report.stopped = Some(why);
            return Ok(report);
        }
    };

    // ---- files ----------------------------------------------------------------
    let coming: Vec<&Found> = photos.iter().filter(|p| p.left_out.is_none()).collect();
    let mut pass = Pass::new(hands, &*source, &setup, apply, &photos);
    let mut said: Vec<(Place, Vec<Given>)> = Vec::new();
    let mut at: HashMap<Place, usize> = HashMap::new();
    let mut done = 0;
    let mut values_too = true;
    while done < coming.len() {
        if !go_on(progress(Step::Files, done, coming.len())) {
            report.stopped = Some(STOPPED.into());
            values_too = false;
            break;
        }
        let batch = &coming[done..done + batch_len(&coming[done..], &setup)];
        let (places, ended) = pass.batch(batch, &mut || go_on(progress(Step::Files, done, coming.len())))?;
        done += batch.len();
        for (photo, places) in batch.iter().zip(places) {
            for place in places {
                let i = *at.entry(place.clone()).or_insert_with(|| {
                    said.push((place, Vec::new()));
                    said.len() - 1
                });
                // A picture and its video are one asset: it is told once.
                if said[i].1.last() != Some(&photo.given) {
                    said[i].1.push(photo.given.clone());
                }
            }
        }
        match ended {
            None => {}
            Some(Ended::Source(Stop(why))) => {
                report.stopped = Some(why);
                break;
            }
            Some(Ended::Here(why)) => {
                report.stopped = Some(why);
                values_too = false;
                break;
            }
        }
    }
    report.files = pass.files;
    report.files.not_reached = report.files.total - report.files.counted();

    // ---- what is said of them ---------------------------------------------------
    if values_too {
        values(hands, &setup, source.about().id, slug, said, &mut report, go_on)?;
    }
    Ok(report)
}

fn progress(step: Step, done: usize, total: usize) -> Progress {
    Progress {
        step,
        done: done as u64,
        total: total as u64,
    }
}

fn setup(inst: &Instance, slug: &str, apply: bool) -> Result<Setup> {
    if apply {
        inst.changeable()?;
    }
    let lib = inst.library(slug)?;
    if lib.external_root.is_some() {
        return Err(Error::Rejected(format!(
            "library {slug} is an external library: its files stay where they are, and nothing can be brought into it"
        )));
    }
    let tuning = &inst.env.tuning;
    Ok(Setup {
        lib: lib.library_id.clone(),
        area: inst.stores().upload_area(),
        stores: inst.stores_beside()?,
        batch_files: tuning.batch_files,
        batch_bytes: tuning.batch_bytes,
        room: tuning.bring_room,
    })
}

/// Everything the source has, with what it said of a photo later put with it.
fn list(
    source: &mut dyn Source,
    notes: &mut Vec<String>,
    go_on: &mut dyn FnMut(Progress) -> bool,
) -> std::result::Result<Vec<Found>, Stop> {
    *notes = source.look()?.notes;
    let mut photos: Vec<Found> = Vec::new();
    let mut later: Vec<(String, Given)> = Vec::new();
    loop {
        if !go_on(progress(Step::Listing, photos.len(), 0)) {
            return Err(Stop(STOPPED.into()));
        }
        let items = source.next()?;
        if items.is_empty() {
            break;
        }
        for item in items {
            match item {
                Item::Photo(found) => photos.push(found),
                Item::More { key, given } => later.push((key, given)),
                Item::Note(note) => notes.push(note),
            }
        }
    }
    let by_key: HashMap<String, usize> = photos.iter().enumerate().map(|(i, p)| (p.key.clone(), i)).collect();
    let mut more: BTreeMap<usize, Vec<Given>> = BTreeMap::new();
    for (key, given) in later {
        // Of a photo the source never gave: an album may name a file that is gone.
        if let Some(i) = by_key.get(&key) {
            more.entry(*i).or_default().push(given);
        }
    }
    for (i, more) in more {
        let mut all = vec![std::mem::take(&mut photos[i].given)];
        all.extend(more);
        photos[i].given = decisions::together(all);
    }
    Ok(photos)
}

/// How many of these photos are one batch: at least one.
fn batch_len(photos: &[&Found], setup: &Setup) -> usize {
    let (mut files, mut bytes) = (0, 0u64);
    for (i, photo) in photos.iter().enumerate() {
        files += photo.files.len();
        bytes = photo.files.iter().fold(bytes, |sum, f| sum.saturating_add(f.size));
        if files >= setup.batch_files || bytes >= setup.batch_bytes {
            return i + 1;
        }
    }
    photos.len()
}

/// Record what the source says and fotela lacks, some photos at a time.
fn values(
    hands: &impl Hands,
    setup: &Setup,
    source: &'static str,
    slug: &str,
    said: Vec<(Place, Vec<Given>)>,
    report: &mut BringReport,
    go_on: &mut dyn FnMut(Progress) -> bool,
) -> Result<()> {
    let apply = report.applied;
    let total = said.len();
    // By id: a check plans an album anew for every part of the photos it goes through.
    let mut albums: BTreeMap<String, String> = BTreeMap::new();
    let mut deleted: BTreeSet<String> = BTreeSet::new();
    let mut samples = Vec::new();
    let mut tagged: BTreeMap<i64, u64> = BTreeMap::new();
    let mut said = said.into_iter();
    let mut done = 0;
    while done < total {
        let short = if apply { setup.no_room_for(0)? } else { None };
        let stop = short.or_else(|| (!go_on(progress(Step::Decisions, done, total))).then(|| STOPPED.into()));
        if let Some(why) = stop {
            report.stopped.get_or_insert(why);
            break;
        }
        let mut wanted: Vec<(String, Given)> = Vec::new();
        let mut new: Vec<Given> = Vec::new();
        for (place, given) in said.by_ref().take(PHOTOS_AT_ONCE) {
            done += 1;
            let given = decisions::together(given);
            match place {
                Place::Asset(id) => wanted.push((id, given)),
                Place::New(_) => new.push(given),
            }
        }
        let (lib, slug, mut decided) = (setup.lib.clone(), slug.to_owned(), report.decided.clone());
        let (plan, decided, refused) = hands.run(move |inst| {
            let conn = inst.index().conn();
            // Into the trash since its file was looked at.
            let ids: Vec<String> = wanted.iter().map(|(id, _)| id.clone()).collect();
            let trashed = fotela_index::trashed_among(conn, &lib, &ids)?;
            wanted.retain(|(id, _)| !trashed.contains(id));
            let mut plan = decisions::plan(conn, &lib, source, &wanted, &mut decided)?;
            let foreseen = decisions::plan_new(conn, &lib, source, new, &mut decided)?;
            plan.new_albums.extend(foreseen.new_albums);
            plan.deleted_albums.extend(foreseen.deleted_albums);
            let mut refused = Vec::new();
            if apply && !plan.ops.is_empty() {
                let actor = decisions::actor(source);
                let items = std::mem::take(&mut plan.ops)
                    .into_iter()
                    .map(|op| GroupItem {
                        op,
                        op_id: None,
                        actor: actor.clone(),
                    })
                    .collect();
                refused.extend(inst.submit_group(&slug, items)?.into_iter().filter_map(|r| r.err()));
            }
            Ok((plan, decided, refused))
        })?;
        report.decided = decided;
        report.notes.extend(refused);
        albums.extend(plan.new_albums);
        deleted.extend(plan.deleted_albums);
        samples.extend(plan.samples);
        for (month, n) in plan.tagged {
            *tagged.entry(month).or_default() += n;
        }
    }
    report.albums = Albums {
        new: albums.into_values().collect(),
        stay_deleted: deleted.len() as u64,
    };
    report.albums.new.sort();
    report.months = month_hints(&tagged, &samples);
    Ok(())
}
