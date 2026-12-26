//! The restic runner against the real restic (when there is one) and against
//! stand-in programs.

use fotela_store::backup::{BackupTool, Progress, Push, RESTIC_VERSION, Repo, ToolError};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The real restic, or `None` after saying `NOT TESTED`. With
/// `FOTELA_TEST_BACKUP=works` a missing restic fails the test.
fn tool() -> Option<BackupTool> {
    let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
    let found = BackupTool::find(dir.as_deref());
    match &found {
        Some(t) => eprintln!("exercised {}", t.describe()),
        None => {
            eprintln!("no restic found: NOT TESTED");
            assert!(
                std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
                "FOTELA_TEST_BACKUP=works but no restic {RESTIC_VERSION} was found"
            );
        }
    }
    found
}

fn write(dir: &Path, name: &str, bytes: &[u8]) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

fn names(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn push(
    repo: &Repo,
    cwd: &Path,
    files: &[&str],
    tags: &[String],
    parent: Option<&str>,
) -> Result<fotela_store::backup::Pushed, ToolError> {
    let mut it = names(files).into_iter();
    let stop = AtomicBool::new(false);
    repo.push(Push {
        cwd,
        files: &mut it,
        tags,
        parent,
        progress: &|_| {},
        stop: &stop,
    })
}

fn is_send_sync_clone<T: Send + Sync + Clone>() {}

#[test]
fn a_repo_can_be_shared_between_threads() {
    is_send_sync_clone::<Repo>();
}

fn whole_round(password: Option<&str>) {
    let Some(tool) = tool() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(&src, "a.txt", b"alpha");
    write(&src, "sub/b.txt", &noise(5000, 1));
    let repo = Repo::new(tool, &tmp.path().join("repo"), password);
    let id = repo.init().unwrap();
    assert_eq!(id.len(), 64);
    assert_eq!(repo.id().unwrap(), id);
    assert!(repo.snapshots().unwrap().is_empty());

    let seen = std::sync::Mutex::new(Vec::<Progress>::new());
    let mut it = names(&["a.txt", "sub/b.txt"]).into_iter();
    let stop = AtomicBool::new(false);
    let first = repo
        .push(Push {
            cwd: &src,
            files: &mut it,
            tags: &["one".to_owned(), "two".to_owned()],
            parent: None,
            progress: &|p| seen.lock().unwrap().push(p),
            stop: &stop,
        })
        .unwrap();
    assert!(!first.unreadable);
    assert!(first.bytes_added > 0);
    let mut read = first.read.clone();
    read.sort();
    assert_eq!(read, names(&["a.txt", "sub/b.txt"]));
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .all(|p| p.files_done <= p.files_total || p.files_total == 0)
    );

    let list = repo.snapshots().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, first.snapshot);
    assert_eq!(list[0].tags, ["one", "two"]);

    assert_eq!(repo.check(false).unwrap(), Vec::<String>::new());
    assert_eq!(repo.check(true).unwrap(), Vec::<String>::new());

    let out = tmp.path().join("out");
    repo.restore(&first.snapshot, &out, &AtomicBool::new(false)).unwrap();
    repo.unlock().unwrap();
    repo.forget(&[first.snapshot]).unwrap();
    assert!(repo.snapshots().unwrap().is_empty());
}

#[test]
fn every_operation_works_on_a_repository_with_a_password() {
    whole_round(Some("correct horse"));
}

#[test]
fn every_operation_works_on_a_repository_without_a_password() {
    whole_round(None);
}

#[test]
fn a_second_push_with_a_parent_reads_exactly_the_new_files() {
    let Some(tool) = tool() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    for (i, n) in ["1", "2", "3", "4"].iter().enumerate() {
        write(&src, n, &noise(3000, i as u64 + 5));
    }
    let repo = Repo::new(tool, &tmp.path().join("repo"), Some("pw"));
    repo.init().unwrap();
    let first = push(&repo, &src, &["1", "2", "3", "4"], &[], None).unwrap();
    for (i, n) in ["5", "6", "7"].iter().enumerate() {
        write(&src, n, &noise(3000, i as u64 + 50));
    }
    let second = push(&repo, &src, &["1", "2", "3", "4", "5", "6", "7"], &[], Some(&first.snapshot)).unwrap();
    let mut read = second.read.clone();
    read.sort();
    assert_eq!(read, names(&["5", "6", "7"]));
}

#[test]
fn two_restores_into_one_folder_give_the_files_back_byte_for_byte() {
    let Some(tool) = tool() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let a = noise(70_000, 9);
    let b = noise(1234, 10);
    write(&src, "d/e/a.bin", &a);
    write(&src, "d/e/b.bin", &b);
    let repo = Repo::new(tool, &tmp.path().join("repo"), Some("pw"));
    repo.init().unwrap();
    let one = push(&repo, &src, &["d/e/a.bin", "d/e/b.bin"], &[], None).unwrap();
    let out = tmp.path().join("out");
    let stop = AtomicBool::new(false);
    repo.restore(&one.snapshot, &out, &stop).unwrap();
    repo.restore(&one.snapshot, &out, &stop).unwrap();
    // The whole relative path comes back, also when all files are in one folder.
    assert_eq!(std::fs::read(out.join("d/e/a.bin")).unwrap(), a);
    assert_eq!(std::fs::read(out.join("d/e/b.bin")).unwrap(), b);
}

#[test]
fn a_file_read_out_of_a_snapshot_has_the_bytes_it_was_pushed_with() {
    let Some(tool) = tool() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let files = [
        ("none", &b"no newline"[..]),
        ("windows", b"a\r\n\r\nb\r"),
        ("noise", &noise(5000, 3)),
    ];
    for (name, bytes) in files {
        write(&tmp.path().join("in"), name, bytes);
    }
    let repo = Repo::new(tool, &tmp.path().join("repo"), None);
    repo.init().unwrap();
    let names = files.map(|(name, _)| name);
    let pushed = push(&repo, &tmp.path().join("in"), &names, &[], None).unwrap();
    let id = pushed.snapshot;
    for (name, bytes) in files {
        assert_eq!(repo.read(&id, name, &AtomicBool::new(false)).unwrap(), bytes, "{name}");
    }
}

#[test]
fn a_wrong_password_and_a_missing_repository_are_their_own_errors() {
    let Some(tool) = tool() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("repo");
    assert!(matches!(
        Repo::new(tool.clone(), &dir, Some("pw")).snapshots(),
        Err(ToolError::NoRepository)
    ));
    Repo::new(tool.clone(), &dir, Some("pw")).init().unwrap();
    let wrong = Repo::new(tool.clone(), &dir, Some("not pw"));
    assert!(matches!(wrong.snapshots(), Err(ToolError::WrongPassword)));
    let none = Repo::new(tool, &dir, None);
    assert!(matches!(none.snapshots(), Err(ToolError::WrongPassword)));
}

#[test]
fn a_killed_push_is_stopped_and_the_next_push_works() {
    let Some(tool) = tool() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    for i in 0..4u64 {
        write(&src, &format!("f{i}"), &noise(4_000_000, i + 20));
    }
    let repo = Repo::new(tool, &tmp.path().join("repo"), Some("pw"));
    repo.init().unwrap();
    let stop = AtomicBool::new(false);
    // The flag is set as the list ends, long before restic can be done.
    let mut list = (0..4).map(|i| OsString::from(format!("f{i}"))).chain(std::iter::from_fn(|| {
        stop.store(true, Ordering::SeqCst);
        None
    }));
    let killed = repo.push(Push {
        cwd: &src,
        files: &mut list,
        tags: &[],
        parent: None,
        progress: &|_| {},
        stop: &stop,
    });
    assert!(matches!(killed, Err(ToolError::Stopped)), "{killed:?}");
    let again = push(&repo, &src, &["f0", "f1", "f2", "f3"], &[], None).unwrap();
    assert_eq!(again.read.len(), 4);
    assert_eq!(repo.snapshots().unwrap().len(), 1);
}

#[test]
fn check_reports_a_damaged_pack() {
    let Some(tool) = tool() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    write(&src, "x", &noise(50_000, 3));
    let dir = tmp.path().join("repo");
    let repo = Repo::new(tool, &dir, Some("pw"));
    repo.init().unwrap();
    push(&repo, &src, &["x"], &[], None).unwrap();
    let mut damaged = 0;
    for entry in walkdir::WalkDir::new(dir.join("data")).into_iter().flatten() {
        if entry.file_type().is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(entry.path(), std::fs::Permissions::from_mode(0o600)).unwrap();
            }
            #[cfg(not(unix))]
            {
                let mut permissions = std::fs::metadata(entry.path()).unwrap().permissions();
                #[allow(
                    clippy::permissions_set_readonly_false,
                    reason = "the lint is about Unix, where this would be world-writable"
                )]
                permissions.set_readonly(false);
                std::fs::set_permissions(entry.path(), permissions).unwrap();
            }
            let mut bytes = std::fs::read(entry.path()).unwrap();
            for b in bytes.iter_mut().take(200) {
                *b ^= 0xff;
            }
            std::fs::write(entry.path(), bytes).unwrap();
            damaged += 1;
        }
    }
    assert!(damaged > 0);
    let problems = repo.check(true).unwrap();
    assert!(!problems.is_empty());
    assert!(problems.iter().all(|p| !p.contains("message_type")), "{problems:?}");
}

#[cfg(unix)]
#[test]
fn a_repository_named_by_a_relative_path_is_the_same_one_for_every_operation() {
    let Some(tool) = tool() else { return };
    let tmp = tempfile::tempdir().unwrap();
    // Up to the root and down again: the folder the tests run in may be read-only.
    let here = std::fs::canonicalize(".").unwrap();
    let mut relative: PathBuf = here.components().skip(1).map(|_| "..").collect();
    let there = std::fs::canonicalize(tmp.path()).unwrap();
    relative.extend(there.components().skip(1));
    let relative = relative.join("repo");
    assert!(relative.is_relative());
    let src = tmp.path().join("src");
    write(&src, "a", b"a");
    let repo = Repo::new(tool, &relative, None);
    repo.init().unwrap();
    push(&repo, &src, &["a"], &[], None).unwrap();
    assert_eq!(repo.snapshots().unwrap().len(), 1);
}

#[cfg(unix)]
mod stand_in {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A `restic` that answers its version, and for anything else runs `body`.
    fn fake(dir: &Path, body: &str) -> BackupTool {
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = version ]; then echo '{{\"message_type\":\"version\",\"version\":\"{RESTIC_VERSION}\"}}'; exit 0; fi\n{body}\n"
        );
        let path = dir.join("restic");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A process another test is starting may still hold the file open for
        // writing for a moment, and Linux does not run such a file.
        (0..40)
            .find_map(|n| {
                std::thread::sleep(std::time::Duration::from_millis(n * 5));
                BackupTool::find(Some(dir))
            })
            .expect("the stand-in answers its version")
    }

    #[test]
    fn restic_is_not_found_when_it_reports_another_version() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("restic");
        std::fs::write(&path, "#!/bin/sh\necho '{\"version\":\"0.1.0\"}'\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(BackupTool::find(Some(tmp.path())).is_none());
        assert!(BackupTool::find(Some(&tmp.path().join("nowhere"))).is_none());
    }

    #[test]
    fn nothing_of_the_parent_environment_reaches_restic_and_the_password_is_not_an_argument() {
        // This test's name in the test program: its module path without the program's name.
        let name = format!(
            "{}::nothing_of_the_parent_environment_reaches_restic_and_the_password_is_not_an_argument",
            module_path!().split_once("::").expect("a module of the test program").1
        );
        if std::env::var_os("RESTIC_REPOSITORY").is_none() {
            // Again in a process of its own: setting variables here would race with the other tests.
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([name.as_str(), "--exact", "--nocapture"])
                .env("RESTIC_REPOSITORY", "nonsense-repo")
                .env("RESTIC_PASSWORD", "nonsense-password")
                .env("RESTIC_PASSWORD_FILE", "nonsense-file")
                .env("HOME", "/nonsense-home")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&status.stdout);
            assert!(status.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let dump = tmp.path().join("dump");
        let tool = fake(
            tmp.path(),
            &format!(
                "/usr/bin/env > '{0}.env'\nfor a in \"$@\"; do echo \"$a\"; done > '{0}.args'\nexit 1",
                dump.display()
            ),
        );
        let repo = Repo::new(tool, Path::new("/some/repo"), Some("the secret"));
        let err = repo.snapshots().unwrap_err();
        let env = std::fs::read_to_string(format!("{}.env", dump.display())).unwrap();
        assert!(!env.contains("nonsense"), "{env}");
        assert!(!env.contains("HOME="), "{env}");
        assert!(env.lines().any(|l| l == "RESTIC_PASSWORD=the secret"), "{env}");
        let args = std::fs::read_to_string(format!("{}.args", dump.display())).unwrap();
        assert!(!args.contains("the secret"));
        assert!(!args.contains("nonsense"));
        assert!(!format!("{err} {err:?} {repo:?}").contains("the secret"));
        // Without a password the variable is not there at all.
        let repo = Repo::new(repo_tool(&tmp), Path::new("/some/repo"), None);
        let _ = repo.snapshots();
        let env = std::fs::read_to_string(format!("{}.env", dump.display())).unwrap();
        assert!(!env.contains("RESTIC_PASSWORD"), "{env}");
        assert!(
            std::fs::read_to_string(format!("{}.args", dump.display()))
                .unwrap()
                .contains("--insecure-no-password")
        );
    }

    fn repo_tool(tmp: &tempfile::TempDir) -> BackupTool {
        BackupTool::find(Some(tmp.path())).unwrap()
    }

    #[test]
    fn restic_exit_codes_become_their_own_errors_and_never_carry_the_password() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = fake(
            tmp.path(),
            "case \"$RESTIC_PASSWORD\" in\n10*) echo gone >&2; exit 10;; 11*) echo \"held by $RESTIC_PASSWORD\" >&2; exit 11;; 12*) exit 12;; esac\nexit 7",
        );
        let with = |p: &str| Repo::new(tool.clone(), Path::new("/r"), Some(p));
        assert!(matches!(with("10").id(), Err(ToolError::NoRepository)));
        assert!(matches!(with("12").id(), Err(ToolError::WrongPassword)));
        match with("11 secret").id() {
            Err(ToolError::Locked(m)) => assert!(!m.contains("secret") && m.contains("held by"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(with("x").id(), Err(ToolError::Failed { .. })));
    }

    #[test]
    fn an_error_says_what_restic_said_and_not_its_json() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = fake(
            tmp.path(),
            "echo 'plain words' >&2\necho '{\"message_type\":\"exit_error\",\"code\":1,\"message\":\"Fatal: no room\"}' >&2\nexit 1",
        );
        let err = Repo::new(tool, Path::new("/r"), None).id().unwrap_err();
        assert_eq!(err.to_string(), "restic cat config: plain words; Fatal: no room");
    }

    #[test]
    fn a_silent_restic_is_killed_when_the_stop_flag_is_set() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = fake(tmp.path(), "exec sleep 60");
        let repo = Repo::new(tool, Path::new("/r"), None);
        let stop = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let result = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(300));
                stop.store(true, Ordering::SeqCst);
            });
            repo.restore("abc", &tmp.path().join("t"), &stop)
        });
        assert!(matches!(result, Err(ToolError::Stopped)), "{result:?}");
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn a_program_that_cannot_start_is_a_failure_that_names_restic() {
        let tmp = tempfile::tempdir().unwrap();
        let tool = fake(tmp.path(), "exit 0");
        let path = tmp.path().join("restic");
        std::fs::remove_file(&path).unwrap();
        let err = Repo::new(tool, Path::new("/r"), Some("hunter2")).id().unwrap_err();
        match err {
            ToolError::Failed { message, .. } => {
                assert!(message.contains("restic"));
                assert!(!message.contains("hunter2"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_listed_name_that_is_not_text_is_counted_as_read() {
        use std::os::unix::ffi::OsStringExt;
        let tmp = tempfile::tempdir().unwrap();
        let tool = fake(
            tmp.path(),
            "cat > /dev/null\necho '{\"message_type\":\"summary\",\"snapshot_id\":\"abc\",\"data_added\":5}'",
        );
        let repo = Repo::new(tool, Path::new("/r"), None);
        let odd = OsString::from_vec(vec![b'a', 0xff, b'b']);
        let mut it = vec![OsString::from("fine"), odd.clone()].into_iter();
        let stop = AtomicBool::new(false);
        let pushed = repo
            .push(Push {
                cwd: tmp.path(),
                files: &mut it,
                tags: &[],
                parent: None,
                progress: &|_| {},
                stop: &stop,
            })
            .unwrap();
        assert_eq!(pushed.read, vec![odd]);
        assert_eq!(pushed.snapshot, "abc");
    }
}
