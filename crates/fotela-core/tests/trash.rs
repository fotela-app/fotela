//! The trash: trashing and restoring, listing, and emptying it in small jobs
//! with a record of each run.

use crate::common;
use common::*;
use fotela_core::trash::{self, RETENTION_DAYS};
use fotela_core::{Clock, Env, Instance, ScanOptions, ThumbSize, VerifyOptions, Viewer};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::{Op, Timestamp, TrashRun};
use serde_json::json;
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

const FULL: VerifyOptions = VerifyOptions { full: true };
const ACTOR: &str = "user:test";
const DAY: i64 = 86_400;
const KEEP_S: u64 = RETENTION_DAYS as u64 * DAY as u64;
const START: i64 = 1_795_593_600;

/// A clock the test moves by hand.
struct Hand(Arc<AtomicI64>);

impl Clock for Hand {
    fn now(&self) -> Timestamp {
        Timestamp::from_unix_seconds(self.0.load(Ordering::SeqCst))
    }
}

fn open_at(sb: &Sandbox, now: &Arc<AtomicI64>, salt: u128) -> Instance {
    let env = Env {
        clock: Box::new(Hand(now.clone())),
        ..env(salt)
    };
    Instance::open(&sb.data(), env).unwrap()
}

fn op(name: &str, args: serde_json::Value) -> Op {
    Op::parse(name, &args).unwrap().unwrap()
}

fn library_with(sb: &Sandbox, n: u32) -> Vec<String> {
    for i in 0..n {
        sb.write(&format!("{i}.jpg"), &photo(i));
    }
    sb.open().import("family", &sb.src()).unwrap();
    sb.asset_ids()
}

fn runs(sb: &Sandbox) -> Vec<String> {
    list(&sb.data().join("meta/family/trash"))
}

fn run_bytes(sb: &Sandbox, name: &str) -> Vec<u8> {
    fs::read(sb.data().join("meta/family/trash").join(name)).unwrap()
}

/// The dump without the journal's position and the list of applied ops,
/// which a restore does move.
fn what_a_person_sees(inst: &Instance) -> String {
    let dump = inst.dump().unwrap();
    let body = dump.split("# applied_op").next().unwrap();
    body.lines()
        .filter(|l| !l.starts_with("[\"0000000000000G000000000001\",\"family\""))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn trash_then_restore_leaves_tags_and_albums_as_they_were() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 3);
    let inst = sb.open();
    inst.submit(
        "family",
        op("tag.add", json!({"assets": [ids[0], ids[1]], "tag": "Beach"})),
        None,
        ACTOR,
    )
    .unwrap();
    inst.submit(
        "family",
        op("album.create", json!({"album_id": "A1", "title": "Summer"})),
        None,
        ACTOR,
    )
    .unwrap();
    inst.submit(
        "family",
        op("album.add", json!({"album_id": "A1", "assets": [ids[0], ids[2]]})),
        None,
        ACTOR,
    )
    .unwrap();
    let before = what_a_person_sees(&inst);

    trash::trash(&inst, "family", &[ids[0].clone(), ids[2].clone()], ACTOR).unwrap();
    let listed = trash::list(&inst, "family").unwrap();
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .all(|l| l.kept_until.unix_seconds() - l.trashed_at.unix_seconds() == 30 * DAY)
    );
    assert!(listed.iter().all(|l| l.bytes > 0 && l.mime == "image/jpeg"));
    assert_ne!(what_a_person_sees(&inst), before);

    trash::restore(&inst, "family", &[ids[0].clone(), ids[2].clone()], ACTOR).unwrap();
    assert_eq!(what_a_person_sees(&inst), before);
    assert!(trash::list(&inst, "family").unwrap().is_empty());
    assert!(inst.verify(None, FULL).unwrap().ok());
}

#[test]
fn trashing_nothing_or_an_unknown_asset_is_refused_and_records_nothing() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    let err = trash::trash(&inst, "family", &[], ACTOR).unwrap_err();
    assert!(err.to_string().contains("no assets given"), "{err}");
    let err = trash::restore(&inst, "family", &[], ACTOR).unwrap_err();
    assert!(err.to_string().contains("no assets given"), "{err}");
    let err = trash::trash(&inst, "family", &[ids[0].clone(), "NOSUCHASSET".into()], ACTOR).unwrap_err();
    assert!(err.to_string().contains("NOSUCHASSET"), "{err}");
    assert!(trash::list(&inst, "family").unwrap().is_empty());
}

#[test]
fn thirty_days_in_the_trash_keep_an_asset_and_thirty_one_purge_it() {
    let sb = Sandbox::new();
    for n in 0..2 {
        let payload = format!("picture {n}");
        let spec = JpegSpec {
            payload: payload.as_bytes(),
            ..Default::default()
        };
        sb.write(&format!("{n}.jpg"), &photo_jpeg(&spec, 64, 48));
    }
    sb.open().import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    {
        let viewer = Viewer::open(&sb.data(), env(700)).unwrap();
        for id in &ids {
            for edge in [256, 1440] {
                assert!(viewer.thumbnail(id, ThumbSize::from_edge(edge).unwrap()).unwrap().is_some());
            }
        }
    }
    assert_eq!(list(&sb.data().join("derived/family")).len(), 4);

    let now = Arc::new(AtomicI64::new(START));
    let inst = open_at(&sb, &now, 1);
    trash::trash(&inst, "family", &ids, ACTOR).unwrap();

    now.store(START + 29 * DAY, Ordering::SeqCst);
    assert!(trash::empty(&inst, "family", KEEP_S, ACTOR).unwrap().is_none());
    assert_eq!(sb.originals().len(), 2);
    assert!(runs(&sb).is_empty());

    now.store(START + 31 * DAY, Ordering::SeqCst);
    let plan = trash::plan(&inst, "family", KEEP_S).unwrap();
    assert_eq!(plan.assets.len(), 2);
    assert!(plan.bytes > 0 && plan.leftovers.is_empty());
    assert!(runs(&sb).is_empty(), "planning writes nothing");
    let report = trash::empty(&inst, "family", KEEP_S, ACTOR).unwrap().unwrap();
    assert_eq!((report.purged, report.kept, report.bytes), (2, 0, plan.bytes));
    assert!(report.leftovers.is_empty());
    assert_eq!((sb.originals().len(), sb.sidecars().len()), (0, 0));
    assert!(list(&sb.data().join("derived/family")).is_empty());
    assert!(inst.verify(None, FULL).unwrap().ok());
    assert_eq!(runs(&sb).len(), 1);
    let doc = TrashRun::parse(&run_bytes(&sb, &runs(&sb)[0])).unwrap();
    assert_eq!(doc.planned.len(), 2);
    assert_eq!(doc.outcome.unwrap().purged.len(), 2);
}

#[test]
fn an_asset_restored_between_begin_and_step_is_kept_and_untouched() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 2);
    let inst = sb.open();
    trash::trash(&inst, "family", &ids, ACTOR).unwrap();
    let mut run = trash::begin(&inst, "family", 0, ACTOR).unwrap().unwrap();
    trash::restore(&inst, "family", &ids[..1], ACTOR).unwrap();
    while run.step(&inst).unwrap() {}
    let report = run.finish(&inst).unwrap();
    assert_eq!((report.purged, report.kept), (1, 1));
    assert_eq!((sb.originals().len(), sb.sidecars().len()), (1, 1));
    assert_eq!(sb.asset_ids(), ids[..1], "the restored one is still there");
    let doc = TrashRun::parse(&run_bytes(&sb, &runs(&sb)[0])).unwrap();
    let outcome = doc.outcome.unwrap();
    assert_eq!(outcome.kept.len(), 1);
    assert_eq!(outcome.kept[0].as_str(), ids[0]);
    assert!(inst.verify(None, FULL).unwrap().ok());
}

#[test]
fn a_run_over_130_assets_takes_three_steps() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 130);
    let inst = sb.open();
    trash::trash(&inst, "family", &ids, ACTOR).unwrap();
    let mut run = trash::begin(&inst, "family", 0, ACTOR).unwrap().unwrap();
    let mut steps = 1;
    while run.step(&inst).unwrap() {
        steps += 1;
    }
    assert_eq!(steps, 3);
    assert_eq!(run.finish(&inst).unwrap().purged, 130);
    assert_eq!(sb.sidecars().len(), 0);
}

#[test]
fn nothing_is_purged_when_the_run_document_cannot_be_written() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 2);
    let inst = sb.open();
    trash::trash(&inst, "family", &ids, ACTOR).unwrap();
    fs::write(sb.data().join("meta/family/trash"), b"in the way").unwrap();
    assert!(trash::empty(&inst, "family", 0, ACTOR).is_err());
    assert_eq!((sb.originals().len(), sb.sidecars().len()), (2, 2));
    assert_eq!(trash::list(&inst, "family").unwrap().len(), 2);
}

#[test]
fn emptying_the_trash_of_an_external_library_leaves_the_users_files_alone() {
    let sb = Sandbox::with_external();
    for (name, n) in [("a.jpg", 1), ("b.jpg", 2)] {
        fs::write(sb.external().join(name), photo(n)).unwrap();
    }
    let inst = sb.open();
    inst.scan("shared", ScanOptions::default()).unwrap();
    let ids: Vec<String> = list(&sb.data().join("meta/shared/assets"))
        .iter()
        .map(|rel| {
            let text = fs::read_to_string(sb.data().join("meta/shared/assets").join(rel)).unwrap();
            serde_json::from_str::<serde_json::Value>(&text).unwrap()["asset_id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(ids.len(), 2);
    let before = folder_snapshot(&sb.external());
    trash::trash(&inst, "shared", &ids, ACTOR).unwrap();
    let report = trash::empty(&inst, "shared", 0, ACTOR).unwrap().unwrap();
    assert_eq!(report.purged, 2);
    assert!(list(&sb.data().join("meta/shared/assets")).is_empty());
    assert_eq!(folder_snapshot(&sb.external()), before);
}

/// Puts a folder where the original `rel` is, so that removing it fails
/// whoever runs the test; [`Blocked::unblock`] puts the original back.
struct Blocked {
    at: std::path::PathBuf,
    aside: std::path::PathBuf,
}

impl Blocked {
    fn new(sb: &Sandbox, rel: &str) -> Self {
        let at = sb.data().join("originals/family").join(rel);
        let aside = sb.dir.path().join("aside");
        fs::rename(&at, &aside).unwrap();
        fs::create_dir(&at).unwrap();
        fs::write(at.join("in the way"), b"x").unwrap();
        Self { at, aside }
    }
    fn unblock(&self) {
        fs::remove_dir_all(&self.at).unwrap();
        fs::rename(&self.aside, &self.at).unwrap();
    }
}

/// The asset of the first original, and that original's path.
fn first_asset(sb: &Sandbox) -> (String, String) {
    let sidecar = sb.sidecars().remove(0);
    let text = fs::read_to_string(sb.data().join("meta/family/assets").join(&sidecar)).unwrap();
    let id = serde_json::from_str::<serde_json::Value>(&text).unwrap()["asset_id"]
        .as_str()
        .unwrap()
        .to_owned();
    (id, sidecar.strip_suffix(".json").unwrap().to_owned())
}

#[test]
fn a_file_that_could_not_be_removed_is_recorded_stays_while_blocked_and_goes_once_unblocked() {
    let sb = Sandbox::new();
    library_with(&sb, 2);
    let (gone, original) = first_asset(&sb);
    let blocked = Blocked::new(&sb, &original);
    let inst = sb.open();
    trash::trash(&inst, "family", std::slice::from_ref(&gone), ACTOR).unwrap();

    let report = trash::empty(&inst, "family", 0, ACTOR).unwrap().unwrap();
    assert_eq!((report.purged, report.leftovers.len()), (1, 1));
    assert_eq!(report.leftovers[0].asset_id.as_str(), gone);
    let first = runs(&sb);
    assert_eq!(first.len(), 1);
    let first_doc = run_bytes(&sb, &first[0]);
    let doc = TrashRun::parse(&first_doc).unwrap();
    assert_eq!(doc.outcome.unwrap().leftovers.len(), 1);

    // Still blocked: it is in the plan and the report, and no document is written.
    assert_eq!(trash::plan(&inst, "family", 0).unwrap().leftovers.len(), 1);
    let again = trash::empty(&inst, "family", 0, ACTOR).unwrap().unwrap();
    assert_eq!(
        (again.run_id, again.purged, again.removed_leftovers, again.leftovers.len()),
        (None, 0, 0, 1)
    );
    assert_eq!(runs(&sb), first, "old leftovers alone write no document");

    // What is left is named as such by verify.
    blocked.unblock();
    let verify = inst.verify(None, FULL).unwrap();
    assert_eq!(verify.errors.len(), 1, "{verify:#?}");
    assert_eq!(verify.errors[0].kind, "orphan-original");
    assert!(
        verify.errors[0].detail.starts_with("what is left of a purge"),
        "{}",
        verify.errors[0].detail
    );

    let done = trash::empty(&inst, "family", 0, ACTOR).unwrap().unwrap();
    assert_eq!((done.run_id, done.removed_leftovers, done.leftovers.len()), (None, 1, 0));
    assert_eq!(sb.originals().len(), 1);
    assert!(inst.verify(None, FULL).unwrap().ok());
    assert!(trash::empty(&inst, "family", 0, ACTOR).unwrap().is_none());
    assert_eq!(runs(&sb), first);
    assert_eq!(run_bytes(&sb, &first[0]), first_doc, "a finished document is never rewritten");
}

#[test]
fn a_leftover_whose_content_was_imported_again_is_kept_and_the_asset_is_intact() {
    let sb = Sandbox::new();
    library_with(&sb, 2);
    let (gone, original) = first_asset(&sb);
    let blocked = Blocked::new(&sb, &original);
    let inst = sb.open();
    trash::trash(&inst, "family", std::slice::from_ref(&gone), ACTOR).unwrap();
    let report = trash::empty(&inst, "family", 0, ACTOR).unwrap().unwrap();
    assert_eq!(report.leftovers.len(), 1);
    blocked.unblock();
    inst.import("family", &sb.src()).unwrap();
    assert_eq!((sb.originals().len(), sb.sidecars().len()), (2, 2));

    assert!(trash::empty(&inst, "family", 0, ACTOR).unwrap().is_none(), "nothing to retry");
    assert_eq!((sb.originals().len(), sb.sidecars().len()), (2, 2));
    assert!(inst.verify(None, FULL).unwrap().ok());
}

#[test]
fn a_run_document_that_cannot_be_read_is_skipped() {
    let sb = Sandbox::new();
    library_with(&sb, 1);
    fs::create_dir_all(sb.data().join("meta/family/trash")).unwrap();
    fs::write(sb.data().join("meta/family/trash/00000000000000000000000001.json"), b"{ cut").unwrap();
    let inst = sb.open();
    assert!(trash::plan(&inst, "family", 0).unwrap().leftovers.is_empty());
    assert!(trash::empty(&inst, "family", 0, ACTOR).unwrap().is_none());
}

#[test]
fn a_retention_longer_than_any_time_purges_nothing() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    trash::trash(&inst, "family", &ids, "cli").unwrap();
    for older in [u64::MAX, i64::MAX as u64, 4_000_000_000_000] {
        assert!(trash::empty(&inst, "family", older, "cli").unwrap().is_none(), "{older}");
    }
}

#[test]
fn a_record_that_names_an_impossible_place_stops_no_emptying_and_no_writer() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let hash = "ab".repeat(32);
    for (n, locator) in ["p:1:.staging/x.jpg", "../../outside.jpg", "x:1:a.jpg", ""]
        .iter()
        .enumerate()
    {
        let doc = json!({
            "v": 1, "run_id": format!("0000000000000000000000000{n}"), "actor": "cli", "older_than_s": 0,
            "started": "2026-01-01T00:00:00Z", "planned": [],
            "outcome": { "finished": "2026-01-01T00:00:00Z", "purged": [], "kept": [], "leftovers": [
                { "asset_id": ids[0], "content_hash": hash, "locator": locator, "reason": "x" }
            ] }
        });
        let dir = sb.data().join("meta/family/trash");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("{n}.json")), doc.to_string()).unwrap();
    }
    let writer = fotela_core::Writer::start(sb.open());
    let wanted = ids.clone();
    let report = writer
        .run(move |inst| {
            trash::trash(inst, "family", &wanted, "cli")?;
            trash::empty(inst, "family", 0, "cli")
        })
        .unwrap()
        .unwrap();
    assert_eq!((report.purged, report.removed_leftovers, report.leftovers.len()), (1, 0, 0));
    assert!(!writer.stopped());
}

#[test]
fn an_emptying_whose_record_cannot_be_written_leaves_the_writer_running() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 2);
    fs::write(sb.data().join("meta/family/trash"), b"in the way").unwrap();
    let writer = fotela_core::Writer::start(sb.open());
    let one = vec![ids[0].clone()];
    writer.run(move |inst| trash::trash(inst, "family", &one, "cli")).unwrap();
    let refused = writer.run(|inst| trash::empty(inst, "family", 0, "cli"));
    assert!(refused.is_err());
    assert!(!writer.stopped());
    assert_eq!(sb.sidecars().len(), 2, "nothing was purged");
    let two = vec![ids[1].clone()];
    writer.run(move |inst| trash::trash(inst, "family", &two, "cli")).unwrap();
}

#[test]
fn a_run_whose_end_cannot_be_recorded_still_finishes() {
    let sb = Sandbox::new();
    let ids = library_with(&sb, 1);
    let inst = sb.open();
    trash::trash(&inst, "family", &ids, "cli").unwrap();
    let mut run = trash::begin(&inst, "family", 0, "cli").unwrap().unwrap();
    while run.step(&inst).unwrap() {}
    fs::remove_dir_all(sb.data().join("meta/family/trash")).unwrap();
    fs::write(sb.data().join("meta/family/trash"), b"in the way").unwrap();
    assert_eq!(run.finish(&inst).unwrap().purged, 1);
    assert!(sb.originals().is_empty());
}
