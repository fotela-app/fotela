//! What the page shows of the backups there are, and the two ways back from
//! one (OpenSpec `backup-details-and-restore`): a copy in a new folder, and
//! putting back what fotela's own libraries have lost.
//!
//! The list is read on a thread of its own and kept ([`refresh`]): a request
//! gets the last reading at once, so a share that hangs holds no page up.
//! Looking is a job of the server's one desk. Putting back and copying are
//! jobs beside it, because they may take days, and nothing else of the server
//! waits for that. One of the three runs at a time ([`Known::busy`]). All run
//! beside the writer; putting back hands it one short job per batch, and none
//! of those can stop it.

use crate::auth::Identity;
use crate::backup::{BackupDesk, abandoned, answer, refused, stop_with};
use crate::console::{Kind, MAX_FINDINGS, Ticket, time_now};
use crate::interim::Peer;
use crate::login::{bad_request, password_again};
use crate::resources::{disk_for, same_disk};
use crate::serve::{App, Failure, Message, code, fail_stop, only_keys};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fotela_core::backup::{At, CopyTo, Copying, Listed, Look, NotSent, Progress, PutBack, RestoreReport, Target, is_part_of};
use fotela_core::s3::Access;
use fotela_core::{Error, Writer};
use fotela_protocol::{LibraryDoc, Timestamp};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The list is read again when it is asked for and older than this.
const FRESH: Duration = Duration::from_secs(60);

/// At most this many of the originals that a copy did not send are answered.
const MAX_NOT_SENT: usize = 200;

/// What a copy into a storage takes on this disk for the originals that pass through it, as restic
/// gives them out a batch at a time.
const PASSING: u64 = 300_000_000;

/// What the desk keeps for this module; forgotten when another folder is set.
#[derive(Default)]
pub(crate) struct Known {
    list: Option<List>,
    /// A reading is under way ...
    reading: bool,
    /// ... and what it reads has changed since it began.
    again: bool,
    /// The bytes of the originals of backups that have them among restic's files, by backup id, as
    /// far as asked.
    originals: BTreeMap<String, u64>,
    /// What the last look found, until it is put back or looked for again.
    look: Option<Found>,
    /// The folders a copy is being made in, by the paths they really have.
    copying_to: Vec<PathBuf>,
    /// A job of this module runs: what it does, for whoever would start another
    /// or set another folder.
    pub(crate) busy: Option<&'static str>,
}

struct List {
    read: Instant,
    backups: Vec<Listed>,
    bytes: Option<u64>,
    disk: Option<(u64, u64)>,
    /// Why it could not be read; `backups` is then what was read before.
    problem: Option<String>,
}

struct Found {
    id: String,
    time: Timestamp,
    full: bool,
    look: Look,
}

#[cfg(unix)]
impl Known {
    /// The bytes the backups take, and when the newest complete one was made, as last read.
    pub(crate) fn kept(&self) -> (Option<u64>, Option<Timestamp>) {
        let Some(list) = &self.list else {
            return (None, None);
        };
        let good = list.backups.iter().filter(|b| b.complete);
        (list.bytes, good.filter_map(|b| Timestamp::parse(&b.time)).max())
    }
}

/// Read the list again, on a thread of its own: at once, or (`!now`) only
/// when the last reading is old. One reading at a time.
pub(crate) fn refresh(desk: &Arc<BackupDesk>, now: bool) {
    let (target, generation) = {
        let mut state = desk.now();
        let Some(target) = state.target.clone().filter(|_| desk.tool.is_some()) else {
            return;
        };
        if state.restore.reading {
            state.restore.again |= now;
            return;
        }
        if !now && state.restore.list.as_ref().is_some_and(|l| l.read.elapsed() < FRESH) {
            return;
        }
        state.restore.reading = true;
        (target, state.generation)
    };
    let desk = desk.clone();
    std::thread::spawn(move || {
        loop {
            let (found, bytes, disk) = (target.backups(), target.bytes().ok(), disk_for(target.dir()));
            let mut state = desk.now();
            // Another folder was set meanwhile: this is not about it.
            if state.generation != generation {
                return;
            }
            let known = &mut state.restore;
            let (backups, problem) = match found {
                Ok(backups) => (backups, None),
                Err(e) => (known.list.take().map(|l| l.backups).unwrap_or_default(), Some(e.to_string())),
            };
            known.list = Some(List {
                read: Instant::now(),
                backups,
                bytes,
                disk,
                problem,
            });
            drop(state);
            if target.may_copy_into_storage() {
                ask_originals(&desk, &target, generation);
            }
            let mut state = desk.now();
            if state.generation != generation {
                return;
            }
            let known = &mut state.restore;
            if !std::mem::take(&mut known.again) {
                known.reading = false;
                return;
            }
        }
    });
}

/// Ask restic for the bytes of the originals of the backups that are not listed with them, newest
/// first, and keep each as it is found. One that fails stays unknown.
fn ask_originals(desk: &BackupDesk, target: &Target, generation: u64) {
    let lacking: Vec<Listed> = {
        let state = desk.now();
        let known = &state.restore;
        let backups = known.list.iter().flat_map(|list| &list.backups);
        backups
            .filter(|b| b.originals_bytes.is_none() && !known.originals.contains_key(&b.backup_id))
            .cloned()
            .collect()
    };
    for backup in lacking {
        let found = target.originals_bytes(&backup);
        let mut state = desk.now();
        if state.generation != generation {
            return;
        }
        if let Ok(bytes) = found {
            state.restore.originals.insert(backup.backup_id, bytes);
        }
        // There are newer backups to be read first.
        if state.restore.again {
            return;
        }
    }
}

/// The external libraries whose files a backup holds, with the bytes of them all.
fn external(backup: &Listed, libraries: &[LibraryDoc]) -> (Vec<String>, u64) {
    let name = |part: &str| {
        let lib = libraries.iter().find(|lib| is_part_of(part, lib));
        lib.map_or_else(|| part.to_owned(), |lib| lib.slug.to_string())
    };
    let parts = || {
        backup
            .parts
            .iter()
            .filter_map(|p| Some((p.part.strip_prefix("external:")?, p.bytes)))
    };
    (
        parts().map(|(part, _)| name(part)).collect(),
        parts().filter_map(|(_, bytes)| bytes).sum(),
    )
}

/// `GET /api/backup/backups`: the backups of this data directory that can be
/// restored, newest first, and the room they take. `looking`: a reading is
/// under way, and this is the one before it, or nothing yet.
pub(crate) async fn backups(State(app): State<Arc<App>>) -> Response {
    refresh(&app.backup, false);
    let state = app.backup.now();
    let mut out = json!({ "looking": state.restore.reading });
    if app.backup.tool.is_some() && state.target.as_ref().is_some_and(|t| t.may_copy_into_storage()) {
        out["into_storage"] = true.into();
    }
    if let Some(list) = &state.restore.list {
        let now = app.libraries.now();
        let shown: Vec<Value> = (list.backups.iter())
            .map(|b| {
                let mut one = json!({ "backup_id": b.backup_id, "time": b.time, "complete": b.complete });
                if let Some(f) = b.figures {
                    one["figures"] = serde_json::to_value(f).expect("figures serialise");
                }
                let asked = || state.restore.originals.get(&b.backup_id).copied();
                if let Some(bytes) = b.originals_bytes.or_else(asked) {
                    one["originals_bytes"] = bytes.into();
                }
                let (libraries, bytes) = external(b, &now);
                if !libraries.is_empty() {
                    one["external"] = json!({ "libraries": libraries, "bytes": bytes });
                }
                one
            })
            .collect();
        out["backups"] = shown.into();
        if let Some(bytes) = list.bytes {
            out["bytes"] = bytes.into();
        }
        // The disk is the computer's, which may not be the administrator's to see (`[fixed]`).
        if let Some((total, free)) = list.disk
            && !app.fixed.holds(fotela_core::Fixable::Computer)
        {
            out["disk"] = json!({ "total": total, "free": free });
        }
        if let Some(problem) = &list.problem {
            out["problem"] = problem.as_str().into();
        }
    }
    answer(StatusCode::OK, out)
}

fn conflict(message: impl Into<Message>) -> Response {
    Failure(StatusCode::CONFLICT, message.into()).into_response()
}

/// A job of this module, and the folder it reads.
struct Job {
    desk: Arc<BackupDesk>,
    /// `None` once the job has ended.
    ticket: Option<Ticket>,
    target: Arc<Target>,
    generation: u64,
}

impl Job {
    /// Take the desk, or for putting back and copying the place beside it. `Err`: the
    /// answer that refuses the request.
    fn begin(app: &App, kind: Kind, busy: &'static str) -> Result<Job, Box<Response>> {
        if app.writer.stopped() {
            let stopped = Error::Environment("the writer has stopped".into());
            return Err(Box::new(fail_stop(app, &stopped).into_response()));
        }
        let desk = app.backup.clone();
        if desk.tool.is_none() {
            let none = Message::coded(code::NO_BACKUP_TOOL, "this build came without restic");
            return Err(Box::new(Failure(StatusCode::SERVICE_UNAVAILABLE, none).into_response()));
        }
        let mut now = desk.now();
        if now.setting {
            return Err(Box::new(conflict("the backup folder is being set")));
        }
        let Some(target) = now.target.clone() else {
            return Err(Box::new(conflict("no backup folder is set")));
        };
        // It holds no job yet, and says of itself what the desk would.
        if now.copying_ahead() {
            return Err(Box::new(conflict("a backup is running")));
        }
        if let Some(busy) = now.restore.busy {
            return Err(Box::new(conflict(busy)));
        }
        let ticket = match kind {
            Kind::PutBack | Kind::Copy => desk.jobs.begin_beside(kind),
            _ => desk.jobs.begin(kind, None),
        };
        let ticket = ticket.map_err(|running| Box::new(conflict(running)))?;
        now.restore.busy = Some(busy);
        let generation = now.generation;
        drop(now);
        Ok(Job {
            desk,
            ticket: Some(ticket),
            target,
            generation,
        })
    }

    fn ticket(&self) -> &Ticket {
        self.ticket.as_ref().expect("the job has not ended")
    }

    /// The flag goes before the job is said to have ended: the next one sets it again.
    fn ended(&mut self) -> Option<Ticket> {
        let ticket = self.ticket.take()?;
        let mut now = self.desk.now();
        now.restore.busy = None;
        now.restore.copying_to.clear();
        drop(now);
        Some(ticket)
    }

    fn end(mut self, ok: bool, summary: String, findings: Option<Value>) {
        if !ok {
            self.desk
                .log(&format!("error: {summary}"), "error: a job with the backup went wrong");
        }
        if let Some(ticket) = self.ended() {
            ticket.end_with(ok, summary, findings);
        }
    }

    /// Refused before anything was done.
    fn withdraw(mut self) {
        if let Some(ticket) = self.ended() {
            ticket.withdraw();
        }
    }

    /// Run `work` on a thread of its own until it ends, told to stop when the
    /// writer stops. Whatever it panics with ends the job as abandoned.
    fn run(self, writer: Writer, work: impl FnOnce(Job) + Send + 'static) {
        let stop = self.desk.stop.clone();
        tokio::spawn(async move {
            let watched = tokio::spawn(stop_with(stop, writer));
            let _ = tokio::task::spawn_blocking(move || work(self)).await;
            watched.abort();
        });
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // A ticket still here ends its job as abandoned.
        drop(self.ended());
    }
}

fn object(body: &[u8], keys: &[&str]) -> Result<serde_json::Map<String, Value>, String> {
    let value: Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let Value::Object(object) = value else {
        return Err("the body is not a JSON object".into());
    };
    only_keys(&object, keys)?;
    Ok(object)
}

fn text(object: &serde_json::Map<String, Value>, name: &str) -> Result<Option<String>, String> {
    match object.get(name) {
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("\"{name}\" is not a string")),
        None => Ok(None),
    }
}

// ---- Looking for what is missing, and putting it back ----------------------------------------

/// `POST /api/backup/look` `{"full"}`: look for originals and sidecars that
/// are missing or damaged, and for a backup that has them. Changes nothing.
pub(crate) async fn look(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let full = match object(&body, &["full"]).map(|o| o.get("full").cloned()) {
        Ok(Some(Value::Bool(full))) => full,
        Ok(Some(_)) => return bad_request("\"full\" is not true or false".into()),
        Ok(None) => return bad_request("\"full\" is missing".into()),
        Err(message) => return bad_request(message),
    };
    let job = match Job::begin(&app, Kind::Look, "missing files are being looked for") {
        Ok(job) => job,
        Err(refusal) => return *refusal,
    };
    // What was found before is of before.
    job.desk.now().restore.look = None;
    let writer = app.writer.clone();
    job.run(app.writer.clone(), move |job| {
        let found = fotela_core::backup::look(
            &writer,
            &job.target,
            full,
            &|done, total| job.ticket().progress(done, total),
            &job.desk.stop,
        );
        match found {
            Ok(look) => {
                let (lost, held) = (look.lost().len(), look.held());
                let summary = match lost {
                    0 => "nothing is missing".to_owned(),
                    lost => format!("{lost} missing or damaged, {held} of them in a backup"),
                };
                let mut now = job.desk.now();
                if now.generation == job.generation {
                    now.restore.look = Some(Found {
                        id: look_id(),
                        time: time_now(),
                        full,
                        look,
                    });
                }
                drop(now);
                job.end(true, summary, None);
            }
            Err(e) => job.end(false, e.to_string(), None),
        }
    });
    answer(StatusCode::ACCEPTED, json!({}))
}

/// No secret: it only tells one look from another, also after a restart.
fn look_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LOOKS: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{nanos:x}-{}", LOOKS.fetch_add(1, Ordering::Relaxed))
}

/// `GET /api/backup/look`: what the last look found; `{}` when there is none.
pub(crate) async fn found(State(app): State<Arc<App>>) -> Response {
    let now = app.backup.now();
    let Some(found) = &now.restore.look else {
        return answer(StatusCode::OK, json!({}));
    };
    let mut lost = found.look.lost();
    let count = lost.len();
    let damaged = lost.iter().filter(|l| l.wrong == "damaged").count();
    let remade = lost.iter().filter(|l| l.remade.is_some()).count();
    let bare = lost.iter().filter(|l| l.remade == Some("bare")).count();
    // What cannot be put back is what a person must know of first.
    lost.sort_by_key(|l| (l.backup.is_some(), l.remade.is_some()));
    lost.truncate(MAX_FINDINGS);
    let body = json!({
        "look_id": found.id,
        "time": found.time,
        "full": found.full,
        "count": count,
        "damaged": damaged,
        "held": found.look.held(),
        "remade": remade,
        "bare": bare,
        "again": found.look.again(),
        "files": lost,
    });
    answer(StatusCode::OK, body)
}

/// `POST /api/backup/put-back` `{"look_id"}`: put back what that look found.
/// 409 when it is not the last one, or was put back already.
pub(crate) async fn put_back(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let asked = match object(&body, &["look_id"]).and_then(|o| text(&o, "look_id")) {
        Ok(Some(id)) => id,
        Ok(None) => return bad_request("\"look_id\" is missing".into()),
        Err(message) => return bad_request(message),
    };
    let job = match Job::begin(&app, Kind::PutBack, "missing files are being put back") {
        Ok(job) => job,
        Err(refusal) => return *refusal,
    };
    let taken = job.desk.now().restore.look.take_if(|found| found.id == asked);
    let Some(mut found) = taken else {
        job.withdraw();
        return conflict("this is not what was found last; look for missing files again");
    };
    let writer = app.writer.clone();
    job.run(app.writer.clone(), move |job| {
        let put = found.look.put_back(
            &job.target,
            &writer,
            &|done, total| job.ticket().progress(done, total),
            &job.desk.stop,
        );
        match put {
            Ok(PutBack {
                done, ended: Some(why), ..
            }) => {
                // The rest can be asked for again, also what only a look that read everything found.
                let mut now = job.desk.now();
                if now.generation == job.generation {
                    now.restore.look = Some(found);
                }
                drop(now);
                job.end(false, format!("{done} put back, and then it ended: {why}"), None);
            }
            Ok(PutBack {
                done,
                bare,
                left,
                ended: None,
            }) => {
                let summary = match left.len() {
                    0 => format!("{done} put back"),
                    left => format!("{done} put back, {left} not"),
                };
                let shown = &left[..left.len().min(MAX_FINDINGS)];
                let findings = json!({ "done": done, "bare": bare, "left": shown, "left_count": left.len() });
                job.end(left.is_empty(), summary, Some(findings));
            }
            Err(e) => job.end(false, e.to_string(), None),
        }
    });
    answer(StatusCode::ACCEPTED, json!({}))
}

// ---- A copy in a new folder ------------------------------------------------------------------

struct Asked {
    backup_id: String,
    dir: PathBuf,
    external_dir: Option<PathBuf>,
    password: String,
    /// Where the originals go, when not into the new data directory.
    storage: Option<Access>,
}

/// The six strings of `storage`.
fn parse_storage(mut object: serde_json::Map<String, Value>) -> Result<Access, String> {
    only_keys(&object, &["endpoint", "region", "bucket", "folder", "key_id", "secret"])?;
    let mut needed = |name: &str| match object.remove(name) {
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(format!("\"storage.{name}\" is not a string")),
        None => Err(format!("\"storage.{name}\" is missing")),
    };
    Ok(Access {
        endpoint: needed("endpoint")?,
        region: needed("region")?,
        bucket: needed("bucket")?,
        folder: needed("folder")?,
        key_id: needed("key_id")?,
        secret: Zeroizing::new(needed("secret")?),
    })
}

/// No value is repeated in a message.
fn parse_copy(body: &[u8]) -> Result<Asked, String> {
    let mut object = object(body, &["backup_id", "dir", "external_dir", "password", "storage"])?;
    // Taken out, so that the secret is nowhere else from here on.
    let storage = match object.remove("storage") {
        Some(Value::Object(storage)) => Some(parse_storage(storage)?),
        Some(_) => return Err("\"storage\" is not an object".into()),
        None => None,
    };
    let needed = |name: &str| text(&object, name)?.ok_or(format!("\"{name}\" is missing"));
    let folder = |name: &str, path: String| match Path::new(&path).is_absolute() {
        true => Ok(PathBuf::from(path)),
        false => Err(format!("\"{name}\" must be an absolute path")),
    };
    Ok(Asked {
        backup_id: needed("backup_id")?,
        dir: folder("dir", needed("dir")?)?,
        external_dir: text(&object, "external_dir")?
            .map(|path| folder("external_dir", path))
            .transpose()?,
        password: needed("password")?,
        storage,
    })
}

/// `POST /api/backup/copy` `{"backup_id", "dir", "external_dir"?, "password",
/// "storage"?}`: restore a backup into a new data directory, which is opened
/// and checked and which this server does not use. With `storage` its
/// originals go there, and the answer comes once the storage was tried.
pub(crate) async fn copy(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let asked = match parse_copy(&body) {
        Ok(asked) => asked,
        Err(message) => return bad_request(message),
    };
    // Only a person who proved who they are just now may have the server write to a folder.
    let refusal = "log in to copy a backup";
    if let Some(refusal) = password_again(&app, &identity, &peer, &headers, asked.password.clone(), refusal).await {
        return refusal;
    }
    let job = match Job::begin(&app, Kind::Copy, "a backup is being copied") {
        Ok(job) => job,
        Err(refusal) => return *refusal,
    };
    // A task of its own: a client that goes away does not stop it half way.
    match tokio::spawn(start_copy(app, job, asked)).await {
        Ok(response) => response,
        Err(_) => abandoned(),
    }
}

/// The path that `dir` has, or will have once it is made in the folder it is in.
fn real(dir: &Path) -> PathBuf {
    let made = || Some(dir.parent()?.canonicalize().ok()?.join(dir.file_name()?));
    dir.canonicalize().ok().or_else(made).unwrap_or_else(|| dir.to_owned())
}

/// Refuses a folder that would be watched, or be an external library's, where a copy is being made:
/// it would be imported from, and perhaps emptied. `dir` is the path it really has. Asked on the
/// writer, just before the folder is recorded.
pub(crate) fn refuse_copying_to(desk: &BackupDesk, dir: &Path) -> fotela_core::Result<()> {
    let state = desk.now();
    let mut to = state.restore.copying_to.iter();
    match to.any(|to| to.starts_with(dir) || dir.starts_with(to)) {
        true => Err(Error::Rejected(format!(
            "{} overlaps the folder a backup is being copied to",
            dir.display()
        ))),
        false => Ok(()),
    }
}

/// Where a copy's originals go, as it is told: without the key.
fn place(endpoint: &str, region: &str, bucket: &str, folder: &str) -> Value {
    json!({ "endpoint": endpoint, "region": region, "bucket": bucket, "folder": folder })
}

/// A refusal of a storage that says what is to be changed.
fn code_of(at: At) -> &'static str {
    match at {
        At::Silent => code::STORAGE_SILENT,
        At::Address => code::STORAGE_ADDRESS,
        At::Region => code::STORAGE_REGION,
        At::Bucket => code::STORAGE_BUCKET,
        At::Used => code::STORAGE_USED,
        At::Folder => code::STORAGE_FOLDER,
        At::Key => code::STORAGE_KEY,
        At::Replaces => code::STORAGE_REPLACES,
    }
}

async fn start_copy(app: Arc<App>, job: Job, asked: Asked) -> Response {
    let (listed, reading, originals) = {
        let now = job.desk.now();
        let list = now.restore.list.as_ref();
        (
            list.and_then(|l| l.backups.iter().find(|b| b.backup_id == asked.backup_id).cloned()),
            now.restore.reading,
            now.restore.originals.get(&asked.backup_id).copied(),
        )
    };
    let Some(listed) = listed else {
        job.withdraw();
        if reading {
            return conflict("the backup folder is still being read; try again in a moment");
        }
        return bad_request("there is no such backup in the backup folder".into());
    };
    let storage = (asked.storage.as_ref()).map(|to| place(&to.endpoint, &to.region, &to.bucket, &to.folder));
    if let Some(to) = &asked.storage {
        job.ticket().storage(to.bucket.clone(), to.folder.clone());
    }
    // Before the rules are read on the writer, where a folder is added too: whichever comes second is refused.
    let given = [Some(asked.dir.clone()), asked.external_dir.clone()];
    let Ok(to) = tokio::task::spawn_blocking(move || given.iter().flatten().map(|dir| real(dir)).collect()).await else {
        return abandoned();
    };
    job.desk.now().restore.copying_to = to;
    let writer = app.writer.clone();
    let rules = tokio::task::spawn_blocking(move || {
        writer.run(|inst| inst.copy_folder_rules().map_err(|e| Error::Rejected(e.to_string())))
    })
    .await;
    let rules = match rules {
        Ok(Ok(rules)) => rules,
        Ok(Err(e)) => {
            job.withdraw();
            return refused(&app, &e);
        }
        Err(_) => return abandoned(),
    };
    // Off the writer: a folder on a share that hangs holds only this job up.
    let target = job.target.clone();
    let checked = tokio::task::spawn_blocking(move || {
        let dir = rules.check_copy(&asked.dir)?;
        let external_dir = match &asked.external_dir {
            Some(_) if external(&listed, &[]).0.is_empty() => {
                return Err(Error::Rejected("this backup holds no files of external libraries".into()));
            }
            Some(external) => Some(rules.check_copy(external)?),
            None => None,
        };
        if let Some(external) = &external_dir
            && (external.starts_with(&dir) || dir.starts_with(external))
        {
            return Err(Error::Rejected("the two folders must not contain one another".into()));
        }
        // How much goes to the storage instead of this disk. Not known: all it could be.
        let elsewhere = asked.storage.as_ref().map(|_| {
            let found = originals.or_else(|| target.originals_bytes(&listed).ok());
            found.unwrap_or_else(|| listed.figures.map_or(0, |f| f.bytes))
        });
        room(&listed, elsewhere, &dir, external_dir.as_deref())?;
        Ok((asked, listed, dir, external_dir))
    })
    .await;
    let (mut asked, listed, dir, external_dir) = match checked {
        Ok(Ok(checked)) => checked,
        Ok(Err(e)) => {
            job.withdraw();
            return bad_request(e.to_string());
        }
        Err(_) => return abandoned(),
    };
    if storage.is_some() {
        job.ticket().step("try", 0, 0);
    }
    // Never on the writer: it waits for the storage.
    let (target, stop) = (job.target.clone(), job.desk.stop.clone());
    let prepared = tokio::task::spawn_blocking(move || {
        let to = CopyTo {
            at: &listed.backup_id,
            target: &dir,
            external_to: external_dir.as_deref(),
            storage: asked.storage.take(),
        };
        (target.prepare_copy(to, &stop), asked, listed)
    })
    .await;
    let (prepared, asked, listed) = match prepared {
        Ok((Ok(prepared), asked, listed)) => (prepared, asked, listed),
        Ok((Err(why), ..)) => {
            job.withdraw();
            let message = why.error.to_string();
            let message = match why.at {
                Some(at) => Message::coded(code_of(at), message),
                None => message.into(),
            };
            return Failure(StatusCode::BAD_REQUEST, message).into_response();
        }
        Err(_) => return abandoned(),
    };
    job.run(app.writer.clone(), move |job| {
        // The bytes it has come to: the job's own count is of files at the end.
        let come = Mutex::new((0, 0));
        let moving = if storage.is_some() { "send" } else { "copy" };
        if storage.is_some() {
            // Tried: no longer that, though nothing is told as sent yet.
            job.ticket().step(moving, 0, 0);
        }
        let how = Copying {
            waiting: &|_| {},
            progress: &|p: Progress| {
                if p.files_total > 0 {
                    job.ticket().step("check", p.files_done, p.files_total);
                } else {
                    *come.lock().unwrap_or_else(|e| e.into_inner()) = (p.bytes_done, p.bytes_total);
                    job.ticket().step(moving, p.bytes_done, p.bytes_total);
                }
            },
            stop: &job.desk.stop,
        };
        // The folders as they were given, not as the system resolves them.
        match prepared.make(&how) {
            Ok(report) => {
                let (ok, summary) = said(&report);
                let findings = copied(&report, &asked);
                job.end(ok, summary, Some(findings));
            }
            Err(not_made) => {
                let mut findings = json!({ "dir": asked.dir, "time": listed.time });
                if let Some(storage) = storage {
                    let (done, total) = *come.lock().unwrap_or_else(|e| e.into_inner());
                    findings["backup_id"] = listed.backup_id.into();
                    findings["storage"] = storage;
                    findings["sent"] = not_made.sent.into();
                    findings["silent"] = not_made.silent.into();
                    findings["done"] = done.into();
                    findings["total"] = total.into();
                }
                job.end(false, not_made.error.to_string(), Some(findings));
            }
        }
    });
    answer(StatusCode::ACCEPTED, json!({}))
}

/// As the page writes sizes, in steps of 1000.
fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

/// Refused when a disk has less free than what goes there and 5% more. What
/// is not known refuses nothing. `elsewhere`: the bytes of the originals, when
/// they go to a storage.
fn room(listed: &Listed, elsewhere: Option<u64>, dir: &Path, external_dir: Option<&Path>) -> fotela_core::Result<()> {
    let Some(figures) = listed.figures else { return Ok(()) };
    let theirs = external(listed, &[]).1;
    let mut here = figures.bytes.saturating_sub(theirs);
    if let Some(originals) = elsewhere {
        here = here.saturating_sub(originals);
        // Those among restic's files pass through this disk.
        if listed.originals_bytes.is_none() {
            here = here.saturating_add(PASSING);
        }
    }
    let mut needed = vec![(dir, here)];
    match external_dir {
        Some(external) if same_disk(dir, external) => needed[0].1 += theirs,
        Some(external) => needed.push((external, theirs)),
        None => {}
    }
    for (dir, bytes) in needed {
        let wanted = bytes.saturating_add(bytes / 20);
        if let Some((_, free)) = disk_for(dir)
            && free < wanted
        {
            return Err(Error::Rejected(format!(
                "there is not enough room for the copy in {}: it needs {} and {} are free",
                dir.display(),
                gigabytes(wanted),
                gigabytes(free)
            )));
        }
    }
    Ok(())
}

/// The errors of the check, without those of the originals that were not sent: they are told apart.
fn errors_besides(report: &RestoreReport) -> usize {
    let not_sent: HashSet<(&str, &str)> = not_sent(report)
        .iter()
        .map(|one| (one.library.as_str(), one.file.as_str()))
        .collect();
    let errors = report.verify.errors.iter();
    errors
        .filter(|e| !not_sent.contains(&(e.library.as_str(), e.subject.as_str())))
        .count()
}

fn not_sent(report: &RestoreReport) -> &[NotSent] {
    report.in_storage.as_ref().map_or(&[], |sent| &sent.not_sent)
}

fn said(report: &RestoreReport) -> (bool, String) {
    let unsent = not_sent(report).len();
    if unsent > 0 {
        return (false, format!("copied; {unsent} photos were not sent"));
    }
    match (&report.not_checked, errors_besides(report)) {
        (Some(why), _) => (true, format!("copied, not checked: {why}")),
        (None, 0) => (true, "copied and checked".into()),
        (None, errors) => (false, format!("copied; the check found {errors} errors")),
    }
}

fn copied(report: &RestoreReport, asked: &Asked) -> Value {
    let mut out = json!({
        "dir": asked.dir,
        "external_dir": asked.external_dir,
        "time": report.time,
        "complete": report.complete,
        "made": true,
        "not_checked": report.not_checked,
        "errors": errors_besides(report),
        "watched": report.watched.len(),
        "listening_set_aside": report.listening_set_aside,
        "search_helper_set_aside": report.search_helper_set_aside,
        "workers_set_aside": report.workers_set_aside,
        "fixed_set_aside": report.fixed_set_aside,
        "operator_set_aside": report.operator_set_aside,
        "sign_in_set_aside": report.sign_in_set_aside,
        "originals_set_aside": report.originals_set_aside,
        "external_not_restored": report.external_not_restored,
    });
    if let Some(sent) = &report.in_storage {
        out["storage"] = place(&sent.endpoint, &sent.region, &sent.bucket, &sent.folder);
        out["not_sent"] = json!(sent.not_sent[..sent.not_sent.len().min(MAX_NOT_SENT)]);
        out["not_sent_count"] = sent.not_sent.len().into();
    }
    out
}
