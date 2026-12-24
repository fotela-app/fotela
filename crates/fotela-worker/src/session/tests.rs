use super::*;
use rustix::process::{Pid, test_kill_process};
use std::time::Instant;

fn program(scratch: &Path, script: &str, file: &Path) -> Program {
    Program {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into(), file.into()],
        scratch: scratch.to_path_buf(),
    }
}

/// The lines a stand-in wrote to `file`, once there are `n`.
fn lines(file: &Path, n: usize) -> Vec<String> {
    let began = Instant::now();
    loop {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        if text.lines().count() >= n {
            return text.lines().map(str::to_owned).collect();
        }
        assert!(began.elapsed() < Duration::from_secs(20), "{text}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn alive(pid: &str) -> bool {
    test_kill_process(Pid::from_raw(pid.trim().parse().unwrap()).unwrap()).is_ok()
}

#[test]
fn nothing_a_session_started_outlives_it() {
    adopt().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pids = dir.path().join("pids");
    // A process of its own in the background, as a decoder's own helper; and, where it can be found
    // again (Linux), one that made itself independent: another session, its parent gone.
    let detached =
        "setsid sh -c 'echo $$ >> \"$0\"; sleep 300 & echo $! >> \"$0\"; exec sleep 300' \"$0\" </dev/null >/dev/null 2>&1 &";
    let script = format!(
        "echo $$ >> \"$0\"; sleep 300 & echo $! >> \"$0\"; {}\nread -r line; exec sleep 300",
        if cfg!(target_os = "linux") { detached } else { "" }
    );
    let session = Session::start(&program(dir.path(), &script, &pids)).unwrap();
    let pids = lines(&pids, if cfg!(target_os = "linux") { 4 } else { 2 });
    assert!(pids.iter().all(|p| alive(p)), "{pids:?}");
    let folder = session.folder().to_path_buf();
    std::fs::write(folder.join("left.jpg"), "a photo").unwrap();
    // Another household's session goes on.
    let other_pid = dir.path().join("other");
    let other = Session::start(&program(dir.path(), "echo $$ > \"$0\"; exec sleep 300", &other_pid)).unwrap();
    let other_pid = lines(&other_pid, 1);
    drop(session);
    for pid in &pids {
        assert!(!alive(pid), "{pid} of {pids:?}");
    }
    assert!(!folder.exists());
    assert!(alive(&other_pid[0]));
    drop(other);
    assert!(!alive(&other_pid[0]));
}

#[test]
fn a_session_gets_a_folder_of_its_own_and_nothing_of_the_fronts_environment() {
    let dir = tempfile::tempdir().unwrap();
    let said = dir.path().join("said");
    let session = Session::start(&program(
        dir.path(),
        "env > \"$0.new\"; mv \"$0.new\" \"$0\"; read -r line",
        &said,
    ))
    .unwrap();
    let env = lines(&said, 5);
    // The tests' own environment has these.
    assert!(std::env::vars_os().any(|(name, _)| name.to_string_lossy().starts_with("CARGO")));
    // What the shell itself adds.
    let own = ["PWD", "SHLVL", "_", "OLDPWD", "TMPDIR", "TMP", "TEMP", "HOME"];
    for line in &env {
        let name = line.split('=').next().unwrap();
        assert!(own.contains(&name) || KEPT.contains(&name), "{line}");
    }
    let folder = session.folder().canonicalize().unwrap();
    let temporary = env.iter().find_map(|l| l.strip_prefix("TMPDIR=")).unwrap();
    assert_eq!(Path::new(temporary).canonicalize().unwrap(), folder);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(folder.metadata().unwrap().permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_decoders_folder_given_from_the_fronts_folder_is_found_from_a_sessions() {
    let here = std::env::current_dir().unwrap();
    assert_eq!(kept("FOTELA_RAW_DIR", "target/release".into()), here.join("target/release"));
    assert_eq!(kept("FOTELA_RAW_DIR", "/opt/fotela".into()), "/opt/fotela");
    assert_eq!(kept("FOTELA_RAW_DIR", "".into()), "");
    assert_eq!(kept("LANG", "C".into()), "C");
}

#[test]
fn a_front_removes_what_a_killed_one_left_and_nothing_else_and_shares_its_folder_with_no_other() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("place-0011/deep")).unwrap();
    std::fs::write(dir.path().join("place-0011/deep/original"), "a photo").unwrap();
    std::fs::write(dir.path().join("holiday.jpg"), "somebody's").unwrap();
    let mine = clear_scratch(dir.path()).unwrap();
    assert!(!dir.path().join("place-0011").exists());
    assert!(dir.path().join("holiday.jpg").exists());
    assert!(clear_scratch(dir.path()).is_err(), "another one is running");
    drop(mine);
    clear_scratch(dir.path()).unwrap();
}

#[test]
fn a_process_that_writes_no_message_or_too_much_has_ended() {
    let read = |bytes: &[u8]| read_answer(&mut BufReader::new(bytes));
    assert!(matches!(
        read(b"{\"message\":\"done\"}\n"),
        Some(Answer::Said(FromWorker::Done { .. }, _))
    ));
    let made =
        |n: u64| format!("{{\"message\":\"made\",\"result\":{{\"kind\":\"faces\",\"version\":\"v\"}},\"bytes\":{n}}}\nabc");
    assert!(matches!(read(made(3).as_bytes()), Some(Answer::Said(_, body)) if body == b"abc"));
    assert!(read(made(4).as_bytes()).is_none(), "cut short");
    assert!(read(made(MAX_RESULT + 1).as_bytes()).is_none());
    assert!(read(b"marked words\n").is_none());
    assert!(read(&vec![b' '; MAX_LINE + 1]).is_none());
}
