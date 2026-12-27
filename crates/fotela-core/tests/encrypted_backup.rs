//! The backup of an encrypted data directory: what is in it, and what opens it. The tests need
//! restic; without it they say `NOT TESTED` (and fail when `FOTELA_TEST_BACKUP=works`).
#![cfg(not(windows))]

use crate::common::{PASSPHRASE, Sandbox, env, folder_snapshot, list, photo};
use fotela_core::backup::{self, CopyTo, Copying, Report, RestoreOptions, RestoreReport, Setup};
use fotela_core::watch::config::Named;
use fotela_core::{
    Env, Error, ExternalFolder, Instance, Opener, RecoveryCode, Resolved, Result, ScanOptions, StorageOptions, Typed,
    VerifyOptions, trash,
};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::{InstanceId, Op};
use fotela_store::backup::{BackupTool, Repo};
use fotela_store::{DocScope, Durability, Fence, Keys, MetaStore, SealedStore};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const LATER: &str = "eleven quiet herons";
/// In everything the test tells fotela.
const WORD: &str = "zanzibar";

struct World {
    sb: Sandbox,
    tool: BackupTool,
    tool_dir: Option<PathBuf>,
    opens: std::cell::Cell<u128>,
}

impl World {
    /// An encrypted library with a photo that is full of [`WORD`] and one that is not, and a backup folder.
    fn new() -> Option<World> {
        let tool_dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
        let Some(tool) = BackupTool::find(tool_dir.as_deref()) else {
            eprintln!("no restic found: NOT TESTED");
            assert!(
                std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
                "FOTELA_TEST_BACKUP=works but no restic was found"
            );
            return None;
        };
        eprintln!("exercised {}", tool.describe());
        let w = World {
            sb: Sandbox::with(true),
            tool,
            tool_dir,
            opens: std::cell::Cell::new(500),
        };
        let spec = JpegSpec {
            model: Some(WORD),
            payload: WORD.as_bytes(),
            ..Default::default()
        };
        w.sb.write(&format!("{WORD}.jpg"), &photo_jpeg(&spec, 320, 200));
        w.sb.write("2.jpg", &photo(2));
        let mut inst = w.open(PASSPHRASE);
        inst.create_library(&format!("{WORD}-trip"), Some(WORD)).unwrap();
        inst.import("family", &w.sb.src()).unwrap();
        let tag = Op::parse("tag.add", &json!({"assets": w.sb.asset_ids(), "tag": WORD}));
        inst.submit("family", tag.unwrap().unwrap(), None, "test").unwrap();
        fs::create_dir(w.folder()).unwrap();
        let doc = w.prepare(&inst, None, false).unwrap();
        inst.backup_record(&doc).unwrap();
        Some(w)
    }

    fn folder(&self) -> PathBuf {
        self.sb.dir.path().join("backup")
    }

    fn env(&self, passphrase: &'static str) -> Env {
        self.opens.set(self.opens.get() + 1);
        Env {
            storage: StorageOptions {
                backup_tool: self.tool_dir.clone(),
                ..env(0).storage
            },
            passphrase: Some(Box::new(move || Ok(Typed::new(passphrase)))),
            ..env(self.opens.get())
        }
    }

    fn open(&self, passphrase: &'static str) -> Instance {
        Instance::open(&self.sb.data(), self.env(passphrase)).unwrap()
    }

    fn prepare(&self, inst: &Instance, password: Option<&str>, external: bool) -> Result<fotela_protocol::BackupDoc> {
        let id = InstanceId::parse(&inst.status().unwrap().instance_id).unwrap();
        let setup = Setup {
            password,
            external,
            encrypted: true,
        };
        backup::prepare_known(
            self.tool_dir.as_deref(),
            &id,
            &self.folder().canonicalize().unwrap(),
            setup,
            None,
        )
    }

    fn push(&self, passphrase: &'static str) -> Report {
        let begun = self.open(passphrase).backup_begin().unwrap();
        begun.run(&|_, _| {}, &AtomicBool::new(false)).unwrap()
    }

    fn to(&self, name: &str) -> PathBuf {
        self.sb.dir.path().join(name)
    }

    fn restore(&self, to: &str, typed: &'static str, recovery_code: bool) -> Result<RestoreReport> {
        backup::restore(
            self.env(typed),
            RestoreOptions {
                from: self.folder(),
                target: self.to(to),
                at: None,
                external_to: None,
                password: None,
                keys: None,
                recovery_code,
                full: true,
                originals: None,
            },
        )
    }

    fn change_passphrase(&self, old: &'static str, new: &str) {
        let new = Typed::new(new).new_passphrase().unwrap();
        let old = Opener::Passphrase(Typed::new(old));
        Instance::set_passphrase(&self.sb.data(), &self.env(PASSPHRASE), &old, &new).unwrap();
    }

    /// The store of a data directory, beside whoever has it open.
    fn store(&self, data: &Path) -> SealedStore {
        let keys = Keys::unlock(data, &Typed::new(PASSPHRASE)).unwrap();
        SealedStore::open(data, data, Durability::Skip, Fence::new(), keys).unwrap()
    }
}

fn refused<T: std::fmt::Debug>(done: Result<T>, what: &str) {
    let why = done.unwrap_err().to_string();
    assert!(why.contains(what), "{why}");
}

fn has(bytes: &[u8], word: &[u8]) -> bool {
    bytes.windows(word.len()).any(|w| w == word)
}

#[test]
fn a_backup_opens_on_another_computer_with_its_passphrase_and_shows_nothing_without_it() {
    let Some(w) = World::new() else { return };
    let report = w.push(PASSPHRASE);
    assert!(report.complete, "{report:?}");
    assert!(w.push(PASSPHRASE).complete, "a second one has nothing to complain about");
    let copy = w.restore("copy", PASSPHRASE, false).unwrap();
    assert!(copy.verify.ok(), "{:?}", copy.verify);
    assert_eq!((copy.verify.sidecars, copy.verify.blobs_hashed), (2, 2));
    let opened = Instance::open(&w.to("copy"), w.env(PASSPHRASE)).unwrap();
    assert_eq!(opened.libraries().len(), 2);
    drop(opened);

    // Everything in the folder, brought out by restic alone.
    let repo = Repo::new(w.tool.clone(), &w.folder(), None);
    let mut files = 0;
    for (n, snapshot) in repo.snapshots().unwrap().into_iter().enumerate() {
        let out = w.to(&format!("raw-{n}"));
        assert!(
            !has(snapshot.tags.join(",").as_bytes(), WORD.as_bytes()),
            "{:?}",
            snapshot.tags
        );
        repo.restore(&snapshot.id, &out, &AtomicBool::new(false)).unwrap();
        for name in list(&out) {
            let bytes = fs::read(out.join(&name)).unwrap();
            for word in [WORD, "family", PASSPHRASE] {
                assert!(!has(name.as_bytes(), word.as_bytes()), "{word} in the name {name}");
                assert!(!has(&bytes, word.as_bytes()), "{word} in {name}");
            }
            assert!(!has(&bytes, b"JFIF") && !has(&bytes, b"Exif"), "a picture in {name}");
            files += 1;
        }
    }
    assert!(files > 10, "{files}");
}

#[test]
fn a_backup_needs_the_passphrase_of_its_day_or_the_recovery_code() {
    let Some(w) = World::new() else { return };
    w.push(PASSPHRASE);
    w.change_passphrase(PASSPHRASE, LATER);
    for wrong in [LATER, "seven brown owls dance"] {
        refused(w.restore("copy", wrong, false), "from the day it was made");
        assert!(!w.to("copy").exists(), "nothing is made for a wrong one");
    }
    assert!(w.restore("copy", PASSPHRASE, false).unwrap().verify.ok());
    // The next backup has the new one.
    w.push(LATER);
    refused(w.restore("next", PASSPHRASE, false), "from the day it was made");
    assert!(w.restore("next", LATER, false).unwrap().verify.ok());
}

#[test]
fn a_backup_is_restored_with_the_recovery_code_which_then_sets_a_new_passphrase() {
    let Some(w) = World::new() else { return };
    // The sandbox's own code is not known: another library, made with one that is.
    let (data, code) = (w.to("mine"), RecoveryCode::random().unwrap());
    let passphrase = Typed::new(PASSPHRASE).new_passphrase().unwrap();
    Instance::init_encrypted(&data, &w.env(PASSPHRASE), &passphrase, &code).unwrap();
    let mut inst = Instance::open(&data, w.env(PASSPHRASE)).unwrap();
    inst.create_library("family", None).unwrap();
    inst.import("family", &w.sb.src()).unwrap();
    let folder = w.to("mine-backup");
    fs::create_dir(&folder).unwrap();
    let id = InstanceId::parse(&inst.status().unwrap().instance_id).unwrap();
    let folder = folder.canonicalize().unwrap();
    let doc = backup::prepare(w.tool_dir.as_deref(), &id, &folder, None, false).unwrap();
    inst.backup_record(&doc).unwrap();
    let begun = inst.backup_begin().unwrap();
    begun.run(&|_, _| {}, &AtomicBool::new(false)).unwrap();
    drop(inst);

    let typed = code.grouped().to_string();
    let with = |typed: String, target: PathBuf| {
        let env = Env {
            passphrase: Some(Box::new(move || Ok(Typed::new(&typed)))),
            ..w.env(PASSPHRASE)
        };
        let options = RestoreOptions {
            from: folder.clone(),
            target,
            at: None,
            external_to: None,
            password: None,
            keys: None,
            recovery_code: true,
            full: true,
            originals: None,
        };
        backup::restore(env, options)
    };
    assert!(with(PASSPHRASE.to_owned(), w.to("copy")).is_err());
    assert!(!w.to("copy").exists());
    assert!(with(typed.clone(), w.to("copy")).unwrap().verify.ok());
    let later = Typed::new(LATER).new_passphrase().unwrap();
    let opener = Opener::Recovery(Typed::new(&typed));
    Instance::set_passphrase(&w.to("copy"), &w.env(PASSPHRASE), &opener, &later).unwrap();
    Instance::open(&w.to("copy"), w.env(LATER)).unwrap();
}

#[test]
fn a_copy_made_by_the_server_opens_with_the_passphrase_of_today() {
    let Some(w) = World::new() else { return };
    let backup = w.push(PASSPHRASE).backup_id;
    w.change_passphrase(PASSPHRASE, LATER);
    // A library made since: its key is in the keyring of today.
    w.open(LATER).create_library("later", None).unwrap();
    let target = w.open(LATER).backup_target().unwrap().unwrap();
    let keyring = w.sb.data().join("keys/keyring");
    let before = fs::read(&keyring).unwrap();
    let how = Copying {
        waiting: &|_| {},
        progress: &|_| {},
        stop: &AtomicBool::new(false),
    };
    let to = w.to("copy");
    let asked = CopyTo {
        at: &backup,
        target: &to,
        external_to: None,
        storage: None,
    };
    let copy = target.prepare_copy(asked, how.stop).unwrap().make(&how).unwrap();
    assert!(copy.verify.ok(), "{:?}", copy.verify);
    assert_eq!(copy.not_checked, None);
    assert_eq!(
        fs::read(&keyring).unwrap(),
        before,
        "the library's own keyring is not written"
    );
    assert!(Instance::open(&w.to("copy"), w.env(PASSPHRASE)).is_err());
    let mut copy = Instance::open(&w.to("copy"), w.env(LATER)).unwrap();
    // It is a library of its own: what is made there is not made here.
    copy.create_library("elsewhere", None).unwrap();
    drop(copy);
    assert_eq!(fs::read(&keyring).unwrap(), before);
}

#[test]
fn what_was_purged_does_not_make_a_backup_incomplete_and_what_was_lost_does() {
    let Some(w) = World::new() else { return };
    // The second time the same photos have other names.
    let mut names = Vec::new();
    for _ in 0..2 {
        assert!(w.push(PASSPHRASE).complete);
        assert_ne!(w.sb.sidecars(), names);
        names = w.sb.sidecars();
        let inst = w.open(PASSPHRASE);
        trash::trash(&inst, "family", &w.sb.asset_ids(), "test").unwrap();
        trash::empty(&inst, "family", 0, "test").unwrap().unwrap();
        assert!(w.sb.sidecars().is_empty());
        drop(inst);
        let after = w.push(PASSPHRASE);
        assert!(after.complete, "{after:?}");
        assert_eq!(w.open(PASSPHRASE).import("family", &w.sb.src()).unwrap().assets, 2);
    }

    w.sb.write("3.jpg", &photo(3));
    let inst = w.open(PASSPHRASE);
    inst.import("family", &w.sb.src()).unwrap();
    drop(inst);
    assert!(w.push(PASSPHRASE).complete);
    let lost = w.sb.sidecar_files().remove(0);
    fs::remove_file(&lost).unwrap();
    let after = w.push(PASSPHRASE);
    let wrong: Vec<&str> = after.problems.iter().map(|p| p.wrong.as_str()).collect();
    assert_eq!((after.complete, wrong), (false, vec!["missing"]), "{after:?}");
}

#[test]
fn a_damaged_original_makes_a_backup_incomplete_whatever_its_length() {
    let Some(w) = World::new() else { return };
    let files = w.sb.original_files();
    let mut bytes = fs::read(&files[0]).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&files[0], bytes).unwrap();
    fs::write(&files[1], b"short").unwrap();
    let report = w.push(PASSPHRASE);
    let wrong: Vec<&str> = report.problems.iter().map(|p| p.wrong.as_str()).collect();
    assert_eq!((report.complete, wrong), (false, vec!["damaged", "damaged"]), "{report:?}");
}

#[test]
fn a_keyring_damaged_on_the_disk_is_named_and_whole_in_the_backup() {
    let Some(w) = World::new() else { return };
    let inst = w.open(PASSPHRASE);
    fs::write(w.sb.data().join("keys/keyring"), b"{").unwrap();
    let report = inst.backup_begin().unwrap().run(&|_, _| {}, &AtomicBool::new(false)).unwrap();
    assert!(!report.complete);
    let named: Vec<_> = report.problems.iter().map(|p| (p.file.as_str(), p.wrong.as_str())).collect();
    assert_eq!(named, [("keys/keyring", "damaged")]);
    drop(inst);
    assert!(Instance::open(&w.sb.data(), w.env(PASSPHRASE)).is_err());
    assert!(w.restore("copy", PASSPHRASE, false).unwrap().verify.ok());
}

#[test]
fn the_watched_folders_of_the_original_are_set_aside_sealed() {
    let Some(w) = World::new() else { return };
    let phone = w.to("phone");
    fs::create_dir(&phone).unwrap();
    let none = Resolved::default();
    let folder = w
        .open(PASSPHRASE)
        .watch_add(&Named::look(&phone), "family", true, &none)
        .unwrap();
    let folders = w.sb.document("watch.json");
    assert!(!has(&fs::read(w.sb.data().join("watch.json")).unwrap(), b"phone"));
    w.push(PASSPHRASE);
    let copy = w.restore("copy", PASSPHRASE, false).unwrap();
    assert_eq!(copy.watched.len(), 1, "{copy:?}");
    assert_eq!(copy.watched[0].dir, folder.dir);
    let store = w.store(&w.to("copy"));
    assert_eq!(store.get_doc(&DocScope::Instance, "watch.json").unwrap(), None);
    let aside = store.get_doc(&DocScope::Instance, "watch.json.restored").unwrap();
    assert_eq!(aside, Some(folders));
}

#[test]
fn photos_that_are_not_encrypted_go_into_a_backup_only_under_a_password() {
    let Some(w) = World::new() else { return };
    let inst = w.open(PASSPHRASE);
    let new = w.to("new");
    fs::create_dir(&new).unwrap();
    let id = InstanceId::parse(&inst.status().unwrap().instance_id).unwrap();
    let mut setup = Setup {
        password: None,
        external: true,
        encrypted: true,
    };
    let set = |setup| backup::prepare_known(w.tool_dir.as_deref(), &id, &new.canonicalize().unwrap(), setup, None);
    refused(set(setup), "password");
    assert!(folder_snapshot(&new).is_empty(), "no repository was made");
    setup.password = Some("a backup password");
    let doc = set(setup).unwrap();
    inst.backup_record(&doc).unwrap();
    let without = fotela_protocol::BackupDoc { password: None, ..doc };
    assert!(matches!(inst.backup_record(&without), Err(Error::Rejected(_))));
}

#[test]
fn a_file_put_back_is_sealed_anew_and_opens() {
    let Some(w) = World::new() else { return };
    w.push(PASSPHRASE);
    let before = w.sb.truth();
    let (original, sidecar) = (w.sb.original_files().remove(0), w.sb.sidecar_files().remove(1));
    let was = fs::read(&original).unwrap();
    fs::write(&original, b"short").unwrap();
    fs::remove_file(sidecar).unwrap();
    let target = w.open(PASSPHRASE).backup_target().unwrap().unwrap();
    let writer = fotela_core::Writer::start(w.open(PASSPHRASE));
    let stop = AtomicBool::new(false);
    let mut look = backup::look(&writer, &target, true, &|_, _| {}, &stop).unwrap();
    assert_eq!((look.lost().len(), look.held()), (2, 2), "{:?}", look.lost());
    let report = look.put_back(&target, &writer, &|_, _| {}, &stop).unwrap();
    writer.shutdown();
    assert_eq!((report.done, report.left.len()), (2, 0), "{report:?}");
    assert_eq!(w.sb.truth(), before);
    assert_ne!(fs::read(&original).unwrap(), was, "under a key of its own");
    let checked = w.open(PASSPHRASE).verify(None, VerifyOptions { full: true }).unwrap();
    assert!(checked.ok(), "{checked:?}");
}

#[test]
fn the_files_of_an_external_library_go_in_with_a_password_and_come_out_under_its_name() {
    let Some(w) = World::new() else { return };
    let films = w.to("films");
    fs::create_dir_all(films.join(WORD)).unwrap();
    fs::write(films.join(WORD).join("a.jpg"), photo(5)).unwrap();
    let slug = format!("{WORD}-films");
    let mut inst = w.open(PASSPHRASE);
    let found = ExternalFolder::check(&films).unwrap();
    inst.create_external_library(&slug, None, &found, &Resolved::default())
        .unwrap();
    inst.scan(&slug, ScanOptions::default()).unwrap();
    let before = folder_snapshot(&films);
    let refused = w.prepare(&inst, None, true);
    assert!(
        matches!(&refused, Err(Error::Rejected(why)) if why.contains("password")),
        "{refused:?}"
    );

    fs::remove_dir_all(w.folder()).unwrap();
    fs::create_dir(w.folder()).unwrap();
    let password = "of the backup";
    inst.backup_record(&w.prepare(&inst, Some(password), true).unwrap()).unwrap();
    drop(inst);
    let report = w.push(PASSPHRASE);
    assert!(report.complete && report.not_covered.is_empty(), "{report:?}");
    let repo = Repo::new(w.tool.clone(), &w.folder(), Some(password));
    let tags: Vec<String> = repo.snapshots().unwrap().into_iter().flat_map(|s| s.tags).collect();
    assert!(!has(tags.join(",").as_bytes(), WORD.as_bytes()), "{tags:?}");

    let restore = |to: &str, external_to: Option<&str>| {
        let options = RestoreOptions {
            from: w.folder(),
            target: w.to(to),
            at: None,
            external_to: external_to.map(|name| w.to(name)),
            password: Some(password.into()),
            keys: None,
            recovery_code: false,
            full: true,
            originals: None,
        };
        backup::restore(w.env(PASSPHRASE), options).unwrap()
    };
    let with = restore("copy", Some("their-files"));
    assert_eq!((&with.external, with.external_not_restored.len()), (&vec![slug.clone()], 0));
    let file = w.to("their-files").join(&slug).join(WORD).join("a.jpg");
    assert_eq!(fs::read(file).unwrap(), photo(5));
    let without = restore("copy-2", None);
    assert_eq!(without.external_not_restored, [slug]);
    assert_eq!(folder_snapshot(&films), before);
}
