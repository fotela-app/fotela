//! The watcher thread and the one-shot scan. Every test passes by the
//! periodic scan alone: none depends on a notification arriving.

use crate::common;
use common::*;
use fotela_core::watch::FolderStatus;
use fotela_core::watch::config::Named;
use fotela_core::watch::run::{WatchHandle, run_once};
use fotela_core::{Instance, Resolved, Writer};
use fotela_media::testkit::{JpegSpec, MovSpec, jpeg, mov};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// An instance with small times, and the folder `phone` watched for `family`.
fn open(sb: &Sandbox, n: u128, watch: bool) -> (Instance, PathBuf) {
    let mut e = env(n);
    // Well above the 30 ms between the writes of the growing-file test, so
    // that a stalled thread on a busy machine does not make a half-written
    // file look settled.
    e.tuning.watch_settle_ms = 400;
    e.tuning.watch_scan_every_ms = 200;
    e.tuning.watch_batch_files = 4;
    let inst = Instance::open(&sb.data(), e).unwrap();
    let phone = sb.dir.path().join("phone");
    fs::create_dir_all(&phone).unwrap();
    let phone = phone.canonicalize().unwrap();
    if watch {
        inst.watch_add(
            &Named::look(&phone),
            "family",
            false,
            &Resolved::external_roots(inst.libraries()),
        )
        .unwrap();
    }
    (inst, phone)
}

fn put(dir: &Path, rel: &str, bytes: &[u8]) {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// Poll every 50 ms for at most 30 s; panic with `show()` when it does not come true.
fn wait_until(what: &str, mut done: impl FnMut() -> bool, show: impl Fn() -> String) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}; last: {}", show());
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_assets(sb: &Sandbox, handle: &WatchHandle, count: usize) {
    wait_until(
        &format!("{count} assets"),
        || sb.sidecars().len() == count,
        || format!("{} assets, {:?}", sb.sidecars().len(), handle.status()),
    );
}

/// Wait until a scan has finished that found nothing left to do.
fn wait_for_quiet(handle: &WatchHandle) {
    let first = handle.status()[0].last_scan;
    wait_until(
        "a finished scan",
        || {
            let s = &handle.status()[0];
            s.last_scan > first && s.waiting == 0 && s.reachable
        },
        || format!("{:?}", handle.status()),
    );
}

fn start(sb: &Sandbox, n: u128) -> (Writer, WatchHandle, PathBuf) {
    let (inst, phone) = open(sb, n, true);
    let writer = Writer::start(inst);
    let handle = WatchHandle::start(writer.clone()).unwrap();
    assert_eq!(handle.folders(), 1);
    (writer, handle, phone)
}

/// The status of the folder `dir`, if it is watched.
fn status_of(handle: &WatchHandle, dir: &Path) -> Option<FolderStatus> {
    handle.status().into_iter().find(|s| Path::new(&s.dir) == dir)
}

#[test]
fn with_no_watched_folder_the_watcher_runs_and_takes_one_added_on_reload() {
    let sb = Sandbox::new();
    let (inst, phone) = open(&sb, 1, false);
    let writer = Writer::start(inst);
    let handle = WatchHandle::start(writer.clone()).unwrap();
    assert_eq!(handle.folders(), 0);
    assert!(handle.status().is_empty());
    put(&phone, "a.jpg", &photo(1));
    put(&phone, "b.jpg", &photo(2));
    let dir = phone.clone();
    writer
        .run(move |inst| {
            inst.watch_add(
                &Named::look(&dir),
                "family",
                false,
                &Resolved::external_roots(inst.libraries()),
            )
            .map(drop)
        })
        .unwrap();
    assert!(handle.reload());
    wait_for_assets(&sb, &handle, 2);
    assert_eq!(handle.folders(), 1);
    wait_until(
        "the status to count them",
        || status_of(&handle, &phone).is_some_and(|s| s.imported == 2 && s.notifications.is_some()),
        || format!("{:?}", handle.status()),
    );
}

#[test]
fn a_folder_removed_and_reloaded_is_no_longer_imported_from_and_the_one_that_stays_keeps_what_it_knew() {
    let sb = Sandbox::new();
    let (inst, phone) = open(&sb, 50, true);
    let camera = sb.dir.path().join("camera");
    fs::create_dir_all(&camera).unwrap();
    let camera = camera.canonicalize().unwrap();
    inst.watch_add(
        &Named::look(&camera),
        "family",
        false,
        &Resolved::external_roots(inst.libraries()),
    )
    .unwrap();
    put(&phone, "a.jpg", &photo(1));
    put(&camera, "b.jpg", &photo(2));
    let writer = Writer::start(inst);
    let handle = WatchHandle::start(writer.clone()).unwrap();
    assert_eq!(handle.folders(), 2);
    wait_for_assets(&sb, &handle, 2);
    let counted = |dir: &Path| status_of(&handle, dir).is_some_and(|s| s.imported == 1 && s.waiting == 0);
    wait_until(
        "both folders gone through",
        || counted(&phone) && counted(&camera),
        || format!("{:?}", handle.status()),
    );
    let before = status_of(&handle, &phone).unwrap();

    let dir = camera.clone();
    writer
        .run(move |inst| inst.watch_remove(&Named::look(&dir)).map(drop))
        .unwrap();
    assert!(handle.reload());
    wait_until(
        "the camera to leave",
        || handle.folders() == 1,
        || format!("{:?}", handle.status()),
    );
    put(&camera, "c.jpg", &photo(3));
    put(&phone, "d.jpg", &photo(4));
    wait_for_assets(&sb, &handle, 3);
    // A pass that found nothing waiting has listed the folders since c.jpg was written.
    wait_for_quiet(&handle);
    assert_eq!(sb.sidecars().len(), 3, "nothing is imported from the folder that left");
    let after = status_of(&handle, &phone).unwrap();
    assert_eq!((after.imported, after.duplicates), (2, 0), "{after:?}");
    assert_eq!(after.notifications, before.notifications, "not asked again");
    assert!(status_of(&handle, &camera).is_none());
    assert!(!writer.stopped());
}

#[test]
fn a_reload_that_cannot_read_watch_json_says_why_and_the_folders_and_the_writer_go_on() {
    let sb = Sandbox::new();
    let (writer, handle, phone) = start(&sb, 51);
    wait_for_quiet(&handle);
    let kept = sb.document("watch.json");
    sb.put_document("watch.json", b"{ not json");
    assert!(handle.reload());
    let said = |handle: &WatchHandle| {
        handle.status()[0]
            .problem
            .as_deref()
            .is_some_and(|p| p.starts_with("the watched folders could not be read again: watch.json cannot be read"))
    };
    wait_until(
        "the reason in the status",
        || said(&handle),
        || format!("{:?}", handle.status()),
    );
    assert_eq!(
        handle.problem(),
        handle.status()[0].problem,
        "said once for all folders as well"
    );
    assert!(!writer.stopped(), "a damaged watch.json does not stop the writer");
    put(&phone, "a.jpg", &photo(1));
    wait_for_assets(&sb, &handle, 1);

    sb.put_document("watch.json", &kept);
    assert!(handle.reload());
    wait_until(
        "the reason to go",
        || handle.status()[0].problem.is_none(),
        || format!("{:?}", handle.status()),
    );
    assert_eq!(handle.folders(), 1);
    assert_eq!(handle.problem(), None);
}

#[cfg(not(windows))]
#[test]
fn a_library_document_that_cannot_be_read_holds_the_import_back_and_the_writer_goes_on() {
    // Each batch has stores of its own, and an encrypted data directory's read this document.
    let sb = Sandbox::with(true);
    let (writer, handle, phone) = start(&sb, 53);
    wait_for_quiet(&handle);
    let document = sb.data().join("meta").join(sb.family_folder()).join("library.json");
    let kept = fs::read(&document).unwrap();
    fs::write(&document, b"{ not json").unwrap();
    put(&phone, "a.jpg", &photo(1));
    wait_until(
        "the reason in the status",
        || writer.stopped() || handle.status()[0].problem.is_some(),
        || format!("{:?}", handle.status()),
    );
    assert!(!writer.stopped(), "a damaged library.json stopped the writer");

    fs::write(&document, kept).unwrap();
    wait_for_assets(&sb, &handle, 1);
}

#[test]
fn with_no_folder_a_reload_that_cannot_read_watch_json_is_said_on_the_handle() {
    let sb = Sandbox::new();
    let (inst, _) = open(&sb, 52, false);
    let writer = Writer::start(inst);
    let handle = WatchHandle::start(writer.clone()).unwrap();
    assert_eq!(handle.problem(), None);
    sb.put_document("watch.json", b"{ not json");
    assert!(handle.reload());
    wait_until(
        "the reason on the handle",
        || {
            handle
                .problem()
                .is_some_and(|p| p.starts_with("the watched folders could not be read again: watch.json cannot be read"))
        },
        || format!("{:?}", handle.problem()),
    );
    assert!(handle.status().is_empty());
    assert!(!writer.stopped());
    fs::remove_file(sb.data().join("watch.json")).unwrap();
    assert!(handle.reload());
    wait_until(
        "the reason to go",
        || handle.problem().is_none(),
        || format!("{:?}", handle.problem()),
    );
}

/// `count` photos in `dir`, all there before the watcher starts, so that one
/// pass finds them ready together and hands them over in many batches.
fn drop_many(dir: &Path, count: u32) {
    for n in 0..count {
        put(dir, &format!("{n:03}.jpg"), &photo(n));
    }
}

/// Wait, looking often, until the first batch is in the library: the pass
/// that imports them all is under way.
fn first_batch_in(sb: &Sandbox) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while sb.sidecars().is_empty() {
        assert!(Instant::now() < deadline, "nothing was imported");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_batch_planned_before_the_switch_was_turned_off_removes_nothing() {
    const COUNT: u32 = 200;
    let sb = Sandbox::new();
    let (inst, phone) = open(&sb, 53, false);
    inst.watch_add(
        &Named::look(&phone),
        "family",
        true,
        &Resolved::external_roots(inst.libraries()),
    )
    .unwrap();
    drop_many(&phone, COUNT);
    let writer = Writer::start(inst);
    let handle = WatchHandle::start(writer.clone()).unwrap();
    first_batch_in(&sb);
    // On the writer thread, between two batches: what is left in the folder
    // now stays there, whatever the pass under way had planned.
    let (dir, folder) = (phone.clone(), phone.clone());
    let left = writer
        .run(move |inst| {
            let left = list(&folder).len();
            inst.watch_change(&Named::look(&dir), false, &fotela_core::Resolved::default())?;
            Ok(left)
        })
        .unwrap();
    assert!(
        left > 0,
        "the pass had ended before the switch was turned off: nothing was shown"
    );
    assert!(handle.reload());
    wait_for_assets(&sb, &handle, COUNT as usize);
    assert_eq!(list(&phone).len(), left, "a file was removed after the switch was turned off");
    wait_until(
        "the status to show the switch off",
        || status_of(&handle, &phone).is_some_and(|s| !s.delete_after_import),
        || format!("{:?}", handle.status()),
    );
}

#[test]
fn a_folder_removed_while_its_files_are_imported_gets_nothing_more_and_the_watcher_lets_it_go_unasked() {
    const COUNT: u32 = 200;
    let sb = Sandbox::new();
    let (inst, phone) = open(&sb, 54, true);
    drop_many(&phone, COUNT);
    let writer = Writer::start(inst);
    let handle = WatchHandle::start(writer.clone()).unwrap();
    first_batch_in(&sb);
    let (dir, assets) = (phone.clone(), sb.data().join("meta").join(sb.family_folder()).join("assets"));
    let imported = writer
        .run(move |inst| {
            let imported = list(&assets).len();
            inst.watch_remove(&Named::look(&dir))?;
            Ok(imported)
        })
        .unwrap();
    assert!(imported < COUNT as usize, "the pass had ended before the folder was removed");
    // No reload is asked for: the next batch finds watch.json written and the
    // watcher reads it again by itself.
    wait_until(
        "the folder to leave",
        || handle.folders() == 0,
        || format!("{:?}", handle.status()),
    );
    assert_eq!(
        sb.sidecars().len(),
        imported,
        "imported from a folder that was no longer watched"
    );
    let dir = phone.to_str().unwrap().to_owned();
    let rows = writer.run(move |inst| inst.watch_seen(&dir)).unwrap();
    assert!(
        rows.is_empty(),
        "rows written again for a folder that was forgotten: {}",
        rows.len()
    );
    assert!(!writer.stopped());
}

#[test]
fn files_already_in_the_folder_are_imported_after_start() {
    let sb = Sandbox::new();
    let (inst, phone) = open(&sb, 2, true);
    for n in 1..=6 {
        put(&phone, &format!("IMG_{n}.jpg"), &photo(n));
    }
    let writer = Writer::start(inst);
    let handle = WatchHandle::start(writer.clone()).unwrap();
    assert_eq!(handle.folders(), 1);
    wait_for_assets(&sb, &handle, 6);
    wait_until(
        "the status to count them",
        || handle.status()[0].imported == 6,
        || format!("{:?}", handle.status()),
    );
}

#[test]
fn files_dropped_while_watching_are_imported() {
    let sb = Sandbox::new();
    let (_writer, handle, phone) = start(&sb, 3);
    wait_for_quiet(&handle);
    assert!(sb.sidecars().is_empty());
    put(&phone, "a.jpg", &photo(1));
    put(&phone, "2026/b.jpg", &photo(2));
    put(&phone, "2026/c.jpg", &photo(3));
    wait_for_assets(&sb, &handle, 3);
}

#[test]
fn a_file_still_growing_is_not_imported_until_it_stops() {
    let sb = Sandbox::new();
    let (_writer, handle, phone) = start(&sb, 4);
    wait_for_quiet(&handle);
    let path = phone.join("growing.jpg");
    fs::write(&path, photo(1)).unwrap();
    {
        use std::io::Write;
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        for _ in 0..20 {
            file.write_all(&[7u8; 1024]).unwrap();
            file.flush().unwrap();
            assert!(sb.sidecars().is_empty(), "imported while it was still growing");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    wait_for_assets(&sb, &handle, 1);
    let originals = sb.original_files();
    assert_eq!(originals.len(), 1);
    assert_eq!(sb.original_bytes(&originals[0]), fs::read(&path).unwrap());
}

#[test]
fn nothing_is_imported_twice_across_a_restart() {
    let sb = Sandbox::new();
    let (writer, handle, phone) = start(&sb, 5);
    put(&phone, "a.jpg", &photo(1));
    put(&phone, "b.jpg", &photo(2));
    wait_for_assets(&sb, &handle, 2);
    wait_for_quiet(&handle);
    let before = sb.sidecars();
    drop(handle);
    drop(writer);

    let (inst, _) = open(&sb, 6, false);
    let writer = Writer::start(inst);
    let handle = WatchHandle::start(writer.clone()).unwrap();
    wait_for_quiet(&handle);
    assert_eq!(sb.sidecars(), before);
    assert_eq!(handle.status()[0].imported, 2);
}

#[test]
fn a_picture_and_its_video_dropped_together_become_one_asset() {
    let sb = Sandbox::new();
    let (_writer, handle, phone) = start(&sb, 7);
    wait_for_quiet(&handle);
    let still = jpeg(&JpegSpec {
        date_time_original: Some("2020:01:01 10:00:00"),
        payload: b"live still",
        ..Default::default()
    });
    let video = mov(&MovSpec {
        duration_ms: 2500,
        payload: b"live video",
        ..Default::default()
    });
    put(&phone, "IMG_1.HEIC", &still);
    put(&phone, "IMG_1.MOV", &video);
    wait_for_assets(&sb, &handle, 1);
    wait_for_quiet(&handle);
    assert_eq!(sb.sidecars().len(), 1);
}

#[test]
fn skipped_files_are_in_the_status_with_their_reason() {
    let sb = Sandbox::new();
    let (_writer, handle, phone) = start(&sb, 8);
    put(&phone, "notes.txt", b"remember the milk");
    put(&phone, "a.jpg", &photo(1));
    let find = |status: Vec<FolderStatus>| status[0].skipped.iter().find(|s| s.path == "notes.txt").cloned();
    wait_until(
        "the skipped file in the status",
        || find(handle.status()).is_some(),
        || format!("{:?}", handle.status()),
    );
    assert!(!find(handle.status()).unwrap().reason.is_empty());
    wait_for_assets(&sb, &handle, 1);
}

#[test]
fn a_folder_that_disappears_is_reported_offline_and_the_writer_keeps_working() {
    let sb = Sandbox::new();
    let (writer, handle, phone) = start(&sb, 9);
    put(&phone, "a.jpg", &photo(1));
    wait_for_assets(&sb, &handle, 1);
    wait_for_quiet(&handle);

    let away = sb.dir.path().join("phone-away");
    fs::rename(&phone, &away).unwrap();
    wait_until(
        "the folder to be reported offline",
        || !handle.status()[0].reachable,
        || format!("{:?}", handle.status()),
    );
    assert!(handle.status()[0].problem.is_some());
    assert!(writer.run(|_| Ok(())).is_ok());
    assert!(!writer.stopped());

    fs::rename(&away, &phone).unwrap();
    put(&phone, "b.jpg", &photo(2));
    wait_for_assets(&sb, &handle, 2);
    wait_until(
        "the folder to be reachable again",
        || handle.status()[0].reachable,
        || format!("{:?}", handle.status()),
    );
    assert!(!writer.stopped());
}

#[test]
fn scanning_once_imports_everything_and_returns() {
    let sb = Sandbox::new();
    let (inst, phone) = open(&sb, 10, true);
    for n in 1..=6 {
        put(&phone, &format!("IMG_{n}.jpg"), &photo(n));
    }
    let writer = Writer::start(inst);
    let status = run_once(&writer).unwrap();
    assert_eq!(status.len(), 1);
    assert_eq!((status[0].imported, status[0].waiting), (6, 0), "{status:?}");
    assert_eq!(status[0].notifications, None);
    assert_eq!(sb.sidecars().len(), 6);
}

#[test]
fn scanning_once_with_no_folder_returns_nothing() {
    let sb = Sandbox::new();
    let (inst, _) = open(&sb, 11, false);
    let writer = Writer::start(inst);
    assert!(run_once(&writer).unwrap().is_empty());
}

#[test]
fn whether_notifications_work_is_reported_for_every_folder() {
    let sb = Sandbox::new();
    let (_writer, handle, _phone) = start(&sb, 12);
    for status in handle.status() {
        assert!(status.notifications.is_some(), "{status:?}");
        println!("notifications for {}: {:?}", status.dir, status.notifications);
    }
}

#[test]
fn a_failed_row_of_a_file_that_went_while_stopped_is_forgotten_at_the_next_start() {
    let sb = Sandbox::new();
    let (inst, phone) = open(&sb, 13, true);
    let dir = phone.to_str().unwrap().to_owned();
    let row = fotela_index::WatchSeen {
        size: 3,
        modified_ns: 5,
        outcome: "failed".into(),
        reason: Some("could not be read".into()),
        content_hash: None,
    };
    inst.watch_remember(&dir, &[("gone.jpg".to_owned(), row)]).unwrap();
    assert_eq!(inst.watch_status().unwrap()[0].failed.len(), 1);
    let writer = Writer::start(inst);
    let status = run_once(&writer).unwrap();
    assert!(status[0].failed.is_empty(), "{status:?}");
    let after = writer.run(|inst| inst.watch_status()).unwrap();
    assert!(after[0].failed.is_empty(), "{after:?}");
}

fn trash_all(sb: &Sandbox, inst: &Instance) {
    let op = fotela_protocol::Op::AssetTrash { assets: sb.asset_ids() };
    inst.submit("family", op, None, "user:test").unwrap();
}

/// How many assets of `family` are in the trash, read once nothing runs.
fn trashed(sb: &Sandbox, n: u128) -> u64 {
    let (inst, _) = open(sb, n, false);
    inst.status().unwrap().libraries[0].trashed
}

/// One `fotela watch run --once`.
fn once(sb: &Sandbox, n: u128) -> Vec<FolderStatus> {
    let (inst, _) = open(sb, n, false);
    let writer = Writer::start(inst);
    let status = run_once(&writer).unwrap();
    writer.shutdown();
    status
}

/// A watched folder with two photos, imported, gone through, and trashed.
fn watched_and_trashed() -> (Sandbox, PathBuf) {
    let sb = Sandbox::new();
    let (inst, phone) = open(&sb, 40, true);
    put(&phone, "a.jpg", &photo(1));
    put(&phone, "b.jpg", &photo(2));
    drop(inst);
    once(&sb, 41);
    let (inst, _) = open(&sb, 42, false);
    trash_all(&sb, &inst);
    (sb, phone)
}

#[test]
fn a_photo_dropped_again_under_a_new_name_is_restored() {
    let (sb, phone) = watched_and_trashed();
    once(&sb, 43);
    assert_eq!(trashed(&sb, 44), 2, "what was there all along restores nothing");
    put(&phone, "again.jpg", &photo(1));
    once(&sb, 45);
    assert_eq!((trashed(&sb, 46), sb.sidecars().len()), (1, 2));
}

#[test]
fn after_a_rebuild_the_files_still_in_the_folder_restore_nothing() {
    let (sb, phone) = watched_and_trashed();
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    once(&sb, 43);
    assert_eq!(trashed(&sb, 44), 2);
    // That pass went through everything: from here on a new file is new.
    put(&phone, "again.jpg", &photo(2));
    once(&sb, 45);
    assert_eq!(trashed(&sb, 46), 1);
}

#[test]
fn a_first_pass_that_dealt_with_only_some_files_does_not_make_the_rest_new() {
    let (sb, phone) = watched_and_trashed();
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    // As a process killed half way leaves it: one file dealt with, no more.
    let (inst, _) = open(&sb, 43, false);
    let folder = inst.watch_folders().unwrap().remove(0);
    let meta = fs::metadata(phone.join("a.jpg")).unwrap();
    let modified = meta.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap();
    let entry = fotela_core::watch::Entry {
        path: "a.jpg".into(),
        size: meta.len(),
        modified_ns: modified.as_nanos() as i64,
    };
    inst.watch_import(&folder, &[vec![entry]]).unwrap();
    assert!(!inst.watch_baseline(&folder.dir).unwrap());
    drop(inst);
    once(&sb, 44);
    assert_eq!(trashed(&sb, 45), 2);
}

#[test]
fn a_file_only_touched_is_not_new() {
    let (sb, phone) = watched_and_trashed();
    let file = fs::File::options().write(true).open(phone.join("a.jpg")).unwrap();
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    drop(file);
    once(&sb, 43);
    assert_eq!(trashed(&sb, 44), 2);
}

#[test]
fn a_folder_added_again_is_gone_through_before_anything_in_it_is_new() {
    let (sb, phone) = watched_and_trashed();
    let (inst, _) = open(&sb, 43, false);
    inst.watch_remove(&Named::look(&phone)).unwrap();
    inst.watch_add(
        &Named::look(&phone),
        "family",
        false,
        &Resolved::external_roots(inst.libraries()),
    )
    .unwrap();
    drop(inst);
    once(&sb, 44);
    assert_eq!(trashed(&sb, 45), 2);
}
