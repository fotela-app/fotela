//! Restoring a backup into a storage. The tests need restic; without it they say `NOT TESTED` (and
//! fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::common::{env, list, photo};
use crate::stored_backup::{World, flipped, is_whole, options, originals_in};
use fotela_core::backup::{self, Copying, OriginalsPlace, OriginalsTo, Progress, RestoreReport, ToStorage, Whose};
use fotela_core::{Env, Error, OriginalsChoice, Result, StorageOptions};
use fotela_store::backup::{Busy, Taken};
use fotela_store::s3::pretend::Trouble;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const FAMILY: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

/// A backed up library of `n` photos.
fn backed_up(n: u32) -> Option<World> {
    let w = World::new(n)?;
    is_whole(&w.push());
    Some(w)
}

fn to(w: &World) -> PathBuf {
    w.sb.dir.path().join("copy")
}

fn new_server(w: &World) -> Env {
    let mut env = Env {
        storage: StorageOptions {
            backup_tool: w.tool_dir.clone(),
            originals: OriginalsChoice::Moved,
            ..Default::default()
        },
        ..env(900)
    };
    env.tuning.restore_wait_ms = 200;
    env.tuning.restore_look_ms = 20;
    env.tuning.originals_pause_ms = 50;
    env
}

/// The storage that the backup names.
fn the_same(take_over: bool) -> ToStorage {
    ToStorage {
        take_over,
        ..Default::default()
    }
}

/// Another folder in it.
fn another(w: &World, folder: &str) -> ToStorage {
    let access = w.storage().access(folder);
    ToStorage {
        place: Some(OriginalsPlace {
            endpoint: access.endpoint,
            region: access.region,
            bucket: access.bucket,
            folder: access.folder,
        }),
        key_file: Some(w.sb.dir.path().join("storage-key")),
        take_over: false,
    }
}

struct Hooks<'a> {
    progress: &'a (dyn Fn(Progress) + Sync),
    waiting: &'a (dyn Fn(Duration) + Sync),
    stop: &'a AtomicBool,
}

fn restore_and(w: &World, storage: ToStorage, hooks: Hooks<'_>) -> Result<RestoreReport> {
    restore_in(new_server(w), w, storage, hooks)
}

fn restore_in(env: Env, w: &World, storage: ToStorage, hooks: Hooks<'_>) -> Result<RestoreReport> {
    let Hooks { progress, waiting, stop } = hooks;
    let how = Copying { progress, waiting, stop };
    backup::restore_with(env, options(w, &to(w), Some(OriginalsTo::Storage(storage))), &how)
}

fn restore(w: &World, storage: ToStorage) -> Result<RestoreReport> {
    let hooks = Hooks {
        progress: &|_| {},
        waiting: &|_| {},
        stop: &AtomicBool::new(false),
    };
    restore_and(w, storage, hooks)
}

/// The originals in `folder` of the storage, by the last part of their names.
fn in_folder(w: &World, folder: &str) -> BTreeMap<String, Vec<u8>> {
    let names = w.storage().originals().into_iter();
    names
        .filter(|name| name.starts_with(&format!("{folder}/")))
        .map(|name| {
            let bytes = w.storage().file(&name).unwrap();
            (name.rsplit('/').next().unwrap().to_owned(), bytes)
        })
        .collect()
}

/// What the storage was asked to change since the last look, but for the check's own files.
fn changes(w: &World) -> Vec<String> {
    let mut asked = w.storage().asked();
    asked.retain(|line| !line.starts_with("GET ") && !line.starts_with("HEAD ") && !line.contains("fotela-check-"));
    asked
}

fn is_checked(report: &RestoreReport, n: u64) {
    assert!(report.verify.ok(), "{:?}", report.verify);
    assert_eq!(report.verify.blobs_hashed, n);
    assert_eq!((&report.originals_damaged, &report.originals_missing), (&vec![], &vec![]));
}

/// `refused` came before anything was made, here or in the storage.
#[track_caller]
fn nothing_changed(w: &World, before: &[String]) {
    assert!(!to(w).exists());
    assert_eq!(w.storage().names(), before);
    assert_eq!(changes(w), [""; 0]);
    let free = matches!(Busy::take(&w.folder(), "prune").unwrap(), Taken::Got(_));
    assert!(free, "the backup folder is given back");
}

#[test]
fn into_the_storage_it_was_in_nothing_is_sent_that_is_there() {
    let Some(w) = backed_up(4) else { return };
    let stored = w.stored();
    let (lost, _) = stored.first_key_value().unwrap();
    w.storage().set_file(&w.there(lost), None);
    w.storage().asked();
    let waited = Mutex::new(Vec::new());
    let hooks = Hooks {
        progress: &|_| {},
        waiting: &|time| waited.lock().unwrap().push(time),
        stop: &AtomicBool::new(false),
    };
    let report = restore_and(&w, the_same(true), hooks).unwrap();
    is_checked(&report, 4);
    let sent: Vec<_> = changes(&w).into_iter().filter(|line| !line.contains("/owner/")).collect();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with("PUT ") && sent[0].contains(lost.as_str()), "{sent:?}");
    let there = report.in_storage.unwrap();
    assert_eq!((there.sent, there.there, there.newer, there.taken_over), (1, 3, 0, true));
    assert_eq!(there.sent_bytes, stored[lost].len() as u64);
    assert_eq!(w.stored(), stored);
    assert_eq!(*waited.lock().unwrap(), [Duration::from_millis(200)]);

    // The new one has it, with the same settings, and the old one may delete nothing more.
    assert!(!report.originals_set_aside);
    assert_eq!(originals_in(&to(&w)), BTreeMap::new());
    let config = |data: PathBuf| fs::read_to_string(data.join("config.toml")).unwrap();
    let of = |text: String| text.split_once("[originals]").unwrap().1.parse::<toml::Table>().unwrap();
    let mut had = of(config(w.sb.data()));
    had.insert("region".into(), "auto".into());
    assert_eq!(of(config(to(&w))), had);
    let copy = w.open_at(&to(&w), |_| ());
    assert!(!copy.take_over_originals().unwrap(), "it was not the new one's");
    drop(copy);
    assert!(w.open().take_over_originals().unwrap());
}

#[test]
fn into_another_folder_everything_is_sent_and_every_photo_opens() {
    let Some(w) = backed_up(5) else { return };
    let stored = w.stored();
    // Nothing of the old folder is needed.
    for name in w.storage().names() {
        w.storage().set_file(&name, None);
    }
    let waited = AtomicUsize::new(0);
    let last = Mutex::new((0, 0));
    let hooks = Hooks {
        progress: &|p| {
            if p.files_total == 0 {
                *last.lock().unwrap() = (p.bytes_done, p.bytes_total);
            }
        },
        waiting: &|_| {
            waited.fetch_add(1, Ordering::SeqCst);
        },
        stop: &AtomicBool::new(false),
    };
    let report = restore_and(&w, another(&w, "elsewhere"), hooks).unwrap();
    is_checked(&report, 5);
    assert_eq!(in_folder(&w, "elsewhere"), stored);
    assert_eq!(in_folder(&w, "photos"), BTreeMap::new());
    let there = report.in_storage.unwrap();
    assert_eq!((there.sent, there.there, there.taken_over), (5, 0, false));
    assert_eq!(there.folder, "elsewhere");
    assert_eq!(waited.load(Ordering::SeqCst), 0, "nobody had it");
    let (done, total) = *last.lock().unwrap();
    assert!(done == total && done > there.sent_bytes, "{done} of {total}");
    assert!(report.originals_set_aside);
    let aside = fs::read_to_string(to(&w).join("config.toml.restored")).unwrap();
    assert!(aside.contains("folder = \"photos\""), "{aside}");
    let config = fs::read_to_string(to(&w).join("config.toml")).unwrap();
    assert!(
        config.contains("folder = \"elsewhere\"") && !config.contains("\"photos\""),
        "{config}"
    );
}

#[test]
fn a_folder_that_somebody_has_is_refused_without_take_over_and_nothing_is_changed() {
    let Some(w) = backed_up(2) else { return };
    // Made after the backup.
    w.storage().set_file(&format!("photos/{FAMILY}/ab/abc"), Some(b"later"));
    let before = w.storage().names();
    w.storage().asked();
    let refused = restore(&w, the_same(false)).unwrap_err();
    assert!(matches!(refused, Error::Rejected(_)), "{refused:?}");
    let said = refused.to_string();
    assert!(said.contains("2 libraries, 1 of them not in this backup"), "{said}");
    assert!(said.contains("--take-over"), "{said}");
    nothing_changed(&w, &before);
    let options = options(&w, &to(&w), None);
    let whose = backup::restore_storage_look(&new_server(&w), &options, &the_same(false)).unwrap();
    assert_eq!(
        whose,
        Whose::Somebodys {
            libraries: 2,
            unknown: 1
        }
    );

    // What a server leaves that was just set up, or a restore that stopped early.
    for name in w.storage().originals() {
        w.storage().set_file(&name, None);
    }
    w.storage()
        .set_file("photos/owner/1", Some(b"0123456789abcdef0123456789abcdef\n"));
    let refused = restore(&w, the_same(false)).unwrap_err().to_string();
    assert!(refused.contains("a restore that stopped early"), "{refused}");
    assert!(!to(&w).exists());
}

#[test]
fn another_familys_folder_is_refused_also_with_take_over() {
    let Some(w) = backed_up(1) else { return };
    let theirs = format!("theirs/{FAMILY}/ab/abc");
    w.storage().set_file(&theirs, Some(b"a photo"));
    w.storage()
        .set_file("theirs/owner/1", Some(b"0123456789abcdef0123456789abcdef\n"));
    let before = w.storage().names();
    w.storage().asked();
    for take_over in [false, true] {
        let storage = ToStorage {
            take_over,
            ..another(&w, "theirs")
        };
        let refused = restore(&w, storage).unwrap_err();
        assert!(matches!(refused, Error::Rejected(_)), "{refused:?}");
        assert!(refused.to_string().contains("none of it is in this backup"), "{refused}");
        nothing_changed(&w, &before);
    }
}

#[test]
fn a_folder_with_files_that_are_not_fotelas_is_refused() {
    let Some(w) = backed_up(1) else { return };
    w.storage().set_file("documents/letter.txt", Some(b"dear"));
    let before = w.storage().names();
    w.storage().asked();
    let storage = ToStorage {
        take_over: true,
        ..another(&w, "documents")
    };
    let refused = restore(&w, storage).unwrap_err().to_string();
    assert!(refused.contains("not fotela's (letter.txt)"), "{refused}");
    nothing_changed(&w, &before);
}

#[test]
fn a_storage_that_replaces_files_is_refused_before_anything_is_made() {
    let Some(w) = backed_up(1) else { return };
    let before = w.storage().names();
    w.storage().asked();
    w.storage().trouble(Trouble {
        replaces: true,
        ..Default::default()
    });
    let refused = restore(&w, another(&w, "elsewhere")).unwrap_err().to_string();
    assert!(refused.contains("the storage cannot keep originals"), "{refused}");
    nothing_changed(&w, &before);
}

#[test]
fn a_restore_that_was_stopped_before_its_first_file_goes_on_in_the_same_folder() {
    let Some(w) = backed_up(3) else { return };
    let storage = w.storage();
    let stored = w.stored();
    let stop = AtomicBool::new(false);
    let hooks = Hooks {
        progress: &|_| {},
        waiting: &|_| stop.store(true, Ordering::SeqCst),
        stop: &stop,
    };
    let stopped = restore_and(&w, the_same(true), hooks).unwrap_err().to_string();
    assert!(stopped.contains("--take-over"), "{stopped}");
    assert!(stopped.contains("`fotela originals take-over` there"), "{stopped}");
    assert!(!to(&w).join("instance.json").exists());

    // The same into an empty folder, which nobody but the stopped one had.
    fs::remove_dir_all(to(&w)).unwrap();
    let elsewhere = |take_over| ToStorage {
        take_over,
        ..another(&w, "elsewhere")
    };
    let after = AtomicBool::new(false);
    let hooks = Hooks {
        progress: &|p| {
            // Restic's files are out by then, and the folder is this one's.
            let claimed = storage.names().iter().any(|name| name == "elsewhere/owner/1");
            after.fetch_or(claimed && p.bytes_total > 0, Ordering::SeqCst);
        },
        waiting: &|_| {},
        stop: &after,
    };
    let stopped = restore_and(&w, elsewhere(false), hooks).unwrap_err().to_string();
    assert!(stopped.contains("--take-over"), "{stopped}");
    assert!(!stopped.contains("the server that had it"), "nobody had it: {stopped}");
    fs::remove_dir_all(to(&w)).unwrap();
    assert!(restore(&w, elsewhere(false)).is_err(), "it has an owner now");
    is_checked(&restore(&w, elsewhere(true)).unwrap(), 3);
    assert_eq!(in_folder(&w, "elsewhere"), stored);
}

#[test]
fn an_original_the_old_server_deletes_while_the_listing_is_late_is_sent_again() {
    let Some(w) = backed_up(3) else { return };
    let storage = w.storage();
    let stored = w.stored();
    let gone = w.there(stored.keys().next().unwrap());
    let hooks = Hooks {
        progress: &|_| {},
        // It was in the middle of a purge, and the listing does not show it for a while.
        waiting: &|_| {
            storage.trouble(Trouble {
                old_listing: true,
                ..Default::default()
            });
            storage.set_file(&gone, None);
        },
        stop: &AtomicBool::new(false),
    };
    let report = restore_and(&w, the_same(true), hooks).unwrap();
    is_checked(&report, 3);
    let there = report.in_storage.unwrap();
    assert_eq!((there.sent, there.there), (1, 2), "the listing was wrong about one");
    assert_eq!(w.stored(), stored);
}

#[test]
fn a_file_with_another_length_is_replaced() {
    let Some(w) = backed_up(3) else { return };
    let stored = w.stored();
    let (name, bytes) = stored.first_key_value().unwrap();
    w.storage().set_file(&w.there(name), Some(&bytes[..bytes.len() - 5]));
    let report = restore(&w, the_same(true)).unwrap();
    is_checked(&report, 3);
    let there = report.in_storage.unwrap();
    assert_eq!((there.there, there.sent), (2, 1));
    assert_eq!(w.stored(), stored);
}

#[test]
fn a_restore_whose_folder_is_taken_over_stops_sending() {
    let Some(w) = backed_up(6) else { return };
    let storage = w.storage();
    // Slow enough for the look to come while it sends.
    w.storage().trouble(Trouble {
        slow_answers: Some(Duration::from_millis(300)),
        ..Default::default()
    });
    let hooks = Hooks {
        progress: &|_| {
            let names = storage.names();
            if names.iter().any(|name| name == "elsewhere/owner/1") {
                storage.set_file("elsewhere/owner/2", Some(b"0123456789abcdef0123456789abcdef\n"));
            }
        },
        waiting: &|_| {},
        stop: &AtomicBool::new(false),
    };
    let lost = restore_and(&w, another(&w, "elsewhere"), hooks).unwrap_err().to_string();
    assert!(lost.contains("another server has taken over"), "{lost}");
    assert!(lost.contains("--take-over"), "{lost}");
    // It is not this restore's any more, and who has it was not stopped by it.
    assert!(!lost.contains("is that one's now") && !lost.contains("has stopped"), "{lost}");
    assert!(in_folder(&w, "elsewhere").len() < 6, "it went on");
    assert!(!to(&w).join("instance.json").exists());
}

#[test]
fn a_restore_that_lost_the_backup_folder_stops_wherever_the_originals_go() {
    let Some(w) = backed_up(6) else { return };
    let folder = w.folder();
    // As another program does that found this one asleep.
    let take_it = |claimed: bool| {
        let busy = folder.join("originals/.busy");
        let mut numbers: Vec<u64> = fs::read_dir(&busy)
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().to_str()?.parse().ok())
            .collect();
        numbers.sort();
        let mine = numbers.last().copied().unwrap_or(0);
        let text = fs::read_to_string(busy.join(mine.to_string())).unwrap_or_default();
        if claimed && text.contains("restore") {
            fs::write(busy.join((mine + 1).to_string()), "someone\nprune\n").unwrap();
        }
    };
    w.storage().trouble(Trouble {
        slow_answers: Some(Duration::from_millis(300)),
        ..Default::default()
    });
    let (progress, go) = (|p: Progress| take_it(p.files_total == 0), AtomicBool::new(false));
    let hooks = Hooks {
        progress: &progress,
        waiting: &|_| {},
        stop: &go,
    };
    let lost = restore_and(&w, another(&w, "elsewhere"), hooks).unwrap_err().to_string();
    assert!(lost.contains("another program took the folder over"), "{lost}");
    assert!(!to(&w).join("instance.json").exists());
    fs::remove_dir_all(to(&w)).unwrap();
    fs::remove_dir_all(w.folder().join("originals/.busy")).unwrap();

    let mut env = new_server(&w);
    env.tuning.restore_look_ms = 0;
    let how = Copying {
        progress: &progress,
        waiting: &|_| {},
        stop: &go,
    };
    let lost = backup::restore_with(env, options(&w, &to(&w), Some(OriginalsTo::Disk)), &how);
    let lost = lost.unwrap_err().to_string();
    assert!(lost.contains("another program took the folder over"), "{lost}");
    assert!(!to(&w).join("instance.json").exists());
}

#[test]
fn a_storage_that_is_away_for_a_moment_costs_the_restore_nothing_and_one_that_stays_away_ends_it() {
    let Some(w) = backed_up(3) else { return };
    let storage = w.storage();
    let begun = AtomicBool::new(false);
    let hooks = Hooks {
        progress: &|_| {},
        waiting: &|_| {
            if !begun.swap(true, Ordering::SeqCst) {
                storage.trouble(Trouble {
                    refuse: Some((2, 503)),
                    ..Default::default()
                });
            }
        },
        stop: &AtomicBool::new(false),
    };
    is_checked(&restore_and(&w, the_same(true), hooks).unwrap(), 3);
    fs::remove_dir_all(to(&w)).unwrap();
    let hooks = Hooks {
        progress: &|_| {},
        waiting: &|_| {
            storage.trouble(Trouble {
                away: true,
                ..Default::default()
            })
        },
        stop: &AtomicBool::new(false),
    };
    let ended = restore_and(&w, the_same(true), hooks).unwrap_err().to_string();
    assert!(ended.contains("the storage cannot be reached"), "{ended}");
    assert!(ended.contains("--take-over"), "{ended}");
    assert!(!to(&w).join("instance.json").exists());
}

#[test]
fn a_damaged_copy_is_not_sent_and_is_named() {
    let Some(w) = backed_up(3) else { return };
    let mut stored = w.stored();
    let (damaged, bytes) = stored.pop_first().unwrap();
    fs::write(w.copy(&damaged), flipped(&bytes)).unwrap();
    let (missing, _) = stored.pop_first().unwrap();
    fs::remove_file(w.copy(&missing)).unwrap();
    let report = restore(&w, another(&w, "elsewhere")).unwrap();
    let named = |all: &[String]| -> Vec<String> { all.iter().map(|l| l.split(' ').nth(1).unwrap().to_owned()).collect() };
    assert_eq!(named(&report.originals_damaged), [damaged]);
    assert_eq!(named(&report.originals_missing), [missing]);
    assert_eq!(in_folder(&w, "elsewhere"), stored);
    assert!(!report.verify.ok());
}

#[test]
fn photos_newer_than_the_backup_are_counted_and_come_back_when_adopted() {
    let Some(w) = backed_up(2) else { return };
    w.sb.write("later.jpg", &photo(77));
    w.open().import("family", &w.sb.src()).unwrap();
    assert_eq!(w.stored().len(), 3);
    let report = restore(&w, the_same(true)).unwrap();
    assert_eq!(report.in_storage.as_ref().unwrap().newer, 1);
    let kinds: Vec<_> = report.verify.errors.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, ["orphan-original"]);
    let copy = w.open_at(&to(&w), |_| ());
    copy.adopt_orphans(None).unwrap();
    let status = copy.verify(None, fotela_core::VerifyOptions { full: true }).unwrap();
    assert_eq!((status.sidecars, status.blobs_hashed, status.warnings.len()), (3, 3, 0));
}

#[test]
fn the_key_and_its_secret_are_in_no_output_and_in_no_file_of_the_new_data_directory() {
    let Some(w) = backed_up(1) else { return };
    let access = w.storage().access("elsewhere");
    let wrong = w.sb.dir.path().join("wrong-key");
    fs::write(&wrong, format!("{}\nanother secret\n", access.key_id)).unwrap();
    let storage = ToStorage {
        key_file: Some(wrong),
        ..another(&w, "elsewhere")
    };
    let refused = restore(&w, storage).unwrap_err();
    let report = restore(&w, another(&w, "elsewhere")).unwrap();
    let mut said = vec![format!("{refused} {refused:?}"), format!("{report:?}")];
    said.push(serde_json::to_string(&report).unwrap());
    for name in list(&to(&w)) {
        said.push(String::from_utf8_lossy(&fs::read(to(&w).join(name)).unwrap()).into_owned());
    }
    assert!(said.len() > 5);
    for text in said {
        assert!(!text.contains(&access.key_id) && !text.contains(&*access.secret) && !text.contains("another secret"));
    }
}

#[test]
fn what_no_storage_can_be_chosen_for_is_refused_before_anything_is_made() {
    let Some(w) = backed_up(1) else { return };
    let before = w.storage().names();
    w.storage().asked();
    let refused = |env: Env, storage: ToStorage| {
        let how = Copying {
            progress: &|_| {},
            waiting: &|_| {},
            stop: &AtomicBool::new(false),
        };
        let options = options(&w, &to(&w), Some(OriginalsTo::Storage(storage)));
        backup::restore_with(env, options, &how).unwrap_err().to_string()
    };
    let mut without = new_server(&w);
    without.storage.originals = OriginalsChoice::Refused;
    assert_eq!(
        refused(without, the_same(true)),
        "this version of fotela cannot restore into a storage yet"
    );
    let no_key = ToStorage {
        key_file: None,
        ..another(&w, "elsewhere")
    };
    assert!(refused(new_server(&w), no_key).contains("--key-file"));
    fs::remove_file(w.sb.dir.path().join("storage-key")).unwrap();
    let said = refused(new_server(&w), the_same(true));
    assert!(
        said.contains("storage-key is not here") && said.contains("--key-file"),
        "{said}"
    );
    nothing_changed(&w, &before);
}

#[test]
fn a_restore_that_is_stopped_while_it_waits_for_the_old_server_ends_at_once() {
    let Some(w) = backed_up(1) else { return };
    let mut env = new_server(&w);
    env.tuning.restore_wait_ms = 120_000;
    let (stop, since) = (AtomicBool::new(false), Mutex::new(None));
    let how = Copying {
        progress: &|_| {},
        waiting: &|_| {
            *since.lock().unwrap() = Some(Instant::now());
            stop.store(true, Ordering::SeqCst);
        },
        stop: &stop,
    };
    let options = options(&w, &to(&w), Some(OriginalsTo::Storage(the_same(true))));
    assert!(backup::restore_with(env, options, &how).is_err());
    let took = since.lock().unwrap().unwrap().elapsed();
    assert!(took < Duration::from_secs(30), "{took:?}");
}

#[test]
fn an_original_that_was_damaged_in_the_storage_already_is_named_without_reading_it() {
    let Some(w) = World::new(3) else { return };
    let (name, bytes) = w.stored().pop_first().unwrap();
    w.storage().set_file(&w.there(&name), Some(&flipped(&bytes)));
    assert!(!w.push().complete);
    let how = Copying {
        progress: &|_| {},
        waiting: &|_| {},
        stop: &AtomicBool::new(false),
    };
    let mut options = options(&w, &to(&w), Some(OriginalsTo::Storage(the_same(true))));
    options.full = false;
    let report = backup::restore_with(new_server(&w), options, &how).unwrap();
    assert!(report.verify.ok(), "it has the right length: {:?}", report.verify);
    assert_eq!(report.originals_damaged.len(), 1);
    assert!(report.originals_damaged[0].ends_with(&name));
}

/// A restore that takes the folder over from the server that made the backup, with the storage in
/// `trouble` when it gets to that.
fn taken_over_in_trouble(w: &World, trouble: Trouble) -> Result<RestoreReport> {
    w.open().take_over_originals().unwrap();
    let (storage, restoring) = (w.storage(), to(w).join(".restoring"));
    let ended = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // From the making of this folder to the take-over the storage is asked nothing.
        scope.spawn(|| {
            while !restoring.exists() && !ended.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            storage.trouble(trouble);
        });
        let mut env = new_server(w);
        // Many looks fit into the pause before it is asked again.
        env.tuning.originals_pause_ms = 500;
        let hooks = Hooks {
            progress: &|_| {},
            waiting: &|_| {},
            stop: &AtomicBool::new(false),
        };
        let report = restore_in(env, w, the_same(true), hooks);
        ended.store(true, Ordering::SeqCst);
        report
    })
}

#[test]
fn a_take_over_that_has_to_be_asked_again_is_not_mistaken_for_a_folder_that_was_lost() {
    let Some(w) = backed_up(1) else { return };
    let trouble = Trouble {
        refuse: Some((1, 503)),
        ..Default::default()
    };
    is_checked(&taken_over_in_trouble(&w, trouble).unwrap(), 1);
}

#[test]
fn a_take_over_that_fails_does_not_say_that_the_old_server_has_stopped() {
    let Some(w) = backed_up(1) else { return };
    let trouble = Trouble {
        away: true,
        ..Default::default()
    };
    let failed = taken_over_in_trouble(&w, trouble).unwrap_err().to_string();
    assert!(failed.contains("may have been taken over already"), "{failed}");
    assert!(
        failed.contains("--take-over") && failed.contains("originals take-over"),
        "{failed}"
    );
    assert!(
        !failed.contains("which has stopped") && !failed.contains("that one's now"),
        "{failed}"
    );
}

#[test]
fn a_storage_that_fails_once_after_the_last_original_was_sent_costs_the_restore_nothing() {
    let Some(w) = backed_up(1) else { return };
    let (storage, once) = (w.storage(), AtomicBool::new(false));
    let hooks = Hooks {
        progress: &|p| {
            let claimed = storage.names().iter().any(|name| name == "elsewhere/owner/1");
            let all_sent = p.files_total == 0 && p.bytes_done == p.bytes_total;
            if claimed && all_sent && !once.swap(true, Ordering::SeqCst) {
                storage.trouble(Trouble {
                    refuse: Some((1, 503)),
                    ..Default::default()
                });
            }
        },
        waiting: &|_| {},
        stop: &AtomicBool::new(false),
    };
    is_checked(&restore_and(&w, another(&w, "elsewhere"), hooks).unwrap(), 1);
}

#[test]
fn a_failure_after_the_originals_were_sent_names_both_ways_on() {
    let Some(w) = backed_up(1) else { return };
    let (storage, half_written) = (w.storage(), to(&w).join(".restoring/instance.json"));
    let hooks = Hooks {
        progress: &|_| {
            if storage.names().iter().any(|name| name == "photos/owner/1") {
                // As a disk that fills up leaves it.
                fs::write(&half_written, "{").unwrap();
            }
        },
        waiting: &|_| {},
        stop: &AtomicBool::new(false),
    };
    let failed = restore_and(&w, the_same(true), hooks).unwrap_err().to_string();
    assert!(
        failed.contains("--take-over") && failed.contains("originals take-over"),
        "{failed}"
    );
    assert!(!to(&w).join("instance.json").exists());
}

#[test]
fn a_panic_while_originals_are_sent_ends_the_restore_and_does_not_hang_it() {
    let (ended, wait) = std::sync::mpsc::channel();
    // On a thread of its own, as a restore that hangs would hang the test.
    std::thread::spawn(move || {
        let Some(w) = backed_up(1) else {
            return ended.send(None).unwrap();
        };
        let (storage, caller) = (w.storage(), std::thread::current().id());
        let hooks = Hooks {
            // Told of each original sent by those who send, on their own threads.
            progress: &|_| {
                let claimed = storage.names().iter().any(|name| name == "elsewhere/owner/1");
                assert!(!claimed || std::thread::current().id() == caller, "as the test wants");
            },
            waiting: &|_| {},
            stop: &AtomicBool::new(false),
        };
        let restore = std::panic::AssertUnwindSafe(|| restore_and(&w, another(&w, "elsewhere"), hooks));
        ended.send(Some(std::panic::catch_unwind(restore).is_err())).unwrap();
    });
    let panicked = wait.recv_timeout(Duration::from_secs(180)).expect("the restore hangs");
    assert_ne!(panicked, Some(false));
}
