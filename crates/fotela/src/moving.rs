//! Moving a library in from another photo service, as an administrator starts, follows and stops
//! it from the page (OpenSpec `import-sources`, D16, D23 and D24).
//!
//! A run is [`bring`] on a thread of its own, the check or the import. It is no job of the desk
//! ([`Jobs`](crate::console::Jobs)): it can take hours, and a backup, a scan or a new library do
//! not wait for it. What it writes it writes in short jobs of the writer thread, batch by batch, as
//! an upload does. One runs at a time.
//!
//! Nothing a source does reaches the writer: trouble with it is a line of the report.
//!
//! An import that a restart cut short goes on by itself ([`go_on`]). What it needs for that, and how
//! the last run ended, is kept in `db/moving.json` ([`Record`]), written when an import begins and
//! when a run ends: a signal ends the process at once on a local disk, so there is no later moment.
//! No place in the export is kept. Running again is always safe: what is in already is read again,
//! to be sure that it is the same, and not copied again.
//!
//! [`bring`]: fotela_core::bring::bring

use crate::auth::Identity;
use crate::console::{MAX_FINDINGS, time_now};
use crate::interim::Peer;
use crate::login::{asked_account, bad_request, password_again};
use crate::serve::{App, Failure, fail_stop, only_keys};
use crate::session::Kept;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::bring::{BringReport, Progress, STOPPED, Step, bring};
use fotela_core::{Error, Writer};
use fotela_protocol::Timestamp;
use fotela_sources::{About, Entry, FileRef, Item, OFFERED, Overview, Source, Stop, Trouble};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The version of the kept file.
const RECORD_VERSION: u32 = 1;
/// So often in a row an import goes on by itself without lasting [`LASTED`]: one that ends the server
/// each time must not keep it from ever running.
const TRIES: u32 = 3;
/// Once it has gone on for so long, it was not the import that ended the server at once.
const LASTED: Duration = Duration::from_secs(60);

/// What a run is of. The same as the last run's needs no password again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct What {
    source: String,
    /// As the person gave it.
    folder: String,
    library: String,
}

/// What the page and the reading of a file say to one another, without waiting for the next batch:
/// one video can take minutes.
#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    bytes: AtomicU64,
}

struct Running {
    /// Counted since the server started: two short runs can end in the same second.
    run: u64,
    what: What,
    apply: bool,
    started: Timestamp,
    /// It began before the server last started.
    resumed: bool,
    progress: Progress,
    shared: Arc<Shared>,
}

impl Running {
    fn new(run: u64, what: What, apply: bool, started: Timestamp, resumed: bool) -> Self {
        Running {
            run,
            what,
            apply,
            started,
            resumed,
            // Before the importer first says anything it is asking the source.
            progress: Progress {
                step: Step::Listing,
                done: 0,
                total: 0,
            },
            shared: Arc::default(),
        }
    }
}

/// An import that has begun and not ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Going {
    what: What,
    started: Timestamp,
    /// How often it went on by itself since it last lasted.
    tries: u32,
}

/// The kept file. It names a folder and holds a report, so it is sealed as the sessions are.
#[derive(Serialize, Deserialize)]
struct Record {
    version: u32,
    runs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    going: Option<Going>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<Last>,
}

/// How a run ended.
enum End {
    /// Through, or as far as the report says.
    Report(Box<BringReport>),
    /// The folder is not the service's export.
    Refused(String),
    /// The library's trouble, or a panic.
    Failed(String),
}

#[derive(Clone, Serialize, Deserialize)]
struct Last {
    run: u64,
    what: What,
    apply: bool,
    started: Timestamp,
    finished: Timestamp,
    /// It went on after a restart: its report counts from there.
    resumed: bool,
    /// `report`, `refused` or `failed`, and what is answered under it.
    end: (String, Value),
    /// The person stopped it.
    asked: bool,
    /// Free on the library's disk when it ended.
    free: Option<u64>,
    /// Nobody gave the password for it since the server started.
    #[serde(skip, default = "yes")]
    from_before: bool,
}

fn yes() -> bool {
    true
}

#[derive(Default)]
struct Now {
    running: Option<Running>,
    last: Option<Last>,
    /// The import a restart is to go on with: the one that runs, or that ran when the server ended.
    going: Option<Going>,
    /// The number of the newest run.
    runs: u64,
}

/// The run that goes on, and how the last one ended.
#[derive(Default)]
pub(crate) struct Moves {
    now: Mutex<Now>,
    kept: Option<Kept>,
}

/// The source as the importer gets it: what is read is counted, and once the person has stopped the
/// run it is gone, also in the middle of a file.
struct Watched {
    inner: Box<dyn Source>,
    shared: Arc<Shared>,
}

impl Watched {
    fn go_on(&self) -> Result<(), Stop> {
        if self.shared.stop.load(Ordering::Relaxed) {
            Err(Stop(STOPPED.into()))
        } else {
            Ok(())
        }
    }
}

struct Counted<'a> {
    inner: Box<dyn std::io::Read + Send + 'a>,
    shared: &'a Shared,
}

impl std::io::Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.shared.stop.load(Ordering::Relaxed) {
            return Err(std::io::Error::other(STOPPED));
        }
        let n = self.inner.read(buf)?;
        self.shared.bytes.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

impl Source for Watched {
    fn about(&self) -> About {
        self.inner.about()
    }

    fn look(&mut self) -> Result<Overview, Stop> {
        self.go_on()?;
        self.inner.look()
    }

    fn next(&mut self) -> Result<Vec<Item>, Stop> {
        self.go_on()?;
        self.inner.next()
    }

    fn open(&self, file: &FileRef) -> Result<Box<dyn std::io::Read + Send + '_>, Trouble> {
        self.go_on().map_err(Trouble::Stop)?;
        Ok(Box::new(Counted {
            inner: self.inner.open(file)?,
            shared: &self.shared,
        }))
    }
}

impl Moves {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// With what the file holds. One that is missing, cannot be read or is of another version is
    /// nothing: the person starts the import again, and it brings what is missing.
    ///
    /// An import that a restart cut short runs from here on, before the first request can ask, so
    /// that no page finds none and stops asking; [`go_on`] gives it its thread.
    pub(crate) fn load(kept: Kept) -> Self {
        let read = kept.read().unwrap_or_else(|e| {
            eprintln!("warning: the last import from another service cannot be read: {e}");
            None
        });
        let record = read.and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok());
        let now = record.filter(|r| r.version == RECORD_VERSION).map(|r| {
            let runs = r.runs + u64::from(r.going.is_some());
            let running = r
                .going
                .as_ref()
                .map(|g| Running::new(runs, g.what.clone(), true, g.started, true));
            Now {
                running,
                last: r.last,
                going: r.going,
                runs,
            }
        });
        Moves {
            now: Mutex::new(now.unwrap_or_default()),
            kept: Some(kept),
        }
    }

    /// Under the lock, so that the file is never older than what is answered.
    fn keep(&self, now: &Now) {
        let Some(kept) = &self.kept else { return };
        let record = Record {
            version: RECORD_VERSION,
            runs: now.runs,
            going: now.going.clone(),
            last: now.last.clone(),
        };
        let written = serde_json::to_vec(&record).map_err(|e| e.to_string());
        if let Err(e) = written.and_then(|bytes| kept.replace(&bytes)) {
            eprintln!("warning: an import from another service would not go on after a restart: {e}");
        }
    }

    /// Whether the run that goes on, or the last one, is of this: the password was given for it.
    /// `asks`: there is a password to ask. Without one, only what was started since the server did
    /// counts: a server started again with `--no-login` reads no folder for whoever reaches it.
    fn known(&self, what: &What, asks: bool) -> bool {
        let now = self.now();
        let running = now.running.as_ref().is_some_and(|r| r.what == *what && (asks || !r.resumed));
        running || now.last.as_ref().is_some_and(|l| l.what == *what && (asks || !l.from_before))
    }

    /// Start a run on a thread of its own. `Err`: one runs already.
    fn start(
        self: &Arc<Self>,
        writer: Writer,
        source: Box<dyn Source>,
        what: What,
        apply: bool,
        names_nothing: bool,
        free: impl FnOnce() -> Option<u64> + Send + 'static,
    ) -> Result<(), String> {
        self.begin(writer, source, what, apply, false, names_nothing, free)
    }

    /// `resumed`: the import a restart cut short, which [`Moves::load`] has put there.
    #[expect(clippy::too_many_arguments, reason = "two callers, and each value is said once")]
    fn begin(
        self: &Arc<Self>,
        writer: Writer,
        source: Box<dyn Source>,
        what: What,
        apply: bool,
        resumed: bool,
        names_nothing: bool,
        free: impl FnOnce() -> Option<u64> + Send + 'static,
    ) -> Result<(), String> {
        let shared = {
            let mut now = self.now();
            if !resumed {
                if now.running.is_some() {
                    return Err("photos are being moved in already; stop that first, or wait until it is through".into());
                }
                let started = time_now();
                now.runs += 1;
                now.running = Some(Running::new(now.runs, what.clone(), apply, started, false));
                if apply {
                    now.going = Some(Going {
                        what: what.clone(),
                        started,
                        tries: 0,
                    });
                    self.keep(&now);
                }
            } else if let Some(going) = now.going.as_mut() {
                going.tries += 1;
                self.keep(&now);
            }
            let running = now.running.as_ref().ok_or("there is no import to go on with")?;
            running.shared.clone()
        };
        let moves = self.clone();
        let run = move || {
            let mut source = Watched {
                inner: source,
                shared: shared.clone(),
            };
            let began = Instant::now();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                bring(&writer, &mut source, &what.library, apply, &mut |progress| {
                    moves.came_to(progress, began.elapsed() >= LASTED);
                    !shared.stop.load(Ordering::Relaxed)
                })
            }));
            let end = match result {
                // Nothing was listed, and not because the person stopped it.
                Ok(Ok(BringReport {
                    stopped: Some(why),
                    files,
                    ..
                })) if files.total == 0 && !shared.stop.load(Ordering::Relaxed) => match resumed {
                    false => End::Refused(why),
                    // It was one before: its disk may only be away.
                    true => End::Failed(why),
                },
                Ok(Ok(report)) => End::Report(Box::new(report)),
                Ok(Err(e)) => End::Failed(e.to_string()),
                Err(_) => End::Failed("an unexpected error; see what the server printed".into()),
            };
            if let End::Failed(why) = &end
                && !crate::signals::stopping()
            {
                // It names files of the export.
                let why = if names_nothing { "the page says why" } else { why.as_str() };
                eprintln!("error: moving in: {why}");
            }
            // The server ends, not the import: it goes on at the next start.
            if apply && !shared.stop.load(Ordering::Relaxed) && (writer.stopped() || crate::signals::stopping()) {
                return;
            }
            moves.finish(end, free());
        };
        let thread = std::thread::Builder::new().name("fotela-moving".into()).spawn(run);
        if let Err(e) = thread {
            // One that was to go on is ended by [`go_on`], with this as the reason.
            if !resumed {
                let mut now = self.now();
                now.running = None;
                now.going = None;
                self.keep(&now);
            }
            return Err(format!("no thread could be started: {e}"));
        }
        Ok(())
    }

    /// How far the run is; `lasted`: it runs for [`LASTED`] already.
    fn came_to(&self, progress: Progress, lasted: bool) {
        let mut now = self.now();
        if let Some(running) = now.running.as_mut() {
            running.progress = progress;
        }
        if lasted && now.going.as_ref().is_some_and(|g| g.tries > 0) {
            now.going.as_mut().expect("just seen").tries = 0;
            self.keep(&now);
        }
    }

    fn finish(&self, end: End, free: Option<u64>) {
        let mut now = self.now();
        if let Some(running) = now.running.take() {
            let end = match end {
                End::Report(report) => ("report", cut(&report)),
                End::Refused(why) => ("refused", why.into()),
                End::Failed(why) => ("failed", why.into()),
            };
            if running.apply {
                now.going = None;
            }
            now.last = Some(Last {
                run: running.run,
                what: running.what,
                apply: running.apply,
                started: running.started,
                finished: time_now(),
                resumed: running.resumed,
                end: (end.0.into(), end.1),
                from_before: running.resumed,
                asked: running.shared.stop.load(Ordering::Relaxed),
                free,
            });
            self.keep(&now);
        }
    }

    /// Whether there was one to stop. It ends within the read it is at, and a restart before that
    /// does not go on with it.
    fn stop(&self) -> bool {
        let mut now = self.now();
        let Some(running) = now.running.as_ref() else {
            return false;
        };
        running.shared.stop.store(true, Ordering::Relaxed);
        if running.apply && now.going.take().is_some() {
            self.keep(&now);
        }
        true
    }

    fn answer(&self) -> Value {
        let now = self.now();
        let of = |run: u64, what: &What, apply: bool, started: Timestamp| {
            json!({
                "run": run,
                "source": what.source,
                "folder": what.folder,
                "library": what.library,
                "apply": apply,
                "started": started,
            })
        };
        let sources = OFFERED
            .iter()
            .map(|e| json!({ "id": e.about.id, "service": e.about.service }));
        let mut out = json!({ "sources": sources.collect::<Vec<_>>() });
        if let Some(r) = &now.running {
            let mut running = of(r.run, &r.what, r.apply, r.started);
            running["stopping"] = r.shared.stop.load(Ordering::Relaxed).into();
            running["bytes_read"] = r.shared.bytes.load(Ordering::Relaxed).into();
            running["progress"] = json!(r.progress);
            if r.resumed {
                running["resumed"] = true.into();
            }
            out["running"] = running;
        }
        if let Some(l) = &now.last {
            let mut last = of(l.run, &l.what, l.apply, l.started);
            last["finished"] = json!(l.finished);
            last["stop_asked"] = l.asked.into();
            last[l.end.0.as_str()] = l.end.1.clone();
            if l.resumed {
                last["resumed"] = true.into();
            }
            if let Some(free) = l.free {
                last["free"] = free.into();
            }
            out["last"] = last;
        }
        out
    }
}

/// The report with its long lists cut: `{"count", "first"}` where a list was.
fn cut(report: &BringReport) -> Value {
    let mut out = json!(report);
    for list in ["/files/not_a_photo", "/files/unreadable", "/albums/new", "/notes"] {
        if let Some(Value::Array(all)) = out.pointer_mut(list).map(Value::take) {
            let first: Vec<Value> = all.iter().take(MAX_FINDINGS).cloned().collect();
            *out.pointer_mut(list).expect("just taken") = json!({ "count": all.len(), "first": first });
        }
    }
    out
}

fn answered(status: StatusCode, body: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// Go on with the import that ran when the server ended, if one did. It was allowed when a person
/// started it with their password; nothing else is started by this. What keeps it from going on is
/// how it ended then, and the page offers to try again.
pub(crate) fn go_on(app: Arc<App>) {
    let (what, tries) = {
        let now = app.moves.now();
        let Some(running) = now.running.as_ref().filter(|r| r.resumed) else {
            return;
        };
        // None: a person was so quick to stop it. It then ends as one they stopped later does.
        (running.what.clone(), now.going.as_ref().map_or(0, |g| g.tries))
    };
    let moves = app.moves.clone();
    let run = move || {
        if let Err(why) = resume(&app, what, tries)
            && !app.writer.stopped()
        {
            app.moves.finish(End::Failed(why), None);
        }
    };
    if let Err(e) = std::thread::Builder::new().name("fotela-moving-on".into()).spawn(run) {
        moves.finish(End::Failed(format!("no thread could be started: {e}")), None);
    }
}

/// `Err`: why it does not go on.
fn resume(app: &Arc<App>, what: What, tries: u32) -> Result<(), String> {
    if tries >= TRIES {
        return Err(format!(
            "the server ended {TRIES} times soon after this import went on by itself, so it waits for you now"
        ));
    }
    if app.look_only.is_on() {
        return Err(fotela_core::Error::LookOnly.to_string());
    }
    if app.fixed.holds(fotela_core::Fixable::Folders) {
        return Err("whoever runs this server has fixed its folders since".into());
    }
    let entry = OFFERED.iter().find(|e| e.about.id == what.source);
    let entry = entry.ok_or_else(|| format!("photos cannot be moved in from {:?}", what.source))?;
    match app.libraries.find(&what.library) {
        None => return Err(format!("no library {:?}", what.library)),
        Some(library) if library.external_root.is_some() => {
            return Err(format!("library {} is an external library", what.library));
        }
        Some(_) => {}
    }
    let rules = app.writer.run(|inst| Ok(inst.export_rules()));
    let rules = rules.and_then(|rules| rules).map_err(|e| e.to_string())?;
    let folder = rules.check(&PathBuf::from(&what.folder)).map_err(|e| e.to_string())?;
    eprintln!("an import from another service goes on after the restart");
    let (source, free) = ((entry.open)(&folder), free_on(app));
    let (writer, quiet) = (app.writer.clone(), app.names_nothing());
    app.moves.begin(writer, source, what, true, true, quiet, free)
}

/// Asks how much is free on the library's disk, where that may be said.
fn free_on(app: &App) -> impl FnOnce() -> Option<u64> + Send + 'static {
    let data_dir = PathBuf::from(&app.started.data_dir);
    let hidden = app.fixed.holds(fotela_core::Fixable::Computer);
    move || crate::resources::disk(&data_dir).filter(|_| !hidden).map(|(_, free)| free)
}

/// `GET /api/admin/migrate`: `sources`, the services there are; `running`; and `last`, how the last
/// run ended: its `report`, or `refused` (the folder is not the service's
/// export), or `failed`.
pub(crate) async fn status(State(app): State<Arc<App>>) -> Response {
    answered(StatusCode::OK, app.moves.answer())
}

struct Asked {
    entry: &'static Entry,
    what: What,
    apply: bool,
    password: Option<String>,
}

/// Nothing here looks at the file system.
fn parse(body: &[u8]) -> Result<Asked, String> {
    let value: Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["source", "folder", "library", "apply", "password"])?;
    let text = |name: &str| match object.get(name) {
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("\"{name}\" is not a string")),
        None => Ok(None),
    };
    let needed = |name: &str| text(name)?.ok_or(format!("\"{name}\" is missing"));
    let source = needed("source")?;
    let entry = OFFERED.iter().find(|e| e.about.id == source);
    let entry = entry.ok_or(format!("\"source\": photos cannot be moved in from {source:?}"))?;
    let folder = needed("folder")?;
    if !PathBuf::from(&folder).is_absolute() {
        return Err("\"folder\" must be an absolute path".into());
    }
    let apply = match object.get("apply") {
        Some(Value::Bool(apply)) => *apply,
        Some(_) => return Err("\"apply\" is not true or false".into()),
        None => return Err("\"apply\" is missing".into()),
    };
    Ok(Asked {
        entry,
        what: What {
            source: entry.about.id.into(),
            folder,
            library: needed("library")?,
        },
        apply,
        password: text("password")?,
    })
}

/// `POST /api/admin/migrate` `{"source", "folder", "library", "apply", "password"?}`: look through an
/// export, or with `apply` import it. 202: it has begun, and `GET /api/admin/migrate` follows it.
/// The password is needed as for a watched folder, since the server reads files outside the data
/// directory, but not for the source, folder and library of the last run.
pub(crate) async fn start(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Asked {
        entry,
        what,
        apply,
        password,
    } = match parse(&body) {
        Ok(asked) => asked,
        Err(message) => return bad_request(message),
    };
    if !app.moves.known(&what, asked_account(&app, &identity).is_some()) {
        let Some(password) = password else {
            return bad_request("\"password\" is missing".into());
        };
        let refused = "log in to move photos in";
        if let Some(refusal) = password_again(&app, &identity, &peer, &headers, password, refused).await {
            return refusal;
        }
    }
    match app.libraries.find(&what.library) {
        None => return bad_request(format!("no library {:?}", what.library)),
        Some(library) if library.external_root.is_some() => {
            return bad_request(format!(
                "library {} is an external library: its files stay where they are, and nothing can be brought into it",
                what.library
            ));
        }
        Some(_) => {}
    }
    // The rules are asked of the writer, the folder is looked at off it.
    let writer = app.writer.clone();
    let folder = PathBuf::from(&what.folder);
    let checked = tokio::task::spawn_blocking(move || {
        let rules = writer.run(|inst| Ok(inst.export_rules()))?;
        Ok(rules.and_then(|rules| rules.check(&folder)))
    });
    let folder = match checked.await {
        Ok(Ok(Ok(folder))) => folder,
        // About the folder the person named, whatever it is.
        Ok(Ok(Err(e))) => return bad_request(e.to_string()),
        // Only a writer that had stopped before.
        Ok(Err::<_, Error>(e)) => return fail_stop(&app, &e).into_response(),
        Err(_) => {
            return Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()).into_response();
        }
    };
    let free = free_on(&app);
    match app.moves.start(
        app.writer.clone(),
        (entry.open)(&folder),
        what,
        apply,
        app.names_nothing(),
        free,
    ) {
        Ok(()) => answered(StatusCode::ACCEPTED, json!({})),
        Err(running) => Failure(StatusCode::CONFLICT, running.into()).into_response(),
    }
}

/// `POST /api/admin/migrate/stop` `{}`: stop what runs; what came in stays. 409 when nothing runs.
pub(crate) async fn stop(State(app): State<Arc<App>>) -> Response {
    if app.moves.stop() {
        answered(StatusCode::ACCEPTED, json!({}))
    } else {
        Failure(StatusCode::CONFLICT, "nothing is being moved in".into()).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_core::{Env, Instance};
    use fotela_protocol::Op;
    use fotela_sources::Found;
    use std::sync::mpsc::{Receiver, Sender, channel};

    const ABOUT: About = About {
        id: "made-up",
        service: "Made Up",
    };

    /// Two photos of 1000 bytes. Reading the second waits, a byte at a time, until it is told.
    struct Slow {
        listed: bool,
        reached: Mutex<Sender<()>>,
        go: Arc<Mutex<Receiver<()>>>,
    }

    struct Dripping<'a>(&'a Slow, bool);

    impl std::io::Read for Dripping<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if std::mem::replace(&mut self.1, true) {
                let _ = self.0.go.lock().unwrap().recv_timeout(Duration::from_millis(20));
            } else {
                let _ = self.0.reached.lock().unwrap().send(());
            }
            buf[0] = 1;
            Ok(1)
        }
    }

    impl Source for Slow {
        fn about(&self) -> About {
            ABOUT
        }
        fn look(&mut self) -> Result<Overview, Stop> {
            Ok(Overview::default())
        }
        fn next(&mut self) -> Result<Vec<Item>, Stop> {
            if std::mem::replace(&mut self.listed, true) {
                return Ok(Vec::new());
            }
            let photo = |name: &str| {
                Item::Photo(Found {
                    key: name.into(),
                    files: vec![FileRef {
                        id: name.into(),
                        name: name.into(),
                        size: 1000,
                    }],
                    ..Found::default()
                })
            };
            Ok(vec![photo("a.txt"), photo("b.txt")])
        }
        fn open(&self, file: &FileRef) -> Result<Box<dyn std::io::Read + Send + '_>, Trouble> {
            Ok(match file.name.as_str() {
                "a.txt" => Box::new(std::io::Read::take(std::io::repeat(7), file.size)),
                _ => Box::new(Dripping(self, false)),
            })
        }
    }

    fn what() -> What {
        What {
            source: "made-up".into(),
            folder: "/export".into(),
            library: "family".into(),
        }
    }

    fn library() -> (tempfile::TempDir, Writer) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        Instance::init(&data, &Env::default()).unwrap();
        let mut inst = Instance::open(&data, Env::default()).unwrap();
        inst.create_library("family", None).unwrap();
        (dir, Writer::start(inst))
    }

    fn until_ended(moves: &Moves) -> Value {
        let end = Instant::now() + Duration::from_secs(30);
        while moves.now().running.is_some() {
            assert!(Instant::now() < end, "still running");
            std::thread::sleep(Duration::from_millis(5));
        }
        moves.answer()["last"].clone()
    }

    /// What a server finds that ended during an import, and where it keeps things now.
    fn after_a_restart() -> (Arc<Moves>, Arc<Mutex<Vec<u8>>>) {
        let record = Record {
            version: RECORD_VERSION,
            runs: 4,
            going: Some(Going {
                what: what(),
                started: time_now(),
                tries: 0,
            }),
            last: None,
        };
        let file = Arc::new(Mutex::new(serde_json::to_vec(&record).unwrap()));
        let (read, replace) = (file.clone(), file.clone());
        let kept = Kept::new(
            move || Ok(Some(read.lock().unwrap().clone())),
            move |bytes| {
                *replace.lock().unwrap() = bytes.to_vec();
                Ok(())
            },
        );
        (Arc::new(Moves::load(kept)), file)
    }

    fn going_in(file: &Mutex<Vec<u8>>) -> Option<Going> {
        serde_json::from_slice::<Record>(&file.lock().unwrap()).unwrap().going
    }

    /// Two photos that are read at once.
    fn quick() -> Box<Slow> {
        Box::new(Slow {
            listed: false,
            reached: Mutex::new(channel().0),
            go: Arc::new(Mutex::new(channel().1)),
        })
    }

    #[test]
    fn an_import_cut_short_runs_from_the_first_answer_on_and_nothing_starts_beside_it() {
        let (_dir, writer) = library();
        let (moves, file) = after_a_restart();
        let first = moves.answer()["running"].clone();
        assert_eq!((&first["run"], &first["resumed"]), (&json!(5), &json!(true)), "{first}");
        assert!(moves.known(&what(), true) && !moves.known(&what(), false));
        let beside = moves.start(writer.clone(), quick(), what(), true, false, || None);
        assert!(beside.is_err());

        moves.begin(writer, quick(), what(), true, true, false, || None).unwrap();
        assert_eq!(going_in(&file).map(|g| g.tries), Some(1), "so that a crash is counted");
        let last = until_ended(&moves);
        assert_eq!((&last["run"], &last["resumed"]), (&json!(5), &json!(true)), "{last}");
        assert_eq!(going_in(&file), None);
    }

    #[test]
    fn an_import_stopped_before_it_could_go_on_brings_nothing_and_stays_stopped() {
        let (_dir, writer) = library();
        let (moves, file) = after_a_restart();
        assert!(moves.stop());
        assert_eq!(going_in(&file), None, "the next restart does not go on with it either");
        moves.begin(writer, quick(), what(), true, true, false, || None).unwrap();
        let last = until_ended(&moves);
        assert_eq!(last["stop_asked"], true, "{last}");
        assert_eq!(last["report"]["files"]["new"], 0, "{last}");
        assert_eq!(going_in(&file), None);
    }

    #[test]
    fn a_run_is_stopped_inside_a_file_and_others_write_meanwhile() {
        let (_dir, writer) = library();
        let (reached, at_the_second) = channel();
        // Kept, so that every byte takes its 20 ms: 1000 of them outlast the test.
        let (_go, wait) = channel();
        let source = Slow {
            listed: false,
            reached: Mutex::new(reached),
            go: Arc::new(Mutex::new(wait)),
        };
        let moves = Arc::new(Moves::default());
        moves
            .start(writer.clone(), Box::new(source), what(), true, false, || None)
            .unwrap();
        at_the_second.recv_timeout(Duration::from_secs(30)).unwrap();

        let running = moves.answer()["running"].clone();
        assert_eq!(running["progress"]["step"], "files");
        assert!(running["bytes_read"].as_u64().unwrap() >= 1000, "{running}");
        let other = Slow {
            listed: false,
            reached: Mutex::new(channel().0),
            go: Arc::new(Mutex::new(channel().1)),
        };
        let second = moves.start(writer.clone(), Box::new(other), what(), true, false, || None);
        assert!(second.unwrap_err().contains("already"));
        let args = json!({ "album_id": "01HZZZZZZZZZZZZZZZZZZZZZZZ", "title": "Meanwhile" });
        let op = Op::parse("album.create", &args).unwrap().unwrap();
        writer.submit("family", op, None, "user:test").unwrap();

        assert!(moves.stop());
        assert_eq!(moves.answer()["running"]["stopping"], true);
        let files = until_ended(&moves)["report"]["files"].clone();
        assert_eq!(files["unreadable"]["count"], 0, "{files}");
        assert_eq!(files["not_reached"], 1, "{files}");
        assert!(!moves.stop());
        assert!(moves.known(&what(), false));
        assert!(!writer.stopped());
    }

    struct Panics;

    impl Source for Panics {
        fn about(&self) -> About {
            ABOUT
        }
        fn look(&mut self) -> Result<Overview, Stop> {
            panic!("a source that is wrong")
        }
        fn next(&mut self) -> Result<Vec<Item>, Stop> {
            Ok(Vec::new())
        }
        fn open(&self, _: &FileRef) -> Result<Box<dyn std::io::Read + Send + '_>, Trouble> {
            Err(Trouble::This("none".into()))
        }
    }

    #[test]
    fn a_source_that_panics_ends_its_run_and_neither_the_writer_nor_the_next_run() {
        let (_dir, writer) = library();
        let moves = Arc::new(Moves::default());
        for n in 1..3 {
            moves
                .start(writer.clone(), Box::new(Panics), what(), true, false, || None)
                .unwrap();
            let last = until_ended(&moves);
            assert_eq!(last["run"], n);
            assert!(last["failed"].as_str().unwrap().contains("unexpected"), "{last}");
        }
        assert!(!writer.stopped());
    }

    #[test]
    fn long_lists_are_cut_and_say_how_long_they_were() {
        let mut report = BringReport::default();
        report.albums.new = (0..250).map(|n| format!("Album {n}")).collect();
        let cut = cut(&report);
        assert_eq!(cut["albums"]["new"]["count"], 250);
        assert_eq!(cut["albums"]["new"]["first"].as_array().unwrap().len(), MAX_FINDINGS);
        assert_eq!(cut["files"]["unreadable"], json!({ "count": 0, "first": [] }));
    }
}
