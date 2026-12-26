//! `fotela originals check` against a pretend storage on this computer.

use fotela_store::s3::pretend::{Pretend, Trouble};
use std::path::Path;
use std::process::{Command, Output};

fn check(storage: &Pretend, key: &str, folder: &Path) -> Output {
    let access = storage.access("photos");
    let key_file = folder.join("key");
    std::fs::write(&key_file, key).unwrap();
    Command::new(env!("CARGO_BIN_EXE_fotela"))
        .args(["--json", "originals", "check", "--bucket", &access.bucket])
        .args(["--endpoint", &access.endpoint, "--key-file"])
        .arg(&key_file)
        .env_remove("FOTELA_DATA")
        .output()
        .unwrap()
}

#[test]
fn the_check_says_whether_a_storage_will_do_and_leaves_nothing_there() {
    let (storage, folder) = (Pretend::start(), tempfile::tempdir().unwrap());
    let access = storage.access("photos");
    let key = format!("{}\n{}\n", access.key_id, *access.secret);

    let good = check(&storage, &key, folder.path());
    assert_eq!(good.status.code(), Some(0), "{good:?}");
    let report: serde_json::Value = serde_json::from_slice(&good.stdout).unwrap();
    assert_eq!(report["usable"], true);
    assert_eq!(storage.names(), Vec::<String>::new());

    storage.trouble(Trouble {
        replaces: true,
        ..Default::default()
    });
    let bad = check(&storage, &key, folder.path());
    assert_eq!(bad.status.code(), Some(1), "{bad:?}");
    let report: serde_json::Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert_eq!(report["usable"], false);
    assert_eq!(storage.names(), Vec::<String>::new());

    storage.trouble(Trouble {
        away: true,
        ..Default::default()
    });
    let away = check(&storage, &key, folder.path());
    assert_eq!(away.status.code(), Some(2), "{away:?}");
}

#[test]
fn the_check_never_prints_the_secret() {
    let (storage, folder) = (Pretend::start(), tempfile::tempdir().unwrap());
    let refused = check(&storage, "PRETENDKEY\nnot-the-secret\n", folder.path());
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    let one_line = check(&storage, "not-the-secret\n", folder.path());
    assert_eq!(one_line.status.code(), Some(2), "{one_line:?}");
    for said in [refused, one_line] {
        let text = [said.stdout, said.stderr].concat();
        assert!(!String::from_utf8_lossy(&text).contains("not-the-secret"));
    }
}
