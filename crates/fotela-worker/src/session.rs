//! One household's process, and everything that comes of it.
//!
//! A photo is decoded in a process of its household alone, never in the front. It gets a cleared
//! environment, a scratch folder of its own for every temporary file, and a pipe for its jobs and its
//! results. When the session ends, everything it started ends before anybody else is served: on Linux
//! the front is the parent of every process whose own parent has gone, so that one a decoder left
//! behind is found, also when it made itself independent. When something cannot be ended or removed,
//! the whole worker stops: its container then takes the rest with it. A session whose front is gone,
//! however it went, ends itself and its decoders ([`end_with_the_front`]).

use fotela_job::{FromWorker, Job, MAX_LINE, MAX_RESULT, ToWorker};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// What a scratch folder's name begins with: nothing else in the folder is ever removed.
const PLACE: &str = "place-";
/// The original, in the scratch folder.
pub const ORIGINAL: &str = "original";
/// How long what a session left behind may take to end.
#[cfg(unix)]
const ENDS_WITHIN: Duration = Duration::from_secs(10);
/// What a session's process gets of the front's environment: where the decoders are, and what their
/// libraries and Windows need. Nothing else, so that no secret in it is within a photo's reach.
const KEPT: [&str; 8] = [
    "PATH",
    "LD_LIBRARY_PATH",
    "SystemRoot",
    "FOTELA_HEIF_DIR",
    "FOTELA_RAW_DIR",
    "FOTELA_FACES_DIR",
    "FOTELA_SEARCH_DIR",
    "LANG",
];

/// `value` as a session needs it, which runs in another folder: a decoders' folder as a whole path.
fn kept(name: &str, value: OsString) -> OsString {
    if !name.starts_with("FOTELA_") || value.is_empty() {
        return value;
    }
    std::path::absolute(&value).map_or(value, PathBuf::into_os_string)
}

/// The sessions' processes that are running.
static RUNNING: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

/// How often a session's process looks whether its front is still there.
const LOOKS: Duration = Duration::from_millis(100);

/// How a session's process is started, and where the scratch folders are.
#[derive(Clone)]
pub struct Program {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub scratch: PathBuf,
}

/// Makes the front the parent of what a session leaves behind (Linux). Before any session.
pub fn adopt() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    rustix::process::set_child_subreaper(Some(rustix::process::getpid()))
        .map_err(|e| format!("what a photo's decoder leaves behind could not be ended: {e}"))?;
    Ok(())
}

/// Takes `scratch` for this front alone, and removes the folders a killed one left in it. It is this
/// front's for as long as the file lives.
pub fn clear_scratch(scratch: &Path) -> Result<std::fs::File, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", scratch.display());
    std::fs::create_dir_all(scratch).map_err(failed)?;
    let lock = crate::identity::open_private(&scratch.join("scratch.lock")).map_err(failed)?;
    lock.try_lock()
        .map_err(|_| format!("another fotela-worker uses {}", scratch.display()))?;
    let mut left = Vec::new();
    for entry in std::fs::read_dir(scratch).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        if entry.file_name().to_string_lossy().starts_with(PLACE) {
            left.push(entry.path());
        }
    }
    if !left.is_empty() {
        // The sessions of a front killed just now end by themselves.
        std::thread::sleep(LOOKS * 5);
    }
    for folder in left {
        remove_folder(&folder).map_err(failed)?;
    }
    Ok(lock)
}

/// In a session's process: ends it and the decoders it runs once `front`, which started it, is gone.
/// A decoder that hangs would otherwise go on beside the next front's households. On Windows a session
/// only ends when it next reads its pipe.
pub fn end_with_the_front(front: u32) {
    #[cfg(unix)]
    std::thread::spawn(move || {
        use rustix::process::{Signal, getpgrp, getpid, getppid, kill_process_group};
        let front = i32::try_from(front).unwrap_or(0);
        while getppid().is_some_and(|parent| parent.as_raw_nonzero().get() == front) {
            std::thread::sleep(LOOKS);
        }
        // Its own group, as the front makes one for each session.
        if getpgrp() == getpid() {
            let _ = kill_process_group(getpgrp(), Signal::KILL);
        }
        std::process::exit(1);
    });
    #[cfg(not(unix))]
    let _ = front;
}

/// A folder that only this account can open.
#[cfg(unix)]
fn make_folder(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn make_folder(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir(path)
}

fn remove_folder(path: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::remove_dir_all(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            // On Windows a file is held a moment longer than its process.
            Err(_) if tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

/// What came from a session's process.
pub enum Answer {
    /// A message, and the bytes it announced.
    Said(FromWorker, Vec<u8>),
    /// It ended, or said something that is no message.
    Ended,
}

pub struct Session {
    child: Option<Child>,
    jobs: ChildStdin,
    pub answers: Receiver<Answer>,
    folder: PathBuf,
}

impl Session {
    pub fn start(program: &Program) -> Result<Session, String> {
        let folder = program.scratch.join(format!("{PLACE}{}", crate::identity::new_token()?));
        make_folder(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut command = Command::new(&program.program);
        command
            .args(&program.args)
            .env_clear()
            .envs(
                KEPT.iter()
                    .filter_map(|name| Some((name, kept(name, std::env::var_os(name)?)))),
            )
            .envs(["TMPDIR", "TMP", "TEMP", "HOME"].map(|name| (name, &folder)))
            .current_dir(&folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // What a decoder says of a photo can quote it.
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        // Known as running before anybody looks for what was left behind.
        let mut running = running();
        let started = command.spawn().inspect(|child| {
            running.insert(child.id());
        });
        drop(running);
        let mut child = started.map_err(|e| {
            let _ = std::fs::remove_dir(&folder);
            format!("a photo's process cannot be started: {e}")
        })?;
        let pipes = (child.stdin.take(), child.stdout.take());
        let (Some(jobs), Some(from)) = pipes else {
            end(child);
            return Err("a photo's process has no pipes".into());
        };
        // One result is kept while the last is being sent.
        let (said, answers) = sync_channel(1);
        std::thread::spawn(move || {
            let mut from = BufReader::new(from);
            loop {
                let answer = read_answer(&mut from).unwrap_or(Answer::Ended);
                let last = matches!(answer, Answer::Ended);
                if said.send(answer).is_err() || last {
                    return;
                }
            }
        });
        Ok(Session {
            child: Some(child),
            jobs,
            answers,
            folder,
        })
    }

    /// Where the next original is written.
    pub fn original(&self) -> Result<std::fs::File, String> {
        self.clear()?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(self.folder.join(ORIGINAL))
            .map_err(|e| format!("the photo cannot be written: {e}"))
    }

    /// Gives the process a job whose original is there.
    pub fn give(&mut self, job: &Job) -> Result<(), String> {
        let mut line = serde_json::to_vec(&ToWorker::Job(job.clone())).map_err(|e| e.to_string())?;
        line.push(b'\n');
        let given = self.jobs.write_all(&line).and_then(|()| self.jobs.flush());
        given.map_err(|_| "the photo's process has ended".into())
    }

    /// Removes the photo and every temporary file.
    pub fn clear(&self) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("the scratch folder cannot be cleared: {e}");
        for entry in std::fs::read_dir(&self.folder).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let removed = if entry.file_type().map_err(failed)?.is_dir() {
                std::fs::remove_dir_all(entry.path())
            } else {
                std::fs::remove_file(entry.path())
            };
            removed.map_err(failed)?;
        }
        Ok(())
    }

    #[cfg(all(test, unix))]
    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            end(child);
        }
        if let Err(e) = remove_folder(&self.folder) {
            stop(&format!("a scratch folder cannot be removed: {e}"));
        }
    }
}

/// Never serves another household beside something of the last one's.
fn stop(why: &str) -> ! {
    eprintln!("fotela-worker: {why}: stopped, so that nobody else is served beside it");
    std::process::exit(1);
}

/// While it is held, no session ends, and so nothing this process started itself is taken for left behind.
#[cfg(all(test, unix))]
pub fn hold() -> impl Sized {
    running()
}

fn running() -> std::sync::MutexGuard<'static, BTreeSet<u32>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends a session's process and everything it started.
fn end(mut child: Child) {
    // Held throughout, so that no session starts meanwhile and is taken for something left behind.
    let mut running = running();
    #[cfg(unix)]
    {
        use rustix::process::{Pid, Signal, kill_process_group};
        // Before it is waited for: until then its number is nobody else's.
        let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
    running.remove(&child.id());
    #[cfg(target_os = "linux")]
    let ended = end_left_behind(&running);
    // Its group is gone once every process in it has ended and been waited for, by the system here.
    #[cfg(all(unix, not(target_os = "linux")))]
    let ended = {
        let until = std::time::Instant::now() + ENDS_WITHIN;
        let group = rustix::process::Pid::from_child(&child);
        loop {
            // Another error means that what is left has ended and is still to be waited for.
            if rustix::process::test_kill_process_group(group) == Err(rustix::io::Errno::SRCH) {
                break true;
            }
            if std::time::Instant::now() > until {
                break false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    #[cfg(unix)]
    if !ended {
        stop("something a photo's decoder started does not end");
    }
}

/// Ends the front's children that are no session's process: what lost its own parent. When one ends,
/// its children become the front's, so this goes on until there is none.
#[cfg(target_os = "linux")]
fn end_left_behind(running: &BTreeSet<u32>) -> bool {
    use rustix::process::{Pid, Signal, WaitOptions, kill_process, waitpid};
    let until = std::time::Instant::now() + ENDS_WITHIN;
    loop {
        let Some(children) = children() else { return false };
        let left: Vec<Pid> = (children.into_iter())
            .filter(|pid| !running.contains(pid))
            .filter_map(|pid| Pid::from_raw(i32::try_from(pid).ok()?))
            .collect();
        if left.is_empty() {
            return true;
        }
        if std::time::Instant::now() > until {
            return false;
        }
        for pid in left {
            let _ = kill_process(pid, Signal::KILL);
            let _ = waitpid(Some(pid), WaitOptions::NOHANG);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The processes whose parent is this one, the ended ones not yet waited for among them.
#[cfg(target_os = "linux")]
fn children() -> Option<Vec<u32>> {
    let me = std::process::id();
    let mut children = Vec::new();
    for entry in std::fs::read_dir("/proc").ok()? {
        let Some(pid) = entry.ok()?.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        // `pid (name) state parent …`, and the name may hold anything.
        let Ok(stat) = std::fs::read(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let after = stat.iter().rposition(|b| *b == b')')?;
        let parent = String::from_utf8_lossy(&stat[after + 1..]).split_whitespace().nth(1)?.parse();
        if parent == Ok(me) {
            children.push(pid);
        }
    }
    Some(children)
}

/// The next message of a session's process. It is not trusted: a photo may have taken it over.
fn read_answer(from: &mut impl BufRead) -> Option<Answer> {
    let line = read_line(from, MAX_LINE)?;
    let said: FromWorker = serde_json::from_slice(&line).ok()?;
    let mut body = Vec::new();
    if let FromWorker::Made { bytes, .. } = &said {
        if *bytes > MAX_RESULT {
            return None;
        }
        from.take(*bytes).read_to_end(&mut body).ok()?;
        if body.len() as u64 != *bytes {
            return None;
        }
    }
    Some(Answer::Said(said, body))
}

/// One line of at most `max` bytes, its newline included.
pub fn read_line(from: &mut impl BufRead, max: usize) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    from.take(max as u64).read_until(b'\n', &mut line).ok()?;
    (line.last() == Some(&b'\n')).then_some(line)
}

/// Runs a process as a session's until it ends, and gives the one line it writes.
pub fn ask_once(program: &Program, within: Duration) -> Result<Vec<u8>, String> {
    let folder = program.scratch.join(format!("{PLACE}{}", crate::identity::new_token()?));
    std::fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut command = Command::new(&program.program);
    command
        .args(&program.args)
        .envs(["TMPDIR", "TMP", "TEMP"].map(|name| (name, &folder)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("this program cannot be run again: {e}"))?;
    let (said, line) = sync_channel(1);
    if let Some(from) = child.stdout.take() {
        std::thread::spawn(move || said.send(read_line(&mut BufReader::new(from), MAX_LINE)));
    }
    let line = line.recv_timeout(within).ok().flatten();
    end(child);
    let _ = remove_folder(&folder);
    line.ok_or_else(|| "what this computer can do could not be found out".into())
}

#[cfg(all(test, unix))]
#[path = "session/tests.rs"]
mod tests;
