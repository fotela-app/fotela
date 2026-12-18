//! A helper program kept running between requests: the supervision that the
//! face helper and the search helper share.
//!
//! The program is started on the first request and answers request after
//! request on its standard input and output: each request is written whole,
//! and its answer is one line. A program that crashes, stops answering within
//! the time limit or writes something that is not a whole line is ended; that
//! request fails, and the next one starts the program again. An answer
//! `{"error": ...}` is a refusal: the request fails and the program is kept.
//!
//! Every pipe is fed or read by a thread of its own, so that no pipe is ever
//! left full, and every wait has a time limit.

use serde::Deserialize;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How to start a helper and how long to wait for each answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperCommand {
    /// As people and error messages name it, for example `fotela-faces`.
    pub name: &'static str,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// For a helper that hangs, not for a slow request.
    pub timeout: Duration,
    /// A longer answer line is not read.
    pub max_answer: u64,
    /// Started in the idle priority class on Windows, where the helper cannot lower its own
    /// priority without unsafe code; elsewhere it lowers its own (`--low-priority`).
    pub idle: bool,
}

/// `command` started in the idle priority class (Windows only; elsewhere nothing).
pub fn idle_class(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// `IDLE_PRIORITY_CLASS` (winbase.h).
        const IDLE_PRIORITY_CLASS: u32 = 0x0000_0040;
        command.creation_flags(IDLE_PRIORITY_CLASS);
    }
    command
}

/// A helper process kept running between requests, started when the first
/// one comes. Requests are answered one at a time, in order.
pub struct HelperSession {
    command: HelperCommand,
    running: Option<Running>,
}

impl std::fmt::Debug for HelperSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HelperSession")
            .field("command", &self.command)
            .field("running", &self.running.is_some())
            .finish()
    }
}

/// Ends a running helper, or a remote helper's connection, from another thread while its
/// session waits for an answer: the request in flight fails.
#[derive(Debug)]
pub(crate) enum Stopper {
    Process(Arc<Mutex<Child>>),
    Connection(std::net::TcpStream),
}

impl Stopper {
    pub(crate) fn stop(&self) {
        match self {
            Stopper::Process(child) => {
                let _ = child.lock().unwrap_or_else(std::sync::PoisonError::into_inner).kill();
            }
            Stopper::Connection(tcp) => {
                let _ = tcp.shutdown(std::net::Shutdown::Both);
            }
        }
    }
}

/// A started helper and the threads that feed and read it.
struct Running {
    /// Shared with a [`Stopper`].
    child: Arc<Mutex<Child>>,
    /// Whole requests, written by a thread of their own.
    requests: mpsc::Sender<Vec<u8>>,
    /// Answer lines as they come, or why no more will.
    answers: mpsc::Receiver<Result<Vec<u8>, String>>,
    /// The last line written on stderr that was not blank.
    complaint: Arc<Mutex<String>>,
    /// Disconnected once stderr has been read to its end.
    complained: mpsc::Receiver<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        // An idle helper is ended, not asked: it holds nothing to save.
        let mut child = self.child.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl HelperSession {
    pub fn new(command: HelperCommand) -> HelperSession {
        HelperSession { command, running: None }
    }

    pub fn command(&self) -> &HelperCommand {
        &self.command
    }

    /// Whether the helper is running.
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Ends the helper, to give its memory back; the next request starts it
    /// again.
    pub fn end(&mut self) {
        self.running = None;
    }

    /// Starts the helper when it is not running.
    pub(crate) fn start(&mut self) -> Result<(), String> {
        if self.running.is_none() {
            self.running = Some(self.spawn()?);
        }
        Ok(())
    }

    /// What ends the running helper from another thread.
    pub(crate) fn stopper(&self) -> Option<Stopper> {
        self.running.as_ref().map(|r| Stopper::Process(Arc::clone(&r.child)))
    }

    /// Sends `request` and returns the answer line, its newline included. A
    /// helper that fails to answer is ended, so the next request starts
    /// another; one that answers `{"error": ...}` is kept.
    pub fn ask(&mut self, request: Vec<u8>) -> Result<Vec<u8>, String> {
        let name = self.command.name;
        self.start()?;
        let running = self.running.as_mut().expect("started above");
        let answered = match running.requests.send(request) {
            Ok(()) => running.answers.recv_timeout(self.command.timeout),
            Err(_) => Err(mpsc::RecvTimeoutError::Disconnected),
        };
        let line = match answered {
            Ok(Ok(line)) => line,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.running = None;
                return Err(format!(
                    "{name}: gave up: no answer after {} s",
                    self.command.timeout.as_secs()
                ));
            }
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                let mut gone = self.running.take().expect("running");
                return Err(gone.ended(name));
            }
        };
        refusal(name, line)
    }

    /// The next answer line to the request last sent, for a request answered with several (a
    /// download's progress lines and then its answer). Fails as [`HelperSession::ask`] does.
    pub fn next_answer(&mut self) -> Result<Vec<u8>, String> {
        let name = self.command.name;
        let running = self.running.as_mut().ok_or_else(|| format!("{name} is not running"))?;
        let line = match running.answers.recv_timeout(self.command.timeout) {
            Ok(Ok(line)) => line,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.running = None;
                return Err(format!(
                    "{name}: gave up: no answer after {} s",
                    self.command.timeout.as_secs()
                ));
            }
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                let mut gone = self.running.take().expect("running");
                return Err(gone.ended(name));
            }
        };
        refusal(name, line)
    }

    fn spawn(&self) -> Result<Running, String> {
        let name = self.command.name;
        let mut command = Command::new(&self.command.program);
        if self.command.idle {
            idle_class(&mut command);
        }
        let mut child = command
            .args(&self.command.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{name} cannot be started: {e}"))?;
        let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(stdin), Some(stdout), Some(stderr)) = (stdin, stdout, stderr) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{name} cannot be started: its pipes are missing"));
        };
        let (requests, to_write) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || feed(stdin, &to_write));
        let (answer, answers) = mpsc::channel();
        let max_answer = self.command.max_answer;
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                let read = (&mut reader).take(max_answer).read_until(b'\n', &mut line);
                let next = match read {
                    Ok(_) if line.last() == Some(&b'\n') => Ok(line),
                    Ok(0) => Err("it ended".to_owned()),
                    Ok(_) => Err("its answer was cut short or too long".to_owned()),
                    Err(e) => Err(e.to_string()),
                };
                let last = next.is_err();
                if answer.send(next).is_err() || last {
                    return;
                }
            }
        });
        let complaint = Arc::new(Mutex::new(String::new()));
        let said = Arc::clone(&complaint);
        let (complaining, complained) = mpsc::channel::<()>();
        // Read as it comes, so that a chatty helper cannot block on a full pipe.
        std::thread::spawn(move || {
            let _complaining = complaining;
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { return };
                if !line.trim().is_empty()
                    && let Ok(mut last) = said.lock()
                {
                    *last = line.trim().chars().take(1000).collect();
                }
            }
        });
        Ok(Running {
            child: Arc::new(Mutex::new(child)),
            requests,
            answers,
            complaint,
            complained,
        })
    }
}

/// The answer `line`, unless it is `{"error": ...}`: a refusal of the request.
pub(crate) fn refusal(name: &str, line: Vec<u8>) -> Result<Vec<u8>, String> {
    #[derive(Deserialize)]
    struct Refused {
        error: String,
    }
    match serde_json::from_slice::<Refused>(&line) {
        Ok(refused) => Err(format!("{name}: {}", refused.error)),
        Err(_) => Ok(line),
    }
}

/// Writes each request whole, until the helper stops reading or the session
/// lets go of it.
fn feed(mut stdin: ChildStdin, requests: &mpsc::Receiver<Vec<u8>>) {
    for request in requests {
        if stdin.write_all(&request).and_then(|()| stdin.flush()).is_err() {
            return;
        }
    }
}

impl Running {
    /// Why a helper that stopped answering did: its exit status and its last
    /// complaint. It is given a moment to exit, then ended.
    fn ended(&mut self, name: &str) -> String {
        let deadline = Instant::now() + Duration::from_millis(500);
        let status = loop {
            let exited = self
                .child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .try_wait();
            match exited {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                _ => break None,
            }
        };
        // Its last words may still be on their way through the pipe.
        let _ = self.complained.recv_timeout(Duration::from_millis(500));
        let said = self.complaint.lock().map(|s| s.clone()).unwrap_or_default();
        match status {
            Some(status) => format!("{name} failed ({status}): {said}"),
            None => format!("{name} stopped answering: {said}"),
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_helper_started_idle_runs_in_the_idle_priority_class() {
        let mut command = Command::new("ping");
        command.args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null());
        let mut child = idle_class(&mut command).spawn().unwrap();
        let asked = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("(Get-Process -Id {}).PriorityClass", child.id()),
            ])
            .output()
            .unwrap();
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(String::from_utf8_lossy(&asked.stdout).trim(), "Idle");
    }
}
