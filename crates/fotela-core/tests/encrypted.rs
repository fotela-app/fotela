//! An encrypted data directory: nothing in it can be read from its files, the passphrase opens it,
//! and what would put photos in the clear beside it is refused.
#![cfg(not(windows))]

use crate::common::{PASSPHRASE, Sandbox, env, folder_snapshot, live_video, photo};
use fotela_core::accounts::{NewAccount, PasswordCost, hash_password};
use fotela_core::watch::config::Named;
use fotela_core::{
    AskPassphrase, Env, Error, ExternalFolder, Instance, Opener, Passphrase, RecoveryCode, Resolved, ThumbSize, Typed,
    VerifyOptions, Viewer,
};
use fotela_media::testkit::{JpegSpec, photo_jpeg};
use fotela_protocol::{Op, Role};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

const ACTOR: &str = "user:test";
/// In everything the test tells fotela: file names, titles, tags, the photo itself.
const WORD: &str = "zanzibar";

fn submit(inst: &Instance, name: &str, args: serde_json::Value) {
    let op = Op::parse(name, &args).unwrap().unwrap();
    inst.submit("family", op, None, ACTOR).unwrap();
}

/// A library that has been told [`WORD`] in every way a person can tell it something.
fn told(sb: &Sandbox) -> Instance {
    let spec = JpegSpec {
        date_time_original: Some("2019:06:14 08:00:00"),
        model: Some(WORD),
        payload: WORD.as_bytes(),
        ..Default::default()
    };
    sb.write(&format!("{WORD}.jpg"), &photo_jpeg(&spec, 320, 200));
    sb.write("IMG_2.JPG", &photo(2));
    sb.write("IMG_2.MOV", &live_video(2));
    let mut inst = sb.open();
    inst.create_library(&format!("{WORD}-trip"), Some(WORD)).unwrap();
    inst.import("family", &sb.src()).unwrap();
    let ids = sb.asset_ids();
    submit(&inst, "tag.add", json!({"assets": ids, "tag": WORD}));
    submit(
        &inst,
        "album.create",
        json!({"album_id": "01J00000000000000000000001", "title": WORD}),
    );
    submit(
        &inst,
        "album.add",
        json!({"album_id": "01J00000000000000000000001", "assets": ids}),
    );
    let cost = PasswordCost {
        memory_kib: 64,
        passes: 1,
    };
    let new = NewAccount {
        login: WORD.into(),
        name: WORD.into(),
        role: Role::Administrator,
        password_hash: hash_password("a good password", cost).unwrap(),
    };
    inst.account_create(new).unwrap().unwrap();
    inst.sessions_file().replace(WORD.as_bytes()).unwrap();
    inst.search_folder().replace_settings(WORD.as_bytes()).unwrap();
    let viewer = Viewer::beside(&inst).unwrap();
    for id in &ids {
        viewer.thumbnail(id, ThumbSize::from_edge(256).unwrap()).unwrap();
    }
    inst
}

/// The files below `dir` with `word` in their bytes or their name.
fn with_word(dir: &Path, word: &[u8]) -> Vec<String> {
    let found = folder_snapshot(dir).into_iter().filter(|(name, _, _, bytes)| {
        let has = |bytes: &[u8]| bytes.windows(word.len()).any(|w| w.eq_ignore_ascii_case(word));
        has(name.as_bytes()) || has(bytes)
    });
    found.map(|(name, ..)| name).collect()
}

#[test]
fn nothing_a_person_told_fotela_can_be_read_from_the_files() {
    let plain = Sandbox::with(false);
    let inst = told(&plain);
    // What the search finds in a plaintext one, so that finding nothing below means something.
    let found = with_word(&plain.data(), WORD.as_bytes()).join(" ");
    for part in [
        ".jpg",
        ".jpg.json",
        "journal/",
        "library.json",
        "accounts.json",
        "sessions.json",
        "settings.json",
        "index.db",
    ] {
        assert!(found.contains(part), "{part} not in {found}");
    }
    drop(inst);

    let sealed = Sandbox::with(true);
    let inst = told(&sealed);
    // While it is open, so with the write-ahead log of the index, and after.
    assert_eq!(with_word(&sealed.data(), WORD.as_bytes()), Vec::<String>::new());
    drop(inst);
    assert_eq!(with_word(&sealed.data(), WORD.as_bytes()), Vec::<String>::new());
    for shape in [&b"\xFF\xD8\xFF"[..], b"SQLite format 3", b"asset_id", b"family", b"tag.add"] {
        assert_eq!(with_word(&sealed.data(), shape), Vec::<String>::new());
    }
    for (name, ..) in folder_snapshot(&sealed.data()) {
        assert!(!name.contains("2019"), "the date a photo was taken is in {name}");
    }
}

#[test]
fn it_answers_after_a_restart_and_after_the_index_is_lost() {
    let sb = Sandbox::with(true);
    let inst = told(&sb);
    let before = inst.dump().unwrap();
    drop(inst);
    let inst = sb.open();
    assert_eq!(inst.dump().unwrap(), before);
    assert_eq!(inst.sessions_file().read().unwrap().unwrap(), WORD.as_bytes());
    drop(inst);
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    let inst = sb.open();
    assert_eq!(inst.dump().unwrap(), before);
    let full = VerifyOptions { full: true };
    let report = inst.verify(None, full).unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.blobs_hashed, 3);
}

fn asking(typed: Option<&'static str>) -> Env {
    let ask: Option<AskPassphrase> = typed.map(|typed| Box::new(move || Ok(Typed::new(typed))) as AskPassphrase);
    Env {
        passphrase: ask,
        ..env(9)
    }
}

#[test]
fn a_wrong_passphrase_or_none_opens_nothing_and_changes_nothing() {
    let sb = Sandbox::with(true);
    drop(told(&sb));
    let before = folder_snapshot(&sb.data());
    for typed in [Some("seven brown owls dance"), None] {
        let writer = Instance::open(&sb.data(), asking(typed)).err().unwrap().to_string();
        let reader = Instance::open_read_only(&sb.data(), asking(typed)).err().unwrap().to_string();
        assert_eq!(writer, reader);
        assert!(writer.contains("passphrase"), "{writer}");
        assert!(folder_snapshot(&sb.data()) == before);
    }
}

fn typed(text: &str) -> Passphrase {
    Typed::new(text).new_passphrase().unwrap()
}

#[test]
fn another_passphrase_opens_the_same_photos_and_the_old_one_no_longer_does() {
    let sb = Sandbox::with(true);
    let inst = told(&sb);
    let content = inst.dump().unwrap();
    let old = || Opener::Passphrase(Typed::new(PASSPHRASE));
    // Not while it is open.
    let why = Instance::set_passphrase(&sb.data(), &env(5), &old(), &typed("eleven quiet herons")).unwrap_err();
    assert!(matches!(why, Error::Environment(_)), "{why}");
    drop(inst);
    let before = folder_snapshot(&sb.data());
    Instance::set_passphrase(&sb.data(), &env(5), &old(), &typed("eleven quiet herons")).unwrap();
    let changed: Vec<String> = folder_snapshot(&sb.data())
        .into_iter()
        .filter(|file| !file.0.ends_with('/') && !file.0.contains("lock") && !before.contains(file))
        .map(|file| file.0)
        .collect();
    assert_eq!(changed, ["keys/keyring"]);
    assert!(Instance::open(&sb.data(), asking(Some(PASSPHRASE))).is_err());
    let inst = Instance::open(&sb.data(), asking(Some("eleven quiet herons"))).unwrap();
    assert_eq!(inst.dump().unwrap(), content);
}

#[test]
fn the_recovery_code_sets_a_passphrase_as_a_person_types_it_and_stays_good() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let code = RecoveryCode::random().unwrap();
    Instance::init_encrypted(&data, &env(0), &typed(PASSPHRASE), &code).unwrap();
    let by = |text: &str, new: &str| Instance::set_passphrase(&data, &env(5), &Opener::Recovery(Typed::new(text)), &typed(new));
    let sloppy = code.grouped().to_lowercase().replace('-', " ");
    by(&sloppy, "eleven quiet herons").unwrap();
    by(&code.grouped(), "eleven louder herons").unwrap();
    Instance::open(&data, asking(Some("eleven louder herons"))).unwrap();
    assert!(by(RecoveryCode::random().unwrap().grouped().as_str(), "nine herons and one").is_err());
    // Each opens as what it is: the passphrase is no recovery code.
    assert!(by("eleven louder herons", "nine herons and one").is_err());
}

#[test]
fn a_plaintext_data_directory_has_no_passphrase_to_change_and_asks_for_none() {
    let sb = Sandbox::with(false);
    let why = Instance::set_passphrase(&sb.data(), &env(5), &Opener::Passphrase(Typed::new("x")), &typed(PASSPHRASE));
    assert!(matches!(why, Err(Error::Rejected(_))));
    let panics: AskPassphrase = Box::new(|| panic!("asked"));
    let env = Env {
        passphrase: Some(panics),
        ..env(6)
    };
    Instance::open(&sb.data(), env).unwrap();
}

#[test]
fn a_folder_with_photos_in_the_clear_is_refused_as_a_request() {
    let sb = Sandbox::with(true);
    let mut inst = sb.open();
    let folder = sb.src();
    let none = Resolved::default();
    let named = ExternalFolder::check(&folder).unwrap();
    let refusals = [
        inst.create_external_library("films", None, &named, &none).map(drop),
        inst.watch_add(&Named::look(&folder), "family", false, &none).map(drop),
    ];
    for refusal in refusals {
        // What is refused to a request does not stop the writer of a server.
        assert!(
            matches!(&refusal, Err(Error::Rejected(why)) if why.contains("encrypted")),
            "{refusal:?}"
        );
    }
    assert!(inst.watch_folders().unwrap().is_empty());
}

#[test]
fn a_photo_whose_original_was_cut_short_is_whole_again_once_it_is_imported_again() {
    let sb = Sandbox::with(true);
    sb.write("a.jpg", &photo(1));
    sb.open().import("family", &sb.src()).unwrap();
    let file = sb.original_files().remove(0);
    // Of a length that no encrypted file has.
    fs::write(&file, b"short").unwrap();
    let report = sb.open().import("family", &sb.src()).unwrap();
    assert_eq!(report.healed, 1, "{report:?}");
    let checked = sb.open().verify(None, VerifyOptions { full: true }).unwrap();
    assert!(checked.ok(), "{checked:?}");
}

/// The one file below `meta/` whose bytes change when `change` runs.
fn written_by(sb: &Sandbox, change: impl FnOnce()) -> PathBuf {
    let meta = sb.data().join("meta");
    let before = folder_snapshot(&meta);
    change();
    let after = folder_snapshot(&meta);
    let mut new = after.into_iter().filter(|f| !f.0.ends_with('/') && !before.contains(f));
    let path = meta.join(new.next().unwrap().0);
    assert_eq!(new.next().map(|f| f.0), None);
    path
}

fn flip_a_byte(path: &Path) {
    let mut bytes = fs::read(path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    fs::write(path, bytes).unwrap();
}

#[test]
fn a_damaged_sidecar_is_reported_and_the_index_is_built_from_the_others() {
    let sb = Sandbox::with(true);
    sb.write("a.jpg", &photo(1));
    sb.open().import("family", &sb.src()).unwrap();
    sb.write("b.jpg", &photo(2));
    let sidecar = written_by(&sb, || drop(sb.open().import("family", &sb.src()).unwrap()));
    flip_a_byte(&sidecar);
    let inst = sb.open();
    let report = inst.verify(None, VerifyOptions::default()).unwrap();
    assert!(report.errors.iter().any(|e| e.kind == "bad-sidecar"), "{:?}", report.errors);
    drop(inst);
    fs::remove_file(sb.data().join("db/index.db")).unwrap();
    let inst = sb.open();
    assert_eq!(inst.status().unwrap().libraries[0].assets, 1);
    // The photo is still there: importing it again must not stop on what lies at its place.
    inst.import("family", &sb.src()).unwrap();
}

#[test]
fn a_damaged_document_is_said_to_be_damaged() {
    let sb = Sandbox::with(true);
    let inst = told(&sb);
    let accounts = sb.data().join("meta/system/accounts.json");
    flip_a_byte(&accounts);
    let why = inst.accounts().unwrap_err();
    assert!(matches!(&why, Error::Damaged(why) if why.contains("accounts.json")), "{why}");
    let report = inst.verify(None, VerifyOptions::default()).unwrap();
    assert!(report.errors.iter().any(|e| e.kind == "accounts-unreadable"));
}
