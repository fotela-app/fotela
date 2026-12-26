//! Running restic: finding it, and each operation a backup needs.
//!
//! Every run starts from an empty environment and gets back only what it
//! needs, so nothing of the user's `RESTIC_*` variables or `HOME` reaches it.
//! The password goes in `RESTIC_PASSWORD`, never on a command line.

use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The only version fotela runs.
pub const RESTIC_VERSION: &str = "0.20.0";
/// The folder a release keeps restic in, next to the executable.
const BUNDLE_DIR: &str = "fotela-backup";
/// How much of what restic said on standard error goes into an error.
const STDERR_KEEP: usize = 4096;
/// For a restic that hangs when asked its version.
const VERSION_TIMEOUT: Duration = Duration::from_secs(20);
/// How often a run looks at the stop flag.
const WATCH_EVERY: Duration = Duration::from_millis(20);

#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("there is no backup repository there")]
    NoRepository,
    #[error("the backup password is wrong")]
    WrongPassword,
    #[error("the backup repository is in use: {0}")]
    Locked(String),
    #[error("stopped")]
    Stopped,
    #[error("restic {what}: {message}")]
    Failed { what: &'static str, message: String },
}

fn failed(what: &'static str, message: impl Into<String>) -> ToolError {
    ToolError::Failed {
        what,
        message: message.into(),
    }
}

#[derive(Debug, Clone)]
pub struct BackupTool {
    program: PathBuf,
}

impl BackupTool {
    /// `dir` given: only `dir/restic[.exe]`; otherwise `fotela-backup/` beside
    /// the executable. `None` unless `restic version --json` reports
    /// [`RESTIC_VERSION`].
    pub fn find(dir: Option<&Path>) -> Option<BackupTool> {
        let folder = match dir {
            Some(dir) => dir.to_path_buf(),
            None => {
                // After symbolic links: on macOS a `fotela` linked onto PATH
                // reports the link, and restic is beside the real file.
                let exe = std::env::current_exe().ok()?;
                #[cfg(unix)]
                let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
                exe.parent()?.join(BUNDLE_DIR)
            }
        };
        let program = folder.join(format!("restic{}", std::env::consts::EXE_SUFFIX));
        if !program.is_file() {
            return None;
        }
        let tool = BackupTool { program };
        let repo = Repo::new(tool.clone(), Path::new(""), None);
        let stop = AtomicBool::new(false);
        let mut out = Vec::new();
        let ran = repo
            .run(
                "version",
                vec!["version".into(), "--json".into()],
                None,
                None,
                &mut |line| {
                    out.extend_from_slice(line);
                    out.push(b'\n');
                },
                &stop,
                Some(VERSION_TIMEOUT),
            )
            .ok()?;
        if ran.code != Some(0) {
            return None;
        }
        let said = String::from_utf8_lossy(&out);
        let version = said
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find_map(|v| v.get("version").and_then(Value::as_str).map(str::to_owned))?;
        (version == RESTIC_VERSION).then_some(tool)
    }

    /// `restic 0.20.0 (included)`.
    pub fn describe(&self) -> String {
        format!("restic {RESTIC_VERSION} (included)")
    }
}

#[derive(Clone)]
pub struct Repo {
    tool: BackupTool,
    dir: PathBuf,
    password: Option<String>,
    /// Read without taking restic's lock: nothing is written to the folder.
    look_only: bool,
}

impl std::fmt::Debug for Repo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Repo")
            .field("dir", &self.dir)
            .field("password", &if self.password.is_some() { "set" } else { "none" })
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub id: String,
    pub time: String,
    pub tags: Vec<String>,
    /// The snapshot it was compared with when it was made, so made before it
    /// whatever the clock said.
    pub parent: Option<String>,
    /// What restic noted when it made the snapshot; an older or foreign one may have none.
    pub summary: Option<Summary>,
}

/// The figures restic keeps with a snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// When restic began and ended, as it wrote the times.
    pub started: String,
    pub ended: String,
    /// Files in the snapshot, and their bytes, whether stored now or before.
    pub files: u64,
    pub bytes: u64,
    /// What it added to the repository, as stored (compressed).
    pub added: u64,
}

/// What [`Repo::restore_with`] is asked besides the snapshot and where to.
pub struct Restoring<'a> {
    /// Only these files, by their names in the snapshot; `None` for all.
    /// One that is not in the snapshot is no error: look for what came out.
    pub only: Option<&'a [String]>,
    /// Told the bytes; files are not counted.
    pub progress: &'a (dyn Fn(Progress) + Sync),
    pub stop: &'a AtomicBool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

pub struct Push<'a> {
    pub cwd: &'a Path,
    /// Relative to `cwd`, `/`-separated; bytes as the file system gives them on Unix.
    pub files: &'a mut dyn Iterator<Item = OsString>,
    pub tags: &'a [String],
    pub parent: Option<&'a str>,
    pub progress: &'a (dyn Fn(Progress) + Sync),
    pub stop: &'a AtomicBool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pushed {
    pub snapshot: String,
    pub bytes_added: u64,
    /// Relative paths restic called "new" or "modified" (not folders), and whether it could not read some (exit 3).
    pub read: Vec<OsString>,
    pub unreadable: bool,
}

/// What a finished child left.
struct Ran {
    code: Option<i32>,
    /// What standard error complained of, a line each, cut at [`STDERR_KEEP`].
    complaints: Vec<String>,
}

impl Ran {
    fn said(&self) -> String {
        match self.complaints.as_slice() {
            [] => match self.code {
                Some(code) => format!("exit code {code}"),
                None => "ended by a signal".to_owned(),
            },
            lines => lines.join("; "),
        }
    }
}

/// Sets a flag when dropped while armed (the caller went away mid-run).
struct Abandon<'a> {
    flag: &'a AtomicBool,
    armed: bool,
}

impl Drop for Abandon<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.flag.store(true, Ordering::SeqCst);
        }
    }
}

/// A name as the bytes restic reads: unchanged on Unix, UTF-8 on Windows.
#[cfg(unix)]
fn name_bytes(name: &OsStr) -> Result<&[u8], ToolError> {
    use std::os::unix::ffi::OsStrExt;
    Ok(name.as_bytes())
}

#[cfg(windows)]
fn name_bytes(name: &OsStr) -> Result<&[u8], ToolError> {
    name.to_str()
        .map(str::as_bytes)
        .ok_or_else(|| failed("backup", "a file name is not valid Unicode"))
}

fn is_text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok()
}

fn number(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// What a line of restic's output says went wrong: the message of an `error`
/// or `exit_error` line, or a line that is not JSON. `None` for anything else.
fn complaint(line: &[u8]) -> Option<String> {
    let text = match serde_json::from_slice::<Value>(line) {
        Ok(v) => {
            if !matches!(v.get("message_type").and_then(Value::as_str), Some("error" | "exit_error")) {
                return None;
            }
            v.pointer("/error/message")
                .or_else(|| v.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("an error without a message")
                .to_owned()
        }
        Err(_) => String::from_utf8_lossy(line).into_owned(),
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

impl Repo {
    pub fn new(tool: BackupTool, dir: &Path, password: Option<&str>) -> Repo {
        Repo {
            tool,
            // A push runs in a folder of its own.
            dir: std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf()),
            password: password.map(str::to_owned),
            look_only: false,
        }
    }

    /// The same repository, for reading only: restic is run with `--no-lock`,
    /// so a look writes nothing to the folder (restic otherwise creates a lock
    /// file, and its `locks/` folder when that is missing, even to list
    /// snapshots). Every command that changes the repository refuses it.
    pub fn look_only(mut self) -> Repo {
        self.look_only = true;
        self
    }

    fn base(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = vec!["--no-cache".into(), "--json".into(), "-r".into(), self.dir.clone().into()];
        if self.password.is_none() {
            args.push("--insecure-no-password".into());
        }
        if self.look_only {
            args.push("--no-lock".into());
        }
        args
    }

    /// Run restic once. Standard output goes line by line to `on_stdout` on a
    /// thread, standard error is drained on another; `files` (a push's list)
    /// is written to standard input as NUL-separated names. A watcher thread
    /// kills the child when `stop` is set, the time is up, or the caller is
    /// gone, so a silent child can be stopped too.
    #[allow(
        clippy::too_many_arguments,
        reason = "one private function that every restic command goes through"
    )]
    fn run(
        &self,
        what: &'static str,
        args: Vec<OsString>,
        cwd: Option<&Path>,
        files: Option<&mut dyn Iterator<Item = OsString>>,
        on_stdout: &mut (dyn FnMut(&[u8]) + Send),
        stop: &AtomicBool,
        limit: Option<Duration>,
    ) -> Result<Ran, ToolError> {
        let mut command = Command::new(&self.tool.program);
        command.env_clear();
        if let Some(password) = &self.password {
            command.env("RESTIC_PASSWORD", password);
        }
        for key in ["TMPDIR", "TEMP", "TMP"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        #[cfg(windows)]
        if let Some(value) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", value);
        }
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        command
            .args(args)
            .stdin(if files.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| failed("restic", format!("restic could not be started: {e}")))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = child.stderr.take().expect("stderr is piped");
        let child = Mutex::new(child);
        let status: Mutex<Option<ExitStatus>> = Mutex::new(None);
        let stopped = AtomicBool::new(false);
        let abandoned = AtomicBool::new(false);
        let mut bad: Option<ToolError> = None;
        let mut said = Vec::new();
        let started = Instant::now();

        std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut reader = BufReader::new(stdout);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match reader.read_until(b'\n', &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            while matches!(line.last(), Some(b'\n' | b'\r')) {
                                line.pop();
                            }
                            on_stdout(&line);
                        }
                    }
                }
            });
            let drain = scope.spawn(|| {
                let mut kept: Vec<String> = Vec::new();
                let mut room = STDERR_KEEP;
                let mut reader = BufReader::new(stderr);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match reader.read_until(b'\n', &mut line) {
                        Ok(0) | Err(_) => break,
                        // Read to the end whatever is kept: a full pipe would hold restic up.
                        Ok(_) => {
                            if let Some(text) = complaint(&line).filter(|t| t.len() <= room) {
                                room -= text.len();
                                kept.push(text);
                            }
                        }
                    }
                }
                kept
            });
            scope.spawn(|| {
                loop {
                    {
                        let mut child = child.lock().unwrap_or_else(|e| e.into_inner());
                        match child.try_wait() {
                            Ok(Some(s)) => {
                                *status.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
                                break;
                            }
                            Ok(None) => {
                                let timed_out = limit.is_some_and(|l| started.elapsed() > l);
                                if stop.load(Ordering::SeqCst) || abandoned.load(Ordering::SeqCst) || timed_out {
                                    stopped.store(true, Ordering::SeqCst);
                                    let _ = child.kill();
                                    let s = child.wait().ok();
                                    *status.lock().unwrap_or_else(|e| e.into_inner()) = s;
                                    break;
                                }
                            }
                            Err(_) => {
                                stopped.store(true, Ordering::SeqCst);
                                let _ = child.kill();
                                let _ = child.wait();
                                break;
                            }
                        }
                    }
                    std::thread::sleep(WATCH_EVERY);
                }
            });
            let mut guard = Abandon {
                flag: &abandoned,
                armed: true,
            };
            if let (Some(stdin), Some(files)) = (stdin, files) {
                let mut out = std::io::BufWriter::new(stdin);
                for name in files {
                    let bytes = match name_bytes(&name) {
                        Ok(bytes) if !bytes.contains(&0) => bytes,
                        Ok(_) => {
                            bad = Some(failed(what, "a file name has a NUL in it"));
                            break;
                        }
                        Err(e) => {
                            bad = Some(e);
                            break;
                        }
                    };
                    // A closed pipe means restic is gone; its exit code says why.
                    if out.write_all(bytes).and_then(|_| out.write_all(&[0])).is_err() {
                        break;
                    }
                }
                if bad.is_none() {
                    let _ = out.flush();
                }
                // Dropped here: standard input closes, restic sees the end of the list.
            }
            guard.armed = bad.is_some();
            drop(guard);
            said = drain.join().unwrap_or_default();
        });

        if let Some(e) = bad {
            return Err(e);
        }
        if stopped.load(Ordering::SeqCst) {
            return Err(ToolError::Stopped);
        }
        let code = status.into_inner().unwrap_or_else(|e| e.into_inner()).and_then(|s| s.code());
        Ok(Ran { code, complaints: said })
    }

    /// What to say of a run that did not end the way it should.
    fn error(&self, what: &'static str, ran: &Ran) -> ToolError {
        let message = ran.said();
        let message = match self.password.as_deref() {
            Some(p) if !p.is_empty() => message.replace(p, "***"),
            _ => message,
        };
        match ran.code {
            Some(10) => ToolError::NoRepository,
            Some(11) => ToolError::Locked(message),
            Some(12) => ToolError::WrongPassword,
            _ => failed(what, message),
        }
    }

    /// One command that must exit 0; its standard output.
    fn simple(&self, what: &'static str, command: Vec<OsString>, stop: &AtomicBool) -> Result<Vec<u8>, ToolError> {
        let mut args = self.base();
        args.extend(command);
        let mut out = Vec::new();
        let ran = self.run(
            what,
            args,
            None,
            None,
            &mut |line| {
                out.extend_from_slice(line);
                out.push(b'\n');
            },
            stop,
            None,
        )?;
        if ran.code == Some(0) {
            Ok(out)
        } else {
            Err(self.error(what, &ran))
        }
    }

    pub fn init(&self) -> Result<String, ToolError> {
        let stop = AtomicBool::new(false);
        self.simple("init", vec!["init".into()], &stop)?;
        self.id()
    }

    pub fn id(&self) -> Result<String, ToolError> {
        let stop = AtomicBool::new(false);
        let out = self.simple("cat config", vec!["cat".into(), "config".into()], &stop)?;
        serde_json::from_slice::<Value>(&out)
            .ok()
            .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned))
            .ok_or_else(|| failed("cat config", "the repository's id could not be read"))
    }

    /// Oldest first, as restic lists them.
    pub fn snapshots(&self) -> Result<Vec<Snapshot>, ToolError> {
        let stop = AtomicBool::new(false);
        let out = self.simple("snapshots", vec!["snapshots".into()], &stop)?;
        let list: Value = serde_json::from_slice(&out).map_err(|_| failed("snapshots", "its answer could not be read"))?;
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
        list.as_array()
            .ok_or_else(|| failed("snapshots", "its answer is not a list"))?
            .iter()
            .map(|s| {
                Ok(Snapshot {
                    id: text(s, "id").ok_or_else(|| failed("snapshots", "a snapshot has no id"))?,
                    time: text(s, "time").unwrap_or_default(),
                    parent: text(s, "parent"),
                    tags: s
                        .get("tags")
                        .and_then(Value::as_array)
                        .map(|t| t.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect())
                        .unwrap_or_default(),
                    summary: s.get("summary").and_then(|v| {
                        Some(Summary {
                            started: text(v, "backup_start")?,
                            ended: text(v, "backup_end")?,
                            files: v.get("total_files_processed")?.as_u64()?,
                            bytes: v.get("total_bytes_processed")?.as_u64()?,
                            added: v.get("data_added_packed").or_else(|| v.get("data_added"))?.as_u64()?,
                        })
                    }),
                })
            })
            .collect()
    }

    pub fn push(&self, push: Push<'_>) -> Result<Pushed, ToolError> {
        let mut args = self.base();
        args.extend(
            ["backup", "--verbose=2", "--host", "fotela", "--files-from-raw", "-"]
                .into_iter()
                .map(OsString::from),
        );
        if !push.tags.is_empty() {
            args.push("--tag".into());
            args.push(push.tags.join(",").into());
        }
        if let Some(parent) = push.parent {
            args.push("--parent".into());
            args.push(parent.into());
        }
        let progress = push.progress;
        let mut read: Vec<OsString> = Vec::new();
        let mut summary: Option<(String, u64)> = None;
        let mut unnamed: Vec<OsString> = Vec::new();
        // Names that are not text cannot be matched against restic's JSON.
        let mut files = push.files.inspect(|name| {
            if name_bytes(name).is_ok_and(|b| !is_text(b)) {
                unnamed.push(name.clone());
            }
        });
        let ran = self.run(
            "backup",
            args,
            Some(push.cwd),
            Some(&mut files),
            &mut |line| {
                let Ok(v) = serde_json::from_slice::<Value>(line) else {
                    return;
                };
                match v.get("message_type").and_then(Value::as_str) {
                    Some("status") => progress(Progress {
                        files_done: number(&v, "files_done"),
                        files_total: number(&v, "total_files"),
                        bytes_done: number(&v, "bytes_done"),
                        bytes_total: number(&v, "total_bytes"),
                    }),
                    Some("verbose_status") => {
                        let new = matches!(v.get("action").and_then(Value::as_str), Some("new" | "modified"));
                        let item = v.get("item").and_then(Value::as_str).unwrap_or("");
                        if new && !item.ends_with('/') && !item.contains('\u{fffd}') {
                            read.push(OsString::from(item.strip_prefix('/').unwrap_or(item)));
                        }
                    }
                    Some("summary") => {
                        if let Some(id) = v.get("snapshot_id").and_then(Value::as_str) {
                            summary = Some((id.to_owned(), number(&v, "data_added")));
                        }
                    }
                    _ => {}
                }
            },
            push.stop,
            None,
        );
        drop(files);
        let ran = ran?;
        let unreadable = match ran.code {
            Some(0) => false,
            Some(3) => true,
            _ => return Err(self.error("backup", &ran)),
        };
        let (snapshot, bytes_added) = summary.ok_or_else(|| failed("backup", "it reported no snapshot"))?;
        read.extend(unnamed);
        Ok(Pushed {
            snapshot,
            bytes_added,
            read,
            unreadable,
        })
    }

    /// Remove what no snapshot uses: what an interrupted push left.
    pub fn prune(&self) -> Result<(), ToolError> {
        self.simple("prune", vec!["prune".into()], &AtomicBool::new(false))
            .map(|_| ())
    }

    /// With `--prune`: what only they used is removed from the repository.
    pub fn forget(&self, snapshots: &[String]) -> Result<(), ToolError> {
        if snapshots.is_empty() {
            return Ok(());
        }
        let mut command: Vec<OsString> = vec!["forget".into(), "--prune".into()];
        command.extend(snapshots.iter().map(OsString::from));
        self.simple("forget", command, &AtomicBool::new(false)).map(|_| ())
    }

    /// The problems restic found; empty is fine.
    pub fn check(&self, read_data: bool) -> Result<Vec<String>, ToolError> {
        let mut args = self.base();
        args.push("check".into());
        if read_data {
            args.push("--read-data".into());
        }
        // The errors are on standard error; standard output has the summary.
        let ran = self.run("check", args, None, None, &mut |_| {}, &AtomicBool::new(false), None)?;
        match ran.code {
            Some(0) => Ok(Vec::new()),
            Some(1) if ran.complaints.is_empty() => Ok(vec!["restic check found a problem".to_owned()]),
            Some(1) => Ok(ran.complaints),
            _ => Err(self.error("check", &ran)),
        }
    }

    pub fn restore(&self, snapshot: &str, target: &Path, stop: &AtomicBool) -> Result<(), ToolError> {
        self.restore_with(
            snapshot,
            target,
            &Restoring {
                only: None,
                progress: &|_| {},
                stop,
            },
        )
    }

    /// Restore a snapshot, or some of its files, below `target`. With
    /// `only`, restic exits 0 whether or not it found them.
    pub fn restore_with(&self, snapshot: &str, target: &Path, how: &Restoring<'_>) -> Result<(), ToolError> {
        let mut args = self.base();
        args.extend(["restore".into(), snapshot.into(), "--target".into(), target.into()]);
        for name in how.only.unwrap_or_default() {
            // Restic reads a pattern; no name fotela chooses has any of these.
            if name.contains(['*', '?', '[', ']', '\\']) {
                return Err(failed("restore", format!("{name} cannot be restored by its name")));
            }
            args.extend(["--include".into(), format!("/{name}").into()]);
        }
        if how.only.is_some_and(<[String]>::is_empty) {
            return Ok(());
        }
        let ran = self.run(
            "restore",
            args,
            None,
            None,
            &mut |line| {
                let Ok(v) = serde_json::from_slice::<Value>(line) else {
                    return;
                };
                if v.get("message_type").and_then(Value::as_str) == Some("status") {
                    (how.progress)(Progress {
                        files_done: 0,
                        files_total: 0,
                        bytes_done: number(&v, "bytes_restored"),
                        bytes_total: number(&v, "total_bytes"),
                    });
                }
            },
            how.stop,
            None,
        )?;
        match ran.code {
            Some(0) => Ok(()),
            _ => Err(self.error("restore", &ran)),
        }
    }

    /// What one small file of a snapshot holds; nothing is written.
    pub fn read(&self, snapshot: &str, name: &str, stop: &AtomicBool) -> Result<Vec<u8>, ToolError> {
        self.simple("dump", vec!["dump".into(), snapshot.into(), format!("/{name}").into()], stop)
    }

    /// The files below the folder `below` (with a leading `/`) of a snapshot,
    /// without the leading `/`. A folder that is not there has none.
    pub fn list_files(&self, snapshot: &str, below: &str) -> Result<Vec<String>, ToolError> {
        let found = self.list_sizes(snapshot, &[below.to_owned()], &AtomicBool::new(false))?;
        Ok(found.into_iter().map(|(name, _)| name).collect())
    }

    /// As [`Repo::list_files`], below any of several folders, with each file's size.
    pub fn list_sizes(&self, snapshot: &str, below: &[String], stop: &AtomicBool) -> Result<Vec<(String, u64)>, ToolError> {
        let mut command: Vec<OsString> = vec!["ls".into(), "--recursive".into(), snapshot.into()];
        command.extend(below.iter().map(OsString::from));
        let out = self.simple("ls", command, stop)?;
        Ok(out
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
            .filter(|v| v.get("type").and_then(Value::as_str) == Some("file"))
            .filter_map(|v| {
                Some((
                    v.get("path")?.as_str()?.trim_start_matches('/').to_owned(),
                    number(&v, "size"),
                ))
            })
            .collect())
    }

    /// Restic's plain `unlock`: it removes stale locks only.
    pub fn unlock(&self) -> Result<(), ToolError> {
        self.simple("unlock", vec!["unlock".into()], &AtomicBool::new(false))
            .map(|_| ())
    }
}
