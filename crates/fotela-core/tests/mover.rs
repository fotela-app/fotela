//! The mover: originals go to the storage on a thread of their own, and nothing waits for it.
#![cfg(not(windows))]

use crate::common;
use common::*;
use fotela_core::bring::{STOPPED, bring};
use fotela_core::mover::{self, MoverHandle, MoverStatus};
use fotela_core::s3::Cause;
use fotela_core::search::VectorSpace;
use fotela_core::watch::config::Named;
use fotela_core::watch::run::WatchHandle;
use fotela_core::{Instance, OriginalsChoice, Resolved, ThumbSize, Tuning, VerifyOptions, Viewer, Writer, trash};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::{ContentHash, LibraryId, Op};
use fotela_sources::example::Shoebox;
use fotela_store::s3::pretend::{Pretend, Trouble};
use fotela_store::s3::{Client, Patience};
use fotela_store::{BlobStore, NameHint};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const PAUSE_MS: u64 = 600;

/// Opened as `serve` does, with short pauses.
fn open(sb: &Sandbox, apart: u128) -> Instance {
    open_with(sb, apart, |_| ())
}

fn open_with(sb: &Sandbox, apart: u128, tune: impl FnOnce(&mut Tuning)) -> Instance {
    let mut env = env(apart);
    env.storage.originals = OriginalsChoice::Moved;
    env.tuning.originals_pause_ms = PAUSE_MS;
    tune(&mut env.tuning);
    Instance::open(&sb.data(), env).unwrap()
}

fn start(writer: &Writer) -> Option<MoverHandle> {
    MoverHandle::start(writer, Box::new(|_, _| true)).unwrap()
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
    let mover = start(&writer).unwrap();
    wait_for("the first three", || storage(&sb).originals().len() == 3 && here(&sb) == 0);

    sb.write("later.jpg", &photo(9));
    let src = sb.src();
    writer.run(move |inst| inst.import("family", &src)).unwrap();
    wait_for("the fourth", || storage(&sb).originals().len() == 4 && here(&sb) == 0);
    wait_until(&mover, "a quiet mover", |s| *s == MoverStatus::default());
    assert_eq!(verified(writer), []);
}

#[test]
fn a_library_on_the_disk_has_no_mover_plain_or_encrypted() {
    let plain = Sandbox::with(false);
    assert!(start(&Writer::start(plain.open())).is_none());
    let encrypted = tempfile::tempdir().unwrap();
    let data = encrypted.path().join("data");
    init_encrypted(&data);
    let inst = Instance::open(&data, env(1)).unwrap();
    assert!(start(&Writer::start(inst)).is_none());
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
    let mover = start(&writer).unwrap();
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
    let mover = start(&writer).unwrap();
    let status = wait_until(&mover, "a problem", |s| s.problem.is_some());
    let problem = status.problem.unwrap();
    assert_eq!(problem.trouble, mover::Trouble::TakesNothing(None));
    assert!(!mover.is_away(), "it answers");
    assert!(problem.to_string().contains("answers and takes no photo"), "{problem}");
    assert_eq!((status.waits.originals, status.waits.oldest.is_some()), (2, true));
    storage(&sb).asked();
    std::thread::sleep(Duration::from_millis(PAUSE_MS / 2));
    let sent: Vec<String> = storage(&sb)
        .asked()
        .into_iter()
        .filter(|asked| asked.starts_with("PUT"))
        .collect();
    assert_eq!(sent, Vec::<String>::new(), "nothing is sent during a pause");

    storage(&sb).trouble(Trouble::default());
    wait_until(&mover, "an empty waiting area", |s| *s == MoverStatus::default());
    assert_eq!(storage(&sb).originals().len(), 2);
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
    let _mover = start(&writer).unwrap();
    wait_for("the small ones", || storage(&sb).originals().len() == 3 && here(&sb) == 1);
}

#[test]
fn what_was_purged_is_deleted_in_the_storage_once_that_answers() {
    let (sb, inst) = with_photos(2);
    let writer = Writer::start(inst);
    let mover = start(&writer).unwrap();
    wait_for("both", || storage(&sb).originals().len() == 2 && here(&sb) == 0);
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
    assert_eq!(storage(&sb).originals(), Vec::<String>::new());
}

#[test]
fn a_key_that_may_not_delete_or_store_is_told_and_the_storage_is_not_away() {
    let (sb, inst) = with_photos(1);
    let writer = Writer::start(inst);
    let mover = start(&writer).unwrap();
    wait_for("the photo", || here(&sb) == 0);
    let deny = |method| {
        storage(&sb).trouble(Trouble {
            deny: Some((method, 403, "AccessDenied")),
            ..Default::default()
        });
    };
    deny("DELETE");
    let assets = sb.asset_ids();
    writer
        .run(move |inst| {
            inst.submit("family", Op::AssetTrash { assets }, None, "user:test")?;
            trash::empty(inst, "family", 0, "user:test")
        })
        .unwrap();
    let status = wait_until(&mover, "a problem", |s| s.problem.is_some());
    assert_eq!(status.problem.unwrap().trouble, mover::Trouble::DeletesNothing);
    assert!(!mover.is_away());
    storage(&sb).trouble(Trouble::default());
    wait_until(&mover, "nothing to say", |s| *s == MoverStatus::default());

    deny("PUT");
    sb.write("more.jpg", &photo(7));
    let src = sb.src();
    writer.run(move |inst| inst.import("family", &src)).unwrap();
    let status = wait_until(&mover, "a problem", |s| s.problem.is_some());
    let problem = status.problem.unwrap();
    assert_eq!(problem.trouble, mover::Trouble::TakesNothing(Some(Cause::Key)));
    assert!(problem.to_string().contains("key_file"), "{problem}");
    assert!(!mover.is_away());
    storage(&sb).trouble(Trouble::default());
    // At once: what failed before does not linger as a storage that fails often.
    wait_until(&mover, "nothing to say", |s| *s == MoverStatus::default());
}

#[test]
fn a_storage_that_does_not_say_whose_the_folder_is_gets_nothing_and_that_is_told() {
    let (sb, inst) = with_photos(1);
    storage(&sb).trouble(Trouble {
        hides_the_owner: true,
        ..Default::default()
    });
    let writer = Writer::start(inst);
    let mover = start(&writer).unwrap();
    let status = wait_until(&mover, "a problem", |s| s.problem.is_some());
    assert_eq!(status.problem.unwrap().trouble, mover::Trouble::OwnerUnknown);
    assert!(!mover.is_away());
    assert_eq!((here(&sb), storage(&sb).names()), (1, Vec::new()));
    storage(&sb).trouble(Trouble::default());
    wait_for("the photo to leave", || here(&sb) == 0);
    wait_until(&mover, "nothing to say", |s| *s == MoverStatus::default());
}

#[test]
fn nothing_is_deleted_in_a_storage_that_answers_everything_but_whose_the_folder_is() {
    let (sb, inst) = with_photos(2);
    let library = family(&inst);
    let writer = Writer::start(inst);
    let mover = start(&writer).unwrap();
    wait_for("both", || storage(&sb).originals().len() == 2 && here(&sb) == 0);
    storage(&sb).trouble(Trouble {
        hides_the_owner: true,
        ..Default::default()
    });
    storage(&sb).asked();
    let assets = sb.asset_ids();
    writer
        .run(move |inst| {
            inst.submit("family", Op::AssetTrash { assets }, None, "user:test")?;
            trash::empty(inst, "family", 0, "user:test")
        })
        .unwrap();
    let untouched = |mover: &MoverHandle| {
        let unknown = |s: &MoverStatus| s.problem.as_ref().is_some_and(|p| p.trouble == mover::Trouble::OwnerUnknown);
        let status = wait_until(mover, "the owner to be unknown", unknown);
        assert!(!mover.is_away());
        assert_eq!((status.waits.leaving, storage(&sb).originals().len()), (2, 2));
        let asked = storage(&sb).asked();
        assert!(!asked.iter().any(|line| line.starts_with("DELETE")), "{asked:?}");
    };
    // The folder was its own a moment ago.
    untouched(&mover);
    drop(mover);

    // After a start it would also remove the parts that an earlier run left, and those may be another's.
    let client = Client::new(storage(&sb).access("photos"), Patience::default()).unwrap();
    client.start_parts(&format!("{library}/00/x")).unwrap();
    let mover = start(&writer).unwrap();
    untouched(&mover);
    assert_eq!(storage(&sb).unfinished(), 1);

    storage(&sb).trouble(Trouble::default());
    wait_until(&mover, "nothing to do", |s| *s == MoverStatus::default());
    assert_eq!((storage(&sb).originals().len(), storage(&sb).unfinished()), (0, 0));
}

#[test]
fn an_outage_that_is_over_leaves_nothing_to_say_before_the_mover_looks_again() {
    let sb = Sandbox::stored();
    sb.write("0.jpg", &photo(0));
    // Three tries within half a second, and then nothing for six.
    let inst = open_with(&sb, 100, |tuning| tuning.originals_pause_ms = 6000);
    inst.import("family", &sb.src()).unwrap();
    storage(&sb).trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let stores = inst.stores_beside().unwrap();
    let writer = Writer::start(inst);
    let mover = start(&writer).unwrap();
    wait_until(&mover, "the storage to be away", |_| mover.is_away());
    std::thread::sleep(Duration::from_millis(500));
    storage(&sb).trouble(Trouble::default());
    // Somebody opens a photo.
    stores.greet_storage();
    let status = mover.status().unwrap();
    assert_eq!((status.waits.originals, status.problem), (1, None));
    wait_for("the photo to leave", || here(&sb) == 0);
}

#[test]
fn an_original_damaged_both_here_and_in_the_storage_is_counted() {
    let (sb, inst) = with_photos(1);
    let file = sb.original_files().remove(0);
    let mut bytes = std::fs::read(&file).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(&file, &bytes).unwrap();
    let id = file.file_name().unwrap().to_str().unwrap();
    let name = format!("photos/{}/{}/{id}", family(&inst), &id[..2]);
    storage(&sb).set_file(&name, Some(&bytes[..middle]));
    let writer = Writer::start(inst);
    let mover = start(&writer).unwrap();
    wait_until(&mover, "the damage", |s| s.damaged > 0);
    // Long enough for three tries: it is no fault of the storage, and holds up nothing.
    std::thread::sleep(Duration::from_millis(PAUSE_MS / 4));
    let status = mover.status().unwrap();
    assert_eq!((status.damaged, status.waits.originals, status.problem), (1, 1, None));
}

#[cfg(unix)]
#[test]
fn an_original_that_cannot_be_read_here_is_no_fault_of_the_storage() {
    use std::os::unix::fs::PermissionsExt;
    let (sb, inst) = with_photos(1);
    let file = sb.original_files().remove(0);
    let may = |mode| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
    may(0o000);
    if std::fs::read(&file).is_ok() {
        println!("NOT TESTED: this user reads every file");
        return;
    }
    let writer = Writer::start(inst);
    let mover = start(&writer).unwrap();
    let status = wait_until(&mover, "a problem", |s| s.problem.is_some());
    assert_eq!(status.problem.unwrap().trouble, mover::Trouble::NotRead);
    may(0o600);
    wait_until(&mover, "nothing to say", |s| *s == MoverStatus::default());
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
    let mover = start(&writer).unwrap();
    wait_for("the photo", || storage(&sb).originals().len() == 1);
    let status = wait_until(&mover, "a look", |s| s.waits.originals == 1);
    assert_eq!(status.problem, None);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(storage(&sb).originals().len(), 1);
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
    let _mover = start(&writer).unwrap();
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
    let _mover = start(&writer).unwrap();
    wait_for("the parts to go", || storage(&sb).unfinished() == 1);
    let left = client.unfinished().unwrap();
    assert_eq!(left[0].0, "somebody/00/x");
}

#[test]
fn a_library_made_while_the_mover_runs_is_moved_too() {
    let (sb, inst) = with_photos(1);
    let writer = Writer::start(inst);
    let mover = start(&writer).unwrap();
    wait_for("the first", || storage(&sb).originals().len() == 1);
    let src = sb.src();
    writer
        .run_mut(move |inst| {
            inst.create_library("travel", None)?;
            inst.import("travel", &src)
        })
        .unwrap();
    wait_for("the other library's", || storage(&sb).originals().len() == 2);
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
    let _mover = start(&writer).unwrap();
    let watch = WatchHandle::start(writer.clone()).unwrap();
    wait_for("the folder's problem", || {
        watch.status()[0]
            .problem
            .as_ref()
            .is_some_and(|p| p.contains("the storage of the originals is behind"))
    });
    assert_eq!(here(&sb), 2);
    storage(&sb).trouble(Trouble::default());
    wait_for("all five", || storage(&sb).originals().len() == 5 && here(&sb) == 0);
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
    let _mover = start(&writer).unwrap();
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

/// A mover that is told by the flag whether anything is still to be made from the originals.
fn start_with(writer: &Writer, used_up: &Arc<AtomicBool>) -> MoverHandle {
    let used_up = used_up.clone();
    let is_used_up = Box::new(move |_: &LibraryId, _: &ContentHash| used_up.load(Ordering::SeqCst));
    MoverHandle::start(writer, is_used_up).unwrap().unwrap()
}

#[test]
fn an_original_is_sent_at_once_and_stays_here_until_nothing_more_is_made_from_it() {
    let (sb, inst) = with_photos(2);
    let stores = inst.stores_beside().unwrap();
    let writer = Writer::start(inst);
    let used_up = Arc::new(AtomicBool::new(false));
    let mover = start_with(&writer, &used_up);
    wait_for("both to be sent", || storage(&sb).originals().len() == 2);
    let status = wait_until(&mover, "no only copy", |s| s.waits.originals == 0);
    assert!(status.waits.sent_bytes > 0 && status.waits.oldest.is_none());
    assert_eq!(here(&sb), 2);
    used_up.store(true, Ordering::SeqCst);
    stores.stir_mover();
    wait_for("both to leave", || here(&sb) == 0);
    assert_eq!(verified(writer), []);
}

#[test]
fn an_original_that_an_earlier_run_sent_is_not_sent_again() {
    let (sb, inst) = with_photos(2);
    let writer = Writer::start(inst);
    let mover = start_with(&writer, &Arc::default());
    wait_until(&mover, "both to be sent", |s| s.waits.originals == 0);
    drop(mover);
    writer.shutdown();
    drop(writer);
    storage(&sb).asked();
    let writer = Writer::start(open(&sb, 200));
    let _mover = start(&writer).unwrap();
    wait_for("both to leave", || here(&sb) == 0);
    let asked = storage(&sb).asked();
    assert!(!asked.iter().any(|request| request.starts_with("PUT")), "{asked:?}");
    assert_eq!(storage(&sb).originals().len(), 2);
}

#[test]
fn an_original_purged_after_it_was_sent_leaves_both_places() {
    let (sb, inst) = with_photos(1);
    let writer = Writer::start(inst);
    let mover = start_with(&writer, &Arc::default());
    wait_until(&mover, "it to be sent", |s| s.waits.originals == 0);
    let assets = sb.asset_ids();
    writer
        .run(move |inst| {
            inst.submit("family", Op::AssetTrash { assets }, None, "user:test")?;
            trash::empty(inst, "family", 0, "user:test")
        })
        .unwrap();
    assert_eq!(here(&sb), 0);
    wait_for("the storage to be empty", || storage(&sb).originals().is_empty());
}

#[test]
fn what_was_sent_does_not_stay_when_the_room_is_needed() {
    let (sb, inst) = behind(5);
    storage(&sb).trouble(Trouble::default());
    let writer = Writer::start(inst);
    let _mover = start_with(&writer, &Arc::default());
    let src = sb.src();
    writer.run(move |inst| inst.import("family", &src)).unwrap();
    wait_for("all to be sent and only what fits in half of the room to stay", || {
        storage(&sb).originals().len() == 5 && here(&sb) == 1
    });
}

#[test]
fn a_photo_is_used_up_once_its_thumbnails_faces_and_vectors_are_made() {
    let sb = Sandbox::with(false);
    let spec = JpegSpec {
        date_time_original: Some("2022:05:06 07:08:09"),
        ..Default::default()
    };
    let bytes = photo_jpeg(&spec, 480, 360);
    sb.write("a.jpg", &bytes);
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let lib = family(&inst);
    drop(inst);
    let viewer = Viewer::open(&sb.data(), env(300)).unwrap();
    let hash = ContentHash::from_bytes(blake3::hash(&bytes).as_bytes());
    let is = |faces, spaces: &[VectorSpace], make| viewer.is_used_up(&lib, &hash, faces, spaces, make).unwrap();
    assert!(!is(None, &[], false), "a photo worker has yet to make its thumbnails");
    assert!(is(None, &[], true));
    assert!(is(None, &[], false), "they were made and kept");
    assert!(!is(Some("v1"), &[], true));
    assert!(!is(None, &[VectorSpace::new("a-model", 4).unwrap()], true));
}

#[test]
fn a_picture_that_breaks_off_on_the_way_is_the_storages_fault_and_not_the_photos() {
    let sb = Sandbox::stored();
    let spec = JpegSpec {
        date_time_original: Some("2022:05:06 07:08:09"),
        ..Default::default()
    };
    let mut bytes = photo_jpeg(&spec, 480, 360);
    bytes.resize(3 << 20, 0);
    sb.write("a.jpg", &bytes);
    let inst = open(&sb, 200);
    inst.import("family", &sb.src()).unwrap();
    let viewer = Viewer::beside(&inst).unwrap();
    let writer = Writer::start(inst);
    let _mover = start(&writer).unwrap();
    wait_for("it to leave", || here(&sb) == 0);
    let asset = sb.asset_ids().remove(0);
    storage(&sb).trouble(Trouble {
        // The head and the end of the file, by which it is opened.
        leaves_after: Some(2),
        ..Default::default()
    });
    let told = viewer.thumbnail(&asset, ThumbSize::Tile);
    assert!(told.is_err_and(|e| e.is_storage_away()));
    storage(&sb).trouble(Trouble::default());
    assert!(viewer.thumbnail(&asset, ThumbSize::Tile).unwrap().is_some());
}

#[test]
fn a_picture_that_comes_in_scraps_over_many_connections_is_still_made() {
    let sb = Sandbox::stored();
    sb.write("a.jpg", &photo_jpeg(&JpegSpec::default(), 480, 360));
    let inst = open(&sb, 200);
    inst.import("family", &sb.src()).unwrap();
    let viewer = Viewer::beside(&inst).unwrap();
    let writer = Writer::start(inst);
    let _mover = start(&writer).unwrap();
    wait_for("it to leave", || here(&sb) == 0);
    storage(&sb).trouble(Trouble {
        cut_reads: Some(100),
        ..Default::default()
    });
    let made = viewer.thumbnail(&sb.asset_ids()[0], ThumbSize::Tile).unwrap();
    assert!(made.is_some());
}

#[test]
fn a_folder_taken_over_during_a_long_round_of_deletes_loses_no_more_files() {
    let (sb, inst) = with_photos(12);
    let writer = Writer::start(inst);
    let mover = start(&writer).unwrap();
    wait_for("all twelve", || storage(&sb).originals().len() == 12 && here(&sb) == 0);
    storage(&sb).trouble(Trouble {
        slow_answers: Some(Duration::from_millis(300)),
        ..Default::default()
    });
    let assets = sb.asset_ids();
    writer
        .run(move |inst| {
            inst.submit("family", Op::AssetTrash { assets }, None, "user:test")?;
            trash::empty(inst, "family", 0, "user:test")
        })
        .unwrap();
    wait_for("the first to go", || storage(&sb).originals().len() < 12);
    let owner = storage(&sb)
        .names()
        .into_iter()
        .find(|name| name.contains("/owner/1"))
        .unwrap();
    let folder = &owner[..owner.find("/owner/").unwrap()];
    storage(&sb).set_file(&format!("{folder}/owner/2"), Some(b"ffffffffffffffffffffffffffffffff\n"));
    wait_for("the takeover to be seen", || mover.taken_over().is_some());
    std::thread::sleep(Duration::from_millis(PAUSE_MS * 2));
    let left = storage(&sb).originals().len();
    assert!(left >= 1, "{left}");
    std::thread::sleep(Duration::from_millis(PAUSE_MS * 2));
    assert_eq!(storage(&sb).originals().len(), left);
}
