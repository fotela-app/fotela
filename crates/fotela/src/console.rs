//! What an administrator sees and changes about the server from the page
//! (OpenSpec `admin-console`): the desk of long jobs, and the routes under
//! `/api/admin/`. Every one is an `Administrator` entry of the route table.
//!
//! A long job (a backup, a scan, a verify, emptying the trash, downloading the
//! search model) runs one at a time, server-wide: a second start while one runs
//! is refused with a sentence naming the one that runs. Putting files back from
//! a backup, or copying one, is the job beside them ([`Jobs::begin_beside`]).
//! The desk keeps what runs, how far it has come, and how the last job of
//! each kind ended. What a job does is its own module's; the desk only
//! knows that it runs. A change to what `serve` built at startup (a watched
//! folder, a new library) holds the desk too, for its whole length ([`Jobs::hold`]):
//! it is refused while a job runs, and no job starts while it is made.

use crate::interim::Peer;
use crate::serve::{App, Failure, blocking};
use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::mover::Trouble;
use fotela_protocol::{Mode, Timestamp};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

/// At most this many of what a job found are answered; its summary counts all.
pub(crate) const MAX_FINDINGS: usize = 100;

/// A long job an administrator starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Backup,
    /// Of an external library.
    Scan,
    Verify,
    /// Emptying the trash: an administrator's, or the daily one of `--empty-trash`.
    Trash,
    /// Downloading a search model (OpenSpec `semantic-search`, design 3b).
    Download,
    /// Looking for originals and sidecars that are missing or damaged.
    Look,
    /// Putting back what a look found, from the backups.
    PutBack,
    /// Copying a backup into a new folder.
    Copy,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Backup => "backup",
            Kind::Scan => "scan",
            Kind::Verify => "verify",
            Kind::Trash => "trash",
            Kind::Download => "download",
            Kind::Look => "look",
            Kind::PutBack => "put_back",
            Kind::Copy => "copy",
        }
    }
}

struct Running {
    kind: Kind,
    library: Option<String>,
    started: Timestamp,
    done: u64,
    total: u64,
    /// What it is doing now, for a job of more than one part.
    step: Option<&'static str>,
    /// Of a copy into a storage: its bucket and the folder there.
    storage: Option<(String, String)>,
}

impl Running {
    /// What a refused start is told: "a backup is running", "a scan of trips is running".
    fn sentence(&self) -> String {
        let what = match self.kind {
            Kind::Backup => "a backup",
            Kind::Scan => "a scan",
            Kind::Verify => "a verify",
            Kind::Trash => return "the trash is being emptied".into(),
            Kind::Download => return "the search model is being downloaded".into(),
            Kind::Look => return "missing files are being looked for".into(),
            Kind::PutBack => return "missing files are being put back".into(),
            Kind::Copy => return "a backup is being copied".into(),
        };
        match &self.library {
            Some(slug) => format!("{what} of {slug} is running"),
            None => format!("{what} is running"),
        }
    }
}

struct Last {
    library: Option<String>,
    started: Timestamp,
    finished: Timestamp,
    ok: bool,
    summary: String,
    /// What the job found that a person should look at, when it found any.
    findings: Option<serde_json::Value>,
}

#[derive(Default)]
struct Now {
    running: Option<Running>,
    /// Putting files back or copying a backup, which may take days and keeps nothing else waiting.
    /// What works on the same files or the same backup folder asks the backup desk (`Known::busy`).
    beside: Option<Running>,
    /// Changes being made now. They do not keep one another out: each is a
    /// job of the writer thread, which makes them one after the other.
    changes: usize,
    last: BTreeMap<Kind, Last>,
}

/// What a job that may not start while a change is made is told.
const CHANGING: &str = "the server's settings are being changed; try again in a moment";

/// Where a job is written down while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Desk,
    Beside,
}

impl Now {
    fn at(&mut self, place: Place) -> &mut Option<Running> {
        match place {
            Place::Desk => &mut self.running,
            Place::Beside => &mut self.beside,
        }
    }
}

/// One long job at a time, server-wide, with putting files back or a copy beside it, and how the last
/// of each kind ended.
#[derive(Default)]
pub(crate) struct Jobs {
    now: Mutex<Now>,
}

pub(crate) fn time_now() -> Timestamp {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Timestamp::from_unix_seconds(seconds)
}

impl Jobs {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Take the desk for a job of `kind`, about `library` when it is about
    /// one. `Err`: the sentence that names the job that runs.
    pub(crate) fn begin(self: &Arc<Self>, kind: Kind, library: Option<String>) -> Result<Ticket, String> {
        self.begin_at(Place::Desk, kind, library)
    }

    /// Begin a job that keeps no other waiting. It is refused as [`Jobs::begin`] is, and leaves the
    /// desk free. One at a time.
    pub(crate) fn begin_beside(self: &Arc<Self>, kind: Kind) -> Result<Ticket, String> {
        self.begin_at(Place::Beside, kind, None)
    }

    fn begin_at(self: &Arc<Self>, place: Place, kind: Kind, library: Option<String>) -> Result<Ticket, String> {
        let mut now = self.now();
        if let Some(running) = &now.running {
            return Err(running.sentence());
        }
        if now.changes > 0 {
            return Err(CHANGING.into());
        }
        if let Some(there) = now.at(place) {
            return Err(there.sentence());
        }
        *now.at(place) = Some(Running {
            kind,
            library,
            started: time_now(),
            done: 0,
            total: 0,
            step: None,
            storage: None,
        });
        Ok(Ticket {
            jobs: self.clone(),
            place,
            ended: false,
        })
    }

    /// Hold the desk for a change to what `serve` built at startup, until the
    /// [`Hold`] is dropped: no job starts meanwhile. A change is not a job,
    /// and leaves nothing in [`Jobs::answer`]. `Err`: the sentence that names
    /// the job that runs.
    pub(crate) fn hold(self: &Arc<Self>) -> Result<Hold, String> {
        let mut now = self.now();
        if let Some(running) = &now.running {
            return Err(running.sentence());
        }
        now.changes += 1;
        Ok(Hold(self.clone()))
    }

    /// What `GET /api/admin/jobs` answers: `running` while a job runs, `beside`
    /// while files are put back or a backup is copied, and `last`, by kind, how the last of each ended.
    pub(crate) fn answer(&self) -> serde_json::Value {
        let now = self.now();
        let mut out = serde_json::json!({ "last": {} });
        for (name, job) in [("running", &now.running), ("beside", &now.beside)] {
            let Some(r) = job else { continue };
            out[name] = serde_json::json!({
                "kind": r.kind.name(),
                "started": r.started,
                "progress": { "done": r.done, "total": r.total },
            });
            if let Some(step) = r.step {
                out[name]["step"] = step.into();
            }
            if let Some(slug) = &r.library {
                out[name]["library"] = slug.as_str().into();
            }
            if let Some((bucket, folder)) = &r.storage {
                out[name]["storage"] = serde_json::json!({ "bucket": bucket, "folder": folder });
            }
        }
        for (kind, l) in &now.last {
            let mut last = serde_json::json!({
                "started": l.started,
                "finished": l.finished,
                "ok": l.ok,
                "summary": l.summary,
            });
            if let Some(slug) = &l.library {
                last["library"] = slug.as_str().into();
            }
            if let Some(findings) = &l.findings {
                last["findings"] = findings.clone();
            }
            out["last"][kind.name()] = last;
        }
        out
    }

    /// The newest failure among how the last job of each kind ended: its kind and when, and not what
    /// went wrong, which may name a library or a folder.
    #[cfg(unix)]
    pub(crate) fn last_failure(&self) -> Option<(Kind, Timestamp)> {
        let now = self.now();
        let failed = now.last.iter().filter(|(_, last)| !last.ok);
        failed.map(|(kind, last)| (*kind, last.finished)).max_by_key(|(_, at)| *at)
    }

    fn end(&self, place: Place, ok: bool, summary: String, findings: Option<serde_json::Value>) {
        let mut now = self.now();
        if let Some(r) = now.at(place).take() {
            let last = Last {
                library: r.library,
                started: r.started,
                finished: time_now(),
                ok,
                summary,
                findings,
            };
            now.last.insert(r.kind, last);
        }
    }
}

/// The desk while one job runs. Its end is said with [`Ticket::end`]; a
/// ticket dropped without it (a panic, a task that was given up) ends the
/// job as abandoned, so the desk is never held by a job that is gone.
pub(crate) struct Ticket {
    jobs: Arc<Jobs>,
    place: Place,
    ended: bool,
}

impl Ticket {
    /// How far the job has come: `done` of `total`, in its own unit.
    pub(crate) fn progress(&self, done: u64, total: u64) {
        if let Some(r) = self.jobs.now().at(self.place) {
            (r.done, r.total) = (done, total);
        }
    }

    /// What the job does from now on, with its own count.
    pub(crate) fn step(&self, step: &'static str, done: u64, total: u64) {
        if let Some(r) = self.jobs.now().at(self.place) {
            (r.step, r.done, r.total) = (Some(step), done, total);
        }
    }

    /// The job writes into this folder of this bucket.
    pub(crate) fn storage(&self, bucket: String, folder: String) {
        if let Some(r) = self.jobs.now().at(self.place) {
            r.storage = Some((bucket, folder));
        }
    }

    /// The job was refused before it did anything: the desk is free again,
    /// and nothing is kept of it.
    pub(crate) fn withdraw(mut self) {
        self.ended = true;
        *self.jobs.now().at(self.place) = None;
    }

    /// The job ended: whether it did what it was for, and what to tell a person.
    pub(crate) fn end(self, ok: bool, summary: String) {
        self.end_with(ok, summary, None);
    }

    /// As [`Ticket::end`], with what the job found for a person to look at.
    pub(crate) fn end_with(mut self, ok: bool, summary: String, findings: Option<serde_json::Value>) {
        self.ended = true;
        self.jobs.end(self.place, ok, summary, findings);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if !self.ended {
            self.jobs.end(self.place, false, "the job was abandoned".into(), None);
        }
    }
}

/// The desk held by a change; a job may start again once every hold is dropped.
pub(crate) struct Hold(Arc<Jobs>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.now().changes -= 1;
    }
}

/// What `GET /api/admin/server` says that `serve` knew once it was listening
/// and that does not change while it runs.
pub(crate) struct Started {
    pub(crate) data_dir: String,
    pub(crate) mode: Mode,
    /// `flock`, `lease` or `none`.
    pub(crate) lock: &'static str,
    pub(crate) empty_trash: bool,
    /// What recovery did while opening, as printed at startup.
    pub(crate) recovery: Vec<String>,
}

/// How long an original may be the only copy before that is worth a warning.
const LATE_AFTER: Duration = Duration::from_secs(3600);

/// What waits for the storage of the originals. Also told to whoever runs the server: no word of it
/// may be from a library.
#[derive(serde::Serialize)]
pub(crate) struct StorageState {
    /// Originals whose only copy is in the data directory, and their bytes there.
    waiting: u64,
    waiting_bytes: u64,
    /// Since when the first of them waits.
    #[serde(skip_serializing_if = "Option::is_none")]
    oldest: Option<Timestamp>,
    /// That is more than an hour.
    late: bool,
    /// Deleted here, and not yet in the storage.
    to_delete: u64,
    /// What is wrong with the storage, in one word; the log says more.
    #[serde(skip_serializing_if = "Option::is_none")]
    trouble: Option<&'static str>,
    /// What is only there cannot be opened.
    away: bool,
    /// Since when, where that is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    trouble_since: Option<Timestamp>,
    /// Originals damaged both here and in the storage.
    damaged: u64,
}

fn moment(time: SystemTime) -> Option<Timestamp> {
    let since = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(Timestamp::from_unix_seconds(since.as_secs() as i64))
}

/// None where the originals stay in the data directory.
pub(crate) async fn storage_state(app: &Arc<App>) -> Result<Option<StorageState>, Failure> {
    let app = app.clone();
    blocking(&app.clone(), move |_| {
        let Some(mover) = &app.mover else { return Ok(None) };
        let status = mover.status()?;
        let waits = status.waits;
        let oldest = waits.oldest;
        Ok(Some(StorageState {
            waiting: waits.originals,
            waiting_bytes: waits.bytes,
            oldest: oldest.and_then(moment),
            late: oldest.is_some_and(|t| t.elapsed().is_ok_and(|age| age > LATE_AFTER)),
            to_delete: waits.leaving,
            trouble: status.problem.as_ref().map(|problem| problem.trouble.word()),
            away: matches!(&status.problem, Some(problem) if matches!(problem.trouble, Trouble::Away(_))),
            trouble_since: status.problem.as_ref().and_then(|problem| moment(problem.since?)),
            damaged: status.damaged,
        }))
    })
    .await
}

/// `GET /api/admin/server`: the server's state, from what `serve` holds. It
/// opens nothing again; the counts come from the index through the viewer,
/// `resources` and `uptime_seconds` are those of `GET /api/v1/server`.
/// It holds no password, hash or token. `listen`, `origins` and `trust_proxy`
/// are the setting in force at the next start; while a change waits to be
/// kept, `pending` is that change: `{listen, origins, trust_proxy,
/// seconds_left, here}`, `here` saying whether this page, where it is, can
/// keep it. `folder_dialog`: whether this page may open the system's folder
/// dialog (`POST /api/admin/folder-dialog`): it is on this computer, and the
/// system has one. `fixed`: the names of what whoever runs the server has
/// fixed; with `computer` among them `data_dir` is null. `originals`: a [`StorageState`],
/// left out where they stay in the data directory.
pub(crate) async fn server(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { addr, local, .. }): ConnectInfo<Peer>,
    headers: axum::http::HeaderMap,
) -> Result<Response, Failure> {
    let libraries = blocking(&app, |v| v.library_counts()).await?;
    // Found once and kept: under `--json` nothing has asked yet.
    let (heif, raw, video) = tokio::task::spawn_blocking(|| {
        (
            fotela_core::heif_decoder(),
            fotela_core::raw_helper(),
            fotela_core::video_decoder(),
        )
    })
    .await
    .map_err(|_| Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()))?;
    let login = if app.auth.no_login() {
        "off"
    } else if app.auth.accounts().accounts.is_empty() {
        "none"
    } else {
        "accounts"
    };
    let s = &app.started;
    let now = app.reach();
    let reach = now.pending.as_ref().map_or(&now, |pending| &pending.before);
    let proxies: Vec<String> = reach.setting.trust_proxy.iter().map(ToString::to_string).collect();
    // What it is while a change waits is what it was before: the change is in `pending`.
    let share = match now.pending.as_ref().and_then(|pending| pending.share.as_ref()) {
        Some(change) => change.before.clone(),
        None => app.share(),
    };
    let share = share.as_deref();
    let (share_listen, share_origins) = match share {
        Some(share) => (
            share.from.listen.answer(share.setting.listen.to_string().into()),
            share.from.origins.answer(share.setting.origin_texts().into()),
        ),
        None => (
            crate::listening::Source::Default.answer(serde_json::Value::Null),
            crate::listening::Source::Default.answer(serde_json::json!([])),
        ),
    };
    let resources = crate::resources::Resources::answer(&app, &libraries);
    let mut body = serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_seconds": app.resources.uptime_seconds(),
        "data_dir": (!app.fixed.holds(fotela_core::Fixable::Computer)).then_some(&s.data_dir),
        "mode": s.mode,
        "lock": s.lock,
        "listen": reach.from.listen.answer(reach.setting.listen.to_string().into()),
        "origins": reach.from.origins.answer(reach.setting.origin_texts().into()),
        "trust_proxy": reach.from.trust_proxy.answer(proxies.into()),
        "share_listen": share_listen,
        "share_origins": share_origins,
        "login": login,
        "helpers": { "heif": heif, "raw": raw, "video": video, "backup": app.backup.tool },
        "empty_trash": s.empty_trash,
        "recovery": s.recovery,
        "resources": resources,
        "libraries": libraries,
        "fixed": app.fixed.names(),
        "folder_dialog": crate::folder_dialog::available() && crate::auth::on_this_computer(addr.ip(), &headers),
    });
    if let Some(originals) = storage_state(&app).await? {
        body["originals"] = serde_json::json!(originals);
    }
    if let Some(pending) = &now.pending {
        let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
        let after = &pending.after.setting;
        body["pending"] = serde_json::json!({
            "listen": after.listen.to_string(),
            "origins": after.origin_texts(),
            "trust_proxy": after.trust_proxy.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "seconds_left": pending.seconds_left(),
            "here": pending.refusal(local, host, None).is_none(),
        });
        if let Some(change) = &pending.share {
            let after = change.after.as_ref();
            body["pending"]["share_listen"] = after.map(|r| r.setting.listen.to_string()).into();
            body["pending"]["share_origins"] = after.map(|r| r.setting.origin_texts()).unwrap_or_default().into();
        }
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

/// `GET /api/admin/jobs`
pub(crate) async fn jobs(State(app): State<Arc<App>>) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(app.jobs.answer())).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_job_runs_at_a_time_and_a_second_is_told_which_runs() {
        let jobs = Arc::new(Jobs::default());
        assert_eq!(jobs.answer(), serde_json::json!({ "last": {} }));
        let ticket = jobs.begin(Kind::Backup, None).unwrap();
        ticket.progress(3, 10);
        assert_eq!(jobs.begin(Kind::Backup, None).err().unwrap(), "a backup is running");
        let running = &jobs.answer()["running"];
        assert_eq!(running["kind"], "backup");
        assert_eq!(running["progress"], serde_json::json!({ "done": 3, "total": 10 }));
        assert!(running.get("library").is_none());

        ticket.end(true, "complete; 0 problems".into());
        let answer = jobs.answer();
        assert!(answer.get("running").is_none(), "{answer}");
        assert_eq!(answer["last"]["backup"]["ok"], true);
        assert_eq!(answer["last"]["backup"]["summary"], "complete; 0 problems");
        jobs.begin(Kind::Backup, None)
            .expect("the desk is free again")
            .end(false, "failed".into());
        assert_eq!(jobs.answer()["last"]["backup"]["summary"], "failed", "the last one is kept");
    }

    #[test]
    fn a_change_is_refused_while_a_job_runs_keeps_a_job_from_starting_and_leaves_no_trace() {
        let jobs = Arc::new(Jobs::default());
        let ticket = jobs.begin(Kind::Backup, None).unwrap();
        assert_eq!(jobs.hold().err().unwrap(), "a backup is running");
        ticket.end(true, "complete; 0 problems".into());
        let before = jobs.answer();

        let one = jobs.hold().unwrap();
        let two = jobs.hold().expect("changes do not keep one another out");
        assert_eq!(jobs.begin(Kind::Backup, None).err().unwrap(), CHANGING);
        assert_eq!(jobs.answer(), before, "a change is not a job");
        drop(one);
        assert_eq!(
            jobs.begin(Kind::Backup, None).err().unwrap(),
            CHANGING,
            "one change is still made"
        );
        drop(two);
        jobs.begin(Kind::Backup, None)
            .expect("the desk is free again")
            .end(true, "".into());
    }

    #[test]
    fn a_job_beside_the_desk_keeps_nobody_waiting_and_its_end_is_kept_whatever_runs_then() {
        let jobs = Arc::new(Jobs::default());
        let busy = jobs.begin(Kind::Backup, None).unwrap();
        assert_eq!(jobs.begin_beside(Kind::PutBack).err().unwrap(), "a backup is running");
        busy.withdraw();
        let beside = jobs.begin_beside(Kind::PutBack).unwrap();
        beside.progress(1, 4);
        assert_eq!(
            jobs.begin_beside(Kind::PutBack).err().unwrap(),
            "missing files are being put back"
        );
        drop(jobs.hold().expect("a change is made meanwhile"));
        let backup = jobs.begin(Kind::Backup, None).expect("a backup is made meanwhile");
        backup.progress(2, 3);
        let answer = jobs.answer();
        assert_eq!(answer["running"]["kind"], "backup");
        assert_eq!(answer["running"]["progress"], serde_json::json!({ "done": 2, "total": 3 }));
        assert_eq!(answer["beside"]["kind"], "put_back");
        assert_eq!(answer["beside"]["progress"], serde_json::json!({ "done": 1, "total": 4 }));

        let left = serde_json::json!({ "left_count": 1 });
        beside.end_with(false, "3 put back, 1 not".into(), Some(left.clone()));
        let answer = jobs.answer();
        assert!(answer.get("beside").is_none(), "{answer}");
        assert_eq!(answer["last"]["put_back"]["findings"], left);
        assert_eq!(answer["running"]["kind"], "backup", "the other one goes on");
        backup.end(true, "complete; 0 problems".into());
        assert_eq!(jobs.answer()["last"]["backup"]["ok"], true);
    }

    #[test]
    fn a_scan_is_named_by_its_library_and_what_it_found_is_kept_with_how_it_ended() {
        let jobs = Arc::new(Jobs::default());
        let ticket = jobs.begin(Kind::Scan, Some("trips".into())).unwrap();
        assert_eq!(jobs.begin(Kind::Backup, None).err().unwrap(), "a scan of trips is running");
        assert_eq!(jobs.hold().err().unwrap(), "a scan of trips is running");
        assert_eq!(jobs.answer()["running"]["library"], "trips");
        let found = serde_json::json!([{ "path": "x:1:a.jpg", "reason": "cannot be read" }]);
        ticket.end_with(false, "1 could not be read".into(), Some(found.clone()));
        let last = &jobs.answer()["last"]["scan"];
        assert_eq!(
            (&last["ok"], &last["library"], &last["findings"]),
            (&false.into(), &"trips".into(), &found)
        );
        jobs.begin(Kind::Backup, None).unwrap().end(true, "".into());
        assert!(jobs.answer()["last"]["backup"].get("findings").is_none());
    }

    #[test]
    fn a_ticket_dropped_without_an_end_frees_the_desk_and_says_the_job_was_abandoned() {
        let jobs = Arc::new(Jobs::default());
        drop(jobs.begin(Kind::Backup, None).unwrap());
        let answer = jobs.answer();
        assert!(answer.get("running").is_none(), "{answer}");
        assert_eq!(answer["last"]["backup"]["ok"], false);
        assert_eq!(answer["last"]["backup"]["summary"], "the job was abandoned");
        assert!(jobs.begin(Kind::Backup, None).is_ok());
    }
}
