//! `fotela backup set|unset|push|status` on the real binary, against the real
//! restic. The tests that push need restic: without it they say `NOT TESTED`
//! (and fail when `FOTELA_TEST_BACKUP=works`).

use crate::common;
use common::*;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXIT_FAILPOINT: i32 = 86;
const PASSWORD: &str = "correct horse battery staple";

/// The folder holding the real restic, or `None` after saying `NOT TESTED`.
fn restic() -> Option<PathBuf> {
    let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    let works = dir.as_ref().is_some_and(|d| {
        Command::new(d.join("restic"))
            .arg("version")
            .output()
            .is_ok_and(|o| o.status.success())
    });
    if works {
        eprintln!("exercised the restic in {}", dir.as_ref().unwrap().display());
        return dir;
    }
    eprintln!("no restic found: NOT TESTED");
    assert!(
        std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
        "FOTELA_TEST_BACKUP=works but no restic was found"
    );
    None
}

/// What restic says, run on its own.
fn restic_run(tool: &Path, repo: &Path, password: Option<&str>, args: &[&str]) -> std::process::Output {
    let mut command = Command::new(tool.join("restic"));
    command.env_clear().args(["--no-cache", "-r"]).arg(repo);
    match password {
        Some(p) => command.env("RESTIC_PASSWORD", p),
        None => command.arg("--insecure-no-password"),
    };
    let out = command.args(args).output().unwrap();
    assert!(
        out.status.success(),
        "restic {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

struct Snap {
    id: String,
    tags: Vec<String>,
}

impl Snap {
    fn has(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
    fn backup(&self) -> String {
        self.tags.iter().find_map(|t| t.strip_prefix("backup=")).unwrap().to_owned()
    }
}

fn snapshots(tool: &Path, repo: &Path, password: Option<&str>) -> Vec<Snap> {
    let out = restic_run(tool, repo, password, &["snapshots", "--json"]);
    let list: Value = serde_json::from_slice(&out.stdout).unwrap();
    list.as_array()
        .unwrap()
        .iter()
        .map(|s| Snap {
            id: s["id"].as_str().unwrap().to_owned(),
            tags: s["tags"]
                .as_array()
                .map(|t| t.iter().map(|t| t.as_str().unwrap().to_owned()).collect())
                .unwrap_or_default(),
        })
        .collect()
}

/// The backups that have a cut tagged complete.
fn complete_backups(snaps: &[Snap]) -> BTreeSet<String> {
    snaps
        .iter()
        .filter(|s| s.has("part=cut") && s.has("complete"))
        .map(Snap::backup)
        .collect()
}

fn no_nulls(value: &Value) {
    match value {
        Value::Null => panic!("a null in the answer"),
        Value::Array(items) => items.iter().for_each(no_nulls),
        Value::Object(map) => map.values().for_each(no_nulls),
        _ => {}
    }
}

struct Set {
    cli: Cli,
    tool: PathBuf,
    repo: PathBuf,
}

impl Set {
    /// A library with its files imported, backing up into an empty folder.
    fn new(password: Option<&str>) -> Option<Set> {
        let tool = restic()?;
        let cli = Cli::new();
        cli.import().ok();
        let repo = cli.dir.path().join("repo");
        fs::create_dir(&repo).unwrap();
        let set = match password {
            Some(p) => cli.run_with_input(
                &["backup", "set", repo.to_str().unwrap(), "--password-stdin"],
                &format!("{p}\n"),
            ),
            None => cli.run(&["backup", "set", repo.to_str().unwrap()]),
        };
        set.ok();
        Some(Set { cli, tool, repo })
    }

    fn push(&self) -> Value {
        let run = self.cli.run(&["backup", "push", "--json"]);
        assert_eq!(run.code, 0, "{}\n{}", run.stdout, run.stderr);
        let report = run.json();
        assert_eq!(report["complete"], true, "{report:#}");
        report
    }

    fn snaps(&self) -> Vec<Snap> {
        snapshots(&self.tool, &self.repo, None)
    }

    fn originals(&self) -> Vec<PathBuf> {
        self.cli.original_paths()
    }

    /// Both parts of a backup into a folder, which `verify --full` then reads as a data directory.
    fn restored_and_verified(&self, backup: &str) {
        let target = self.cli.dir.path().join(format!("restored-{backup}"));
        for part in ["part=files", "part=cut"] {
            let snap = self
                .snaps()
                .into_iter()
                .find(|s| s.backup() == backup && s.has(part))
                .unwrap_or_else(|| panic!("{backup} has no {part}"));
            restic_run(
                &self.tool,
                &self.repo,
                None,
                &["restore", &snap.id, "--target", target.to_str().unwrap()],
            );
        }
        let family = self.cli.family_folder();
        for dir in [
            format!("meta/{family}/assets"),
            format!("meta/{family}/journal"),
            format!("originals/{family}/.staging"),
        ] {
            fs::create_dir_all(target.join(dir)).unwrap();
        }
        let verify = self
            .cli
            .run(&["--data", target.to_str().unwrap(), "verify", "--full", "--json"]);
        assert_eq!(verify.code, 0, "{}\n{}", verify.stdout, verify.stderr);
    }
}

#[test]
fn a_first_backup_is_complete_and_status_says_so() {
    let Some(s) = Set::new(None) else { return };
    let before = s.cli.run(&["backup", "status"]).ok();
    assert!(before.stdout.contains("no backup has been made yet"), "{}", before.stdout);
    let report = s.push();
    no_nulls(&report);
    assert_eq!(report["problems"], serde_json::json!([]));
    assert!(report["backup_id"].as_str().unwrap().len() == 26);
    let status = s.cli.run(&["backup", "status", "--json"]).ok().json();
    no_nulls(&status);
    assert_eq!(status["configured"], true);
    assert_eq!(status["newest"]["backup_id"], report["backup_id"]);
    assert_eq!(status["newest"]["complete"], true);
    let human = s.cli.run(&["backup", "push"]).ok();
    assert!(human.stdout.contains("is complete"), "{}", human.stdout);
    s.restored_and_verified(report["backup_id"].as_str().unwrap());
}

#[test]
fn a_removed_and_a_damaged_original_give_exit_1_name_them_and_keep_the_last_complete_backup() {
    let Some(s) = Set::new(None) else { return };
    let first = s.push();
    let first = first["backup_id"].as_str().unwrap().to_owned();
    let originals = s.originals();
    let (gone, short) = (originals[0].clone(), originals[1].clone());
    let (gone_bytes, short_bytes) = (fs::read(&gone).unwrap(), fs::read(&short).unwrap());
    fs::remove_file(&gone).unwrap();
    fs::write(&short, &short_bytes[..short_bytes.len() / 2]).unwrap();

    let run = s.cli.run(&["backup", "push"]);
    assert_eq!(run.code, 1, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("INCOMPLETE"), "{}", run.stdout);
    assert!(
        run.stdout.contains("MISSING") && run.stdout.contains("DAMAGED"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("family"), "{}", run.stdout);
    let json = s.cli.run(&["backup", "push", "--json"]);
    assert_eq!(json.code, 1);
    let report = json.json();
    no_nulls(&report);
    assert_eq!(report["complete"], false);
    let problems = report["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 2, "{report:#}");
    let wrong: BTreeSet<&str> = problems.iter().map(|p| p["wrong"].as_str().unwrap()).collect();
    assert_eq!(wrong, BTreeSet::from(["missing", "damaged"]), "{report:#}");
    for problem in problems {
        assert!(problem["asset_id"].is_string(), "{problem:#}");
        assert_eq!(problem["library"], "family", "{problem:#}");
        assert!(!problem["file"].as_str().unwrap().is_empty(), "{problem:#}");
    }
    let status = s.cli.run(&["backup", "status"]).ok();
    assert!(status.stdout.contains("INCOMPLETE"), "{}", status.stdout);

    let snaps = s.snaps();
    assert_eq!(complete_backups(&snaps), BTreeSet::from([first.clone()]));
    s.restored_and_verified(&first);

    fs::create_dir_all(gone.parent().unwrap()).unwrap();
    fs::write(&gone, gone_bytes).unwrap();
    fs::write(&short, short_bytes).unwrap();
    let after = s.push();
    assert_eq!(after["complete"], true);
}

#[test]
fn a_push_killed_at_any_of_the_three_points_leaves_the_earlier_backups_whole_and_the_next_push_succeeds() {
    let Some(s) = Set::new(None) else { return };
    let first = s.push()["backup_id"].as_str().unwrap().to_owned();
    let mut made = BTreeSet::from([first.clone()]);
    let mut killed_before = BTreeSet::new();
    for point in ["backup.cut_taken", "backup.files_pushed", "backup.cut_pushed"] {
        // Something this push would add.
        s.cli.write(&format!("{point}.jpg"), &jpeg_with(point));
        s.cli.import().ok();
        // Only the last point has a cut to speak of: make that backup an incomplete one.
        let victim = s.originals()[0].clone();
        let bytes = fs::read(&victim).unwrap();
        if point == "backup.cut_pushed" {
            fs::remove_file(&victim).unwrap();
        }

        let crashed = s.cli.crash(point, &["backup", "push"]);
        assert_eq!(crashed.code, EXIT_FAILPOINT, "{point}: {}", crashed.stderr);

        let snaps = s.snaps();
        assert_eq!(complete_backups(&snaps), made, "{point}");
        let killed: BTreeSet<String> = snaps
            .iter()
            .map(Snap::backup)
            .filter(|b| !made.contains(b) && !killed_before.contains(b))
            .collect();
        // Killed before anything was pushed, nothing of that backup is in the folder.
        assert_eq!(killed.len(), usize::from(point != "backup.cut_taken"), "{point}: {killed:?}");
        let has_cut = snaps.iter().any(|s| s.has("part=cut") && killed.contains(&s.backup()));
        assert_eq!(has_cut, point == "backup.cut_pushed", "{point}");
        killed_before.extend(killed);
        if point == "backup.cut_pushed" {
            s.restored_and_verified(&first);
            fs::create_dir_all(victim.parent().unwrap()).unwrap();
            fs::write(&victim, bytes).unwrap();
        }

        // It builds on what the killed one left, so each is restored.
        let next = s.push()["backup_id"].as_str().unwrap().to_owned();
        made.insert(next.clone());
        assert_eq!(complete_backups(&s.snaps()), made, "{point}");
        s.restored_and_verified(&next);
    }
}

fn jpeg_with(text: &str) -> Vec<u8> {
    use fotela_media::testkit::{JpegSpec, jpeg};
    jpeg(&JpegSpec {
        date_time_original: Some("2021:03:04 05:06:07"),
        payload: text.as_bytes(),
        ..Default::default()
    })
}

#[test]
fn an_empty_folder_where_the_repository_was_gives_exit_2_and_stays_empty() {
    let Some(s) = Set::new(None) else { return };
    s.push();
    fs::remove_dir_all(&s.repo).unwrap();
    fs::create_dir(&s.repo).unwrap();
    let run = s.cli.run(&["backup", "push"]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    // As the file system spells it: on Windows the temp folder's name may come in other letter case.
    let repo = fs::canonicalize(&s.repo).unwrap();
    assert!(run.stderr.contains(repo.to_str().unwrap()), "{}", run.stderr);
    assert_eq!(fs::read_dir(&s.repo).unwrap().count(), 0);
}

#[test]
fn the_backup_of_another_data_directory_is_refused_and_its_files_stay_as_they_were() {
    let Some(a) = Set::new(None) else { return };
    a.push();
    let before = folder_snapshot_files(&a.repo);
    let b = Cli::new();
    let run = b.run(&["backup", "set", a.repo.to_str().unwrap()]);
    assert_eq!(run.code, 2, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stderr.contains("not of this data directory"), "{}", run.stderr);
    assert!(!b.data().join("backup.json").exists());
    assert_eq!(folder_snapshot_files(&a.repo), before);
}

/// Names and bytes of the files below a folder (restic's lock folder changes its time on a read).
fn folder_snapshot_files(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                out.push((
                    path.strip_prefix(root).unwrap().to_string_lossy().into_owned(),
                    fs::read(&path).unwrap(),
                ));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn the_password_is_in_no_output_no_error_and_no_process_argument() {
    let Some(tool) = restic() else { return };
    let cli = Cli::new();
    cli.import().ok();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();

    // A restic that writes down what it is asked, and then is the real one.
    #[cfg(unix)]
    let wrapper = {
        use std::os::unix::fs::PermissionsExt;
        let folder = cli.dir.path().join("wrapper");
        fs::create_dir(&folder).unwrap();
        let log = cli.dir.path().join("restic-arguments");
        let script = folder.join("restic");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\nexec '{}' \"$@\"\n",
                log.display(),
                tool.join("restic").display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        (folder, log)
    };
    #[cfg(unix)]
    let through = |args: &[&str], input: &str| {
        use std::io::Write;
        let mut child = Command::new(env!("CARGO_BIN_EXE_fotela"))
            .args(args)
            .env("FOTELA_DATA", cli.data())
            .env("FOTELA_DEBUG_TUNING", "durable=0")
            .env("FOTELA_BACKUP_TOOL_DIR", &wrapper.0)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        let out = child.wait_with_output().unwrap();
        (
            out.status.code().unwrap(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    #[cfg(not(unix))]
    let through = |args: &[&str], input: &str| {
        let run = cli.run_with_input(args, input);
        (run.code, format!("{}{}", run.stdout, run.stderr))
    };

    let mut said = String::new();
    for (args, input) in [
        (
            vec!["backup", "set", repo.to_str().unwrap(), "--password-stdin"],
            format!("{PASSWORD}\n"),
        ),
        (vec!["backup", "status"], String::new()),
        (vec!["backup", "status", "--json"], String::new()),
        (vec!["backup", "push"], String::new()),
        (vec!["backup", "push", "--json"], String::new()),
    ] {
        let (code, out) = through(&args, &input);
        assert_eq!(code, 0, "{args:?}: {out}");
        said.push_str(&out);
    }
    // A wrong password, in the folder's own repository, is no reason to say either.
    let other = cli.dir.path().join("other");
    fs::create_dir(&other).unwrap();
    restic_run(&tool, &other, Some(PASSWORD), &["init"]);
    let (code, out) = through(
        &["backup", "set", other.to_str().unwrap(), "--password-stdin"],
        "not the password at all\n",
    );
    assert_eq!(code, 2, "{out}");
    assert!(!out.contains("not the password at all"), "{out}");
    said.push_str(&out);
    assert!(!said.contains(PASSWORD), "{said}");

    let document = fs::read_to_string(cli.data().join("backup.json")).unwrap();
    assert!(document.contains(PASSWORD));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(cli.data().join("backup.json")).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let arguments = fs::read_to_string(&wrapper.1).unwrap();
        assert!(arguments.lines().count() > 10, "restic was asked nothing: {arguments}");
        assert!(!arguments.contains(PASSWORD) && !arguments.contains("not the password at all"));
    }
    // It is no part of a backup.
    let snaps = snapshots(&tool, &repo, Some(PASSWORD));
    for snap in snaps {
        let out = restic_run(&tool, &repo, Some(PASSWORD), &["ls", "--recursive", &snap.id]);
        assert!(!String::from_utf8_lossy(&out.stdout).contains("backup.json"));
    }
}

#[test]
fn unsetting_removes_the_document_and_leaves_the_backup() {
    let Some(s) = Set::new(None) else { return };
    s.push();
    let before = folder_snapshot_files(&s.repo);
    assert!(s.cli.data().join("backup.json").exists());
    let run = s.cli.run(&["backup", "unset"]).ok();
    assert!(run.stdout.contains("stays"), "{}", run.stdout);
    assert!(!s.cli.data().join("backup.json").exists());
    assert_eq!(folder_snapshot_files(&s.repo), before);
    let status = s.cli.run(&["backup", "status", "--json"]).ok().json();
    assert_eq!(status, serde_json::json!({"configured": false}));
    let push = s.cli.run(&["backup", "push"]);
    assert_eq!(push.code, 2, "{}", push.stderr);
    // Setting the same folder up again finds its own backup there.
    s.cli.run(&["backup", "set", s.repo.to_str().unwrap()]).ok();
    s.push();
}

// ---- no restic needed -------------------------------------------------------

#[test]
fn every_rule_for_the_folder_is_refused_with_its_reason_and_nothing_is_made() {
    let cli = Cli::new();
    let at = |name: &str| cli.dir.path().join(name);
    let set = |dir: &Path| cli.run(&["backup", "set", dir.to_str().unwrap()]);
    fs::create_dir(at("busy")).unwrap();
    fs::write(at("busy/holiday.jpg"), b"x").unwrap();
    fs::write(at("file"), b"x").unwrap();
    fs::create_dir(cli.data().join("inside")).unwrap();
    for (dir, reason) in [
        (at("nowhere"), "not a folder"),
        (at("file"), "not a folder"),
        (at("busy"), "not empty"),
        (cli.data(), "data directory"),
        (cli.data().join("inside"), "data directory"),
        (cli.dir.path().to_path_buf(), "data directory"),
    ] {
        let run = set(&dir);
        assert_eq!(run.code, 2, "{}: {}{}", dir.display(), run.stdout, run.stderr);
        assert!(run.stderr.contains(reason), "{}: {}", dir.display(), run.stderr);
    }
    assert!(!at("nowhere").exists());
    assert!(!cli.data().join("backup.json").exists());

    let folder = at("phone");
    fs::create_dir(&folder).unwrap();
    cli.run(&["watch", "add", folder.to_str().unwrap(), "--library", "family"])
        .ok();
    let run = set(&folder);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("watched folder"), "{}", run.stderr);

    #[cfg(unix)]
    {
        let link = at("link-to-data");
        std::os::unix::fs::symlink(cli.data(), &link).unwrap();
        let run = set(&link);
        assert_eq!(run.code, 2, "{}", run.stderr);
        assert!(run.stderr.contains("data directory"), "{}", run.stderr);
        assert!(!cli.data().join("backup.json").exists());
    }
}

#[test]
fn a_build_without_restic_says_so_and_exits_2_without_touching_the_folder() {
    let cli = Cli::new();
    let nothing = cli.dir.path().join("no-tool");
    fs::create_dir(&nothing).unwrap();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let env = [("FOTELA_BACKUP_TOOL_DIR", nothing.as_os_str())];
    let run = cli.run_with(&["backup", "set", repo.to_str().unwrap()], &env);
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(run.stderr.contains("this build came without restic"), "{}", run.stderr);
    assert_eq!(fs::read_dir(&repo).unwrap().count(), 0);
    assert!(!cli.data().join("backup.json").exists());
}

#[test]
fn a_password_that_is_too_short_or_missing_is_refused_without_being_shown() {
    let cli = Cli::new();
    let repo = cli.dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    for input in ["short\n", "\n", ""] {
        let run = cli.run_with_input(&["backup", "set", repo.to_str().unwrap(), "--password-stdin"], input);
        assert_eq!(run.code, 2, "{input:?}: {}", run.stderr);
        if !input.trim().is_empty() {
            assert!(!run.stderr.contains(input.trim()), "{}", run.stderr);
        }
    }
    assert_eq!(fs::read_dir(&repo).unwrap().count(), 0);
    assert!(!cli.data().join("backup.json").exists());
}

#[test]
fn a_push_with_nothing_set_up_exits_2_and_status_says_there_is_none() {
    let cli = Cli::new();
    let run = cli.run(&["backup", "push"]);
    assert_eq!(run.code, 2, "{}", run.stderr);
    assert!(run.stderr.contains("fotela backup set"), "{}", run.stderr);
    let status = cli.run(&["backup", "status"]).ok();
    assert!(status.stdout.contains("no backup is set up"), "{}", status.stdout);
}

#[test]
fn a_backup_command_while_a_server_runs_exits_2_as_every_other_command_does() {
    let cli = Cli::new();
    let server = Server::start(&cli);
    for args in [["backup", "push"], ["backup", "unset"]] {
        let run = cli.run(&args);
        assert_eq!(run.code, 2, "{args:?}: {}{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("in use"), "{}", run.stderr);
    }
    drop(server);
}
