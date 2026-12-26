//! While the server is look only (OpenSpec `operator-channel`) the core refuses every change of a
//! library, whoever asks for it, and the writer goes on.

use crate::common;
use common::*;
use fotela_core::accounts::{AccountChange, NewAccount};
use fotela_core::upload::{UploadId, UploadState};
use fotela_core::watch::{Entry, WatchFolder};
use fotela_core::{Error, ExternalFolder, GroupItem, Instance, Resolved, Result, ScanOptions, Writer, trash};
use fotela_protocol::accounts::PASSWORD_UNSET;
use fotela_protocol::{LibraryId, Op, Role};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const DAY_MS: i64 = 24 * 3600 * 1000;

fn tag(id: &str) -> Op {
    Op::TagAdd {
        assets: vec![id.to_owned()],
        tag: "sea".into(),
    }
}

fn family(inst: &Instance) -> LibraryId {
    inst.library("family").unwrap().library_id.clone()
}

/// An upload with `bytes` on disk, last touched at `updated_ms`.
fn stage(inst: &Instance, n: u8, bytes: &[u8], updated_ms: i64, complete: bool) -> UploadId {
    let (desk, lib, id) = (inst.upload_desk(), family(inst), UploadId::from_bytes(&[n; 16]));
    let mut state = UploadState {
        owner: None,
        name: format!("{n}.jpg"),
        length: Some(bytes.len() as u64),
        stated_hash: None,
        group: None,
        parts: 1,
        created_ms: updated_ms,
        updated_ms,
        offset: 0,
        complete: false,
        hash: None,
        guest: None,
    };
    desk.create(&lib, &id, &state).unwrap();
    let mut file = desk.open_append(&lib, &id, 0).unwrap();
    file.write_all(bytes).unwrap();
    state.offset = file.sync().unwrap();
    state.complete = complete;
    desk.put_state(&lib, &id, &state).unwrap();
    id
}

type Snapshot = Vec<(String, u64, SystemTime, Vec<u8>)>;

/// The originals with their staging folders, the sidecars, the journal and the documents.
fn truth(sb: &Sandbox) -> (Snapshot, Snapshot) {
    let of = |name| folder_snapshot(&sb.data().join(name));
    (of("originals"), of("meta"))
}

fn put(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn refused<T>(what: &str, result: Result<T>) {
    match result {
        Err(Error::LookOnly) => {}
        Err(e) => panic!("{what}: {e}"),
        Ok(_) => panic!("{what}: it was done"),
    }
}

#[test]
fn every_entry_that_changes_a_library_refuses_and_writes_nothing() {
    let sb = Sandbox::with_external();
    sb.write("a.jpg", &photo(1));
    sb.write("b.jpg", &photo(2));
    let mut inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    trash::trash(&inst, "family", &ids[..1], "user:test").unwrap();
    let upload = stage(&inst, 7, &photo(3), 0, true);
    let new = put(&sb.dir.path().join("more"), "c.jpg", &photo(4));
    put(&sb.external(), "d.jpg", &photo(5));
    let phone = sb.dir.path().join("phone").to_path_buf();
    let e = put(&phone, "e.jpg", &photo(6)).metadata().unwrap();
    let watched = WatchFolder {
        dir: phone.to_str().unwrap().to_owned(),
        library_id: family(&inst),
        delete_after_import: true,
    };
    let entry = Entry {
        path: "e.jpg".into(),
        size: e.len(),
        modified_ns: e.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_nanos() as i64,
    };
    let anna = || NewAccount {
        login: "anna".into(),
        name: "Anna".into(),
        role: Role::Administrator,
        password_hash: PASSWORD_UNSET.into(),
    };
    let other = sb.dir.path().join("other");
    std::fs::create_dir(&other).unwrap();

    inst.set_look_only(true);
    let before = (truth(&sb), folder_snapshot(&phone));
    let lib = family(&inst);
    let item = |op| GroupItem {
        op,
        op_id: None,
        actor: "user:test".into(),
    };
    refused("submit", inst.submit("family", tag(&ids[1]), None, "user:test"));
    refused("submit_group", inst.submit_group("family", vec![item(tag(&ids[1]))]));
    let batch = inst.submit_batch("family", tag(&ids[1]), "01JDXN00000000000000000901", "user:test");
    refused("submit_batch", batch);
    refused("restore", trash::restore(&inst, "family", &ids[..1], "user:test"));
    refused("trash::begin", trash::begin(&inst, "family", 0, "trash"));
    refused("import", inst.import("family", new.parent().unwrap()));
    refused("import_units", inst.import_units(&lib, vec![vec![new.clone()]]));
    refused("import_staged", inst.import_staged(&lib, Vec::new()));
    refused("complete_upload", inst.complete_upload(&lib, &upload));
    refused("import_uploads", inst.import_uploads(&lib, vec![vec![upload.clone()]]));
    refused("adopt_upload", inst.adopt_upload(&lib, &upload));
    refused("watch_import", inst.watch_import(&watched, &[vec![entry]]));
    refused("scan", inst.scan("shared", ScanOptions::default()));
    refused("create_library", inst.create_library("new", None));
    let folder = ExternalFolder::check(&other).unwrap();
    let external = inst.create_external_library("other", None, &folder, &Resolved::default());
    refused("create_external_library", external);
    refused("account_setup", inst.account_setup(anna()));
    refused("group_create", inst.group_create("Cousins".into(), Vec::new()));
    refused("family_member_create", inst.family_member_create("Ben".into(), None));
    assert_eq!((truth(&sb), folder_snapshot(&phone)), before);

    // It is a pause and not a state of the library: everything is taken again afterwards.
    inst.set_look_only(false);
    inst.submit("family", tag(&ids[1]), None, "user:test").unwrap();
    inst.complete_upload(&lib, &upload).unwrap();
    inst.scan("shared", ScanOptions::default()).unwrap();
    assert_eq!(sb.asset_ids().len(), 3);
}

/// The guard lets only these through (`crates/fotela/src/serve.rs`), and the core has to do them.
#[test]
fn a_password_can_be_set_and_an_account_turned_off_while_look_only() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let new = |login: &str| NewAccount {
        login: login.into(),
        name: login.into(),
        role: Role::Administrator,
        password_hash: "$argon2id$v=19$m=64,t=1,p=1$c29tZXNhbHQ$RdescudvJCsgt3ub+b7dWRWJTmaaJObG".into(),
    };
    inst.account_setup(new("anna")).unwrap().unwrap();
    let (_, ben) = inst.account_create(new("ben")).unwrap().unwrap();
    inst.set_look_only(true);
    let off = AccountChange {
        disabled: Some(true),
        ..Default::default()
    };
    let doc = inst.account_change(&ben, off).unwrap().unwrap();
    assert!(doc.accounts.iter().any(|a| a.account_id == ben && a.disabled));
    let own = AccountChange {
        password_hash: Some(new("x").password_hash),
        ..Default::default()
    };
    inst.account_change(&ben, own).unwrap().unwrap();
}

#[test]
fn look_only_never_stops_the_writer() {
    let sb = Sandbox::new();
    sb.write("a.jpg", &photo(1));
    sb.open().import("family", &sb.src()).unwrap();
    let id = sb.asset_ids().remove(0);
    let writer = Writer::start(sb.open());
    let switch = writer.run(|inst| Ok(inst.look_only().clone())).unwrap();
    let submit = |writer: &Writer| writer.submit("family", tag(&id), None, "user:test");

    // What is queued before the switch is recorded, and what is queued after it is refused.
    let (started, is_held) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let queued = |f: Box<dyn FnOnce(&Writer) -> bool + Send>| {
        let writer = writer.clone();
        let answer = std::thread::spawn(move || f(&writer));
        std::thread::sleep(std::time::Duration::from_millis(100));
        answer
    };
    let holder = queued(Box::new(move |w| {
        w.run(move |_| {
            started.send(()).unwrap();
            held.recv().unwrap();
            Ok(())
        })
        .is_ok()
    }));
    is_held.recv().unwrap();
    let (first, second) = (id.clone(), id.clone());
    let before = queued(Box::new(move |w| w.submit("family", tag(&first), None, "user:test").is_ok()));
    let throw = queued(Box::new(|w| {
        w.run(|inst| {
            inst.set_look_only(true);
            Ok(())
        })
        .is_ok()
    }));
    let after = queued(Box::new(move |w| {
        matches!(w.submit("family", tag(&second), None, "user:test"), Err(Error::LookOnly))
    }));
    release.send(()).unwrap();
    for (what, answer) in [("holder", holder), ("before", before), ("throw", throw), ("after", after)] {
        assert!(answer.join().unwrap(), "{what}");
    }

    assert!(switch.is_on());
    refused("run", writer.run(|inst| inst.group_create("Cousins".into(), Vec::new())));
    refused("run_mut", writer.run_mut(|inst| inst.create_library("new", None)));
    refused("submit", submit(&writer));
    assert!(!writer.stopped());
    writer
        .run(|inst| {
            inst.set_look_only(false);
            Ok(())
        })
        .unwrap();
    submit(&writer).unwrap();
}

#[test]
fn an_emptying_that_look_only_overtakes_keeps_the_rest_and_records_what_it_did() {
    let sb = Sandbox::new();
    // More than one step takes at once (64).
    for n in 0..70 {
        sb.write(&format!("{n}.jpg"), &photo(n));
    }
    let inst = sb.open();
    inst.import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    trash::trash(&inst, "family", &ids, "user:test").unwrap();

    let mut run = trash::begin(&inst, "family", 0, "trash").unwrap().unwrap();
    assert!(run.step(&inst).unwrap());
    let left = sb.originals();
    inst.set_look_only(true);
    assert!(!run.step(&inst).unwrap(), "nothing is left to do");
    let report = run.finish(&inst).unwrap();
    assert_eq!((report.purged, report.kept), (64, 6));
    assert_eq!(sb.originals(), left);
    let runs = sb.data().join("meta/family/trash");
    let names = list(&runs);
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(runs.join(&names[0])).unwrap()).unwrap();
    assert_eq!(doc["outcome"]["kept"].as_array().unwrap().len(), 6);

    inst.set_look_only(false);
    assert_eq!(trash::empty(&inst, "family", 0, "trash").unwrap().unwrap().purged, 6);
}

#[test]
fn a_scan_that_look_only_overtakes_records_nothing_more_and_can_be_ended() {
    let sb = Sandbox::with_external();
    for n in 0..9 {
        put(&sb.external(), &format!("{n}.jpg"), &photo(n));
    }
    let inst = sb.open();
    let shared = sb.data().join("meta/shared");
    let sidecars = || list(&shared.join("assets")).len();
    let mut run = inst.scan_begin("shared", ScanOptions::default()).unwrap();
    while sidecars() == 0 {
        run.read().unwrap();
        assert!(run.step(&inst).unwrap());
    }
    let recorded = sidecars();
    assert!(recorded < 9);
    inst.set_look_only(true);
    run.read().unwrap();
    refused("step", run.step(&inst));
    run.finish(&inst).unwrap();
    assert_eq!(sidecars(), recorded);
    assert!(!list(&shared).iter().any(|name| name.contains("importing")));

    inst.set_look_only(false);
    inst.scan("shared", ScanOptions::default()).unwrap();
    assert_eq!(sidecars(), 9);
}

#[test]
fn the_sweep_leaves_a_received_upload_however_long_look_only_lasts_and_drops_an_abandoned_one() {
    let sb = Sandbox::new();
    let inst = sb.open();
    let received = stage(&inst, 1, &photo(1), 0, true);
    let abandoned = stage(&inst, 2, b"half", 0, false);
    inst.set_look_only(true);
    for at_start in [true, false] {
        let report = inst.sweep_uploads(400 * DAY_MS, at_start).unwrap();
        assert_eq!((report.imported, report.adopted), (0, 0));
        assert!(report.problems.is_empty(), "{:?}", report.problems);
    }
    let (desk, lib) = (inst.upload_desk(), family(&inst));
    assert!(desk.state(&lib, &received).unwrap().is_some());
    assert!(desk.state(&lib, &abandoned).unwrap().is_none());
    assert!(sb.asset_ids().is_empty());

    inst.set_look_only(false);
    assert_eq!(inst.sweep_uploads(400 * DAY_MS, false).unwrap().imported, 1);
    assert_eq!(sb.asset_ids().len(), 1);
}
