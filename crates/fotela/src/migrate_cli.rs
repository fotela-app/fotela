//! `fotela migrate --from <service> <folder>`: moving in from another photo
//! service (the import-sources change). A check unless `--apply` is given. The
//! export is only read; `fotela_core::bring` does the work, and here are its
//! progress and its report.

use crate::{Failure, env, human_bytes, photos, print, utc_offset};
use fotela_core::Instance;
use fotela_core::bring::{BringReport, Counts, Progress, Step, bring};
use fotela_core::takeout::MonthHint;
use fotela_sources::OFFERED;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How often a step that goes on says how far it came.
const SAY_EVERY: Duration = Duration::from_secs(10);

/// The services there are, by the word `--from` takes: "takeout (Google Photos)".
fn offered() -> String {
    let each: Vec<String> = OFFERED
        .iter()
        .map(|e| format!("{} ({})", e.about.id, e.about.service))
        .collect();
    each.join(", ")
}

/// The help of `--from`.
pub fn from_help() -> String {
    format!("The service the export is from: {}", offered())
}

pub fn run(from: &str, folder: PathBuf, library: &str, apply: bool, json: bool, data: Option<PathBuf>) -> Result<bool, Failure> {
    let entry = OFFERED
        .iter()
        .find(|e| e.about.id == from)
        .ok_or_else(|| Failure::Usage(format!("--from takes one of: {}; not {from:?}", offered())))?;
    let data = data.ok_or_else(|| Failure::Usage("no data directory: pass --data <DIR> or set FOTELA_DATA".into()))?;
    let inst = Instance::open(&data, env()?)?;
    if !json {
        for note in inst.recovery_notes() {
            eprintln!("recovery: {note}");
        }
    }
    let folder = inst.export_rules()?.check(&folder)?;

    let mut said: Option<(Step, Instant)> = None;
    let mut go_on = |p: Progress| {
        if !json && said.is_none_or(|(step, at)| step != p.step || at.elapsed() >= SAY_EVERY) {
            eprintln!("{}", how_far(p));
            said = Some((p.step, Instant::now()));
        }
        true
    };
    let report = bring(&inst, &mut *(entry.open)(&folder), library, apply, &mut go_on)?;

    // Nothing to report on: the folder is not what it should be, or the source could not list it.
    if let Some(why) = &report.stopped
        && report.files.total == 0
    {
        return Err(Failure::Usage(why.clone()));
    }
    print(json, &report, || say(&report));
    Ok(report.stopped.is_none() && report.files.unreadable.is_empty())
}

fn how_far(p: Progress) -> String {
    match p.step {
        Step::Listing => format!("reading the export: {} photos so far", p.done),
        Step::Files => format!("photos: {} of {}", p.done, p.total),
        Step::Decisions => format!("albums and details: {} of {}", p.done, p.total),
    }
}

/// The report in words.
fn say(report: &BringReport) {
    let files = &report.files;
    let coming = if report.applied { "imported" } else { "to import" };
    println!(
        "{} files in the export: {} {coming} ({}), {} already in the library",
        files.total,
        files.new,
        human_bytes(files.new_bytes),
        files.already_there
    );
    let line = |n: u64, what: &str| {
        if n > 0 {
            println!("  {n} {what}");
        }
    };
    line(files.another_copy, "with the same content as another file of the export");
    line(files.in_trash, "in fotela's trash, where they stay");
    line(files.purged, "deleted for good in fotela, not imported again");
    for l in &files.left_out {
        line(l.files, &format!("left out: {}", l.reason));
    }
    line(files.not_reached, "not reached");

    let albums = &report.albums;
    if !albums.new.is_empty() || albums.stay_deleted > 0 {
        println!("albums: {} new", albums.new.len());
        for title in &albums.new {
            println!("    {title}");
        }
        line(albums.stay_deleted, "deleted in fotela, not made again");
    }

    let decided = &report.decided;
    let rec = if report.applied { "recorded" } else { "to record" };
    for (what, counts) in [
        ("dates", &decided.captured),
        ("descriptions", &decided.description),
        ("places", &decided.place),
        ("favourites", &decided.favorite),
        ("ratings", &decided.rating),
        ("tags", &decided.tags),
        ("names", &decided.names),
        ("photos in albums", &decided.in_albums),
    ] {
        if *counts != Counts::default() {
            println!("{}", counted(what, counts, rec));
        }
    }

    for note in &report.notes {
        println!("{note}");
    }
    for s in &files.not_a_photo {
        println!("not imported {}: {}", s.path, s.reason);
    }
    for s in &files.unreadable {
        println!("FAILED  {}: {}", s.path, s.reason);
    }
    print_months(&report.months);
    if let Some(why) = &report.stopped {
        println!("stopped early: {why}; run it again to go on");
    }
    if !report.applied {
        println!("only a check, by names, sizes and dates: nothing was written; run it again with --apply to import");
    }
}

/// One kind of value: how many are recorded, and of the others why not.
fn counted(what: &str, counts: &Counts, rec: &str) -> String {
    let mut line = format!("{what}: {} {rec}", counts.recorded);
    for (n, why) in [
        (counts.already_had, "already there"),
        (counts.before, "recorded earlier and changed since"),
        (counts.refused, "refused"),
    ] {
        if n > 0 {
            line.push_str(&format!(", {n} {why}"));
        }
    }
    line
}

/// The months whose capture times came in UTC, for choosing their zone; nothing without any.
pub fn print_months(months: &[MonthHint]) {
    if months.is_empty() {
        return;
    }
    println!("capture times recorded in UTC, tagged \"time zone unknown\"; choose their zone with `fotela time-zone`:");
    for m in months {
        match m.offset_min {
            Some(off) => {
                let from = m.from_month.as_ref().map(|f| format!(", from {f}")).unwrap_or_default();
                println!(
                    "  {}  {} tagged, nearby photos suggest {} ({}{from})",
                    m.month,
                    m.tagged,
                    utc_offset(off),
                    photos(m.based_on)
                );
            }
            None => println!("  {}  {} tagged, no suggestion", m.month, m.tagged),
        }
    }
}
