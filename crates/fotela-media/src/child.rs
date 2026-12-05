//! Running a helper program that takes its input on stdin and answers on
//! stdout, under a time limit. Used by the RAW and face helpers.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// A helper that ran to its end.
pub(crate) struct Exited {
    pub status: ExitStatus,
    /// At most the `limit` given to [`run`].
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Exited {
    /// The last line the helper wrote on stderr that is not blank.
    pub fn last_complaint(&self) -> String {
        let said = String::from_utf8_lossy(&self.stderr);
        said.lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_owned()
    }
}

pub(crate) enum Failure {
    /// The program could not be started (not there, not executable).
    NotStarted(std::io::Error),
    /// It could not be waited for.
    Lost(String),
    /// It was killed after the time limit.
    GaveUp,
}

/// Runs `program` with `args`, writes `input` to its stdin, and reads at most
/// `limit` bytes of its stdout; one still writing past that is killed, since
/// nobody would read the rest. Killed when it has not exited after `timeout`.
pub(crate) fn run(program: &Path, args: &[OsString], input: Vec<u8>, timeout: Duration, limit: u64) -> Result<Exited, Failure> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(Failure::NotStarted)?;
    let stdin = child.stdin.take();
    let stderr = child.stderr.take();
    let stdout = child.stdout.take();
    let child = Arc::new(Mutex::new(child));
    let killed = Arc::new(AtomicBool::new(false));

    // A write error (the helper exited early) is not what decides the
    // outcome: the exit status and the output are.
    let writer = std::thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(&input);
        }
    });
    // Read as it comes, so that a chatty helper cannot block on a full pipe.
    let complaints = std::thread::spawn(move || {
        let mut said = Vec::new();
        if let Some(mut stderr) = stderr {
            let _ = stderr.read_to_end(&mut said);
        }
        said
    });
    let (stop, stopped) = mpsc::channel::<()>();
    let watchdog = {
        let child = Arc::clone(&child);
        let killed = Arc::clone(&killed);
        std::thread::spawn(move || {
            if let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(timeout)
                && let Ok(mut child) = child.lock()
                // One that has already finished is not "given up on",
                // however close to the limit it came.
                && matches!(child.try_wait(), Ok(None))
            {
                killed.store(true, Ordering::SeqCst);
                let _ = child.kill();
            }
        })
    };

    let mut output = Vec::new();
    if let Some(stdout) = stdout {
        let _ = stdout.take(limit).read_to_end(&mut output);
    }
    if output.len() as u64 >= limit {
        // Nobody reads the rest, so a helper that is still writing would
        // never exit.
        if let Ok(mut child) = child.lock() {
            let _ = child.kill();
        }
    }

    // Wait for the exit with the watchdog still running: a helper that
    // closed its output but neither exits nor reads its input would
    // otherwise block the writer thread for ever. Polling (not `wait()`
    // under the lock) leaves the lock free for the watchdog's kill; the
    // pipes are all being drained, so the helper cannot be stuck on them.
    let status = loop {
        let polled = child
            .lock()
            .map_err(|_| Failure::Lost("internal error".into()))?
            .try_wait()
            .map_err(|e| Failure::Lost(e.to_string()))?;
        match polled {
            Some(status) => break status,
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    };
    drop(stop);
    let _ = watchdog.join();
    let _ = writer.join();
    let said = complaints.join().unwrap_or_default();

    if killed.load(Ordering::SeqCst) {
        return Err(Failure::GaveUp);
    }
    Ok(Exited {
        status,
        stdout: output,
        stderr: said,
    })
}
