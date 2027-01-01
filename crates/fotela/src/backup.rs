//! A backup made while the server runs (design: OpenSpec
//! `backup-local-directory`).
//!
//! The cut is taken by one job of the writer thread; everything after it runs
//! beside the server. Nothing may be purged while a backup takes the cut and
//! pushes it, so that and the emptying of the trash take the same lock
//! ([`BackupDesk::purging`]); and while a backup folder is set up, nothing is
//! purged until its newest backup is known to be complete
//! ([`BackupDesk::purge_refusal`]) and, where originals are in a storage, has
//! the copies it lists ([`BackupDesk::copies_refusal`]).
//!
//! Those copies can take hours, so they are made first ([`Ahead`]), with
//! neither that lock nor the desk of long jobs.
//! Whatever goes wrong with a backup is kept here for the administrator to
//! see; it never stops the writer. A backup is a job of the server's one desk
//! ([`Jobs`]): it does not start while another job runs, or, having copied
//! ahead, waits for that job to end. Restic is this
//! process's child: it is killed when the writer stops, and does not outlive
//! the process.

use crate::auth::Identity;
use crate::console::{Jobs, Kind, Ticket, time_now};
use crate::interim::Peer;
use crate::login::{bad_request, password_again};
use crate::serve::{App, Failure, Libraries, Message, code, fail_stop, only_keys};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::backup::{Ahead, Copied, Progress, Report, Setup, Step, Target, View};
use fotela_core::{Error, Instance, Writer};
use fotela_protocol::{BackupDoc, InstanceId, Mode, Timestamp};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// At most this many problems are answered; the count is of all.
const MAX_PROBLEMS: usize = 100;

struct Running {
    started: Timestamp,
    step: Step,
    progress: Progress,
    /// Copying ahead, or waiting for the desk after it: no job holds the desk for it.
    ahead: bool,
}

struct Last {
    backup_id: String,
    time: String,
    complete: bool,
    /// Known only for a backup this process made.
    report: Option<Report>,
}

struct Failed {
    time: Timestamp,
    message: String,
}

#[derive(Default)]
pub(crate) struct Now {
    /// The backup that is set up.
    view: Option<View>,
    /// A folder is being set: no backup starts and no other folder is set.
    pub(crate) setting: bool,
    /// Counts the folders set, so that a look at an older one is discarded.
    pub(crate) generation: u64,
    running: Option<Running>,
    last: Option<Last>,
    /// Why the latest attempt made no backup; gone once one is made.
    failed: Option<Failed>,
    /// The folder set up has been looked at ([`look`]): `last` is what it holds.
    looked: bool,
    /// The folder that is set up, for what reads it beside the writer.
    pub(crate) target: Option<Arc<Target>>,
    /// The list of its backups, and what was found to put back from them.
    pub(crate) restore: crate::restore::Known,
}

impl Now {
    /// Whether a backup runs that the desk of long jobs does not know of yet.
    pub(crate) fn copying_ahead(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.ahead)
    }

    /// Why nothing may be purged now (OpenSpec `admin-console`, U6): a
    /// backup folder is set up and its newest backup is not known to be
    /// complete. `None` with no folder set up, or a complete newest backup.
    /// `tool`: whether restic came with this build.
    fn purge_refusal(&self, tool: bool) -> Option<String> {
        let why = match &self.view {
            // `backup.json` could not be read at the start: what is set up is not known.
            None => format!("the backup set-up cannot be read: {}", self.failed.as_ref()?.message),
            Some(view) => self.refusal_with_folder(&view.dir, tool)?,
        };
        Some(format!("{why}; nothing is deleted for good until a backup is complete"))
    }

    /// [`Now::purge_refusal`] once a folder is set up: `at`. A failed attempt
    /// counts before an older complete backup: what has changed since that
    /// backup is in no backup.
    fn refusal_with_folder(&self, at: &str, tool: bool) -> Option<String> {
        Some(match (&self.last, &self.failed) {
            _ if !tool => format!(
                "a backup folder is set up ({at}) but this build came without restic, so no backup can be known to be complete"
            ),
            (Some(_), Some(failed)) => format!("the latest backup in {at} failed: {}", failed.message),
            (Some(last), None) if last.complete => return None,
            (Some(last), None) => format!("the newest backup in {at}, of {}, is incomplete", last.time),
            (None, _) if self.running.is_some() => format!("no backup has been made in {at} yet: the first is running"),
            (None, Some(failed)) => format!("no complete backup is known in {at}: {}", failed.message),
            (None, None) if !self.looked => format!("the backup folder {at} has not been looked at yet"),
            (None, None) => format!("no backup has been made in {at} yet"),
        })
    }
}

/// One backup at a time, and what is known of the last.
pub(crate) struct BackupDesk {
    now: Mutex<Now>,
    /// Held by whoever purges for a whole run, and by a backup from its cut to its end.
    pub(crate) purging: Arc<tokio::sync::Mutex<()>>,
    /// What restic is, for a person; `None` when this build came without.
    pub(crate) tool: Option<String>,
    /// Where restic is looked for, when not beside the executable.
    pub(crate) tool_dir: Option<PathBuf>,
    /// The server's libraries, for the slugs of the external ones.
    libraries: Libraries,
    /// For the tags of a backup.
    instance: InstanceId,
    /// Whether the data directory is encrypted, and the log so names no folder.
    encrypted: bool,
    /// Whether originals are in a storage, and a backup so lists copies of them.
    storing: bool,
    pub(crate) stop: Arc<AtomicBool>,
    /// The server's one desk of long jobs: a backup holds it while it runs.
    pub(crate) jobs: Arc<Jobs>,
}

/// Held while a folder is being set; the flag goes when it is dropped, on
/// every way out.
struct Setting(Arc<BackupDesk>);

impl Drop for Setting {
    fn drop(&mut self) {
        self.0.now().setting = false;
    }
}

impl BackupDesk {
    /// Reads `backup.json` only; what the folder holds is looked at by [`look`].
    pub(crate) fn new(
        instance: &Instance,
        libraries: Libraries,
        jobs: Arc<Jobs>,
        tool: Option<String>,
        tool_dir: Option<PathBuf>,
    ) -> (Arc<BackupDesk>, Option<Arc<Target>>) {
        let mut now = Now::default();
        let mut target = None;
        let mut unread = None;
        match instance.backup().and_then(|view| Ok((view, instance.backup_target()?))) {
            Ok((view, found)) => {
                now.view = view;
                target = found.map(Arc::new);
                now.target = target.clone();
            }
            // Not a reason to refuse to serve: it is said to the administrator.
            Err(e) => {
                unread = Some(e.to_string());
                now.failed = Some(Failed {
                    time: time_now(),
                    message: e.to_string(),
                });
            }
        }
        let desk = BackupDesk {
            now: Mutex::new(now),
            purging: Arc::default(),
            tool,
            tool_dir,
            libraries,
            instance: instance.backup_instance(),
            encrypted: instance.mode() == Mode::Encrypted,
            // Where it cannot be told, the copies are looked for.
            storing: !matches!(instance.stores_beside(), Ok(stores) if !stores.is_storing()),
            stop: Arc::default(),
            jobs,
        };
        if let Some(why) = unread {
            desk.log(&format!("warning: {why}"), "warning: the backup's settings cannot be read");
        }
        (Arc::new(desk), target)
    }

    /// Whether a backup runs: other work on the originals waits for it.
    #[allow(dead_code, reason = "similar-photos 10 asks it")]
    pub(crate) fn is_running(&self) -> bool {
        self.now().running.is_some()
    }

    pub(crate) fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Why the trash may not be emptied now, when it may not (OpenSpec
    /// `admin-console`, U6): a backup folder is set up and its newest backup
    /// is not known to be complete. Asked by each emptying before each library.
    pub(crate) fn purge_refusal(&self) -> Option<String> {
        self.now().purge_refusal(self.tool.is_some())
    }

    /// Why the trash may not be emptied although [`BackupDesk::purge_refusal`]
    /// allows it: a copy that the newest backup lists is not there. Runs restic
    /// and reads the folder, so unlike that one it is not asked for showing.
    pub(crate) async fn copies_refusal(&self) -> Option<String> {
        if !self.storing || self.tool.is_none() {
            return None;
        }
        let target = self.now().target.clone()?;
        let dir = target.dir().display().to_string();
        let why = match tokio::task::spawn_blocking(move || target.newest_is_whole()).await {
            Ok(Ok(true)) => return None,
            Ok(Ok(false)) => format!("the newest backup in {dir} lacks originals it had"),
            Ok(Err(e)) => format!("the copies of the newest backup in {dir} cannot be looked for: {e}"),
            Err(_) => format!("the copies of the newest backup in {dir} cannot be looked for: the look was abandoned"),
        };
        Some(format!("{why}; nothing is deleted for good until a backup is complete"))
    }

    /// What `GET /api/backup` answers. `settable`: whether whoever asks could set the folder.
    pub(crate) fn answer(&self, settable: bool) -> serde_json::Value {
        let external: Vec<String> = (self.libraries.now().iter())
            .filter(|l| l.external_root.is_some())
            .map(|l| l.slug.to_string())
            .collect();
        let now = self.now();
        let mut out = serde_json::json!({
            "supported": self.tool.is_some(),
            "settable": settable && self.tool.is_some(),
            "external_libraries": external,
        });
        if let Some(view) = &now.view {
            out["dir"] = view.dir.as_str().into();
            out["password"] = view.password.into();
            out["external"] = view.external.into();
        }
        if let Some(r) = &now.running {
            out["running"] = serde_json::json!({
                "started": r.started,
                "step": r.step.name(),
                "files_done": r.progress.files_done,
                "files_total": r.progress.files_total,
                "bytes_done": r.progress.bytes_done,
                "bytes_total": r.progress.bytes_total,
            });
        }
        if let Some(l) = &now.last {
            out["last"] = serde_json::json!({ "backup_id": l.backup_id, "time": l.time, "complete": l.complete });
            if let Some(report) = &l.report {
                let shown = &report.problems[..report.problems.len().min(MAX_PROBLEMS)];
                out["last"]["problems"] = serde_json::to_value(shown).expect("problems serialise");
                out["last"]["problem_count"] = report.problems.len().into();
                out["last"]["not_covered"] = report.not_covered.clone().into();
            }
        }
        if let Some(f) = &now.failed {
            out["failed"] = serde_json::json!({ "time": f.time, "message": f.message });
        }
        out
    }

    /// What whoever runs the server is told: times and numbers, and never a folder or why it failed.
    #[cfg(unix)]
    pub(crate) fn for_operator(&self) -> crate::operator::BackupState {
        use crate::operator::{BackupState, Ended, Try};
        let now = self.now();
        // Only from the folder's own list, read again after each backup: this process's notes have the
        // time a backup ended, and the answer would change when it is started again.
        let (bytes, last_good) = now.restore.kept();
        let last = now.last.as_ref().and_then(|l| Some((Timestamp::parse(&l.time)?, l.complete)));
        let last_try = match (&now.failed, last) {
            (Some(failed), _) => Some(Try {
                time: failed.time,
                result: Ended::Failed,
            }),
            (None, Some((time, complete))) => Some(Try {
                time,
                result: if complete { Ended::Complete } else { Ended::Incomplete },
            }),
            (None, None) => None,
        };
        BackupState {
            // Without a view a failure is that of `backup.json`, which is there and cannot be read.
            set_up: now.view.is_some() || now.failed.is_some(),
            running: now.running.is_some(),
            bytes,
            last_good,
            last_try,
        }
    }

    /// Tell a running backup, or a job that restores, to stop and wait, for at most `limit`, until it has.
    pub(crate) fn halt(&self, limit: Duration) {
        self.stop.store(true, Ordering::SeqCst);
        let end = std::time::Instant::now() + limit;
        let busy = || {
            let now = self.now();
            now.running.is_some() || now.restore.busy.is_some()
        };
        while busy() && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The folder just recorded is the one that is set up; what was known of
    /// the old one is forgotten.
    fn replaced(&self, view: View, target: Option<Arc<Target>>) {
        let mut now = self.now();
        now.view = Some(view);
        now.target = target;
        now.restore = Default::default();
        now.last = None;
        now.failed = None;
        now.looked = false;
        now.generation += 1;
    }

    fn fail(&self, message: String) {
        self.log(&format!("error: backup: {message}"), "error: the backup failed");
        let mut now = self.now();
        now.running = None;
        now.failed = Some(Failed {
            time: time_now(),
            message,
        });
    }

    /// A line of the log. What goes wrong with a backup names its folder, and often a file, so for
    /// an encrypted data directory the line is only `what`.
    pub(crate) fn log(&self, line: &str, what: &str) {
        match self.encrypted {
            true => eprintln!("{what}; the page says why"),
            false => eprintln!("{line}"),
        }
    }

    fn made(&self, report: Report) {
        eprintln!(
            "backup {}: {}, {} problems, {} bytes added in {} s",
            report.backup_id,
            if report.complete { "complete" } else { "INCOMPLETE" },
            report.problems.len(),
            report.bytes_added,
            report.seconds
        );
        let mut now = self.now();
        now.running = None;
        now.failed = None;
        now.last = Some(Last {
            backup_id: report.backup_id.clone(),
            time: time_now().to_string(),
            complete: report.complete,
            report: Some(report),
        });
    }
}

/// Look at the newest backup in the folder, on a thread of its own: a share
/// that hangs holds nothing else up.
pub(crate) fn look(desk: Arc<BackupDesk>, target: Arc<Target>) {
    if desk.tool.is_none() {
        return;
    }
    crate::restore::refresh(&desk, true);
    let generation = desk.now().generation;
    std::thread::spawn(move || {
        let found = target.newest();
        let mut now = desk.now();
        // Another folder was set meanwhile: this is not about it.
        if now.generation != generation {
            return;
        }
        now.looked = true;
        // A backup was made, tried, or set up elsewhere in the meantime.
        if now.running.is_some() || now.last.is_some() || now.failed.is_some() {
            return;
        }
        match found {
            Ok(Some(newest)) => {
                now.last = Some(Last {
                    backup_id: newest.backup_id,
                    time: newest.time,
                    complete: newest.complete,
                    report: None,
                });
            }
            Ok(None) => {}
            Err(e) => {
                desk.log(&format!("warning: {e}"), "warning: the backup folder could not be looked at");
                now.failed = Some(Failed {
                    time: time_now(),
                    message: e.to_string(),
                });
            }
        }
    });
}

/// Why a backup was not started.
pub(crate) enum Refused {
    NoTool,
    NotSet,
    Running,
    Setting,
    /// Another job holds the desk; what runs, in words.
    Busy(String),
}

/// How a backup begins.
enum Begin {
    /// With the desk, as a job that takes the cut.
    Cut(Ticket),
    /// With the originals that are in a storage, which need no desk yet.
    CopyAhead(Box<Ahead>),
}

/// What has to be copied before the cut; `None` where restic takes the
/// originals. A failure is `None` too: taking the cut meets it again, and
/// there it is recorded.
async fn ahead_of(writer: &Writer) -> Option<Ahead> {
    let writer = writer.clone();
    let asked = tokio::task::spawn_blocking(move || {
        writer.run(|inst| {
            // Never an error of the job, a panic included: it would stop the writer.
            let ahead = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inst.backup_ahead()));
            Ok(ahead.ok().and_then(Result::ok).flatten())
        })
    })
    .await;
    asked.ok().and_then(Result::ok).flatten()
}

/// Start a backup; it goes on by itself.
pub(crate) async fn start(desk: &Arc<BackupDesk>, writer: &Writer) -> Result<(), Refused> {
    let begin = loop {
        let generation = desk.now().generation;
        let ahead = ahead_of(writer).await;
        let mut now = desk.now();
        if desk.tool.is_none() {
            return Err(Refused::NoTool);
        }
        if now.running.is_some() {
            return Err(Refused::Running);
        }
        if now.setting {
            return Err(Refused::Setting);
        }
        if now.view.is_none() {
            return Err(Refused::NotSet);
        }
        // Another folder was set while the writer was asked: what it said is of the old one.
        if now.generation != generation {
            continue;
        }
        let (begin, step) = match ahead {
            Some(ahead) => {
                // Files may be put back from the same folder meanwhile.
                let ahead = match &now.target {
                    Some(target) => ahead.beside(target),
                    None => ahead,
                };
                (Begin::CopyAhead(Box::new(ahead)), Step::Originals)
            }
            None => {
                let ticket = desk.jobs.begin(Kind::Backup, None).map_err(Refused::Busy)?;
                (Begin::Cut(ticket), Step::Files)
            }
        };
        now.running = Some(Running {
            started: time_now(),
            step,
            progress: Progress::default(),
            ahead: matches!(begin, Begin::CopyAhead(_)),
        });
        break begin;
    };
    let (desk, writer) = (desk.clone(), writer.clone());
    tokio::spawn(async move {
        match begin {
            Begin::Cut(ticket) => {
                // An emptying of the trash ends first, and none begins until this has ended.
                let _purging = desk.purging.clone().lock_owned().await;
                let watched = tokio::spawn(stop_with(desk.stop.clone(), writer.clone()));
                cut_and_push(&desk, &writer, ticket, None).await;
                watched.abort();
            }
            Begin::CopyAhead(ahead) => {
                let watched = tokio::spawn(stop_with(desk.stop.clone(), writer.clone()));
                match copy_ahead(&desk, *ahead).await {
                    Ok(copied) => match take_desk(&desk).await {
                        Some(ticket) => {
                            // Only with the desk held: an emptying holds the desk and takes this.
                            let _purging = desk.purging.clone().lock_owned().await;
                            cut_and_push(&desk, &writer, ticket, Some(copied)).await;
                        }
                        None => {
                            // Gives up the folder's copies, before the process may end.
                            drop(copied);
                            desk.fail("the backup was stopped before it was made".into());
                        }
                    },
                    Err(message) => {
                        // Listed with the jobs when the desk is free.
                        if let Ok(ticket) = desk.jobs.begin(Kind::Backup, None) {
                            ticket.end(false, message.clone());
                        }
                        desk.fail(message);
                    }
                }
                watched.abort();
            }
        }
    });
    Ok(())
}

/// Copy the originals that are in a storage, beside the server. On every way
/// out but with `Ok`, the folder's copies are given up when this returns.
async fn copy_ahead(desk: &Arc<BackupDesk>, ahead: Ahead) -> Result<Copied, String> {
    let d = desk.clone();
    let done = tokio::task::spawn_blocking(move || {
        ahead.run(
            &|step, progress| {
                if let Some(r) = d.now().running.as_mut() {
                    (r.step, r.progress) = (step, progress);
                }
            },
            &d.stop,
        )
    })
    .await;
    match done {
        Ok(copied) => copied.map_err(|e| e.to_string()),
        Err(_) => Err("the backup was abandoned".into()),
    }
}

/// The desk, once no other job holds it; `None` when told to stop first.
async fn take_desk(desk: &Arc<BackupDesk>) -> Option<Ticket> {
    while !desk.stop.load(Ordering::SeqCst) {
        {
            let mut now = desk.now();
            if let Ok(ticket) = desk.jobs.begin(Kind::Backup, None) {
                if let Some(r) = now.running.as_mut() {
                    r.ahead = false;
                }
                return Some(ticket);
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    None
}

/// The job of a backup, holding the desk and `purging`: the cut, the push, and how it ended.
async fn cut_and_push(desk: &Arc<BackupDesk>, writer: &Writer, ticket: Ticket, copied: Option<Copied>) {
    let (d, w) = (desk.clone(), writer.clone());
    let done = tokio::task::spawn_blocking(move || {
        // Quick, and refused rather than failed: it must not stop the writer.
        // A panic in the cut would end the writer thread for good.
        let made = w
            .run(|inst| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inst.backup_begin()))
                    .unwrap_or_else(|_| Err(Error::Rejected("the backup could not be set up".into())))
            })
            .and_then(|begun| {
                begun.with(copied).run(
                    &|step, progress| {
                        ticket.progress(progress.files_done, progress.files_total);
                        if let Some(r) = d.now().running.as_mut() {
                            (r.step, r.progress) = (step, progress);
                        }
                    },
                    &d.stop,
                )
            });
        (ticket, made)
    })
    .await;
    // The desk is free before the backup's own state says it ended, so
    // that whoever sees it ended can start the next job.
    match done {
        Ok((ticket, Ok(report))) => {
            let summary = format!(
                "{}; {} problems",
                if report.complete { "complete" } else { "incomplete" },
                report.problems.len()
            );
            // Before the job ends: whoever sees it ended is told that the list is being read.
            crate::restore::refresh(desk, true);
            ticket.end(report.complete, summary);
            desk.made(report)
        }
        Ok((ticket, Err(e))) => {
            ticket.end(false, e.to_string());
            desk.fail(e.to_string())
        }
        // The ticket went with the task, and ended the job as abandoned.
        Err(_) => desk.fail("the backup was abandoned".into()),
    }
}

/// Set `stop` once the writer has stopped: what the backup would go on reading
/// may be another process's by then.
pub(crate) async fn stop_with(stop: Arc<AtomicBool>, writer: Writer) {
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        tick.tick().await;
        if writer.stopped() || crate::signals::stopping() {
            stop.store(true, Ordering::SeqCst);
            return;
        }
    }
}

pub(crate) fn answer(status: StatusCode, body: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// `GET /api/backup`
pub(crate) async fn status(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>) -> Response {
    let settable = !app.auth.no_login() && matches!(identity, Identity::Account(_));
    answer(StatusCode::OK, app.backup.answer(settable))
}

/// `POST /api/backup/start`
pub(crate) async fn start_route(State(app): State<Arc<App>>) -> Response {
    if app.writer.stopped() {
        return fail_stop(&app, &Error::Environment("the writer has stopped".into())).into_response();
    }
    match start(&app.backup, &app.writer).await {
        Ok(()) => answer(StatusCode::ACCEPTED, serde_json::json!({})),
        Err(Refused::Running) => Failure(StatusCode::CONFLICT, "a backup is running".into()).into_response(),
        Err(Refused::Setting) => Failure(StatusCode::CONFLICT, "the backup folder is being set".into()).into_response(),
        Err(Refused::NotSet) => Failure(StatusCode::CONFLICT, "no backup folder is set".into()).into_response(),
        Err(Refused::Busy(running)) => Failure(StatusCode::CONFLICT, running.into()).into_response(),
        Err(Refused::NoTool) => Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            Message::coded(code::NO_BACKUP_TOOL, "this build came without restic"),
        )
        .into_response(),
    }
}

/// The fewest characters a backup password may have.
const PASSWORD_MIN: usize = 8;

struct Folder {
    dir: String,
    external: bool,
    password: String,
    backup_password: Option<String>,
}

/// What `POST /api/backup/folder` asks. Nothing here looks at the file system,
/// and no value is repeated in a message.
fn parse_folder(body: &[u8]) -> Result<Folder, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["dir", "external", "password", "backup_password"])?;
    let text = |name: &str| match object.get(name) {
        Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("\"{name}\" is not a string")),
        None => Ok(None),
    };
    let dir = text("dir")?.ok_or("\"dir\" is missing")?;
    let password = text("password")?.ok_or("\"password\" is missing")?;
    let backup_password = text("backup_password")?;
    let external = match object.get("external") {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(_) => return Err("\"external\" is not true or false".into()),
        None => return Err("\"external\" is missing".into()),
    };
    if dir.is_empty() || !std::path::Path::new(&dir).is_absolute() {
        return Err("\"dir\" must be an absolute path".into());
    }
    if backup_password.as_ref().is_some_and(|p| p.chars().count() < PASSWORD_MIN) {
        return Err(format!("the backup password must be at least {PASSWORD_MIN} characters"));
    }
    Ok(Folder {
        dir,
        external,
        password,
        backup_password,
    })
}

pub(crate) fn abandoned() -> Response {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()).into_response()
}

/// An error that came back from the writer: only what is about the request is
/// the person's; anything else has stopped the writer.
pub(crate) fn refused(app: &App, e: &Error) -> Response {
    match e {
        Error::Rejected(message) => bad_request(message.clone()),
        e => fail_stop(app, e).into_response(),
    }
}

/// `POST /api/backup/folder`
pub(crate) async fn folder_route(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let asked = match parse_folder(&body) {
        Ok(asked) => asked,
        Err(message) => return bad_request(message),
    };
    // Only a person who proved who they are just now may point the server at a folder.
    let refused = "log in to set the backup folder";
    if let Some(refusal) = password_again(&app, &identity, &peer, &headers, asked.password.clone(), refused).await {
        return refusal;
    }
    if app.backup.tool.is_none() {
        return Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            Message::coded(code::NO_BACKUP_TOOL, "this build came without restic"),
        )
        .into_response();
    }
    let setting = {
        let mut now = app.backup.now();
        if now.running.is_some() {
            return Failure(StatusCode::CONFLICT, "a backup is running".into()).into_response();
        }
        if now.setting {
            return Failure(StatusCode::CONFLICT, "the backup folder is being set".into()).into_response();
        }
        if let Some(busy) = now.restore.busy {
            return Failure(StatusCode::CONFLICT, busy.into()).into_response();
        }
        now.setting = true;
        Setting(app.backup.clone())
    };
    // A task of its own: a client that goes away does not stop it half way.
    let shared = app.clone();
    match tokio::spawn(set_folder(shared, setting, asked)).await {
        Ok(response) => response,
        Err(_) => abandoned(),
    }
}

async fn set_folder(app: Arc<App>, _setting: Setting, asked: Folder) -> Response {
    let dir = std::path::PathBuf::from(&asked.dir);
    let writer = app.writer.clone();
    let checking = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            // Whatever goes wrong here is about the request, not the writer's.
            let rules = inst.backup_folder_rules().map_err(|e| Error::Rejected(e.to_string()))?;
            let recorded = inst.backup_recorded().map_err(|e| Error::Rejected(e.to_string()))?;
            Ok((rules, recorded))
        })
    })
    .await;
    let (rules, recorded) = match checking {
        Ok(Ok(found)) => found,
        Ok(Err(e)) => return refused(&app, &e),
        Err(_) => return abandoned(),
    };
    let tool_dir = app.backup.tool_dir.clone();
    let (instance, encrypted) = (app.backup.instance.clone(), app.backup.encrypted);
    let (external, password) = (asked.external, asked.backup_password);
    // Off the writer: a folder on a share that hangs holds only this request up.
    let prepared = tokio::task::spawn_blocking(move || {
        let folder = rules.check(&dir)?;
        let setup = Setup {
            password: password.as_deref(),
            external,
            encrypted,
        };
        fotela_core::backup::prepare_known(tool_dir.as_deref(), &instance, &folder, setup, recorded.as_ref())
    })
    .await;
    let doc: BackupDoc = match prepared {
        Ok(Ok(doc)) => doc,
        Ok(Err(Error::Rejected(message) | Error::Environment(message))) => return bad_request(message),
        Ok(Err(e)) => return Failure::from(e).into_response(),
        Err(_) => return abandoned(),
    };
    let view = View {
        dir: doc.dir.clone(),
        password: doc.password.is_some(),
        external: doc.external,
    };
    // A library whose trash is being emptied was let through under the folder
    // set up now: the new one is recorded once it is done, so the next library
    // is asked about the new one.
    let purging = app.backup.purging.clone().lock_owned().await;
    let (writer, desk) = (app.writer.clone(), app.backup.clone());
    let recording = tokio::task::spawn_blocking(move || {
        let _purging = purging;
        writer.run(move |inst| {
            inst.backup_record(&doc)?;
            let target = inst.backup_target().ok().flatten().map(Arc::new);
            desk.replaced(view, target.clone());
            Ok(target)
        })
    })
    .await;
    match recording {
        Ok(Ok(target)) => {
            if let Some(target) = target {
                look(app.backup.clone(), target);
            }
            answer(StatusCode::OK, app.backup.answer(true))
        }
        Ok(Err(e)) => refused(&app, &e),
        Err(_) => abandoned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_up() -> Now {
        Now {
            view: Some(View {
                dir: "/backups/photos".into(),
                password: false,
                external: false,
            }),
            ..Now::default()
        }
    }

    fn last(complete: bool) -> Option<Last> {
        Some(Last {
            backup_id: "b1".into(),
            time: "2026-12-04T08:00:00Z".into(),
            complete,
            report: None,
        })
    }

    fn failed(message: &str) -> Option<Failed> {
        Some(Failed {
            time: time_now(),
            message: message.into(),
        })
    }

    #[test]
    fn the_trash_is_emptied_with_no_backup_folder_or_a_complete_newest_backup_and_otherwise_not_with_the_reason() {
        let after = "; nothing is deleted for good until a backup is complete";
        let looked = |now: Now| Now { looked: true, ..now };
        for (now, tool, expected) in [
            (Now::default(), true, None),
            (Now::default(), false, None),
            (
                looked(Now {
                    last: last(true),
                    ..set_up()
                }),
                true,
                None,
            ),
            (
                looked(Now {
                    last: last(true),
                    failed: failed("the folder went away"),
                    ..set_up()
                }),
                true,
                Some("the latest backup in /backups/photos failed: the folder went away"),
            ),
            (
                looked(Now {
                    last: last(false),
                    failed: failed("the folder went away"),
                    ..set_up()
                }),
                true,
                Some("the latest backup in /backups/photos failed: the folder went away"),
            ),
            (
                looked(Now {
                    last: last(false),
                    ..set_up()
                }),
                true,
                Some("the newest backup in /backups/photos, of 2026-12-04T08:00:00Z, is incomplete"),
            ),
            (looked(set_up()), true, Some("no backup has been made in /backups/photos yet")),
            (
                set_up(),
                true,
                Some("the backup folder /backups/photos has not been looked at yet"),
            ),
            (
                looked(Now {
                    last: last(true),
                    ..set_up()
                }),
                false,
                Some(
                    "a backup folder is set up (/backups/photos) but this build came without restic, \
                     so no backup can be known to be complete",
                ),
            ),
            (
                looked(Now {
                    failed: failed("restic: the repository cannot be read"),
                    ..set_up()
                }),
                true,
                Some("no complete backup is known in /backups/photos: restic: the repository cannot be read"),
            ),
        ] {
            let expected = expected.map(|why| format!("{why}{after}"));
            assert_eq!(now.purge_refusal(tool), expected);
        }
        let unreadable = Now {
            failed: failed("backup.json cannot be read"),
            ..Now::default()
        };
        assert_eq!(
            unreadable.purge_refusal(true),
            Some(format!("the backup set-up cannot be read: backup.json cannot be read{after}"))
        );
    }

    /// The folder restic is in, when this run has it; `NOT TESTED` otherwise,
    /// which fails under `FOTELA_TEST_BACKUP=works`.
    fn restic_dir() -> Option<PathBuf> {
        let dir = std::env::var_os("FOTELA_BACKUP_TOOL_DIR").map(PathBuf::from);
        let found = dir.filter(|d| d.join(format!("restic{}", std::env::consts::EXE_SUFFIX)).is_file());
        if found.is_none() {
            eprintln!("no restic found: NOT TESTED");
            assert!(
                std::env::var("FOTELA_TEST_BACKUP").as_deref() != Ok("works"),
                "no restic was found"
            );
        }
        found
    }

    /// A library's trash being emptied holds `purging` and was let through
    /// under the folder set up then; a folder set meanwhile must wait, or the
    /// next library would be emptied with nothing known of the new folder.
    #[test]
    fn a_backup_folder_is_not_recorded_while_a_library_s_trash_is_being_emptied() {
        use crate::serve::tests::Library;
        use fotela_protocol::{AccountId, Role};
        let Some(tool) = restic_dir() else { return };
        let lib = Library::serving(vec![(1, Role::Administrator, vec![])], false, Some(tool));
        let mut doc = (*lib.app.auth.accounts()).clone();
        let cost = fotela_core::accounts::PasswordCost {
            memory_kib: 64,
            passes: 1,
        };
        doc.accounts[0].password = fotela_core::accounts::hash_password("correct horse", cost).unwrap();
        lib.app.auth.replace(doc);
        assert_eq!(lib.app.auth.accounts().accounts[0].account_id, AccountId::from_u128(1));
        let token = lib.session(1);
        let repo = tempfile::tempdir().unwrap();
        let repo = repo.path().canonicalize().unwrap();
        let body = serde_json::json!({ "dir": repo, "external": false, "password": "correct horse" }).to_string();

        let emptying = lib.app.backup.purging.blocking_lock();
        std::thread::scope(|s| {
            let asked = s.spawn(|| lib.send("POST", "/api/backup/folder", &token, Some(&body)));
            let end = std::time::Instant::now() + Duration::from_secs(60);
            while !repo.join("config").is_file() {
                assert!(std::time::Instant::now() < end, "restic made no repository");
                assert!(!asked.is_finished(), "answered before the repository was made");
                std::thread::sleep(Duration::from_millis(20));
            }
            // The rest of restic's set-up took 0.8 s here, and recording is a
            // writer job of a few milliseconds.
            std::thread::sleep(Duration::from_secs(3));
            assert!(!asked.is_finished(), "the folder was set while the trash was being emptied");
            assert!(lib.app.backup.answer(true).get("dir").is_none());
            drop(emptying);
            let (status, answer) = asked.join().unwrap();
            assert_eq!(status, 200, "{}", String::from_utf8_lossy(&answer));
        });
        assert_eq!(lib.app.backup.answer(true)["dir"], repo.to_str().unwrap());
    }
}
