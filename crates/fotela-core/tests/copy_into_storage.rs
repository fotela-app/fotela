//! A copy that a server makes with its originals in a storage somebody typed. The tests need restic;
//! without it they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::common::{list, photo};
use crate::stored_backup::{World, flipped, is_whole};
use fotela_core::backup::{
    self, At, CopyTo, Copying, NotMade, OriginalsTo, Progress, Refused, RestoreReport, Step, Target, ToStorage,
};
use fotela_core::{Instance, OriginalsChoice};
use fotela_store::backup::{Busy, Taken};
use fotela_store::s3::Access;
use fotela_store::s3::pretend::{Pretend, Trouble};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

fn backed_up(n: u32) -> Option<World> {
    let w = World::new(n)?;
    is_whole(&w.push());
    Some(w)
}

fn to(w: &World) -> PathBuf {
    w.sb.dir.path().join("copy")
}

/// The instance of a server, whose originals a mover moves.
fn served(w: &World) -> Instance {
    w.open_with(|env| {
        env.storage.originals = OriginalsChoice::Moved;
        env.tuning.originals_pause_ms = 20;
        env.tuning.restore_look_ms = 20;
    })
}

fn target(w: &World) -> Target {
    served(w).backup_target().unwrap().unwrap()
}

fn prepare(w: &World, target: &Target, storage: Option<Access>) -> Result<backup::Prepared, Refused> {
    let newest = target.backups().unwrap().remove(0).backup_id;
    let to = to(w);
    let asked = CopyTo {
        at: &newest,
        target: &to,
        external_to: None,
        storage,
    };
    target.prepare_copy(asked, &AtomicBool::new(false))
}

fn make(prepared: backup::Prepared, progress: &(dyn Fn(Progress) + Sync)) -> Result<RestoreReport, NotMade> {
    prepared.make(&Copying {
        progress,
        waiting: &|_| panic!("an empty folder is nobody's to wait for"),
        stop: &AtomicBool::new(false),
    })
}

fn folder_of(storage: &Pretend, folder: &str) -> usize {
    let names = storage.originals().into_iter();
    names.filter(|name| name.starts_with(&format!("{folder}/"))).count()
}

#[test]
fn a_copy_keeps_the_key_that_was_typed_sealed_and_opens_with_it() {
    let Some(w) = backed_up(3) else { return };
    let access = w.storage().access("elsewhere");
    let report = make(prepare(&w, &target(&w), Some(access.clone())).unwrap(), &|_| {}).unwrap();
    assert!(report.verify.ok(), "{:?}", report.verify);
    assert_eq!(
        (report.verify.blobs_hashed, report.verify.blobs),
        (0, 3),
        "nothing is read back"
    );
    let there = report.in_storage.as_ref().unwrap();
    assert_eq!((there.sent, there.there, there.taken_over), (3, 0, false));
    assert_eq!(there.not_sent, []);
    assert_eq!(folder_of(w.storage(), "elsewhere"), 3);
    let config = fs::read_to_string(to(&w).join("config.toml")).unwrap();
    assert!(config.contains("key_file = \"originals-key\""), "{config}");
    assert!(to(&w).join("originals-key").is_file());
    let mut said = vec![format!("{report:?} {access:?}"), serde_json::to_string(&report).unwrap()];
    for name in list(&to(&w)) {
        said.push(String::from_utf8_lossy(&fs::read(to(&w).join(name)).unwrap()).into_owned());
    }
    for text in said {
        assert!(!text.contains(&access.key_id) && !text.contains(&*access.secret), "{text}");
    }

    // Its files are read through that key, and a new photo goes there.
    fs::remove_file(w.sb.dir.path().join("storage-key")).unwrap();
    w.sb.write("later.jpg", &photo(77));
    let copy = w.open_at(&to(&w), |_| ());
    copy.import("family", &w.sb.src()).unwrap();
    assert_eq!(folder_of(w.storage(), "elsewhere"), 4);
    let read = copy.verify(None, fotela_core::VerifyOptions { full: true }).unwrap();
    assert!(read.ok() && read.blobs_hashed == 4, "{read:?}");
}

#[test]
fn a_backup_of_such_a_copy_lacks_the_key_and_restoring_it_asks_for_one() {
    let Some(w) = backed_up(2) else { return };
    let access = w.storage().access("elsewhere");
    make(prepare(&w, &target(&w), Some(access)).unwrap(), &|_| {}).unwrap();
    fs::remove_dir_all(w.folder()).unwrap();
    let copy = w.open_at(&to(&w), |_| ());
    w.set_up(&copy, true);
    let (quietly, go) = (|_: Step, _: Progress| {}, AtomicBool::new(false));
    let copied = copy.backup_ahead().unwrap().unwrap().run(&quietly, &go).unwrap();
    is_whole(&copy.backup_begin().unwrap().with(Some(copied)).run(&quietly, &go).unwrap());

    let back = w.sb.dir.path().join("back");
    let restore = |originals| {
        let options = crate::stored_backup::options(&w, &back, Some(originals));
        let mut env = crate::common::env(950);
        env.storage.backup_tool = w.tool_dir.clone();
        env.storage.originals = OriginalsChoice::Moved;
        backup::restore(env, options)
    };
    let same = ToStorage {
        take_over: true,
        ..Default::default()
    };
    let said = restore(OriginalsTo::Storage(same)).unwrap_err().to_string();
    assert!(said.contains("in no backup") && said.contains("--key-file"), "{said}");
    assert!(!back.exists());
    restore(OriginalsTo::Disk).unwrap();
    assert!(!back.join("originals-key").exists());
}

#[test]
fn a_copy_without_its_key_says_what_is_missing() {
    let Some(w) = backed_up(1) else { return };
    let access = w.storage().access("elsewhere");
    make(prepare(&w, &target(&w), Some(access)).unwrap(), &|_| {}).unwrap();
    fs::remove_file(to(&w).join("originals-key")).unwrap();
    let mut env = crate::common::env(951);
    env.storage.originals = OriginalsChoice::Moved;
    let said = Instance::open(&to(&w), env).err().unwrap().to_string();
    assert!(said.contains("originals-key") && said.contains("key_file"), "{said}");
}

#[test]
fn what_is_wrong_with_a_storage_is_told_apart_and_nothing_is_made() {
    let Some(w) = backed_up(1) else { return };
    let target = target(&w);
    let storage = w.storage();
    storage.set_file("strange/holiday.txt", Some(b"mine"));
    storage.set_file(&format!("theirs/{}/ab/abc", "01ARZ3NDEKTSV4RRFFQ69G5FZZ"), Some(b"theirs"));
    let before = storage.names();
    let good = || storage.access("elsewhere");
    let own = storage.originals()[0].split_once("/").unwrap().0.to_owned();
    let changed = |change: &dyn Fn(&mut Access)| {
        let mut access = good();
        change(&mut access);
        access
    };
    let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let cases = [
        (At::Silent, changed(&|a| a.endpoint = format!("http://{nobody}"))),
        (At::Address, changed(&|a| a.endpoint = "ftp://s3.example".into())),
        (At::Address, changed(&|a| a.endpoint = "http://s3.example".into())),
        (At::Region, changed(&|a| a.region = "".into())),
        (At::Bucket, changed(&|a| a.bucket = "two/parts".into())),
        (At::Folder, changed(&|a| a.folder = "../up".into())),
        (At::Folder, changed(&|a| a.folder = "strange".into())),
        (At::Used, changed(&|a| a.folder = "theirs".into())),
        (At::Used, changed(&|a| a.folder = own.clone())),
        (At::Used, changed(&|a| a.folder = format!("{own}/copy"))),
        (At::Key, changed(&|a| *a.secret = "another secret".into())),
        (At::Key, changed(&|a| *a.secret = "two\nlines".into())),
        (At::Key, changed(&|a| a.key_id = "".into())),
    ];
    let refused = |at: At, access: Access| {
        let told = access.folder.clone();
        let refused = prepare(&w, &target, Some(access)).err();
        let refused = refused.unwrap_or_else(|| panic!("{told} is not refused, but should be: {at:?}"));
        assert_eq!(refused.at, Some(at), "{told}: {}", refused.error);
        let said = refused.error.to_string();
        assert!(!said.contains("another secret") && !said.contains(&*good().secret), "{said}");
        assert!(!to(&w).exists());
        assert_eq!(storage.names(), before);
        assert!(matches!(Busy::take(&w.folder(), "prune").unwrap(), Taken::Got(_)));
    };
    for (at, access) in cases {
        refused(at, access);
    }
    for (replaces, replaces_parts) in [(true, false), (false, true)] {
        storage.trouble(Trouble {
            replaces,
            replaces_parts,
            ..Default::default()
        });
        refused(At::Replaces, good());
    }
    storage.trouble(Trouble::default());
    make(prepare(&w, &target, Some(good())).unwrap(), &|_| {}).unwrap();
}

#[test]
fn a_server_that_keeps_originals_nowhere_else_makes_no_copy_into_a_storage() {
    let Some(w) = backed_up(1) else { return };
    assert!(target(&w).may_copy_into_storage());
    let Some(plain) = World::of(crate::common::Sandbox::with(false)) else {
        return;
    };
    let inst = plain.open();
    plain.set_up(&inst, false);
    assert!(!inst.backup_target().unwrap().unwrap().may_copy_into_storage());
}

#[test]
fn a_backup_of_the_same_server_is_made_while_a_copy_reads_the_copies_and_another_program_waits() {
    for storage in [true, false] {
        let Some(w) = backed_up(3) else { return };
        w.sb.write("later.jpg", &photo(77));
        w.open().import("family", &w.sb.src()).unwrap();
        let inst = served(&w);
        let target = inst.backup_target().unwrap().unwrap();
        let access = storage.then(|| w.storage().access("elsewhere"));
        let prepared = prepare(&w, &target, access).unwrap();
        let held = || matches!(Busy::take(&w.folder(), "prune").unwrap(), Taken::Held(_));
        assert!(held());
        let (quietly, go) = (|_: Step, _: Progress| {}, AtomicBool::new(false));
        let ahead = inst.backup_ahead().unwrap().unwrap().beside(&target);
        let copied = ahead.run(&quietly, &go).unwrap();
        is_whole(&inst.backup_begin().unwrap().with(Some(copied)).run(&quietly, &go).unwrap());
        assert!(held(), "the copy still reads there");
        let report = make(prepared, &|_| {}).unwrap();
        assert!(report.verify.ok() && report.verify.blobs == 3, "{:?}", report.verify);
        assert!(!held());
    }
}

#[test]
fn a_copy_is_made_while_a_backup_of_the_same_server_holds_the_copies() {
    let Some(w) = backed_up(2) else { return };
    let inst = served(&w);
    let target = inst.backup_target().unwrap().unwrap();
    let held = || matches!(Busy::take(&w.folder(), "prune").unwrap(), Taken::Held(_));
    let (quietly, go) = (|_: Step, _: Progress| {}, AtomicBool::new(false));
    let ahead = inst.backup_ahead().unwrap().unwrap().beside(&target);
    let copied = ahead.run(&quietly, &go).unwrap();
    assert!(held());
    let prepared = prepare(&w, &target, None).unwrap();
    is_whole(&inst.backup_begin().unwrap().with(Some(copied)).run(&quietly, &go).unwrap());
    assert!(held(), "the copy still reads there");
    assert!(make(prepared, &|_| {}).unwrap().verify.ok());
    assert!(!held());
}

#[test]
fn what_is_damaged_or_missing_in_the_backup_is_named_as_the_library_names_it() {
    let Some(w) = backed_up(3) else { return };
    let mut stored = w.stored();
    let (damaged, bytes) = stored.pop_first().unwrap();
    fs::write(w.copy(&damaged), flipped(&bytes)).unwrap();
    let (missing, _) = stored.pop_first().unwrap();
    fs::remove_file(w.copy(&missing)).unwrap();
    let access = w.storage().access("elsewhere");
    let report = make(prepare(&w, &target(&w), Some(access)).unwrap(), &|_| {}).unwrap();
    let not_sent = report.in_storage.unwrap().not_sent;
    let mut wrong: Vec<_> = not_sent.iter().map(|one| one.wrong).collect();
    wrong.sort_unstable();
    assert_eq!(wrong, ["damaged", "missing"]);
    // The check finds the same two, and only these.
    let mut found: Vec<_> = report
        .verify
        .errors
        .iter()
        .map(|e| (e.library.clone(), e.subject.clone()))
        .collect();
    let mut named: Vec<_> = not_sent.into_iter().map(|one| (one.library, one.file)).collect();
    found.sort();
    named.sort();
    assert_eq!(found, named);
}

#[test]
fn a_storage_that_stops_answering_ends_the_copy_and_what_was_sent_stays() {
    let Some(w) = backed_up(9) else { return };
    let prepared = prepare(&w, &target(&w), Some(w.storage().access("elsewhere"))).unwrap();
    let told = Mutex::new((0, 0));
    // Slow, so that it is away before the last is sent.
    let slow = Trouble {
        slow_answers: Some(std::time::Duration::from_millis(300)),
        ..Default::default()
    };
    w.storage().trouble(slow);
    let storage = w.storage();
    let ended = make(prepared, &|p| {
        *told.lock().unwrap() = (p.bytes_done, p.bytes_total);
        if folder_of(storage, "elsewhere") > 0 {
            storage.trouble(Trouble {
                away: true,
                ..Default::default()
            });
        }
    })
    .unwrap_err();
    assert!(ended.sent && ended.silent, "{ended:?}");
    let (done, total) = *told.lock().unwrap();
    assert!(done < total, "{done} of {total}");
    assert!(folder_of(w.storage(), "elsewhere") > 0);
    assert!(!to(&w).join("instance.json").exists());
    // As the page says: two other empty folders.
    w.storage().trouble(Trouble::default());
    fs::rename(to(&w), w.sb.dir.path().join("half")).unwrap();
    let report = make(prepare(&w, &target(&w), Some(w.storage().access("third"))).unwrap(), &|_| {}).unwrap();
    assert!(report.verify.ok());
}

#[test]
fn a_folder_that_a_stopped_copy_may_have_taken_is_never_said_to_be_untouched() {
    let Some(w) = backed_up(1) else { return };
    let target = target(&w);
    let mut taken = 0;
    for answers in 0..5 {
        let folder = format!("elsewhere{answers}");
        let prepared = prepare(&w, &target, Some(w.storage().access(&folder))).unwrap();
        w.storage().trouble(Trouble {
            leaves_after: Some(answers),
            ..Default::default()
        });
        let ended = make(prepared, &|_| {});
        w.storage().trouble(Trouble::default());
        let names = w.storage().names();
        if let Err(ended) = ended
            && names.iter().any(|name| name.starts_with(&format!("{folder}/")))
        {
            taken += 1;
            assert!(ended.sent && ended.silent, "after {answers} answers: {ended:?}");
        }
        fs::remove_dir_all(to(&w)).unwrap();
    }
    assert!(taken > 0);
}

#[test]
fn the_bytes_of_the_originals_are_known_of_a_backup_with_copies_and_asked_of_one_without() {
    let Some(w) = backed_up(3) else { return };
    let bytes: usize = w.stored().values().map(Vec::len).sum();
    let target = target(&w);
    let newest = target.backups().unwrap().remove(0);
    assert_eq!(newest.originals_bytes, Some(bytes as u64));
    assert_eq!(target.originals_bytes(&newest).unwrap(), bytes as u64);

    let Some(d) = World::of(crate::common::Sandbox::with(true)) else {
        return;
    };
    d.sb.write("a.jpg", &photo(1));
    let inst = d.open();
    inst.import("family", &d.sb.src()).unwrap();
    d.set_up(&inst, true);
    let (quietly, go) = (|_: Step, _: Progress| {}, AtomicBool::new(false));
    inst.backup_begin().unwrap().run(&quietly, &go).unwrap();
    let target = inst.backup_target().unwrap().unwrap();
    let newest = target.backups().unwrap().remove(0);
    assert_eq!(newest.originals_bytes, None);
    let sealed = crate::stored_backup::originals_in(&d.sb.data())
        .values()
        .map(Vec::len)
        .sum::<usize>();
    assert_eq!(target.originals_bytes(&newest).unwrap(), sealed as u64);
}
