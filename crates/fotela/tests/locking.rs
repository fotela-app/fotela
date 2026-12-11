//! The storage variables as the command line reads them: how a data directory
//! on a network filesystem is locked, and where its cache goes. The network
//! filesystem is pretended with `FOTELA_DEBUG_FSTYPE`.

use crate::common;
use common::*;
use std::ffi::OsStr;
use std::path::Path;

/// Every file below `root`, by its last name.
fn file_names(root: &Path) -> Vec<String> {
    list(root)
        .iter()
        .map(|rel| rel.rsplit('/').next().unwrap().to_owned())
        .collect()
}

#[test]
fn a_new_data_directory_records_flock() {
    let cli = Cli::new();
    assert_eq!(
        std::fs::read_to_string(cli.data().join(".fotela-lock/mode")).unwrap(),
        "flock\n"
    );
}

#[test]
fn an_unknown_lock_mode_is_a_usage_error() {
    let cli = Cli::new();
    let run = cli.run_with(&["status"], &[("FOTELA_LOCK", OsStr::new("bogus"))]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("FOTELA_LOCK"), "{}", run.stderr);
    assert!(!run.stderr.contains("none"), "{}", run.stderr);
}

#[test]
fn none_warns_at_every_start() {
    let cli = Cli::new();
    let fresh = cli.dir.path().join("fresh");
    let fresh = fresh.to_str().unwrap();
    let env = [("FOTELA_LOCK", OsStr::new("none"))];
    cli.run(&["init", fresh]).ok();
    let created = cli.run_with(&["--data", fresh, "library", "create", "a"], &env);
    assert_eq!(created.code, 0, "stderr:\n{}", created.stderr);
    assert!(created.stderr.contains("FOTELA_LOCK=none"), "{}", created.stderr);
    let status = cli.run_with(&["--data", fresh, "status"], &env);
    assert_eq!(status.code, 0, "stderr:\n{}", status.stderr);
    assert!(status.stderr.contains("FOTELA_LOCK=none"), "{}", status.stderr);
}

#[test]
fn a_network_data_directory_without_a_cache_is_refused() {
    let cli = Cli::new();
    let run = cli.run_with(&["status"], &[("FOTELA_DEBUG_FSTYPE", OsStr::new("data=nfs"))]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("FOTELA_CACHE"), "{}", run.stderr);
}

#[test]
fn auto_on_nfs_with_a_local_cache_takes_a_lease() {
    let cli = Cli::new();
    let net = cli.dir.path().join("net");
    let net = net.to_str().unwrap();
    let cache = cli.dir.path().join("cache");
    let env = [
        ("FOTELA_DEBUG_FSTYPE", OsStr::new("data=nfs")),
        ("FOTELA_CACHE", cache.as_os_str()),
    ];
    cli.run_with(&["--data", net, "init", net], &env).ok();
    let created = cli.run_with(&["--data", net, "library", "create", "a"], &env);
    assert_eq!(created.code, 0, "stderr:\n{}", created.stderr);
    assert!(!created.stderr.contains("warning:"), "{}", created.stderr);
    let lock = std::path::Path::new(net).join(".fotela-lock");
    assert_eq!(std::fs::read_to_string(lock.join("mode")).unwrap(), "lease\n");
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(lock.join("lease.1")).unwrap()).unwrap();
    assert_eq!(record["owner"]["command"], "library create");
    assert_eq!(record["released"], true, "{record}");
    // Released, so the next command opens at once.
    let start = std::time::Instant::now();
    cli.run_with(&["--data", net, "status"], &env).ok();
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn an_explicit_flock_on_nfs_with_a_local_cache_works_and_warns() {
    let cli = Cli::new();
    let net = cli.dir.path().join("net");
    let net = net.to_str().unwrap();
    let cache = cli.dir.path().join("cache");
    let env = [
        ("FOTELA_DEBUG_FSTYPE", OsStr::new("data=nfs")),
        ("FOTELA_CACHE", cache.as_os_str()),
        ("FOTELA_LOCK", OsStr::new("flock")),
    ];
    cli.run_with(&["--data", net, "init", net], &env).ok();
    let created = cli.run_with(&["--data", net, "library", "create", "a"], &env);
    assert_eq!(created.code, 0, "stderr:\n{}", created.stderr);
    assert!(created.stderr.contains("warning:"), "{}", created.stderr);
    assert!(created.stderr.contains("flock"), "{}", created.stderr);

    let imported = cli.run_with(
        &["--data", net, "import", cli.src().to_str().unwrap(), "--library", "a"],
        &env,
    );
    assert_eq!(imported.code, 0, "stderr:\n{}", imported.stderr);

    let status = cli.run_with(&["--data", net, "status", "--json"], &env).ok().json();
    let assets = status["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["slug"] == "a")
        .unwrap()["assets"]
        .as_u64();
    assert_eq!(assets, Some(12), "{status}");

    let instance: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(Path::new(net).join("instance.json")).unwrap()).unwrap();
    let instance_id = instance["instance_id"].as_str().unwrap();
    assert!(cache.join(instance_id).join("db/index.db").exists());
    assert!(!Path::new(net).join("db").exists());
    assert!(
        file_names(Path::new(net))
            .iter()
            .all(|name| !name.starts_with(".fotela-probe-")),
        "{:?}",
        file_names(Path::new(net))
    );
}

#[test]
fn a_cache_on_a_network_filesystem_is_refused() {
    let cli = Cli::new();
    let cache = cli.dir.path().join("cache");
    let run = cli.run_with(
        &["status"],
        &[
            ("FOTELA_CACHE", cache.as_os_str()),
            ("FOTELA_DEBUG_FSTYPE", OsStr::new("cache=nfs")),
        ],
    );
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("FOTELA_CACHE"), "{}", run.stderr);
}

#[test]
fn an_unknown_fs_checks_value_is_a_usage_error() {
    let cli = Cli::new();
    let run = cli.run_with(&["status"], &[("FOTELA_FS_CHECKS", OsStr::new("maybe"))]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
}

#[test]
fn a_malformed_fstype_override_is_a_usage_error() {
    let cli = Cli::new();
    let run = cli.run_with(&["status"], &[("FOTELA_DEBUG_FSTYPE", OsStr::new("nfs"))]);
    assert_eq!(run.code, 2, "stdout:\n{}\nstderr:\n{}", run.stdout, run.stderr);
}

#[test]
fn a_local_data_directory_without_variables_works_as_before() {
    let cli = Cli::new();
    cli.import().ok();
    cli.run(&["verify"]).ok();
    assert!(cli.data().join("db/index.db").exists());
}
