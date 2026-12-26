//! Moving a library in from another photo service, as an administrator starts, follows and stops
//! it from the page (OpenSpec `import-sources`, D16, D23 and D24).
//!
//! A run is [`bring`] on a thread of its own, the check or the import. It is no job of the desk
//! ([`Jobs`](crate::console::Jobs)): it can take hours, and a backup, a scan or a new library do
//! not wait for it. What it writes it writes in short jobs of the writer thread, batch by batch, as
//! an upload does. One runs at a time.
//!
//! Nothing a source does reaches the writer: trouble with it is a line of the report. The last run's
//! report is kept in memory only; running again is always safe, so a restart loses nothing else.
//!
//! [`bring`]: fotela_core::bring::bring

use crate::auth::Identity;
use crate::console::{MAX_FINDINGS, time_now};
use crate::interim::Peer;
use crate::login::{bad_request, password_again};
use crate::serve::{App, Failure, fail_stop, only_keys};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::bring::{BringReport, Progress, STOPPED, Step, bring};
use fotela_core::{Error, Writer};
use fotela_protocol::Timestamp;
use fotela_sources::{About, Entry, FileRef, Item, OFFERED, Overview, Source, Stop, Trouble};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// What a run is of. The same as the last run's needs no password again.
#[derive(Debug, Clone, PartialEq, Eq)]
struct What {
    source: &'static str,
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
    progress: Progress,
    shared: Arc<Shared>,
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

struct Last {
    run: u64,
    what: What,
    apply: bool,
    started: Timestamp,
    finished: Timestamp,
    end: End,
    /// The person stopped it.
    asked: bool,
    /// Free on the library's disk when it ended.
    free: Option<u64>,
}

#[derive(Default)]
struct Now {
    running: Option<Running>,
    last: Option<Last>,
    /// The number of the newest run.
    runs: u64,
}

/// The run that goes on, and how the last one ended.
#[derive(Default)]
pub(crate) struct Moves {
    now: Mutex<Now>,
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

    /// Whether the run that goes on, or the last one, is of this: the password was given for it.
    fn known(&self, what: &What) -> bool {
        let now = self.now();
        now.running.as_ref().is_some_and(|r| r.what == *what) || now.last.as_ref().is_some_and(|l| l.what == *what)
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
        let shared = Arc::new(Shared::default());
        {
            let mut now = self.now();
            if now.running.is_some() {
                return Err("photos are being moved in already; stop that first, or wait until it is through".into());
            }
            now.runs += 1;
            now.running = Some(Running {
                run: now.runs,
                what: what.clone(),
                apply,
                started: time_now(),
                // Before the importer first says anything it is asking the source.
                progress: Progress {
                    step: Step::Listing,
                    done: 0,
                    total: 0,
                },
                shared: shared.clone(),
            });
        }
        let moves = self.clone();
        let run = move || {
            let mut source = Watched {
                inner: source,
                shared: shared.clone(),
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                bring(&writer, &mut source, &what.library, apply, &mut |progress| {
                    if let Some(running) = moves.now().running.as_mut() {
                        running.progress = progress;
                    }
                    !shared.stop.load(Ordering::Relaxed)
                })
            }));
            let end = match result {
                // Nothing was listed, and not because the person stopped it.
                Ok(Ok(BringReport {
                    stopped: Some(why),
                    files,
                    ..
                })) if files.total == 0 && !shared.stop.load(Ordering::Relaxed) => End::Refused(why),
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
            moves.finish(end, free());
        };
        let thread = std::thread::Builder::new().name("fotela-moving".into()).spawn(run);
        if let Err(e) = thread {
            self.now().running = None;
            return Err(format!("no thread could be started: {e}"));
        }
        Ok(())
    }

    fn finish(&self, end: End, free: Option<u64>) {
        let mut now = self.now();
        if let Some(running) = now.running.take() {
            now.last = Some(Last {
                run: running.run,
                what: running.what,
                apply: running.apply,
                started: running.started,
                finished: time_now(),
                end,
                asked: running.shared.stop.load(Ordering::Relaxed),
                free,
            });
        }
    }

    /// Whether there was one to stop. It ends within the read it is at.
    fn stop(&self) -> bool {
        let now = self.now();
        let running = now.running.as_ref();
        running.inspect(|r| r.shared.stop.store(true, Ordering::Relaxed)).is_some()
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
            out["running"] = running;
        }
        if let Some(l) = &now.last {
            let mut last = of(l.run, &l.what, l.apply, l.started);
            last["finished"] = json!(l.finished);
            last["stop_asked"] = l.asked.into();
            match &l.end {
                End::Report(report) => last["report"] = cut(report),
                End::Refused(why) => last["refused"] = why.as_str().into(),
                End::Failed(why) => last["failed"] = why.as_str().into(),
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

/// `GET /api/admin/migrate`: `sources`, the services there are; `running`; and `last`, how the last
/// run since the server started ended: its `report`, or `refused` (the folder is not the service's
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
            source: entry.about.id,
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
    if !app.moves.known(&what) {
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
    let data_dir = PathBuf::from(&app.started.data_dir);
    let hidden = app.fixed.holds(fotela_core::Fixable::Computer);
    let free = move || crate::resources::disk(&data_dir).filter(|_| !hidden).map(|(_, free)| free);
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
    use std::time::{Duration, Instant};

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
            source: "made-up",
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
        assert!(moves.known(&what()));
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
