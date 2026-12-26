//! The mover: originals go to the storage on a thread of their own, and nothing waits for it.

use crate::common;
use common::*;
use fotela_core::bring::{STOPPED, bring};
use fotela_core::mover::{MoverHandle, MoverStatus};
use fotela_core::watch::config::Named;
use fotela_core::watch::run::WatchHandle;
use fotela_core::{Instance, OriginalsChoice, Resolved, Tuning, VerifyOptions, Writer, trash};
use fotela_protocol::{LibraryId, Op};
use fotela_sources::example::Shoebox;
use fotela_store::s3::pretend::{Pretend, Trouble};
use fotela_store::s3::{Client, Patience};
use fotela_store::{BlobStore, NameHint};
use serde_json::json;
use std::time::{Duration, Instant};

const PAUSE_MS: u64 = 600;

/// Opened as `serve` does, with short pauses.
fn open(sb: &Sandbox, salt: u128) -> Instance {
    open_with(sb, salt, |_| ())
}

fn open_with(sb: &Sandbox, salt: u128, tune: impl FnOnce(&mut Tuning)) -> Instance {
    let mut env = env(salt);
    env.storage.originals = OriginalsChoice::Moved;
    env.tuning.originals_pause_ms = PAUSE_MS;
    tune(&mut env.tuning);
    Instance::open(&sb.data(), env).unwrap()
}

/// `n` photos, imported and not moved.
fn with_photos(n: u32) -> (Sandbox, Instance) {
    let sb = Sandbox::stored();
    for i in 0..n {
        sb.write(&format!("{i}.jpg"), &photo(i));
    }
    let inst = open(&sb, 100);
    inst.import("family", &sb.src()).unwrap();
    assert_eq!(here(&sb), n as usize);
    (sb, inst)
}

fn storage(sb: &Sandbox) -> &Pretend {
    sb.storage.as_ref().unwrap()
}

/// How many originals lie in the data directory. The storage is not asked.
fn here(sb: &Sandbox) -> usize {
    let files = list(&sb.data().join("originals"));
    files
        .iter()
        .filter(|file| file.rsplit('/').next().unwrap().len() == 64 && !file.contains(".leaving"))
        .count()
}

fn family(inst: &Instance) -> LibraryId {
    inst.library("family").unwrap().library_id.clone()
}

#[track_caller]
fn wait_until(mover: &MoverHandle, what: &str, done: impl Fn(&MoverStatus) -> bool) -> MoverStatus {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let status = mover.status().unwrap();
        if done(&status) {
            return status;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}: {status:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[track_caller]
fn wait_for(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What a full verify finds, once nothing else runs.
fn verified(writer: Writer) -> Vec<fotela_core::Issue> {
    writer
        .run(|inst| inst.verify_begin(None, VerifyOptions { full: true }))
        .and_then(|mut run| {
            run = writer.run(move |inst| run.step(inst).map(|_| run))?;
            while run.read() {}
            writer.run(|inst| run.finish(inst))
        })
        .unwrap()
        .errors
}

#[test]
fn what_an_earlier_run_left_and_what_comes_in_go_to_the_storage_and_every_photo_opens() {
    let (sb, inst) = with_photos(3);
    drop(inst);
    let writer = Writer::start(open(&sb, 200));
    let mover = MoverHandle::start(&writer).unwrap().unwrap();
    wait_for("the first three", || storage(&sb).names().len() == 3 && here(&sb) == 0);

    sb.write("later.jpg", &photo(9));
    let src = sb.src();
    writer.run(move |inst| inst.import("family", &src)).unwrap();
    wait_for("the fourth", || storage(&sb).names().len() == 4 && here(&sb) == 0);
    wait_until(&mover, "a quiet mover", |s| *s == MoverStatus::default());
    assert_eq!(verified(writer), []);
}

#[test]
fn a_library_on_the_disk_has_no_mover_plain_or_encrypted() {
    let plain = Sandbox::with(false);
    assert!(MoverHandle::start(&Writer::start(plain.open())).unwrap().is_none());
    let encrypted = tempfile::tempdir().unwrap();
    let data = encrypted.path().join("data");
    init_encrypted(&data);
    let inst = Instance::open(&data, env(1)).unwrap();
    assert!(MoverHandle::start(&Writer::start(inst)).unwrap().is_none());
}

#[test]
fn while_the_storage_is_silent_changes_are_made_and_the_mover_is_dropped_at_once() {
    let (sb, inst) = with_photos(1);
    let assets = sb.asset_ids();
    storage(&sb).trouble(Trouble {
        silent: true,
        ..Default::default()
    });
    let writer = Writer::start(inst);
    let mover = MoverHandle::start(&writer).unwrap().unwrap();
    wait_for("a request", || storage(&sb).connections() > 0);
    let began = Instant::now();
    let op = Op::AssetTrash { assets };
    writer.run(move |inst| inst.submit("family", op, None, "user:test")).unwrap();
    drop(mover);
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(here(&sb), 1);
}

#[test]
fn a_storage_that_takes_nothing_is_left_alone_for_longer_each_time_and_used_when_it_is_back() {
    let (sb, inst) = with_photos(2);
    storage(&sb).trouble(Trouble {
        room: Some(0),
        ..Default::default()
    });
    let writer = Writer::start(inst);
    let mover = MoverHandle::start(&writer).unwrap().unwrap();
    let status = wait_until(&mover, "a problem", |s| s.problem.is_some());
    assert!(
        status
            .problem
            .unwrap()
            .starts_with("originals cannot be moved to the storage")
    );
    assert_eq!((status.waits.originals, status.waits.oldest.is_some()), (2, true));
    storage(&sb).asked();
    std::thread::sleep(Duration::from_millis(PAUSE_MS / 2));
    assert_eq!(storage(&sb).asked(), Vec::<String>::new(), "nothing is asked during a pause");

    storage(&sb).trouble(Trouble::default());
    wait_until(&mover, "an empty waiting area", |s| *s == MoverStatus::default());
    assert_eq!(storage(&sb).names().len(), 2);
}

#[test]
fn one_original_that_cannot_go_does_not_hold_up_the_others() {
    let sb = Sandbox::stored();
    let mut large = photo(0);
    large.resize(400_000, 0);
    sb.write("0.jpg", &large);
    let inst = open(&sb, 100);
    inst.import("family", &sb.src()).unwrap();
    for i in 1..4 {
        sb.write(&format!("{i}.jpg"), &photo(i));
    }
    inst.import("family", &sb.src()).unwrap();
    storage(&sb).trouble(Trouble {
        room: Some(100_000),
        ..Default::default()
    });
    let writer = Writer::start(inst);
    let _mover = MoverHandle::start(&writer).unwrap().unwrap();
    wait_for("the small ones", || storage(&sb).names().len() == 3 && here(&sb) == 1);
}

#[test]
fn what_was_purged_is_deleted_in_the_storage_once_that_answers() {
    let (sb, inst) = with_photos(2);
    let writer = Writer::start(inst);
    let mover = MoverHandle::start(&writer).unwrap().unwrap();
    wait_for("both", || storage(&sb).names().len() == 2 && here(&sb) == 0);
    storage(&sb).trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let assets = sb.asset_ids();
    writer
        .run(move |inst| {
            inst.submit("family", Op::AssetTrash { assets }, None, "user:test")?;
            trash::empty(inst, "family", 0, "user:test")
        })
        .unwrap();
    let status = wait_until(&mover, "a problem", |s| s.problem.is_some());
    assert_eq!((status.waits.originals, status.waits.leaving), (0, 2), "{status:?}");
    storage(&sb).trouble(Trouble::default());
    wait_until(&mover, "no notes", |s| *s == MoverStatus::default());
    assert_eq!(storage(&sb).names(), Vec::<String>::new());
}

#[test]
fn an_original_no_sidecar_names_is_not_sent() {
    let (sb, inst) = with_photos(1);
    let lib = family(&inst);
    let stores = inst.stores_beside().unwrap();
    let staged = stores
        .stage(&lib, &mut &b"an upload whose sidecar is not written yet"[..])
        .unwrap();
    let hint = NameHint {
        captured: None,
        ext: "jpg",
        stem_of: None,
        purged: 0,
    };
    stores.commit(&lib, staged, &hint).unwrap();
    let writer = Writer::start(inst);
    let mover = MoverHandle::start(&writer).unwrap().unwrap();
    wait_for("the photo", || storage(&sb).names().len() == 1);
    let status = wait_until(&mover, "a look", |s| s.waits.originals == 1);
    assert_eq!(status.problem, None);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(storage(&sb).names().len(), 1);
}

#[test]
fn a_file_cut_short_in_the_storage_gives_way_to_the_whole_one() {
    let (sb, inst) = with_photos(1);
    let file = sb.original_files().remove(0);
    let whole = std::fs::read(&file).unwrap();
    let id = file.file_name().unwrap().to_str().unwrap();
    let name = format!("photos/{}/{}/{id}", family(&inst), &id[..2]);
    storage(&sb).set_file(&name, Some(&whole[..whole.len() / 2]));
    let writer = Writer::start(inst);
    let _mover = MoverHandle::start(&writer).unwrap().unwrap();
    wait_for("the move", || here(&sb) == 0);
    assert!(storage(&sb).file(&name).unwrap() == whole);
    assert_eq!(verified(writer), []);
}

#[test]
fn parts_that_an_earlier_run_left_are_removed_and_those_of_others_stay() {
    let (sb, inst) = with_photos(0);
    let client = Client::new(storage(&sb).access("photos"), Patience::default()).unwrap();
    client.start_parts(&format!("{}/00/x", family(&inst))).unwrap();
    client.start_parts("somebody/00/x").unwrap();
    let writer = Writer::start(inst);
    let _mover = MoverHandle::start(&writer).unwrap().unwrap();
    wait_for("the parts to go", || storage(&sb).unfinished() == 1);
    let left = client.unfinished().unwrap();
    assert_eq!(left[0].0, "somebody/00/x");
}

#[test]
fn a_library_made_while_the_mover_runs_is_moved_too() {
    let (sb, inst) = with_photos(1);
    let writer = Writer::start(inst);
    let mover = MoverHandle::start(&writer).unwrap().unwrap();
    wait_for("the first", || storage(&sb).names().len() == 1);
    let src = sb.src();
    writer
        .run_mut(move |inst| {
            inst.create_library("travel", None)?;
            inst.import("travel", &src)
        })
        .unwrap();
    wait_for("the other library's", || storage(&sb).names().len() == 2);
    wait_until(&mover, "a quiet mover", |s| *s == MoverStatus::default());
}

/// The storage takes nothing, and about two of the photos of 20,000 bytes may wait for it.
fn behind(photos: u32) -> (Sandbox, Instance) {
    let sb = Sandbox::stored();
    for i in 0..photos {
        let mut bytes = photo(i);
        bytes.resize(20_000, 0);
        sb.write(&format!("{i}.jpg"), &bytes);
    }
    storage(&sb).trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let inst = open_with(&sb, 100, |tuning| {
        tuning.originals_waiting_bytes = Some(50_000);
        tuning.batch_files = 1;
        tuning.watch_batch_files = 1;
        tuning.watch_settle_ms = 50;
        tuning.watch_scan_every_ms = 100;
    });
    (sb, inst)
}

#[test]
fn files_of_a_watched_folder_stay_there_until_there_is_room_for_them() {
    let (sb, inst) = behind(5);
    let src = sb.src().canonicalize().unwrap();
    inst.watch_add(
        &Named::look(&src),
        "family",
        false,
        &Resolved::external_roots(inst.libraries()),
    )
    .unwrap();
    let writer = Writer::start(inst);
    let _mover = MoverHandle::start(&writer).unwrap().unwrap();
    let watch = WatchHandle::start(writer.clone()).unwrap();
    wait_for("the folder's problem", || {
        watch.status()[0]
            .problem
            .as_ref()
            .is_some_and(|p| p.contains("the storage of the originals is behind"))
    });
    assert_eq!(here(&sb), 2);
    storage(&sb).trouble(Trouble::default());
    wait_for("all five", || storage(&sb).names().len() == 5 && here(&sb) == 0);
    wait_for("no problem", || watch.status()[0].problem.is_none());
}

/// The same photos as the export of another service.
fn export(sb: &Sandbox) -> Shoebox {
    let photos: Vec<_> = (0..5).map(|i| json!({ "file": format!("{i}.jpg") })).collect();
    sb.write("shoebox.json", json!({ "photos": photos }).to_string().as_bytes());
    Shoebox::new(&sb.src())
}

#[test]
fn what_is_moved_in_waits_for_the_storage_and_can_be_stopped_meanwhile() {
    let (sb, inst) = behind(5);
    let writer = Writer::start(inst);
    let _mover = MoverHandle::start(&writer).unwrap().unwrap();
    let begun = Instant::now();
    let report = bring(&writer, &mut export(&sb), "family", true, &mut |_| {
        begun.elapsed() < Duration::from_secs(3)
    })
    .unwrap();
    assert_eq!((report.stopped.as_deref(), report.files.new), (Some(STOPPED), 2));
    storage(&sb).trouble(Trouble::default());
    let report = bring(&writer, &mut export(&sb), "family", true, &mut |_| true).unwrap();
    assert_eq!((report.stopped, report.files.new, report.files.already_there), (None, 3, 2));
}

#[test]
fn a_command_that_moves_photos_in_ends_when_too_many_wait_as_nothing_moves_them() {
    let (sb, inst) = behind(5);
    let report = bring(&inst, &mut export(&sb), "family", true, &mut |_| true).unwrap();
    let why = report.stopped.unwrap();
    assert!(why.contains("the storage of the originals is behind"), "{why}");
    assert_eq!((report.files.new, here(&sb)), (2, 2));
}

#[test]
fn a_file_larger_than_what_may_wait_is_let_in_while_nothing_waits_and_one_at_a_time() {
    let (sb, inst) = behind(0);
    let (lib, stores) = (family(&inst), inst.stores_beside().unwrap());
    let first = stores.promise(&lib, 1_000_000).unwrap();
    assert!(first.is_some());
    assert!(stores.promise(&lib, 1).unwrap().is_none(), "the first is on its way");
    drop(first);
    let small = stores.promise(&lib, 30_000).unwrap();
    assert!(stores.promise(&lib, 30_000).unwrap().is_none());
    assert!(stores.promise(&lib, 20_000).unwrap().is_some());
    drop((small, sb));
}
