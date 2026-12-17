//! Search in `serve` (the semantic-search change): one background worker
//! gives every photo its vector through the search helper, and the routes
//! rank a library's photos against a description.
//!
//! The worker is a thread of its own, as the faces' is: it writes nothing
//! but vectors under `derived/` (through [`LibraryVectors`]) and reads the
//! index through a connection of its own. It checks the helper's pack after
//! the server answers, takes a few photos of one library at a time, each once
//! no request is being answered (as faces do), at the speed an administrator
//! chose: at Low it rests after each photo as long as the photo took, the
//! decoding here included. A helper that keeps failing turns search off until
//! the pack passes its check again, [`RECHECK`] later; a photo that makes it
//! fail twice is passed over until the server starts again.
//!
//! The settings (`settings.json` in the models folder: the chosen pack and the
//! speed) are a cache, read at start (a damaged file is read as the defaults)
//! and written only on an administrator's request, through the writer
//! thread. A query's text is never logged or kept but in the query cache.

use crate::serve::{App, Failure, Message, Path, Query, blocking, only_keys};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::search::SearchFolder;
use fotela_core::search::{
    Cursor, Embedded, Filters, LibraryVectors, PackInfo, Page, SearchEngine, SearchHelper, VectorSpace, this_helper,
};
use fotela_core::{Error, IndexReader};
use fotela_protocol::LibraryId;
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

/// The pack chosen when the settings name none.
const DEFAULT_PACK: &str = "eg2";
/// Photos of one library taken before the next library's turn.
const TURN: usize = 4;
/// How often the index is looked at for new photos while it changes.
const REFRESH: Duration = Duration::from_secs(2);
/// After this many photos in a row the helper failed on, search is off until the pack passes its
/// check again...
const FAILURES: u32 = 5;
/// ...which it is asked to do this long after; and a pack not installed is looked for again.
const RECHECK: Duration = Duration::from_secs(600);
/// After this many photos in a row whose vector could not be stored, the worker reads everything
/// again a minute later.
const ERRORS: u32 = 3;
/// The helper is ended after this long with nothing to do, to give its memory back.
const REST: Duration = Duration::from_secs(600);
/// Query vectors kept, by pack identity and text: the pages of one search rank against the same
/// vector, bit for bit, and a search asked again costs nothing.
const QUERIES: usize = 64;
/// The longest query, in characters; the helper reads at most 256 tokens of it.
const MAX_QUERY: usize = 1000;
/// A page of a search: the default and the most.
const PAGE: (usize, usize) = (50, 200);
/// The photos one search may answer in all: the default and the most.
const LIMIT: (usize, usize) = (200, 1000);

/// How fast photos are given their vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Speed {
    Paused,
    /// Two threads, and a rest after each photo as long as it took.
    #[default]
    Low,
    /// Half the cores.
    Normal,
    /// Every core, at the normal CPU priority.
    Full,
}

impl Speed {
    const ALL: [Speed; 4] = [Speed::Paused, Speed::Low, Speed::Normal, Speed::Full];

    fn name(self) -> &'static str {
        match self {
            Speed::Paused => "paused",
            Speed::Low => "low",
            Speed::Normal => "normal",
            Speed::Full => "full",
        }
    }

    fn named(name: &str) -> Option<Speed> {
        Speed::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The helper's threads at this speed, on a computer of `cores`.
    fn threads(self, cores: usize) -> usize {
        match self {
            Speed::Paused | Speed::Low => 2.min(cores),
            Speed::Normal => (cores / 2).max(1),
            Speed::Full => cores,
        }
        .max(1)
    }
}

/// `settings.json`, as read: the keys this build knows, and the whole object, so that a key a
/// later build wrote is kept when the file is written again.
#[derive(Debug, Clone, Default)]
struct Settings {
    pack: Option<String>,
    speed: Speed,
    object: serde_json::Map<String, serde_json::Value>,
}

impl Settings {
    /// The settings in `bytes`; a file that cannot be read gives the defaults, and says why.
    fn parse(bytes: Option<&[u8]>) -> Settings {
        let Some(bytes) = bytes else {
            return Settings::default();
        };
        let object = match serde_json::from_slice::<serde_json::Value>(bytes) {
            Ok(serde_json::Value::Object(object)) => object,
            _ => {
                eprintln!(
                    "search: settings.json cannot be read; the default settings are used until an administrator changes one"
                );
                return Settings::default();
            }
        };
        let text = |key: &str| object.get(key).and_then(|v| v.as_str()).map(str::to_owned);
        Settings {
            pack: text("model"),
            speed: text("speed").and_then(|s| Speed::named(&s)).unwrap_or_default(),
            object,
        }
    }

    fn pack(&self) -> &str {
        self.pack.as_deref().unwrap_or(DEFAULT_PACK)
    }

    /// The file, with `speed` set.
    fn with_speed(&self, speed: Speed) -> Settings {
        let mut object = self.object.clone();
        object.insert("speed".into(), speed.name().into());
        Settings {
            pack: self.pack.clone(),
            speed,
            object,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(&self.object).expect("a map serialises");
        bytes.push(b'\n');
        bytes
    }
}

/// Where the model stands for the whole server.
#[derive(Clone)]
enum Engine {
    /// The check runs (it starts once the server answers).
    Checking,
    /// The pack passed its check.
    Ready(Arc<SearchEngine>),
    Off(Off),
}

/// Why search is off for the whole server.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Off {
    /// No folder to look for the helper in, or no helper there.
    NoHelper,
    /// The helper does not know the pack the settings name.
    Unknown,
    /// The pack is not installed.
    NotInstalled,
    /// The pack did not pass its check.
    Check,
    /// The helper failed on photo after photo.
    Failing,
}

impl Off {
    /// Why, for people: no path, nothing the helper said.
    fn reason(self) -> &'static str {
        match self {
            Off::NoHelper => "The search helper that comes with fotela is not beside it.",
            Off::Unknown => "The search helper does not know the chosen model.",
            Off::NotInstalled => "The search model is not installed.",
            Off::Check => {
                "The search model did not find its known photos correctly when it was checked; it is checked again within ten minutes."
            }
            Off::Failing => "The search helper failed on photo after photo; it is checked again within ten minutes.",
        }
    }
}

/// One library's progress, as the routes see it, replaced whole.
#[derive(Debug, Clone, Copy, Default)]
struct Progress {
    done: u64,
    total: u64,
    passed_over: u64,
    /// Photos are left to take.
    left: bool,
}

/// A query's vector, by the pack identity and the text it was made of.
type KeptQuery = (String, String, Arc<Vec<f32>>);

/// Search for every library, between the worker and the routes.
pub(crate) struct SearchDesk {
    folder: SearchFolder,
    helper: Option<SearchHelper>,
    engine: RwLock<Engine>,
    settings: RwLock<Settings>,
    /// The packs the helper knows, as it said at the last check.
    packs: RwLock<Vec<PackInfo>>,
    progress: RwLock<HashMap<LibraryId, Progress>>,
    /// The time one photo takes at the speed now, rest included, as last measured.
    per_photo: RwLock<Option<Duration>>,
    queries: Mutex<VecDeque<KeptQuery>>,
    /// When the helper was last asked something, by the worker or a search: it is ended after
    /// [`REST`] of neither.
    used: Mutex<Option<Instant>>,
    /// Set by [`SearchDesk::changed`]; the worker takes it.
    woken: Mutex<bool>,
    wake: Condvar,
}

impl SearchDesk {
    /// The helper beside the executable (or in `FOTELA_SEARCH_DIR`), with its packs in `folder`;
    /// checked by [`start`], not here.
    pub(crate) fn new(folder: SearchFolder) -> SearchDesk {
        let settings = match folder.read_settings() {
            Ok(bytes) => Settings::parse(bytes.as_deref()),
            Err(e) => {
                eprintln!("search: settings.json cannot be read ({e}); the default settings are used");
                Settings::default()
            }
        };
        SearchDesk {
            helper: this_helper(folder.for_helper()),
            folder,
            engine: RwLock::new(Engine::Checking),
            settings: RwLock::new(settings),
            packs: RwLock::new(Vec::new()),
            progress: RwLock::new(HashMap::new()),
            per_photo: RwLock::new(None),
            queries: Mutex::new(VecDeque::new()),
            used: Mutex::new(None),
            woken: Mutex::new(false),
            wake: Condvar::new(),
        }
    }

    /// Something changed that the worker should see soon (a setting, the libraries).
    pub(crate) fn changed(&self) {
        *self.woken.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.wake.notify_all();
    }

    fn engine(&self) -> Engine {
        self.engine.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn set_engine(&self, engine: Engine) {
        *self.engine.write().unwrap_or_else(|p| p.into_inner()) = engine;
    }

    fn settings(&self) -> Settings {
        self.settings.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The engine when search can be used now, else why not.
    fn ready(&self) -> Result<Arc<SearchEngine>, &'static str> {
        match self.engine() {
            Engine::Ready(engine) => Ok(engine),
            Engine::Checking => Err("Search is starting: its model is being checked."),
            Engine::Off(off) => Err(off.reason()),
        }
    }

    fn publish(&self, lib: &LibraryId, progress: Option<Progress>) {
        let mut all = self.progress.write().unwrap_or_else(|p| p.into_inner());
        match progress {
            Some(p) => all.insert(lib.clone(), p),
            None => all.remove(lib),
        };
    }

    /// The library's progress; before the worker's first look at it, none.
    fn progress(&self, lib: &LibraryId) -> Option<Progress> {
        self.progress.read().unwrap_or_else(|p| p.into_inner()).get(lib).copied()
    }

    /// Whether [`SearchDesk::changed`] came since it was last taken; `take` takes it.
    fn woken(&self, take: bool) -> bool {
        let mut woken = self.woken.lock().unwrap_or_else(|p| p.into_inner());
        if take { std::mem::take(&mut *woken) } else { *woken }
    }

    /// Waits for [`SearchDesk::changed`] or `at_most`, and says whether it came.
    fn wait_wake(&self, at_most: Duration) -> bool {
        let woken = self.woken.lock().unwrap_or_else(|p| p.into_inner());
        let (mut woken, _) = self
            .wake
            .wait_timeout_while(woken, at_most, |w| !*w)
            .unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *woken)
    }

    fn use_helper(&self) {
        *self.used.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
    }

    /// Whether the helper has been asked nothing for [`REST`].
    fn idle(&self) -> bool {
        self.used
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_none_or(|t| t.elapsed() >= REST)
    }

    /// The vector of `text` under `engine`'s pack: kept from an earlier search, or asked of the
    /// helper (while the worker's photo, if any, finishes).
    fn query(&self, engine: &SearchEngine, text: &str) -> Result<Arc<Vec<f32>>, String> {
        let identity = engine.identity();
        {
            let mut kept = self.queries.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(at) = kept.iter().position(|(i, t, _)| i == identity && t == text) {
                let found = kept.remove(at).expect("found above");
                let vector = found.2.clone();
                kept.push_front(found);
                return Ok(vector);
            }
        }
        self.use_helper();
        let vector = Arc::new(engine.text(text)?);
        let mut kept = self.queries.lock().unwrap_or_else(|p| p.into_inner());
        kept.push_front((identity.to_owned(), text.to_owned(), vector.clone()));
        kept.truncate(QUERIES);
        Ok(vector)
    }
}

/// Starts the worker: the pack's check first, then the libraries.
pub(crate) fn start(app: Arc<App>) {
    let spawned = std::thread::Builder::new().name("search".into()).spawn(move || {
        let mut worker = Worker::default();
        loop {
            worker.turn(&app);
        }
    });
    if let Err(e) = spawned {
        eprintln!("search: off: the worker cannot be started: {e}");
    }
}

/// What the worker keeps of one library.
struct Library {
    vectors: LibraryVectors,
    /// Times the helper failed on the photo that is next.
    failed: u32,
    /// Photos in a row whose vector could not be stored.
    errors: u32,
    /// Its photos have been listed once.
    listed: bool,
}

#[derive(Default)]
struct Worker {
    reader: Option<IndexReader>,
    libraries: HashMap<LibraryId, Library>,
    refreshed: Option<Instant>,
    /// The index changed since the libraries were last listed.
    stale: bool,
    /// Photos in a row the helper failed on.
    failures: u32,
    /// When search was turned off, to check again.
    off_since: Option<Instant>,
    /// The speed the engine was last set to, and the engine it was set on.
    applied: Option<(Speed, usize)>,
}

impl Worker {
    fn turn(&mut self, app: &App) {
        let desk = &app.search;
        let engine = match desk.engine() {
            Engine::Checking => {
                self.check(desk);
                return;
            }
            Engine::Off(_) if self.off_since.is_none_or(|t| t.elapsed() >= RECHECK) => {
                self.check(desk);
                return;
            }
            Engine::Off(_) => {
                desk.wait_wake(REFRESH);
                return;
            }
            Engine::Ready(engine) => engine,
        };
        match self.step(app, &engine) {
            Ok(None) => {}
            Ok(Some(wait)) => {
                if engine.awake() && desk.idle() {
                    engine.rest();
                }
                if desk.wait_wake(wait) {
                    self.refreshed = None;
                }
            }
            Err(e) => {
                // A cache that cannot be read or written now may be later; nothing here is the
                // truth, and nothing stops the server.
                eprintln!("search: {e}; trying again in a minute");
                self.reader = None;
                self.libraries.clear();
                desk.wait_wake(Duration::from_secs(60));
            }
        }
    }

    /// Runs the check, and starts over: the vectors of another pack are another table.
    fn check(&mut self, desk: &SearchDesk) {
        check(desk);
        self.libraries.clear();
        self.applied = None;
        self.failures = 0;
        self.off_since = matches!(desk.engine(), Engine::Off(_)).then(Instant::now);
    }

    /// One round: the libraries, new photos, a few taken. `None` when there is more to do at
    /// once, or how long to wait for something to do.
    fn step(&mut self, app: &App, engine: &Arc<SearchEngine>) -> fotela_core::Result<Option<Duration>> {
        let desk = &app.search;
        let viewer = &app.viewer;
        if desk.woken(true) {
            self.refreshed = None;
        }
        let speed = desk.settings().speed;
        self.apply(engine, speed);
        if self.reader.is_none() {
            self.reader = Some(viewer.reader()?);
            self.refreshed = None;
        }
        let reader = self.reader.as_mut().expect("opened above");
        self.stale |= reader.changed()?;
        let refresh = self.refreshed.is_none() || (self.stale && self.refreshed.is_some_and(|t| t.elapsed() >= REFRESH));
        let reader = self.reader.as_ref().expect("opened above");

        let dim =
            u16::try_from(engine.dim()).map_err(|_| Error::Environment("the search model's vectors are too long".into()))?;
        let space = VectorSpace::new(engine.identity(), dim).map_err(|e| Error::Environment(e.to_string()))?;
        let libraries = app.libraries.now();
        self.libraries.retain(|lib, _| libraries.iter().any(|d| &d.library_id == lib));
        for doc in libraries.iter() {
            let lib = &doc.library_id;
            if !self.libraries.contains_key(lib) {
                let vectors = LibraryVectors::open(viewer, lib.clone(), &space)?;
                self.libraries.insert(
                    lib.clone(),
                    Library {
                        vectors,
                        failed: 0,
                        errors: 0,
                        listed: false,
                    },
                );
            }
        }

        let mut more = false;
        for doc in libraries.iter() {
            let lib = &doc.library_id;
            let library = self.libraries.get_mut(lib).expect("kept above");
            if refresh || !library.listed {
                library.vectors.refresh(reader)?;
                library.listed = true;
            }
            desk.publish(lib, Some(progress_of(&library.vectors)));
            for _ in 0..TURN {
                if speed == Speed::Paused || !library.vectors.has_next() || desk.woken(false) {
                    break;
                }
                app.requests.wait_quiet();
                let began = Instant::now();
                desk.use_helper();
                let embedded = match library.vectors.embed(viewer, reader, engine) {
                    Ok(embedded) => {
                        library.errors = 0;
                        embedded
                    }
                    Err(e) => {
                        // The photo is passed over; after a few in a row, the library's vectors
                        // cannot be written: everything is read again a minute later.
                        library.vectors.skip();
                        library.errors += 1;
                        if library.errors >= ERRORS {
                            return Err(e);
                        }
                        eprintln!("search: {e}");
                        continue;
                    }
                };
                match embedded {
                    Embedded::Stored | Embedded::Unreadable(_) | Embedded::Gone => {
                        library.failed = 0;
                        self.failures = 0;
                    }
                    Embedded::Helper(why) => {
                        eprintln!("search: {why}");
                        library.failed += 1;
                        self.failures += 1;
                        if library.failed >= 2 {
                            library.vectors.skip();
                            library.failed = 0;
                        }
                        if self.failures >= FAILURES {
                            eprintln!(
                                "search: off: the helper failed on {FAILURES} photos in a row; checking it again in {} minutes",
                                RECHECK.as_secs() / 60
                            );
                            desk.set_engine(Engine::Off(Off::Failing));
                            self.failures = 0;
                            self.off_since = Some(Instant::now());
                            return Ok(Some(REFRESH));
                        }
                    }
                    Embedded::Nothing => break,
                }
                desk.publish(lib, Some(progress_of(&library.vectors)));
                let took = began.elapsed();
                let rested = speed == Speed::Low && !desk.wait_wake(took);
                let per_photo = if rested { 2 * took } else { took };
                let mut measured = desk.per_photo.write().unwrap_or_else(|p| p.into_inner());
                // An average over the last few photos or so.
                *measured = Some(measured.map_or(per_photo, |m| (m * 7 + per_photo) / 8));
                drop(measured);
                if speed == Speed::Low && !rested {
                    // Woken during the rest: a setting changed.
                    self.refreshed = None;
                    break;
                }
            }
            let progress = progress_of(&library.vectors);
            more |= progress.left && speed != Speed::Paused;
            desk.publish(lib, Some(progress));
        }
        if refresh {
            self.refreshed = Some(Instant::now());
            self.stale = false;
        }
        Ok((!more).then_some(REFRESH))
    }

    /// Sets the engine's threads and priority for `speed`, when they changed.
    fn apply(&mut self, engine: &Arc<SearchEngine>, speed: Speed) {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let threads = speed.threads(cores);
        let key = Arc::as_ptr(engine) as usize;
        if self.applied == Some((speed, key)) {
            return;
        }
        engine.set_low_priority(speed != Speed::Full);
        if let Err(why) = engine.set_threads(threads) {
            eprintln!("search: {why}");
        }
        self.applied = Some((speed, key));
    }
}

fn progress_of(vectors: &LibraryVectors) -> Progress {
    let (done, total) = vectors.progress();
    Progress {
        done,
        total,
        passed_over: vectors.passed_over(),
        left: vectors.has_next(),
    }
}

/// Runs the check of the chosen pack, and says what it found.
fn check(desk: &SearchDesk) {
    let pack = desk.settings().pack().to_owned();
    let checked = match &desk.helper {
        Some(helper) if helper.program().is_file() => checked(desk, helper, &pack),
        _ => Err((Off::NoHelper, "there is no fotela-search to use".to_owned())),
    };
    match checked {
        Ok(engine) => {
            eprintln!("search: {}", engine.identity());
            desk.set_engine(Engine::Ready(Arc::new(engine)));
        }
        Err((off, why)) => {
            eprintln!("search: off: {why}");
            desk.set_engine(Engine::Off(off));
        }
    }
}

fn checked(desk: &SearchDesk, helper: &SearchHelper, pack: &str) -> Result<SearchEngine, (Off, String)> {
    let packs = helper.packs().map_err(|why| (Off::Check, why))?;
    *desk.packs.write().unwrap_or_else(|p| p.into_inner()) = packs.clone();
    match packs.iter().find(|p| p.id == pack) {
        None => Err((Off::Unknown, format!("the helper does not know the pack {pack:?}"))),
        Some(p) if !p.installed => Err((Off::NotInstalled, format!("{} is not installed", p.name))),
        Some(_) => helper.works(pack).map_err(|why| (Off::Check, why)),
    }
}

// --- The routes.

fn no_store(body: serde_json::Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn bad(message: impl Into<String>) -> Failure {
    Failure(StatusCode::BAD_REQUEST, message.into().into())
}

/// 503 with why search cannot be used now.
fn off(why: &str) -> Failure {
    Failure(
        StatusCode::SERVICE_UNAVAILABLE,
        Message::coded(crate::serve::code::SEARCH_OFF, why),
    )
}

fn library_of(app: &App, slug: &str) -> Result<LibraryId, Failure> {
    app.auth
        .library(slug)
        .map(|l| l.library_id)
        .ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such library".into()))
}

/// Where search stands: ready or why not, the pack, the speed.
fn standing(app: &App) -> serde_json::Value {
    let desk = &app.search;
    let settings = desk.settings();
    let mut body = serde_json::json!({
        "ready": desk.ready().is_ok(),
        "model": settings.pack(),
        "speed": settings.speed.name(),
    });
    if let Err(why) = desk.ready() {
        body["reason"] = why.into();
    }
    body
}

/// `GET /api/v1/libraries/{slug}/search/state`: whether search can be used, and how far the
/// library's photos are.
pub(crate) async fn state(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Result<Response, Failure> {
    let lib = library_of(&app, &slug)?;
    let desk = &app.search;
    let published = desk.progress(&lib);
    let progress = published.unwrap_or_default();
    let speed = desk.settings().speed;
    // Not yet looked at: whether photos are left is not known, so it runs until it is.
    let left = published.is_none_or(|p| p.left);
    let running = left && desk.ready().is_ok() && speed != Speed::Paused;
    let mut body = standing(&app);
    body["progress"] = serde_json::json!({
        "done": progress.done,
        "total": progress.total,
        "passed_over": progress.passed_over,
        "running": running,
    });
    let per_photo = *desk.per_photo.read().unwrap_or_else(|p| p.into_inner());
    if running && let Some(per_photo) = per_photo {
        let left = progress.total.saturating_sub(progress.done + progress.passed_over);
        body["progress"]["seconds_left"] = (per_photo.as_secs_f64() * left as f64).ceil().into();
    }
    Ok(no_store(body))
}

#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    q: String,
    from: Option<String>,
    to: Option<String>,
    person: Option<String>,
    album: Option<String>,
    tag: Option<String>,
    favorite: Option<String>,
    after: Option<String>,
    size: Option<usize>,
    limit: Option<usize>,
}

/// `YYYY-MM-DD`.
fn day(name: &str, value: Option<String>) -> Result<Option<String>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    let b = value.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() == 10 && b[4] == b'-' && b[7] == b'-' && digits(0..4) && digits(5..7) && digits(8..10) {
        Ok(Some(value))
    } else {
        Err(bad(format!("\"{name}\" is not a day: YYYY-MM-DD")))
    }
}

/// `GET /api/v1/libraries/{slug}/search?q=…`: a page of the photos the filters allow (`from` and
/// `to` days, `person`, `album`, `tag`, `favorite=1`), the nearest to the description first, at
/// most `limit` in all (200; 1,000 at most), `size` a page (50; 200 at most).
pub(crate) async fn search(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(q): Query<SearchQuery>,
) -> Result<Response, Failure> {
    library_of(&app, &slug)?;
    let text = q.q.trim().to_owned();
    if text.is_empty() {
        return Err(bad("\"q\" is empty"));
    }
    if text.chars().count() > MAX_QUERY {
        return Err(bad(format!("\"q\" is longer than {MAX_QUERY} characters")));
    }
    let favorite = match q.favorite.as_deref() {
        None | Some("0") | Some("false") => false,
        Some("1") | Some("true") => true,
        Some(_) => return Err(bad("\"favorite\" is not 1 or 0")),
    };
    let filters = Filters {
        from: day("from", q.from)?,
        to: day("to", q.to)?,
        person: q.person.filter(|p| !p.is_empty()),
        album: q.album.filter(|a| !a.is_empty()),
        tag: q.tag.filter(|t| !t.is_empty()),
        favorite,
    };
    let after = match q.after.as_deref().filter(|a| !a.is_empty()) {
        None => None,
        Some(after) => Some(Cursor::decode(after).ok_or_else(|| bad("\"after\" is not a cursor of a search"))?),
    };
    let page = Page {
        after,
        size: q.size.unwrap_or(PAGE.0).clamp(1, PAGE.1),
        limit: q.limit.unwrap_or(LIMIT.0).clamp(1, LIMIT.1),
    };
    let engine = app.search.ready().map_err(off)?;
    let dim = u16::try_from(engine.dim()).map_err(|_| off("The search model's vectors are too long."))?;
    let space = VectorSpace::new(engine.identity(), dim).map_err(|_| off("The search model has a name that cannot be used."))?;
    let asking = app.clone();
    let vector = match tokio::task::spawn_blocking(move || asking.search.query(&engine, &text)).await {
        Ok(Ok(vector)) => vector,
        Ok(Err(why)) => {
            // What the helper said, never the query.
            eprintln!("search: a query failed: {why}");
            return Err(off("The search helper failed; try again."));
        }
        Err(_) => return Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    };
    let found = blocking(&app, move |v| v.search(&slug, (&space, &vector), &filters, &page)).await?;
    let found = found.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album or person".into()))?;
    let mut body = serde_json::json!({
        "items": found.items,
        "more": found.next.is_some(),
        "searched": found.searched,
        "waiting": found.waiting,
    });
    if let Some(next) = found.next {
        body["next"] = next.into();
    }
    Ok(no_store(body))
}

/// `GET /api/admin/search/model`: the packs the helper knows, the chosen one, whether search can
/// be used, and the speed.
pub(crate) async fn model(State(app): State<Arc<App>>) -> Result<Response, Failure> {
    Ok(no_store(admin_state(&app)))
}

fn admin_state(app: &App) -> serde_json::Value {
    let desk = &app.search;
    let mut body = standing(app);
    if let Ok(engine) = desk.ready() {
        body["identity"] = engine.identity().into();
    }
    let packs = desk.packs.read().unwrap_or_else(|p| p.into_inner()).clone();
    body["packs"] = packs
        .iter()
        .map(|p| {
            serde_json::json!({
                "id": p.id, "name": p.name, "family": p.family, "dim": p.dim,
                "licence": p.licence, "size": p.size, "installed": p.installed,
            })
        })
        .collect();
    body["speeds"] = Speed::ALL.iter().map(|s| s.name()).collect();
    body
}

/// `POST /api/admin/search/indexing` `{"speed"}`: how fast photos are given their vectors, kept in
/// `settings.json`.
pub(crate) async fn indexing(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    let value: serde_json::Value = serde_json::from_slice(&body).map_err(|e| bad(format!("the body is not JSON: {e}")))?;
    let object = value.as_object().ok_or_else(|| bad("the body is not a JSON object"))?;
    only_keys(object, &["speed"]).map_err(bad)?;
    let speed = object
        .get("speed")
        .and_then(|s| s.as_str())
        .and_then(Speed::named)
        .ok_or_else(|| bad("\"speed\" is not paused, low, normal or full"))?;
    let writer = app.writer.clone();
    let on_writer = app.clone();
    let saved = tokio::task::spawn_blocking(move || {
        writer.run(move |_| {
            // Made and written on the writer thread, one change after another, so that none is
            // lost; answered whatever happens, so that the writer goes on.
            let desk = &on_writer.search;
            let saved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let settings = desk.settings().with_speed(speed);
                desk.folder.replace_settings(&settings.bytes())?;
                *desk.settings.write().unwrap_or_else(|p| p.into_inner()) = settings;
                Ok::<_, fotela_core::search::StoreError>(())
            }));
            Ok(match saved {
                Ok(Ok(())) => Ok(()),
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err("a panic".to_owned()),
            })
        })
    })
    .await;
    match saved {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(why))) => {
            eprintln!("search: settings.json could not be written: {why}");
            return Err(Failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the setting could not be saved; the server's log says why".into(),
            ));
        }
        // Only a writer that had stopped before.
        Ok(Err(e)) => return Err(crate::serve::fail_stop(&app, &e)),
        Err(_) => return Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
    app.search.changed();
    Ok(no_store(admin_state(&app)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_cannot_be_read_are_the_defaults_and_a_later_builds_keys_are_kept() {
        let none = Settings::parse(None);
        assert_eq!((none.pack(), none.speed), (DEFAULT_PACK, Speed::Low));
        for damaged in [&b"{"[..], b"[]", b"\"low\""] {
            let s = Settings::parse(Some(damaged));
            assert_eq!((s.pack(), s.speed), (DEFAULT_PACK, Speed::Low));
        }
        let s = Settings::parse(Some(br#"{"model":"eg2","speed":"warp","helper":{"address":"x"}}"#));
        assert_eq!(s.speed, Speed::Low, "an unknown speed is the default");
        let written = s.with_speed(Speed::Full).bytes();
        let back: serde_json::Value = serde_json::from_slice(&written).unwrap();
        assert_eq!(back["speed"], "full");
        assert_eq!(back["helper"]["address"], "x");
        assert_eq!(back["model"], "eg2");
    }

    #[test]
    fn each_speed_uses_its_threads() {
        assert_eq!(Speed::Low.threads(20), 2);
        assert_eq!(Speed::Low.threads(1), 1);
        assert_eq!(Speed::Normal.threads(20), 10);
        assert_eq!(Speed::Normal.threads(1), 1);
        assert_eq!(Speed::Full.threads(20), 20);
    }

    #[test]
    fn a_day_is_four_two_and_two_digits() {
        assert!(day("from", Some("2024-02-29".into())).is_ok());
        for bad in ["2024-2-29", "20240229", "2024-02-2x", "２０２４-02-29"] {
            assert!(day("from", Some(bad.into())).is_err(), "{bad}");
        }
    }
}
