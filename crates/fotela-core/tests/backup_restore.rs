//! Restoring a backup that was made while an import ran. The tests need
//! restic; without it they say `NOT TESTED` (and fail when
//! `FOTELA_TEST_BACKUP=works`).

use crate::common;
use common::*;
use fotela_core::backup::{self, OriginalsTo, RestoreOptions};
use fotela_core::{Env, Instance, StorageOptions};
use fotela_store::backup::BackupTool;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// The real restic's folder, or `None` after saying `NOT TESTED`.
fn restic() -> Option<Option<PathBuf>> {
    let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    match BackupTool::find(dir.as_deref()) {
        Some(tool) => {
            eprintln!("exercised {}", tool.describe());
            Some(dir)
        }
        None => {
            eprintln!("no restic found: NOT TESTED");
            assert!(
                std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
                "FOTELA_TEST_BACKUP=works but no restic was found"
            );
            None
        }
    }
}

fn env_with(apart: u128, tool: &Option<PathBuf>) -> Env {
    Env {
        storage: StorageOptions {
            backup_tool: tool.clone(),
            ..env(0).storage
        },
        ..env(apart)
    }
}

#[test]
fn a_backup_made_while_an_import_ran_restores_with_a_clean_full_verify() {
    let Some(tool) = restic() else { return };
    let sb = Sandbox::new();
    for n in 0..3 {
        sb.write(&format!("{n}.jpg"), &photo(n));
    }
    sb.open().import("family", &sb.src()).unwrap();
    let folder = sb.dir.path().join("backup");
    fs::create_dir(&folder).unwrap();

    let inst = Instance::open(&sb.data(), env_with(500, &tool)).unwrap();
    let canonical = inst.backup_check_folder(&folder).unwrap();
    let instance = fotela_protocol::InstanceId::parse(&inst.status().unwrap().instance_id).unwrap();
    let doc = backup::prepare(tool.as_deref(), &instance, &canonical, None, false).unwrap();
    inst.backup_record(&doc).unwrap();

    let begun = inst.backup_begin().unwrap();
    sb.write("late.jpg", &photo(99));
    inst.import("family", &sb.src()).unwrap();
    let report = begun.run(&|_, _| {}, &AtomicBool::new(false)).unwrap();
    assert!(report.complete, "{report:?}");
    drop(inst);

    let target = sb.dir.path().join("restored");
    let restored = backup::restore(
        env_with(600, &tool),
        RestoreOptions {
            from: folder.clone(),
            target: target.clone(),
            at: Some(report.backup_id.clone()),
            external_to: None,
            password: None,
            keys: None,
            recovery_code: false,
            full: true,
            originals: stored().then_some(OriginalsTo::Disk),
        },
    )
    .unwrap();
    assert!(restored.complete);
    assert_eq!(restored.backup_id, report.backup_id);
    assert!(restored.verify.errors.is_empty(), "{:?}", restored.verify);
    assert_eq!(restored.verify.blobs_hashed, restored.verify.blobs);
    // The photo imported after the cut is in the backup: its sidecar was listed after the cut.
    assert_eq!(restored.verify.sidecars, 4, "{:?}", restored.verify);
    assert!(!target.join("backup.json").exists());
    assert!(!target.join(".restoring").exists());
}
