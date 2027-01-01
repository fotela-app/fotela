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
//! The settings (`settings.json` in the models folder: the chosen pack, the
//! speed and a switch under way) are a cache, read at start (a damaged file is
//! read as the defaults) and written only through the writer thread, on an
//! administrator's request and by the worker as a switch goes. A switch runs
//! two engines, searches answering with the one before until every photo has
//! the new one's vector ([`Worker::plan`], [`Worker::move_over`]). A query's
//! text is never logged or kept but in the query cache.

use crate::auth::Identity;
use crate::console::Kind;
use crate::interim::Peer;
use crate::login::{bad_request, password_again};
use crate::serve::{App, Failure, Message, Path, Query, blocking, only_keys};
use crate::similar::Limited;
use crate::similar::settings::SimilarSettings;
use crate::workers::{Came, Desk, Key, Thing};
use axum::Extension;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::search::SearchFolder;
use fotela_core::search::{
    Cancel, Cursor, Embedded, Filters, HelperFailure, LibraryVectors, PackInfo, Page, Pairing, SearchEngine, SearchHelper,
    Trouble, VectorSpace, this_helper,
};
use fotela_core::{Error, IndexReader, Instance, SearchHelperSettings};
use fotela_protocol::LibraryId;
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

/// The pack chosen when the settings name none.
const DEFAULT_PACK: &str = "eg2q8";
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
/// How long a search waits for a helper at the lowest priority (the photo in flight, then its own
/// text) before it is ended and the search answered at normal priority (the user, 2026-12-17: on a
/// Linux server with every core busy a search otherwise took about 100 s)...
const PATIENCE: Duration = Duration::from_secs(1);
/// ...as are the searches after it, while photos wait, until this long passes with none.
const QUIET: Duration = Duration::from_secs(60);
/// Below this much memory on the helper's computer, two models are never in memory together
/// during a switch (the user, 2026-12-17: below 8 GB). A computer sold with 8 GB shows a little
/// less; one that does not say counts as below.
const SMALL_MEMORY: u64 = 15 * (1 << 30) / 2;
/// The memory a pack needs on the helper's computer to look at photos, in bytes: the minimum and the
/// recommended. `eg2` was measured at 2.2 GB peak on the M5 (design 11, 2026-12-17). `eg2q8`: the
/// helper 0.75 GB, and 1.18 GB at most with `serve` and the face helper, under a limit of 2 GB without
/// swap, over photos of 48 megapixels (2026-12-26, a real x86_64). A pack not listed says none.
const MEMORY: &[(&str, u64, u64)] = &[("eg2q8", 2 << 30, 4 << 30), ("eg2", 4 << 30, 8 << 30)];
/// An upgrade's new pack is downloaded again at most this often after a download failed.
const DOWNLOAD_AGAIN: Duration = Duration::from_secs(3600);

/// Why the pack called `name` is refused on a computer with less than `minimum`; without `memory`
/// how much it has is kept to itself.
pub(crate) fn too_small(name: &str, minimum: u64, memory: Option<u64>) -> String {
    let has = memory.map_or("less".to_owned(), |m| format!("{:.1} GB", m as f64 / f64::from(1u32 << 30)));
    format!(
        "{name} needs at least {} GB of memory, and the computer search runs on has {has}",
        minimum >> 30
    )
}

/// The least memory `pack` needs, when a computer that says it has `memory` has too little of it.
/// One sold with exactly the minimum says a little less, as part of it is reserved: an eighth less
/// passes. One that does not say passes.
pub(crate) fn too_little_memory(memory: Option<u64>, pack: &str) -> Option<u64> {
    let (_, minimum, _) = MEMORY.iter().find(|(id, _, _)| *id == pack)?;
    (memory? < minimum - minimum / 8).then_some(*minimum)
}

/// A pack being downloaded (design 3b), and how the last download that failed ended.
#[derive(Default)]
struct Download {
    running: Option<Downloading>,
    /// The pack and why, until another download starts.
    failed: Option<(String, String)>,
    /// When the worker last started an upgrade's download.
    tried: Option<Instant>,
}

struct Downloading {
    model: String,
    done: u64,
    total: u64,
    cancel: Cancel,
}

/// Query vectors kept, by pack identity and text: the pages of one search rank against the same
/// vector, bit for bit, and a search asked again costs nothing.
const QUERIES: usize = 64;
/// The longest query, in characters; the helper reads at most 256 tokens of it, and a shared one
/// takes fewer characters ([`SearchDesk::max_query`]).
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
    pub(crate) const ALL: [Speed; 4] = [Speed::Paused, Speed::Low, Speed::Normal, Speed::Full];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Speed::Paused => "paused",
            Speed::Low => "low",
            Speed::Normal => "normal",
            Speed::Full => "full",
        }
    }

    pub(crate) fn named(name: &str) -> Option<Speed> {
        Speed::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The threads work takes at this speed, on a computer of `cores`.
    pub(crate) fn threads(self, cores: usize) -> usize {
        match self {
            Speed::Paused | Speed::Low => 2.min(cores),
            Speed::Normal => (cores / 2).max(1),
            Speed::Full => cores,
        }
        .max(1)
    }
}

/// `serving` in `settings.json`, while a switch runs: the pack and the identity search answers
/// under, and whether an upgrade began the switch (`"why": "upgrade"`) rather than an
/// administrator's choice.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Serving {
    pack: String,
    identity: String,
    upgrade: bool,
}

/// `settings.json`, as read: the keys this build knows, and the whole object, so that a key a
/// later build wrote is kept when the file is written again.
#[derive(Debug, Clone, Default)]
pub(crate) struct Settings {
    /// `model`: the pack chosen.
    pack: Option<String>,
    speed: Speed,
    /// `serving`, while a switch runs.
    serving: Option<Serving>,
    /// `helper`: a paired helper on another computer; none is the one here.
    helper: Option<Pairing>,
    /// `similar`: what an administrator chose for similar photos, kept here as this file is
    /// written whole.
    pub(crate) similar: Option<SimilarSettings>,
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
        let text = |v: Option<&serde_json::Value>| v.and_then(|v| v.as_str()).map(str::to_owned);
        let serving = object.get("serving").and_then(|s| {
            Some(Serving {
                pack: text(s.get("pack"))?,
                identity: text(s.get("identity"))?,
                upgrade: text(s.get("why")).as_deref() == Some("upgrade"),
            })
        });
        let helper = object.get("helper").and_then(|h| {
            let pairing = Pairing::from_parts(&text(h.get("address"))?, &text(h.get("token"))?, &text(h.get("fingerprint"))?);
            pairing
                .map_err(|why| eprintln!("search: settings.json: the remote helper: {why}; the one here is used"))
                .ok()
        });
        Settings {
            helper,
            pack: text(object.get("model")),
            speed: text(object.get("speed")).and_then(|s| Speed::named(&s)).unwrap_or_default(),
            serving,
            similar: object.get("similar").and_then(SimilarSettings::read),
            object,
        }
    }

    fn pack(&self) -> &str {
        self.pack.as_deref().unwrap_or(DEFAULT_PACK)
    }

    /// These settings with `change` made, the object's keys written again from the fields.
    fn with(&self, change: impl FnOnce(&mut Settings)) -> Settings {
        let mut s = self.clone();
        change(&mut s);
        let o = &mut s.object;
        if let Some(pack) = &s.pack {
            o.insert("model".into(), pack.as_str().into());
        }
        o.insert("speed".into(), s.speed.name().into());
        match &s.serving {
            Some(v) => {
                let mut serving = serde_json::json!({ "pack": v.pack, "identity": v.identity });
                if v.upgrade {
                    serving["why"] = "upgrade".into();
                }
                o.insert("serving".into(), serving)
            }
            None => o.remove("serving"),
        };
        // Only when it changed: a pairing this build cannot read is kept as it is.
        match &s.helper {
            _ if s.helper == self.helper => None,
            Some(pairing) => {
                let (address, token, fingerprint) = pairing.parts();
                let helper = serde_json::json!({ "address": address, "token": token, "fingerprint": fingerprint });
                o.insert("helper".into(), helper)
            }
            None => o.remove("helper"),
        };
        // Only when it changed, for the same reason.
        if s.similar != self.similar
            && let Some(similar) = &s.similar
        {
            similar.write(o);
        }
        s
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(&self.object).expect("a map serialises");
        bytes.push(b'\n');
        bytes
    }
}

/// A pack in use: its engine, which passed its check, and its helper's use.
struct Side {
    pack: String,
    engine: SearchEngine,
    /// When its helper was last asked something: it is ended after the desk's idle time ([`REST`]).
    used: Mutex<Option<Instant>>,
    /// The speed its helper was last set to.
    applied: Mutex<Option<Speed>>,
}

impl Side {
    fn new(pack: &str, engine: SearchEngine) -> Side {
        Side {
            pack: pack.to_owned(),
            engine,
            used: Mutex::new(None),
            applied: Mutex::new(None),
        }
    }

    fn identity(&self) -> &str {
        self.engine.identity()
    }

    fn space(&self) -> fotela_core::Result<VectorSpace> {
        let dim =
            u16::try_from(self.engine.dim()).map_err(|_| Error::Environment("the search model's vectors are too long".into()))?;
        VectorSpace::new(self.identity(), dim).map_err(|e| Error::Environment(e.to_string()))
    }

    fn use_now(&self) {
        *self.used.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
    }

    /// Ends the helper when it has been asked nothing for `rest`.
    fn rest_if_idle(&self, rest: Duration) {
        let idle = self
            .used
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_none_or(|t| t.elapsed() >= rest);
        if idle && self.engine.awake() {
            self.engine.rest();
        }
    }

    /// Sets the helper's threads and priority for `speed`, when they changed.
    fn apply(&self, speed: Speed) {
        let mut applied = self.applied.lock().unwrap_or_else(|p| p.into_inner());
        if *applied == Some(speed) {
            return;
        }
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        self.engine.set_low_priority(speed != Speed::Full);
        if let Err(why) = self.engine.set_threads(speed.threads(cores)) {
            eprintln!("search: {why}");
        }
        *applied = Some(speed);
    }
}

/// The engines search uses.
struct Engines {
    /// What every search is answered with, and what new photos are given their vectors under first.
    serving: Arc<Side>,
    /// The pack being switched to, once it passed its check.
    target: Option<Arc<Side>>,
    /// Why the switch to the chosen pack is held, when it is.
    held: Option<Off>,
}

/// Where the model stands for the whole server.
#[derive(Clone)]
enum Engine {
    /// The check runs (it starts once the server answers).
    Checking,
    Ready(Arc<Engines>),
    Off(Off),
}

/// Why search is off for the whole server, or a switch is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Off {
    /// No folder to look for the helper in, or no helper there.
    NoHelper,
    /// The helper does not know the pack the settings name.
    Unknown,
    /// The pack is not installed.
    NotInstalled,
    /// The helper's computer has less memory than the pack needs, so many bytes, and no photo has a
    /// vector under it.
    Memory(u64),
    /// The pack did not pass its check.
    Check,
    /// The helper failed on photo after photo.
    Failing,
    /// The paired helper on another computer cannot be reached.
    Unreachable,
    /// The helper at the paired address is not the paired one, or refused the pairing.
    NotPaired,
    /// `config.toml` names a shared helper whose token cannot be read.
    NoToken,
    /// The helper `config.toml` names is another one, or does not take the token.
    NoHousehold,
    /// The shared helper cannot load the model from before, under which the photos have their
    /// vectors, and takes no photo to make others.
    Before,
}

impl Off {
    /// Why, for people: no path, nothing the helper said.
    fn reason(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Off::NoHelper => "The search helper that comes with fotela is not beside it.",
            Off::Unknown => "The search helper does not know the chosen model.",
            Off::NotInstalled => "The search model is not installed.",
            Off::Memory(minimum) => {
                return format!(
                    "The search model needs at least {} GB of memory, and the computer search runs on has less.",
                    minimum >> 30
                )
                .into();
            }
            Off::Check => {
                "The search model did not find its known photos correctly when it was checked; it is checked again within ten minutes."
            }
            Off::Failing => "The search helper failed on photo after photo; it is checked again within ten minutes.",
            Off::Unreachable => "The search helper on the other computer cannot be reached; it is tried again.",
            Off::NotPaired => {
                "The search helper at the paired address is not the paired one, or no longer takes its pairing: pair it again."
            }
            Off::Before => {
                "The shared search helper cannot load the model that looked at this server's photos. It is tried again."
            }
            Off::NoToken => "The shared search helper's token cannot be read; the server's log says why. It is tried again.",
            Off::NoHousehold => {
                "The shared search helper does not take this server's token, or is not the one config.toml names. It is tried again."
            }
        })
    }

    /// The trouble a failure was, as a reason, else `otherwise`.
    fn of(failure: &HelperFailure, otherwise: Off) -> Off {
        match failure.trouble {
            Some(Trouble::Unreachable) => Off::Unreachable,
            Some(Trouble::NotPaired) => Off::NotPaired,
            Some(Trouble::Cut) | None => otherwise,
        }
    }

    /// When to try again after the `tries`th time in a row: an unreachable helper after 10 s,
    /// 1 min, then every 10 min; anything else after [`RECHECK`].
    fn again_after(self, tries: u32) -> Duration {
        match (self, tries) {
            (Off::Unreachable | Off::NoToken | Off::NoHousehold | Off::Before, 0 | 1) => Duration::from_secs(10),
            (Off::Unreachable | Off::NoToken | Off::NoHousehold | Off::Before, 2) => Duration::from_secs(60),
            _ => RECHECK,
        }
    }
}

/// One library's progress under one identity, as the routes see it.
#[derive(Debug, Clone, Copy, Default)]
struct Progress {
    done: u64,
    total: u64,
    passed_over: u64,
    /// Photos are left to take.
    left: bool,
}

/// One library's progress, replaced whole: under the serving identity, and the target's.
#[derive(Debug, Clone, Copy, Default)]
struct Published {
    serving: Progress,
    target: Option<Progress>,
}

/// A query's vector, by the pack identity and the text it was made of.
type KeptQuery = (String, String, Arc<Vec<f32>>);

/// How an engine is made of a pack, under one of its identities kept from before or its own (none):
/// checked ([`SearchHelper::works_as`]); unchecked in tests.
type Make = fn(&SearchHelper, &str, Option<&str>) -> Result<SearchEngine, HelperFailure>;

/// Whether an engine's helper may run now: below 8 GB during a switch, only one at a time.
enum Turn<'a> {
    /// No such rule now.
    Free,
    /// The other is ended; it stays so while this is held.
    Mine(#[allow(dead_code, reason = "held, not read: the other waits while it lives")] MutexGuard<'a, ()>),
    /// The target waits: a search uses the serving helper.
    Wait,
}

/// Who gives the photos their vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Describes {
    /// The helper, as it does the search texts.
    Helper,
    /// The photo workers; the helper is asked texts only.
    Workers,
    /// The helper is shared and takes texts only, and there are no workers: new photos wait.
    Nobody,
}

/// What a helper says of itself.
#[derive(Clone)]
struct About {
    version: String,
    /// Its computer's memory.
    memory: Option<u64>,
    /// Its processor is one the model runs slowly on.
    slow_cpu: bool,
    /// It is shared by several households: search texts only, and its models are not ours to change.
    shared: bool,
    max_characters: Option<usize>,
}

/// Search for every library, between the worker and the routes.
pub(crate) struct SearchDesk {
    folder: SearchFolder,
    /// The helper here, or the paired one on another computer.
    helper: RwLock<Option<SearchHelper>>,
    make: Make,
    engine: RwLock<Engine>,
    settings: RwLock<Settings>,
    /// The packs the helper knows, as it last said.
    packs: RwLock<Vec<PackInfo>>,
    /// What the helper last said of itself.
    about: RwLock<Option<About>>,
    /// The helper `config.toml` names, set by whoever runs the server: it goes before one paired on
    /// the page, and the page cannot change it.
    operator: Option<SearchHelperSettings>,
    /// Photo workers give the photos their vectors: the helper is asked texts only.
    workers: bool,
    /// Held while an engine's helper runs below 8 GB during a switch ([`Turn`]).
    alone: Mutex<()>,
    /// How long a helper asked nothing is kept, in milliseconds: [`REST`], shorter in tests.
    rest_ms: AtomicU64,
    /// [`QUIET`] in milliseconds, shorter in tests.
    quiet_ms: AtomicU64,
    progress: RwLock<HashMap<LibraryId, Published>>,
    /// The time one photo takes at the speed now, rest included, as last measured.
    per_photo: RwLock<Option<Duration>>,
    queries: Mutex<VecDeque<KeptQuery>>,
    /// A pack was deleted: the worker removes the vectors no installed pack has.
    retidy: AtomicBool,
    /// Another helper was paired, or a pack installed: the worker checks search again with it.
    recheck: AtomicBool,
    /// The worker is checking search, or about to: answers say so, and the page reads them again.
    checking: AtomicBool,
    download: Mutex<Download>,
    /// Set by [`SearchDesk::changed`]; the worker takes it.
    woken: Mutex<bool>,
    wake: Condvar,
}

impl SearchDesk {
    /// The helper beside the executable (or in `FOTELA_SEARCH_DIR`), with its packs in `folder`;
    /// checked by [`start`], not here.
    /// `operator` is the helper `config.toml` names, if any.
    pub(crate) fn new(folder: SearchFolder, operator: Option<SearchHelperSettings>) -> SearchDesk {
        let settings = read_settings(&folder);
        let helper = match operator {
            // Its token is read when search is checked.
            Some(_) => None,
            None => helper_for(&folder, &settings),
        };
        SearchDesk::with(folder, helper, SearchHelper::works_as).naming(operator)
    }

    /// The desk with the helper `config.toml` names.
    pub(crate) fn naming(self, operator: Option<SearchHelperSettings>) -> SearchDesk {
        SearchDesk { operator, ..self }
    }

    /// The desk when photo workers are set up.
    pub(crate) fn beside_workers(self, workers: bool) -> SearchDesk {
        SearchDesk { workers, ..self }
    }

    /// `helper` instead of the one the settings name.
    pub(crate) fn with(folder: SearchFolder, helper: Option<SearchHelper>, make: Make) -> SearchDesk {
        let settings = read_settings(&folder);
        SearchDesk {
            helper: RwLock::new(helper),
            make,
            folder,
            engine: RwLock::new(Engine::Checking),
            settings: RwLock::new(settings),
            packs: RwLock::new(Vec::new()),
            about: RwLock::new(None),
            operator: None,
            workers: false,
            alone: Mutex::new(()),
            rest_ms: AtomicU64::new(REST.as_millis() as u64),
            quiet_ms: AtomicU64::new(QUIET.as_millis() as u64),
            progress: RwLock::new(HashMap::new()),
            per_photo: RwLock::new(None),
            queries: Mutex::new(VecDeque::new()),
            retidy: AtomicBool::new(false),
            recheck: AtomicBool::new(false),
            checking: AtomicBool::new(false),
            download: Mutex::new(Download::default()),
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

    pub(crate) fn settings(&self) -> Settings {
        self.settings.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn helper(&self) -> Option<SearchHelper> {
        let helper = self.helper.read().unwrap_or_else(|p| p.into_inner()).clone();
        if self.describes() == Describes::Workers {
            helper.map(SearchHelper::for_texts_only)
        } else {
            helper
        }
    }

    /// What searches are answered with now, else why not.
    fn ready(&self) -> Result<Arc<Side>, Cow<'static, str>> {
        match self.engine() {
            Engine::Ready(engines) => Ok(engines.serving.clone()),
            Engine::Checking => Err("Search is starting: its model is being checked.".into()),
            Engine::Off(off) => Err(off.reason()),
        }
    }

    fn publish(&self, lib: &LibraryId, published: Published) {
        self.progress
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(lib.clone(), published);
    }

    /// The library's progress; before the worker's first look at it, none.
    fn progress(&self, lib: &LibraryId) -> Option<Published> {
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

    /// The vector of `text` under `side`'s pack: kept from an earlier search, or asked of the
    /// helper (while the worker's photo, if any, finishes).
    fn query(&self, side: &Side, text: &str) -> Result<Arc<Vec<f32>>, HelperFailure> {
        let identity = side.identity();
        {
            let mut kept = self.queries.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(at) = kept.iter().position(|(i, t, _)| i == identity && t == text) {
                let found = kept.remove(at).expect("found above");
                let vector = found.2.clone();
                kept.push_front(found);
                return Ok(vector);
            }
        }
        side.use_now();
        let vector = Arc::new(self.text(side, text)?);
        let mut kept = self.queries.lock().unwrap_or_else(|p| p.into_inner());
        kept.push_front((identity.to_owned(), text.to_owned(), vector.clone()));
        kept.truncate(QUERIES);
        Ok(vector)
    }

    /// The vector of `text`, asked of `side`'s helper. One at the lowest priority that has not
    /// answered within [`PATIENCE`] (a photo in flight, then the text) is ended, with the photo
    /// of the target that holds the computer below 8 GB, and the text asked at normal priority.
    fn text(&self, side: &Side, text: &str) -> Result<Vec<f32>, HelperFailure> {
        // Below 8 GB the target's photo holds the computer too ([`SearchDesk::turn`]).
        let small = self.small_memory();
        let in_the_way: Vec<Arc<Side>> = match self.engine() {
            Engine::Ready(engines) => [Some(Arc::clone(&engines.serving)), engines.target.clone()]
                .into_iter()
                .flatten()
                .filter(|s| small || s.identity() == side.identity())
                .collect(),
            _ => Vec::new(),
        };
        let (answered, waiting) = std::sync::mpsc::channel::<()>();
        let timer = std::thread::Builder::new().name("search-patience".into()).spawn(move || {
            if waiting.recv_timeout(PATIENCE) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                for side in &in_the_way {
                    side.engine.cut();
                }
            }
        });
        if let Err(e) = timer {
            eprintln!("search: {e}");
        }
        let turn = self.turn(side);
        let mut vector = side.engine.text(text);
        if matches!(&vector, Err(f) if f.trouble == Some(Trouble::Cut)) {
            // Its own text, cut: asked again at normal priority.
            vector = side.engine.text(text);
        }
        drop(answered);
        drop(turn);
        vector
    }

    /// The pack `id` as an engine under `identity` (one kept from before; its own when none or
    /// the same), when the helper knows it, it is installed and it passes.
    fn side(&self, helper: &SearchHelper, packs: &[PackInfo], id: &str, identity: Option<&str>) -> Result<Side, Off> {
        match packs.iter().find(|p| p.id == id) {
            None => Err(Off::Unknown),
            Some(p) if !p.installed => Err(Off::NotInstalled),
            Some(p) => {
                let identity = identity.filter(|i| *i != p.identity);
                if identity.is_some_and(|i| !p.previous.iter().any(|kept| kept == i)) {
                    return Err(Off::Unknown);
                }
                match (self.make)(helper, id, identity) {
                    Ok(engine) => Ok(Side::new(id, engine)),
                    Err(failure) => {
                        eprintln!("search: {id}: {failure}");
                        Err(self.off_of(&failure, Off::Check))
                    }
                }
            }
        }
    }

    /// The packs, asked of the helper again, with what it says of itself.
    fn packs_now(&self, helper: &SearchHelper) -> Result<Vec<PackInfo>, HelperFailure> {
        let hello = helper.hello()?;
        *self.packs.write().unwrap_or_else(|p| p.into_inner()) = hello.packs.clone();
        *self.about.write().unwrap_or_else(|p| p.into_inner()) = Some(About {
            version: hello.version,
            memory: hello.memory,
            slow_cpu: hello.slow_cpu,
            shared: hello.shared,
            max_characters: hello.max_characters,
        });
        Ok(hello.packs)
    }

    /// The pack chosen, and its identity now when the helper said.
    fn wanted(&self) -> (String, Option<String>) {
        let chosen = self.settings().pack().to_owned();
        let packs = self.packs.read().unwrap_or_else(|p| p.into_inner());
        let identity = packs.iter().find(|p| p.id == chosen).map(|p| p.identity.clone());
        (chosen, identity)
    }

    fn rest(&self) -> Duration {
        Duration::from_millis(self.rest_ms.load(Ordering::SeqCst))
    }

    fn quiet(&self) -> Duration {
        Duration::from_millis(self.quiet_ms.load(Ordering::SeqCst))
    }

    /// Why `failure` turns search off, or holds a switch. A helper `config.toml` names is not paired
    /// on the page, where a refused pairing is made again.
    fn off_of(&self, failure: &HelperFailure, otherwise: Off) -> Off {
        match Off::of(failure, otherwise) {
            Off::NotPaired if self.operator.is_some() => Off::NoHousehold,
            off => off,
        }
    }

    fn about(&self) -> Option<About> {
        self.about.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Whether the helper is shared by several households, as it last said: whoever runs it installs,
    /// deletes and throttles its models. Who looks at the photos is [`SearchDesk::describes`].
    fn shared(&self) -> bool {
        self.about().is_some_and(|a| a.shared)
    }

    /// Who gives the photos their vectors, by what the helper last said.
    fn describes(&self) -> Describes {
        if self.workers {
            Describes::Workers
        } else if self.shared() {
            Describes::Nobody
        } else {
            Describes::Helper
        }
    }

    /// The least memory `pack` needs, when the helper's computer has too little of it to begin
    /// looking at photos with it. Nothing where the photos are looked at elsewhere: the helper then
    /// loads only what reads texts.
    fn too_small_for(&self, pack: &str) -> Option<u64> {
        match self.describes() {
            Describes::Helper => too_little_memory(self.about().and_then(|a| a.memory), pack),
            Describes::Workers | Describes::Nobody => None,
        }
    }

    /// The longest search text taken now, in characters.
    fn max_query(&self) -> usize {
        self.about()
            .and_then(|a| a.max_characters)
            .map_or(MAX_QUERY, |m| m.min(MAX_QUERY))
    }

    /// Whether the helper's computer has less than 8 GB, or did not say. A shared one holds its
    /// models as it can: its memory is not ours to spare.
    fn small_memory(&self) -> bool {
        self.about()
            .is_none_or(|a| !a.shared && a.memory.is_none_or(|m| m < SMALL_MEMORY))
    }

    /// The helper `config.toml` names, its token read now; `Off::NoToken`, logged, when it cannot be.
    fn take_operators(&self) -> Result<(), Off> {
        let Some(operator) = &self.operator else {
            return Ok(());
        };
        let helper = operators_helper(&self.folder, operator).map_err(|why| {
            eprintln!("search: {why}");
            Off::NoToken
        })?;
        *self.helper.write().unwrap_or_else(|p| p.into_inner()) = Some(helper);
        Ok(())
    }

    /// Whether `side`'s helper may run now. Below 8 GB during a switch the other is ended first,
    /// and the target waits while the serving helper is in use: a search ends the target's, and
    /// the target goes on once the serving helper rested.
    fn turn(&self, side: &Side) -> Turn<'_> {
        if !self.small_memory() {
            return Turn::Free;
        }
        // Also while a switch's engine is being made and checked (`Worker::plan`, `check`).
        let alone = self.alone.lock().unwrap_or_else(|p| p.into_inner());
        let Engine::Ready(engines) = self.engine() else {
            return Turn::Mine(alone);
        };
        let Some(target) = &engines.target else {
            return Turn::Mine(alone);
        };
        let is_target = side.identity() == target.identity();
        let other = if is_target { &engines.serving } else { target };
        if is_target && other.engine.awake() {
            return Turn::Wait;
        }
        if other.engine.awake() {
            other.engine.rest();
        }
        Turn::Mine(alone)
    }
}

/// The settings in `folder`; the defaults when they cannot be read.
fn read_settings(folder: &SearchFolder) -> Settings {
    match folder.read_settings() {
        Ok(bytes) => Settings::parse(bytes.as_deref()),
        Err(e) => {
            eprintln!("search: settings.json cannot be read ({e}); the default settings are used");
            Settings::default()
        }
    }
}

/// The helper `settings` name: the paired one on another computer, else the one beside fotela.
fn helper_for(folder: &SearchFolder, settings: &Settings) -> Option<SearchHelper> {
    let models = folder.for_helper();
    match &settings.helper {
        Some(pairing) => Some(SearchHelper::remote(pairing.clone(), models)),
        None => this_helper(models),
    }
}

/// The helper `[search_helper]` of `config.toml` names. The reason it cannot be used never holds the
/// token.
fn operators_helper(folder: &SearchFolder, operator: &SearchHelperSettings) -> Result<SearchHelper, String> {
    let file = operator.token_file.display();
    let token = std::fs::read_to_string(&operator.token_file)
        .map_err(|e| format!("the token file {file} of [search_helper] cannot be read: {e}"))?;
    let pairing = Pairing::from_parts(&operator.address, token.trim(), &operator.fingerprint)
        .map_err(|_| format!("the token file {file} of [search_helper] holds no token: the second part of the pairing code"))?;
    Ok(SearchHelper::remote(pairing, folder.for_helper()))
}

/// The helper the commands of `fotela search` use: the one `serve` uses.
pub(crate) fn helper_of(inst: &Instance) -> Result<Option<SearchHelper>, String> {
    let folder = inst.search_folder();
    match inst.search_helper_settings().map_err(|e| e.to_string())? {
        Some(operator) => operators_helper(&folder, &operator).map(Some),
        None => Ok(helper_for(&folder, &read_settings(&folder))),
    }
}

/// The pack chosen, for `fotela search`: the administrator's choice, or the default.
pub(crate) fn chosen_in(inst: &Instance) -> String {
    read_settings(&inst.search_folder()).pack().to_owned()
}

/// The pack `serve` would answer searches with, and the identity when it is not the pack's own now:
/// the one serving while a switch runs, one an upgrade switches from, or else the chosen one.
pub(crate) fn answers_in(inst: &Instance, packs: &[PackInfo], vectors: &dyn Fn(&str, usize) -> u64) -> (String, Option<String>) {
    let settings = read_settings(&inst.search_folder());
    let serving = settings.serving.clone().map(|s| (s.pack, s.identity));
    match serving.or_else(|| upgrade_from(packs, settings.pack(), vectors)) {
        Some((pack, identity)) => (pack, Some(identity)),
        None => (settings.pack().to_owned(), None),
    }
}

/// Why the settings were not saved.
enum Unsaved {
    /// Writing them failed (logged): the server goes on.
    Failed,
    /// The writer had stopped before.
    Stopped(Error),
}

/// Writes the settings `change` makes of the ones now, on the writer thread (one change after
/// another, so that none is lost), and keeps them. Answered whatever happens, so that the writer
/// goes on. Blocks.
fn save(app: &Arc<App>, change: impl FnOnce(&mut Settings) + Send + 'static) -> Result<(), Unsaved> {
    let on_writer = app.clone();
    let saved = app.writer.run(move |_| {
        let desk = &on_writer.search;
        let saved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let settings = desk.settings().with(change);
            desk.folder.replace_settings(&settings.bytes())?;
            *desk.settings.write().unwrap_or_else(|p| p.into_inner()) = settings;
            Ok::<_, fotela_core::search::StoreError>(())
        }));
        Ok(match saved {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("a panic".to_owned()),
        })
    });
    match saved {
        Ok(Ok(())) => Ok(()),
        Ok(Err(why)) => {
            eprintln!("search: settings.json could not be written: {why}");
            Err(Unsaved::Failed)
        }
        Err(e) => Err(Unsaved::Stopped(e)),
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

/// What the worker keeps of one library under one identity.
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
    /// By library and identity.
    libraries: HashMap<(LibraryId, String), Library>,
    refreshed: Option<Instant>,
    /// The index changed since the libraries were last listed.
    stale: bool,
    /// Photos in a row the helper failed on, by identity.
    failures: HashMap<String, u32>,
    /// When search was turned off, to check again.
    off_since: Option<Instant>,
    /// The pack a switch to is held, why, and since when, to try it again.
    held: Option<(String, Off, Instant)>,
    /// Times in a row search was off, or a switch held, for the same reason: an unreachable helper
    /// is tried again sooner at first.
    tries: u32,
    /// The photos the helper failed on under the target were tried once more.
    retried: bool,
    /// The vectors no engine or installed pack uses were removed.
    tidied: bool,
}

impl Worker {
    fn turn(&mut self, app: &Arc<App>) {
        let desk = &app.search;
        if desk.recheck.load(Ordering::SeqCst) {
            self.tries = 0;
            self.check(app);
            return;
        }
        let engines = match desk.engine() {
            Engine::Checking => {
                self.check(app);
                return;
            }
            Engine::Off(off) if self.off_since.is_none_or(|t| t.elapsed() >= off.again_after(self.tries)) => {
                self.check(app);
                return;
            }
            Engine::Off(_) => {
                self.let_go(app);
                if desk.wait_wake(REFRESH) {
                    // A setting changed: the chosen pack may be another.
                    self.off_since = None;
                }
                return;
            }
            Engine::Ready(engines) => engines,
        };
        let upgraded = |side: &Side| side.engine.upgraded();
        if upgraded(&engines.serving) | engines.target.as_deref().is_some_and(upgraded) {
            // A remote helper upgraded while the server runs: checked again, an upgrade begins.
            eprintln!("search: the search helper was upgraded; search is checked again");
            self.tries = 0;
            self.check(app);
            return;
        }
        if self.plan(app, &engines) {
            return;
        }
        download_upgrade(app, &engines);
        if desk.retidy.swap(false, Ordering::SeqCst) {
            self.tidied = false;
        }
        if !self.tidied {
            self.tidy(app, &engines);
        }
        match self.step(app, &engines) {
            Ok(None) => {}
            Ok(Some(wait)) => {
                engines.serving.rest_if_idle(desk.rest());
                if let Some(target) = &engines.target {
                    target.rest_if_idle(desk.rest());
                }
                if desk.wait_wake(wait) {
                    self.refreshed = None;
                }
            }
            Err(e) => {
                // A cache that cannot be read or written now may be later; nothing here is the
                // truth, and nothing stops the server.
                eprintln!("search: {e}; trying again in a minute");
                self.let_go(app);
                self.reader = None;
                self.libraries.clear();
                desk.wait_wake(Duration::from_secs(60));
            }
        }
    }

    /// Asks for no vectors while search is off, as which model they would be for is not known, or
    /// while they cannot be kept. What a worker makes meanwhile waits until it is known.
    fn let_go(&self, app: &App) {
        crate::wanted::vectors(app, Vec::new());
        if app.search.describes() == Describes::Workers {
            for doc in app.libraries.now().iter() {
                app.workers.wants(&doc.library_id, Desk::Search, Instant::now(), None);
            }
        }
    }

    /// Keeps the vectors that came from the photo workers. Every library is listed: a photo that is
    /// on no list is one that went.
    fn take_vectors(&mut self, app: &App) -> fotela_core::Result<()> {
        let reader = self.reader.as_ref().expect("opened by the caller");
        let mut deliveries = app.workers.take(Desk::Search).into_iter();
        while let Some(delivery) = deliveries.next() {
            let (key, Thing::Vector(identity)) = (&delivery.key, &delivery.thing) else {
                continue;
            };
            // Search moved to another model since it was asked for.
            let Some(library) = self.libraries.get_mut(&(key.library.clone(), identity.clone())) else {
                continue;
            };
            let Some(c) = library.vectors.take(&key.hash, key.orientation) else {
                continue;
            };
            let dim = usize::from(library.vectors.table().space().dim());
            match &delivery.came {
                Came::Vector(vector) if vector.len() == dim => match library.vectors.store(reader, &c, vector) {
                    Ok(_) => library.errors = 0,
                    Err(e) => {
                        library.vectors.give_back(c);
                        // Everything is listed again a minute later, and these are tried again.
                        app.workers
                            .put_back(Desk::Search, std::iter::once(delivery).chain(deliveries));
                        return Err(e);
                    }
                },
                Came::Vector(_) | Came::Faces(_) | Came::Nothing => library.vectors.pass_over(&c),
            }
        }
        Ok(())
    }

    /// Says which photos of `lib` lack a vector under the model in use, and under the one search
    /// moves to; none are asked for while search is paused.
    fn ask_workers(&self, app: &App, lib: &LibraryId, sides: &[&Arc<Side>], looked: Instant) {
        let paused = app.search.settings().speed == Speed::Paused;
        let mut lacks = Vec::new();
        for side in sides {
            let library = self.libraries.get(&(lib.clone(), side.identity().to_owned()));
            for c in library.iter().flat_map(|l| l.vectors.waiting()) {
                let key = Key {
                    library: lib.clone(),
                    hash: c.content_hash.clone(),
                    orientation: c.orientation,
                };
                lacks.push((key, Thing::Vector(side.identity().to_owned())));
            }
        }
        app.workers.wants(lib, Desk::Search, looked, (!paused).then_some(lacks));
    }

    /// The engines changed: what was kept for the old ones is let go.
    fn engines_changed(&mut self, app: &App, engines: Engine) {
        let desk = &app.search;
        if let Engine::Ready(e) = &engines {
            if desk.describes() == Describes::Nobody {
                eprintln!("search: the helper is shared and takes search texts only: new photos wait for a worker");
            }
            let keep: Vec<&str> = [Some(e.serving.identity()), e.target.as_ref().map(|t| t.identity())]
                .into_iter()
                .flatten()
                .collect();
            self.libraries.retain(|(_, identity), _| keep.contains(&identity.as_str()));
            match &e.target {
                Some(t) => eprintln!("search: {}, switching to {}", e.serving.identity(), t.identity()),
                None => eprintln!("search: {}", e.serving.identity()),
            }
            if let Some(off) = e.held {
                eprintln!("search: the switch to {} is held: {}", desk.settings().pack(), off.reason());
                let again = self.held.as_ref().is_some_and(|(_, was, _)| *was == off);
                self.tries = if again { self.tries + 1 } else { 1 };
                self.held = Some((desk.settings().pack().to_owned(), off, Instant::now()));
            } else {
                self.held = None;
                self.tries = 0;
            }
        } else {
            self.libraries.clear();
        }
        desk.set_engine(engines);
        self.failures.clear();
        self.retried = false;
        self.tidied = false;
        self.refreshed = None;
    }

    /// Checks the chosen pack, and the one search answered with while a switch ran.
    /// [`Worker::check_now`], said in the answers while it runs. The request to check again is
    /// taken only once `checking` is set, so no answer between the two says neither; one made
    /// while it runs is kept for the next turn.
    fn check(&mut self, app: &Arc<App>) {
        let desk = &app.search;
        desk.checking.store(true, Ordering::SeqCst);
        desk.recheck.store(false, Ordering::SeqCst);
        self.check_now(app);
        desk.checking.store(false, Ordering::SeqCst);
    }

    fn check_now(&mut self, app: &Arc<App>) {
        let desk = &app.search;
        let was = match desk.engine() {
            Engine::Off(off) => Some(off),
            _ => None,
        };
        let vectors = |identity: &str, dim: usize| -> u64 {
            let Ok(space) = u16::try_from(dim)
                .map_err(|_| ())
                .and_then(|d| VectorSpace::new(identity, d).map_err(|_| ()))
            else {
                return 0;
            };
            let libraries = app.libraries.now();
            libraries
                .iter()
                .map(|doc| match app.viewer.vector_count(&doc.library_id, &space) {
                    Ok(n) => n,
                    Err(e) => {
                        eprintln!("search: {e}");
                        0
                    }
                })
                .sum()
        };
        let (engine, record) = check(desk, &vectors);
        if let Record::Begin(serving) = &record {
            let serving = serving.clone();
            eprintln!(
                "search: an upgrade: {} answers searches until every photo has its vector under the model now",
                serving.identity
            );
            let _ = save(app, move |s| s.serving = Some(serving));
        }
        self.off_since = matches!(engine, Engine::Off(_)).then(Instant::now);
        let tries = self.tries;
        if let Engine::Off(off) = engine {
            eprintln!("search: off: {}", off.reason());
        }
        let off = match engine {
            Engine::Off(off) => Some(off),
            _ => None,
        };
        self.engines_changed(app, engine);
        if off.is_some() {
            self.tries = if off == was { tries + 1 } else { 1 };
        }
        if matches!(record, Record::Settle) {
            // The pack search answered with is gone or is the chosen one: the switch is over.
            let _ = save(app, |s| s.serving = None);
        }
    }

    /// Follows the chosen pack: a switch begun, given up or held. Says whether the engines
    /// changed.
    fn plan(&mut self, app: &Arc<App>, engines: &Engines) -> bool {
        let desk = &app.search;
        let settings = desk.settings();
        let wanted = desk.wanted();
        let chosen = wanted.0.clone();
        let is_wanted =
            |side: &Side| side.pack == wanted.0 && wanted.1.as_deref().is_none_or(|identity| identity == side.identity());
        let serving = &engines.serving;
        if is_wanted(serving) {
            if engines.target.is_none() && engines.held.is_none() {
                if settings.serving.is_some() {
                    let _ = save(app, |s| s.serving = None);
                }
                return false;
            }
            // Given up: what was made for the target stays, for a switch to it later.
            if let Some(target) = &engines.target {
                target.engine.rest();
            }
            if save(app, |s| s.serving = None).is_err() {
                return false;
            }
            let back = Engines {
                serving: serving.clone(),
                target: None,
                held: None,
            };
            self.engines_changed(app, Engine::Ready(Arc::new(back)));
            return true;
        }
        if engines.target.as_deref().is_some_and(is_wanted) {
            return false;
        }
        let tries = self.tries;
        let waiting = self
            .held
            .as_ref()
            .is_some_and(|(pack, off, since)| *pack == chosen && since.elapsed() < off.again_after(tries));
        if engines.target.is_none() && waiting {
            return false;
        }
        // Another pack: the one being switched to, if any, is given up for it.
        let Some(helper) = desk.helper() else {
            return false;
        };
        if let Some(target) = &engines.target {
            target.engine.rest();
        }
        let target = match desk.packs_now(&helper) {
            Ok(packs) => {
                // Below 8 GB the target's check loads its model: the serving one is ended first.
                let small = desk.small_memory();
                let _alone = small.then(|| {
                    let alone = desk.alone.lock().unwrap_or_else(|p| p.into_inner());
                    serving.engine.rest();
                    alone
                });
                let side = desk.side(&helper, &packs, &chosen, None);
                if let (true, Ok(side)) = (small, &side) {
                    // Ended too, before the lock goes: a search until the engines change is
                    // answered by the serving one, which must find it ended.
                    side.engine.rest();
                }
                side
            }
            Err(failure) => {
                eprintln!("search: {failure}");
                Err(desk.off_of(&failure, Off::Check))
            }
        };
        let was = Serving {
            pack: serving.pack.clone(),
            identity: serving.identity().to_owned(),
            upgrade: settings
                .serving
                .as_ref()
                .is_some_and(|s| s.upgrade && s.identity == serving.identity()),
        };
        if save(app, move |s| {
            // From the engine itself: a choice saved while search moved may name the pack before.
            s.serving = Some(was);
        })
        .is_err()
        {
            return false;
        }
        let (target, held) = match target {
            Ok(side) => (Some(Arc::new(side)), None),
            Err(off) => (None, Some(off)),
        };
        let next = Engines {
            serving: serving.clone(),
            target,
            held,
        };
        self.engines_changed(app, Engine::Ready(Arc::new(next)));
        true
    }

    /// Removes the vectors of identities neither an engine nor an installed pack has (a pack
    /// deleted, or one an upgrade changed). Safe to repeat.
    fn tidy(&mut self, app: &Arc<App>, engines: &Engines) {
        let desk = &app.search;
        if desk.describes() == Describes::Nobody {
            // Nobody could make them again, and what this helper does not know the one before it may:
            // nothing is removed.
            return;
        }
        let mut keep: Vec<String> = vec![engines.serving.identity().to_owned()];
        if let Some(target) = &engines.target {
            keep.push(target.identity().to_owned());
        }
        let packs = desk.packs.read().unwrap_or_else(|p| p.into_inner()).clone();
        for p in packs.iter().filter(|p| p.installed) {
            keep.push(p.identity.clone());
            keep.extend(p.previous.iter().cloned());
        }
        let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
        for doc in app.libraries.now().iter() {
            match app.viewer.keep_vectors(&doc.library_id, &keep) {
                Ok(0) => {}
                Ok(n) => eprintln!(
                    "search: removed the vectors of {n} model(s) no longer installed in {}",
                    app.log_name(doc.slug.as_str())
                ),
                Err(e) => {
                    eprintln!("search: {e}");
                    return;
                }
            }
        }
        self.tidied = true;
    }

    /// One round: the libraries, new photos, a few taken. `None` when there is more to do at
    /// once, or how long to wait for something to do.
    fn step(&mut self, app: &Arc<App>, engines: &Engines) -> fotela_core::Result<Option<Duration>> {
        let desk = &app.search;
        let viewer = &app.viewer;
        if desk.woken(true) {
            self.refreshed = None;
        }
        let describes = match desk.describes() {
            // It said that it is shared when it was connected to again, since search was checked.
            Describes::Helper if engines.serving.engine.texts_only() => Describes::Nobody,
            as_checked => as_checked,
        };
        let workers = describes == Describes::Workers;
        // No other than the helper is throttled here. With nobody the photos wait, and none is
        // passed over.
        let speed = if describes == Describes::Helper {
            desk.settings().speed
        } else {
            Speed::Paused
        };
        // Below 8 GB during a switch: the target at the lowest speed, and only once the serving
        // helper rested (a search uses it meanwhile).
        let small = engines.target.is_some() && desk.small_memory();
        // Below 8 GB, photos are taken by the one in memory: the serving one while a search uses
        // it (new photos only), else the target.
        let mut serving_now = small && engines.serving.engine.awake();
        let speed_of = |side: &Side| {
            let target = engines.target.as_ref().is_some_and(|t| t.identity() == side.identity());
            if small && target && speed != Speed::Paused {
                Speed::Low
            } else {
                speed
            }
        };
        if self.reader.is_none() {
            self.reader = Some(viewer.reader()?);
            self.refreshed = None;
        }
        let reader = self.reader.as_mut().expect("opened above");
        self.stale |= reader.changed()?;
        let refresh = self.refreshed.is_none() || (self.stale && self.refreshed.is_some_and(|t| t.elapsed() >= REFRESH));

        // The serving side first: a photo new during a switch is found at once.
        let sides: Vec<&Arc<Side>> = [Some(&engines.serving), engines.target.as_ref()]
            .into_iter()
            .flatten()
            .collect();
        let made = describes != Describes::Nobody && desk.settings().speed != Speed::Paused;
        let spaces = sides.iter().filter(|_| made).map(|side| side.space());
        crate::wanted::vectors(app, spaces.collect::<Result<_, _>>()?);
        let libraries = app.libraries.now();
        self.libraries
            .retain(|(lib, _), _| libraries.iter().any(|d| &d.library_id == lib));
        for doc in libraries.iter() {
            for side in &sides {
                let key = (doc.library_id.clone(), side.identity().to_owned());
                if let std::collections::hash_map::Entry::Vacant(entry) = self.libraries.entry(key) {
                    let vectors = LibraryVectors::open(viewer, doc.library_id.clone(), &side.space()?)?;
                    entry.insert(Library {
                        vectors,
                        failed: 0,
                        errors: 0,
                        listed: false,
                    });
                }
            }
        }

        let reader = self.reader.as_ref().expect("opened above");
        let mut listed = Vec::new();
        for doc in libraries.iter() {
            let looked = Instant::now();
            let mut fresh = false;
            for side in &sides {
                let library = self
                    .libraries
                    .get_mut(&(doc.library_id.clone(), side.identity().to_owned()))
                    .expect("kept above");
                if refresh || !library.listed {
                    library.vectors.refresh(reader)?;
                    library.listed = true;
                    fresh = true;
                }
            }
            if fresh {
                listed.push((&doc.library_id, looked));
            }
        }
        if workers {
            self.take_vectors(app)?;
            for (lib, looked) in listed {
                self.ask_workers(app, lib, &sides, looked);
            }
        }
        let reader = self.reader.as_ref().expect("opened above");
        let mut more = false;
        // Searches answered at normal priority: that helper's photos wait until they are quiet.
        let mut hold = None;
        let mut took = false;
        for doc in libraries.iter() {
            let lib = &doc.library_id;
            self.publish(desk, lib, engines);
            for _ in 0..TURN {
                if speed == Speed::Paused || desk.woken(false) {
                    break;
                }
                // Each, as below 8 GB a search may have cut the target's photo.
                let waits = |side: &Side| small && (side.identity() == engines.serving.identity()) != serving_now;
                let next = sides.iter().find(|side| {
                    !waits(side)
                        && self
                            .libraries
                            .get(&(lib.clone(), side.identity().to_owned()))
                            .is_some_and(|l| l.vectors.has_next())
                        // A helper answering searches at normal priority takes no photo until they
                        // are quiet (at full speed it is at normal priority anyway); asked only
                        // with a photo for it, as it then goes back to the lowest priority, its
                        // model loaded again.
                        && (speed_of(side) == Speed::Full || match side.engine.searches_hold(desk.quiet()) {
                            Some(left) => {
                                hold = Some(hold.map_or(left, |h: Duration| h.min(left)));
                                false
                            }
                            None => true,
                        })
                });
                let Some(side) = next else {
                    break;
                };
                let identity = side.identity().to_owned();
                let library = self.libraries.get_mut(&(lib.clone(), identity.clone())).expect("kept above");
                let side_speed = speed_of(side);
                app.requests.wait_quiet();
                let turn = desk.turn(side);
                if matches!(turn, Turn::Wait) {
                    serving_now = true;
                    continue;
                }
                side.apply(side_speed);
                let began = Instant::now();
                side.use_now();
                took = true;
                let embedded = match library.vectors.embed(viewer, reader, &side.engine) {
                    Ok(embedded) => {
                        library.errors = 0;
                        embedded
                    }
                    Err(e) if e.is_storage_away() => {
                        eprintln!("search: {e}; trying again later");
                        let pause = app.mover.as_ref().map_or(REFRESH, |mover| mover.pause());
                        return Ok(Some(pause));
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
                let failures = self.failures.entry(identity.clone()).or_default();
                match embedded {
                    Embedded::Stored | Embedded::Unreadable(_) | Embedded::Gone => {
                        library.failed = 0;
                        *failures = 0;
                    }
                    Embedded::Helper(HelperFailure {
                        trouble: Some(Trouble::Cut),
                        ..
                    }) => {
                        // A search ended it, to be answered at normal priority: the photo is
                        // taken again later.
                        break;
                    }
                    Embedded::Helper(failure) if failure.trouble.is_some() => {
                        // The connection's fault, not the photo's: nothing is passed over.
                        eprintln!("search: {}", failure.message);
                        let off = desk.off_of(&failure, Off::Unreachable);
                        self.stopped(app, engines, side, off);
                        return Ok(Some(REFRESH));
                    }
                    Embedded::Helper(why) => {
                        eprintln!("search: {why}");
                        library.failed += 1;
                        *failures += 1;
                        if library.failed >= 2 {
                            library.vectors.skip();
                            library.failed = 0;
                        }
                        if *failures >= FAILURES {
                            eprintln!(
                                "search: the helper failed on {FAILURES} photos in a row under {}; trying it again in {} minutes",
                                side.identity(),
                                RECHECK.as_secs() / 60
                            );
                            self.stopped(app, engines, side, Off::Failing);
                            return Ok(Some(REFRESH));
                        }
                    }
                    Embedded::Nothing => break,
                }
                drop(turn);
                self.publish(desk, lib, engines);
                let took = began.elapsed();
                let rested = side_speed == Speed::Low && !desk.wait_wake(took);
                let per_photo = if rested { 2 * took } else { took };
                let mut measured = desk.per_photo.write().unwrap_or_else(|p| p.into_inner());
                // An average over the last few photos or so.
                *measured = Some(measured.map_or(per_photo, |m| (m * 7 + per_photo) / 8));
                drop(measured);
                if side_speed == Speed::Low && !rested {
                    // Woken during the rest: a setting changed.
                    self.refreshed = None;
                    break;
                }
            }
            let published = self.publish(desk, lib, engines);
            let left = (published.serving.left && !(small && !serving_now))
                || published.target.is_some_and(|t| t.left && !(small && serving_now));
            more |= left && speed != Speed::Paused;
        }
        if refresh {
            self.refreshed = Some(Instant::now());
            self.stale = false;
        }
        if let Some(target) = &engines.target {
            if refresh {
                if self.target_done(target) {
                    // A move that could not be saved is tried again a minute later.
                    let moved = self.move_over(app, engines, target);
                    return Ok((!moved).then_some(Duration::from_secs(60)));
                }
            } else if !self
                .libraries
                .iter()
                .any(|((_, i), l)| i == target.identity() && l.vectors.has_next())
            {
                // The last photo was taken on a round that did not look at the index: the next
                // one does, and decides.
                self.refreshed = None;
                return Ok(None);
            }
        }
        if let Some(hold) = hold.filter(|_| !took) {
            return Ok(Some(hold.min(REFRESH)));
        }
        Ok((!more).then_some(REFRESH))
    }

    /// Whether every library has every photo it can have under `target`, once the photos the
    /// helper failed on were tried once more.
    fn target_done(&mut self, target: &Side) -> bool {
        let mut under = self.libraries.iter_mut().filter(|((_, i), _)| i == target.identity());
        if under.any(|(_, l)| l.vectors.has_next() || !l.listed) {
            return false;
        }
        let failed = self
            .libraries
            .iter()
            .any(|((_, i), l)| i == target.identity() && l.vectors.has_failed());
        if failed && !self.retried {
            for ((_, i), l) in self.libraries.iter_mut() {
                if i == target.identity() {
                    l.vectors.retry();
                }
            }
            self.retried = true;
            self.refreshed = None;
            return false;
        }
        true
    }

    /// Search moves to `target`: one write of the settings, then the engines. The old pack stays
    /// installed, with its vectors. Says whether it moved.
    fn move_over(&mut self, app: &Arc<App>, engines: &Engines, target: &Arc<Side>) -> bool {
        if save(app, |s| s.serving = None).is_err() {
            return false;
        }
        engines.serving.engine.rest();
        let moved = Engines {
            serving: target.clone(),
            target: None,
            held: None,
        };
        self.engines_changed(app, Engine::Ready(Arc::new(moved)));
        true
    }

    /// The helper cannot go on under `side` (`off` says why): search is off when it is the
    /// serving side, the switch is held when it is the target.
    fn stopped(&mut self, app: &App, engines: &Engines, side: &Side, off: Off) {
        side.engine.rest();
        if side.identity() == engines.serving.identity() {
            eprintln!("search: off: {}", off.reason());
            let again = matches!(app.search.engine(), Engine::Off(was) if was == off);
            self.tries = if again { self.tries + 1 } else { 1 };
            let tries = self.tries;
            self.off_since = Some(Instant::now());
            self.engines_changed(app, Engine::Off(off));
            self.tries = tries;
        } else {
            let held = Engines {
                serving: engines.serving.clone(),
                target: None,
                held: Some(off),
            };
            self.engines_changed(app, Engine::Ready(Arc::new(held)));
        }
    }

    /// Publishes the library's progress, and gives it.
    fn publish(&self, desk: &SearchDesk, lib: &LibraryId, engines: &Engines) -> Published {
        let of = |side: &Side| {
            self.libraries
                .get(&(lib.clone(), side.identity().to_owned()))
                .map(|l| progress_of(&l.vectors))
                .unwrap_or_default()
        };
        let published = Published {
            serving: of(&engines.serving),
            target: engines.target.as_deref().map(of),
        };
        desk.publish(lib, published);
        published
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

/// What [`check`] found the settings should say of a switch.
enum Record {
    /// Nothing changes.
    Keep,
    /// The settings name a switch that is over.
    Settle,
    /// An upgrade begins a switch from this.
    Begin(Serving),
}

/// Checks the chosen pack, and the one a switch answers with; says what search uses, and what the
/// settings should say of a switch. `vectors` counts the photos with a vector under an identity
/// (of that length) in every library.
fn check(desk: &SearchDesk, vectors: &dyn Fn(&str, usize) -> u64) -> (Engine, Record) {
    if let Err(off) = desk.take_operators() {
        return (Engine::Off(off), Record::Keep);
    }
    let Some(helper) = desk.helper().filter(SearchHelper::is_present) else {
        return (Engine::Off(Off::NoHelper), Record::Keep);
    };
    let packs = match desk.packs_now(&helper) {
        Ok(packs) => packs,
        Err(failure) => {
            eprintln!("search: {failure}");
            return (Engine::Off(desk.off_of(&failure, Off::Check)), Record::Keep);
        }
    };
    // Below 8 GB, one model in memory at a time while the engines are checked, and none once they
    // are, until one is used under the lock again.
    let small = desk.small_memory();
    let _held = small.then(|| desk.alone.lock().unwrap_or_else(|p| p.into_inner()));
    let rest = |engine: &Engine| {
        if let (true, Engine::Ready(engines)) = (small, engine) {
            engines.serving.engine.rest();
            if let Some(target) = &engines.target {
                target.engine.rest();
            }
        }
    };
    rest(&desk.engine());
    let checked = check_with(desk, &helper, &packs, small, vectors);
    rest(&checked.0);
    checked
}

/// [`check`] with the helper and its packs.
fn check_with(
    desk: &SearchDesk,
    helper: &SearchHelper,
    packs: &[PackInfo],
    small: bool,
    vectors: &dyn Fn(&str, usize) -> u64,
) -> (Engine, Record) {
    let settings = desk.settings();
    let chosen = settings.pack();
    // Below its minimum memory a pack is not begun with, however it was installed; one under which
    // photos have vectors, also of a pipeline before, goes on.
    let begun = |p: &PackInfo| std::iter::once(&p.identity).chain(&p.previous).any(|i| vectors(i, p.dim) > 0);
    let short = (packs.iter().find(|p| p.id == chosen && p.installed)).and_then(|p| Some((p, desk.too_small_for(&p.id)?)));
    let target = match short {
        Some((pack, minimum)) if !begun(pack) => Err(Off::Memory(minimum)),
        _ => desk.side(helper, packs, chosen, None),
    };
    if let (true, Ok(side)) = (small, &target) {
        side.engine.rest();
    }
    let ready = |serving: Side, target: Option<Side>, held: Option<Off>| {
        Engine::Ready(Arc::new(Engines {
            serving: Arc::new(serving),
            target: target.map(Arc::new),
            held,
        }))
    };
    let alone = |target: Result<Side, Off>, record| match target {
        Ok(side) => (ready(side, None, None), record),
        Err(off) => (Engine::Off(off), Record::Keep),
    };
    // Without the model from before, the chosen one answers with what it has and is given the rest.
    // Not when nobody would give it any, nor when a shared helper still has the model from before and
    // cannot load it now: search then says why it is off, and that model is tried again. A model the
    // shared helper does not have it can never load, and while search is off no worker is asked for
    // anything: the workers give the chosen one the rest.
    let without = |target: Result<Side, Off>, (pack, identity): (&str, &str), off: Off, record| {
        let count = |id: &str, identity: &str| packs.iter().find(|p| p.id == id).map_or(0, |p| vectors(identity, p.dim));
        let before = packs.iter().find(|p| p.id == pack && p.installed);
        let has = before.is_some_and(|p| p.identity == identity || p.previous.iter().any(|i| i == identity));
        let waits = match desk.describes() {
            Describes::Helper => false,
            Describes::Workers => desk.shared() && has,
            Describes::Nobody => true,
        };
        match &target {
            Ok(side) if waits && count(&side.pack, side.identity()) < count(pack, identity) => {
                let off = match off {
                    Off::Unreachable | Off::NoHousehold | Off::NotPaired => off,
                    _ => Off::Before,
                };
                (Engine::Off(off), Record::Keep)
            }
            _ => alone(target, record),
        }
    };
    let Some(serving) = settings.serving.clone() else {
        let Some((pack, identity)) = upgrade_from(packs, chosen, vectors) else {
            return alone(target, Record::Keep);
        };
        let from = match desk.side(helper, packs, &pack, Some(&identity)) {
            Ok(from) => from,
            Err(off) => return without(target, (&pack, &identity), off, Record::Keep),
        };
        let begin = Record::Begin(Serving {
            pack,
            identity,
            upgrade: true,
        });
        return match target {
            Ok(side) => (ready(from, Some(side), None), begin),
            Err(off) => (ready(from, None, Some(off)), begin),
        };
    };
    let now = packs.iter().find(|p| p.id == chosen).map(|p| p.identity.as_str());
    if serving.pack == chosen && now.is_none_or(|identity| identity == serving.identity) {
        // Switched back before the move was written down.
        return alone(target, Record::Settle);
    }
    let from = desk.side(helper, packs, &serving.pack, Some(&serving.identity));
    match (from, target) {
        (Ok(from), Ok(target)) => (ready(from, Some(target), None), Record::Keep),
        (Ok(from), Err(off)) => (ready(from, None, Some(off)), Record::Keep),
        // What search answered with is gone: the chosen pack answers, with what it has.
        (Err(off), target) => without(target, (&serving.pack, &serving.identity), off, Record::Settle),
    }
}

/// What an upgrade switches from, as (pack, identity): when the chosen pack's identity now has no
/// vector in any library (a new pipeline, or a new pack chosen by default), the identity the
/// helper still loads (an installed pack's, or one of a pipeline kept from before) with the most,
/// the chosen pack's first among equals. None on a new library or a first start, where nothing has a
/// vector, but for a pack the chosen one took the place of.
fn upgrade_from(packs: &[PackInfo], chosen: &str, vectors: &dyn Fn(&str, usize) -> u64) -> Option<(String, String)> {
    let now = packs.iter().find(|p| p.id == chosen);
    if now.is_some_and(|p| vectors(&p.identity, p.dim) > 0) {
        return None;
    }
    let mut best: Option<((u64, bool), String, String)> = None;
    for p in packs.iter().filter(|p| p.installed) {
        for identity in std::iter::once(&p.identity).chain(&p.previous) {
            if now.is_some_and(|n| n.identity == *identity) {
                continue;
            }
            let rank = (vectors(identity, p.dim), p.id == chosen);
            if rank.0 > 0 && best.as_ref().is_none_or(|(b, _, _)| rank > *b) {
                best = Some((rank, p.id.clone(), identity.clone()));
            }
        }
    }
    // An installed pack that the chosen one, not installed yet, took the place of: search stays on
    // with it while the new one is downloaded, though no photo has a vector.
    let replaced = || {
        let installed = |p: &&PackInfo| p.installed && p.replaced_by.as_deref() == Some(chosen);
        let p = packs.iter().find(installed).filter(|_| now.is_none_or(|n| !n.installed))?;
        Some((p.id.clone(), p.identity.clone()))
    };
    best.map(|(_, pack, identity)| (pack, identity)).or_else(replaced)
}

// --- The routes.

fn no_store(body: serde_json::Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn bad(message: impl Into<String>) -> Failure {
    Failure(StatusCode::BAD_REQUEST, message.into().into())
}

/// 503 with why search cannot be used now.
fn off(why: impl AsRef<str>) -> Failure {
    Failure(
        StatusCode::SERVICE_UNAVAILABLE,
        Message::coded(crate::serve::code::SEARCH_OFF, why.as_ref()),
    )
}

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

fn library_of(app: &App, slug: &str) -> Result<LibraryId, Failure> {
    app.auth
        .library(slug)
        .map(|l| l.library_id)
        .ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such library".into()))
}

/// 409: what a shared helper leaves to whoever runs it.
fn operators_only() -> Failure {
    Failure(
        StatusCode::CONFLICT,
        "the search helper is shared by several households: whoever runs it installs and deletes its models".into(),
    )
}

/// Writes a change of the settings for a route.
pub(crate) async fn save_for(app: &Arc<App>, change: impl FnOnce(&mut Settings) + Send + 'static) -> Result<(), Failure> {
    let on = app.clone();
    match tokio::task::spawn_blocking(move || save(&on, change)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(Unsaved::Failed)) => Err(Failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the setting could not be saved; the server's log says why".into(),
        )),
        Ok(Err(Unsaved::Stopped(e))) => Err(crate::serve::fail_stop(app, &e)),
        Err(_) => Err(abandoned()),
    }
}

/// Where search stands: ready or why not, the pack chosen, the speed.
fn standing(app: &App) -> serde_json::Value {
    let desk = &app.search;
    // Being checked, or about to be: the answer changes without anyone asking for anything. Read in
    // the order it goes: asked for, under way, and only then what came of it. The other way round,
    // a check that ends in between would be in neither, and the page would stop reading again.
    let checking =
        desk.recheck.load(Ordering::SeqCst) || desk.checking.load(Ordering::SeqCst) || matches!(desk.engine(), Engine::Checking);
    let ready = desk.ready();
    let settings = desk.settings();
    let mut body = serde_json::json!({
        "ready": ready.is_ok(),
        "model": settings.pack(),
        "speed": settings.speed.name(),
        "max_characters": desk.max_query(),
    });
    if let Err(why) = ready {
        body["reason"] = why.into();
    }
    if checking {
        body["checking"] = true.into();
    }
    body
}

/// What can be had of a library's vectors now.
#[allow(dead_code, reason = "similar-photos 10 asks it")]
pub(crate) struct VectorsNow {
    /// The vectors searches are answered with; none while search cannot be used.
    pub(crate) space: Option<VectorSpace>,
    /// Photos that are given a vector without anyone doing anything more.
    pub(crate) on_their_way: u64,
    /// Why a photo that has no vector, and none on its way, gets none.
    pub(crate) limited: Option<Limited>,
}

#[allow(dead_code, reason = "similar-photos 10 asks it")]
pub(crate) fn vectors_now(app: &App, lib: &LibraryId) -> VectorsNow {
    let desk = &app.search;
    let none = |limited| VectorsNow {
        space: None,
        on_their_way: 0,
        limited: Some(limited),
    };
    let engines = match desk.engine() {
        Engine::Ready(engines) => engines,
        // Soon known: until then the vectors are taken to be coming.
        Engine::Checking => {
            return VectorsNow {
                space: None,
                on_their_way: 1,
                limited: None,
            };
        }
        Engine::Off(Off::Unreachable | Off::NotPaired | Off::NoToken | Off::NoHousehold | Off::Before) => {
            return none(Limited::SearchWaiting);
        }
        Engine::Off(Off::NoHelper | Off::Unknown | Off::NotInstalled | Off::Memory(_) | Off::Check | Off::Failing) => {
            return none(Limited::SearchOff);
        }
    };
    let Ok(space) = engines.serving.space() else {
        return none(Limited::SearchOff);
    };
    let published = desk.progress(lib);
    let (on_their_way, limited) = if desk.settings().speed == Speed::Paused {
        (0, Some(Limited::SearchPaused))
    } else if desk.describes() == Describes::Nobody || waiting(app, &engines.serving).is_some() {
        (0, Some(Limited::SearchWaiting))
    } else {
        let left = |p: Progress| {
            if p.left {
                p.total.saturating_sub(p.done + p.passed_over).max(1)
            } else {
                0
            }
        };
        let passed_over = published.is_some_and(|p| p.serving.passed_over > 0);
        (
            // Not looked at yet: whether any is left is not known. During a switch every photo is
            // given another vector, and what is compared before that is compared again.
            published.map_or(1, |p| left(p.serving).max(p.target.map_or(0, left))),
            passed_over.then_some(Limited::SearchPassedOver),
        )
    };
    VectorsNow {
        space: Some(space),
        on_their_way,
        limited,
    }
}

/// The switch under way, if any: the pack switched to with its `progress` (one library's, or every
/// library's together) and why its photos wait when they do, or why it is held.
fn switching(app: &App, progress: Option<Progress>) -> Option<serde_json::Value> {
    let desk = &app.search;
    let Engine::Ready(engines) = desk.engine() else {
        return None;
    };
    let settings = desk.settings();
    let why = if settings.serving.as_ref().is_some_and(|s| s.upgrade) {
        "upgrade"
    } else {
        "chosen"
    };
    if let Some(target) = &engines.target {
        let mut switch = serde_json::json!({ "model": target.pack, "identity": target.identity(), "why": why });
        if let Some(progress) = progress {
            switch["progress"] = progress_json(progress);
            if progress.left
                && let Some(waiting) = waiting(app, target)
            {
                switch["waiting"] = waiting;
            }
        }
        return Some(switch);
    }
    engines
        .held
        .map(|off| serde_json::json!({ "model": settings.pack(), "held": off.reason(), "why": why }))
}

fn progress_json(p: Progress) -> serde_json::Value {
    serde_json::json!({ "done": p.done, "total": p.total, "passed_over": p.passed_over })
}

/// Why the photos with no vector of `side`'s model wait, when they do: no photo worker can be used, or
/// none has that model. Nothing while the photos are paused, which is why then.
fn waiting(app: &App, side: &Side) -> Option<serde_json::Value> {
    if app.search.describes() != Describes::Workers || app.search.settings().speed == Speed::Paused {
        return None;
    }
    let vector = Thing::Vector(side.identity().to_owned());
    app.workers.waiting(Some(&vector), "No photo worker has this search model.")
}

/// `GET /api/v1/libraries/{slug}/search/state`: whether search can be used, how far the library's
/// photos are, and a switch's progress in it.
pub(crate) async fn state(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Result<Response, Failure> {
    let lib = library_of(&app, &slug)?;
    let desk = &app.search;
    let published = desk.progress(&lib);
    let progress = published.map(|p| p.serving).unwrap_or_default();
    let speed = desk.settings().speed;
    let serving = desk.ready().ok();
    let indexing = serving.is_some() && speed != Speed::Paused && desk.describes() != Describes::Nobody;
    // Not yet looked at: whether photos are left is not known, so it runs until it is.
    let running = indexing && published.is_none_or(|p| p.serving.left);
    let mut body = standing(&app);
    body["progress"] = progress_json(progress);
    body["progress"]["running"] = running.into();
    if running && let Some(waiting) = serving.and_then(|side| waiting(&app, &side)) {
        body["waiting"] = waiting;
    }
    let per_photo = *desk.per_photo.read().unwrap_or_else(|p| p.into_inner());
    if running && let Some(per_photo) = per_photo {
        let left = progress.total.saturating_sub(progress.done + progress.passed_over);
        body["progress"]["seconds_left"] = (per_photo.as_secs_f64() * left as f64).ceil().into();
    }
    let target = published.and_then(|p| p.target);
    if let Some(mut switch) = switching(&app, target) {
        if let (Some(target), Some(progress)) = (target, switch.get_mut("progress")) {
            progress["running"] = (indexing && target.left).into();
        }
        body["switch"] = switch;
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

/// A search's cursor: the identity it ranked under, then where its page ended.
fn cursor_of(after: &str) -> Option<(&str, Cursor)> {
    let (identity, rest) = after.split_once('.')?;
    Some((identity, Cursor::decode(rest)?))
}

/// `GET /api/v1/libraries/{slug}/search?q=…`: a page of the photos the filters allow (`from` and
/// `to` days, `person`, `album`, `tag`, `favorite=1`), the nearest to the description first, at
/// most `limit` in all (200; 1,000 at most), `size` a page (50; 200 at most). A cursor of a search
/// under another model (search moved meanwhile) is 410: the search starts again.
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
    let most = app.search.max_query();
    if text.chars().count() > most {
        return Err(bad(format!("\"q\" is longer than {most} characters")));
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
        Some(after) => Some(cursor_of(after).ok_or_else(|| bad("\"after\" is not a cursor of a search"))?),
    };
    let side = app.search.ready().map_err(off)?;
    let identity = side.identity().to_owned();
    if after.as_ref().is_some_and(|(of, _)| *of != identity) {
        return Err(Failure(
            StatusCode::GONE,
            "search uses another model since this search began; start it again".into(),
        ));
    }
    let page = Page {
        after: after.map(|(_, cursor)| cursor),
        size: q.size.unwrap_or(PAGE.0).clamp(1, PAGE.1),
        limit: q.limit.unwrap_or(LIMIT.0).clamp(1, LIMIT.1),
    };
    let space = side
        .space()
        .map_err(|_| off("The search model has a name or size that cannot be used."))?;
    let asking = app.clone();
    let vector = match tokio::task::spawn_blocking(move || asking.search.query(&side, &text)).await {
        Ok(Ok(vector)) => vector,
        Ok(Err(HelperFailure { trouble, message })) => {
            // What the helper said, never the query.
            eprintln!("search: a query failed: {message}");
            return Err(off(match trouble {
                Some(Trouble::Unreachable) => Off::Unreachable.reason(),
                Some(Trouble::NotPaired) if app.search.operator.is_some() => {
                    // Its token may be another now: read again by the check. No photo is sent to a
                    // shared helper, so nothing else would notice.
                    app.search.recheck.store(true, Ordering::SeqCst);
                    app.search.changed();
                    Off::NoHousehold.reason()
                }
                Some(Trouble::NotPaired) => Off::NotPaired.reason(),
                Some(Trouble::Cut) | None => "The search helper failed; try again.".into(),
            }));
        }
        Err(_) => return Err(abandoned()),
    };
    let found = blocking(&app, move |v| v.search(&slug, (&space, &vector), &filters, &page)).await?;
    let found = found.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such album or person".into()))?;
    let mut body = serde_json::json!({
        "items": found.items,
        "more": found.next.is_some(),
        "searched": found.searched,
        "waiting": found.waiting,
        "likely": found.likely,
    });
    if let Some(next) = found.next {
        body["next"] = format!("{identity}.{next}").into();
    }
    Ok(no_store(body))
}

/// `GET /api/admin/search/model`: the packs the helper knows, the chosen one, the one searches are
/// answered with, a switch's progress over every library, whether search can be used, the speed.
pub(crate) async fn model(State(app): State<Arc<App>>) -> Result<Response, Failure> {
    Ok(no_store(admin_state(&app)))
}

fn admin_state(app: &App) -> serde_json::Value {
    let desk = &app.search;
    // Before `standing`: a download asks for the check before it goes, so one that ends in between
    // is still said to be under way here, or the check is there.
    let (running, failed) = {
        let download = desk.download.lock().unwrap_or_else(|p| p.into_inner());
        let running =
            (download.running.as_ref()).map(|r| serde_json::json!({ "model": r.model, "done": r.done, "total": r.total }));
        let failed = (download.failed.as_ref()).map(|(model, reason)| serde_json::json!({ "model": model, "reason": reason }));
        (running, failed)
    };
    let mut body = standing(app);
    if let Some(running) = running {
        body["download"] = running;
    }
    if let Some(failed) = failed {
        body["download_failed"] = failed;
    }
    if let Ok(side) = desk.ready() {
        body["identity"] = side.identity().into();
        body["serving"] = side.pack.as_str().into();
    }
    let mut every = Progress::default();
    for target in (desk.progress.read().unwrap_or_else(|p| p.into_inner()).values()).filter_map(|p| p.target) {
        every.done += target.done;
        every.total += target.total;
        every.passed_over += target.passed_over;
        every.left |= target.left;
    }
    if let Some(switch) = switching(app, Some(every)) {
        body["switch"] = switch;
    }
    // What another model has to fetch from the storage of the originals. Without it only that is not said.
    let libraries = app.libraries.now();
    let to_fetch = libraries.iter().filter_map(|l| app.viewer.bytes_to_fetch(&l.library_id).ok());
    let to_fetch: u64 = to_fetch.sum();
    if to_fetch > 0 {
        body["fetch_bytes"] = to_fetch.into();
    }
    let packs = desk.packs.read().unwrap_or_else(|p| p.into_inner()).clone();
    let in_use = in_use(app);
    let about = desk.about();
    let shared = about.as_ref().is_some_and(|a| a.shared);
    // Whoever runs the server keeps its computer to themselves.
    let hidden = app.fixed.holds(fotela_core::Fixable::Computer);
    body["packs"] = packs
        .iter()
        .map(|p| {
            let mut pack = serde_json::json!({
                "id": p.id, "name": p.name, "family": p.family, "dim": p.dim,
                "licence": p.licence, "size": p.size, "installed": p.installed,
                "removable": p.installed && !shared && !in_use.contains(&p.id),
            });
            if let Some(by) = &p.replaced_by {
                pack["replaced_by"] = by.as_str().into();
            }
            if let Some((_, minimum, recommended)) = MEMORY.iter().find(|(id, _, _)| *id == p.id) {
                pack["memory"] = serde_json::json!({ "minimum": minimum, "recommended": recommended });
                let short = match p.installed {
                    true => desk.too_small_for(&p.id),
                    false => too_little_memory(about.as_ref().and_then(|a| a.memory), &p.id),
                };
                if short.is_some() && !shared && !hidden {
                    pack["memory"]["short"] = true.into();
                }
            }
            pack
        })
        .collect();
    if desk.describes() == Describes::Workers {
        body["workers"] = true.into();
    }
    body["speeds"] = Speed::ALL.iter().map(|s| s.name()).collect();
    // Never the token.
    body["helper"] = match (&desk.operator, desk.settings().helper) {
        (Some(operator), _) => serde_json::json!({ "where": "remote", "address": operator.address, "operator": true }),
        (None, Some(pairing)) => serde_json::json!({ "where": "remote", "address": pairing.address() }),
        (None, None) => serde_json::json!({ "where": "this" }),
    };
    // A helper of another version than fotela's: a remote one not yet upgraded.
    if let Some(about) = about {
        body["helper"]["outdated"] = (about.version != env!("CARGO_PKG_VERSION")).into();
        body["helper"]["version"] = about.version.into();
        if about.shared {
            body["helper"]["shared"] = true.into();
        } else if !hidden {
            // The memory of the computer it runs on, and whether its processor is slow for the model
            // where it is the one that looks at the photos, as it said.
            if let Some(memory) = about.memory {
                body["helper"]["memory"] = memory.into();
            }
            if about.slow_cpu && desk.describes() == Describes::Helper {
                body["helper"]["slow_cpu"] = true.into();
            }
        }
    }
    body
}

/// The packs that may not be deleted: the one chosen, the one searches are answered with and the
/// one switched to.
fn in_use(app: &App) -> Vec<String> {
    let desk = &app.search;
    let settings = desk.settings();
    let mut packs = vec![settings.pack().to_owned()];
    packs.extend(settings.serving.map(|s| s.pack));
    if let Engine::Ready(engines) = desk.engine() {
        packs.push(engines.serving.pack.clone());
        packs.extend(engines.target.as_ref().map(|t| t.pack.clone()));
    }
    packs
}

/// The body's one key `key`, a string, and no other.
fn one_text(body: &[u8], key: &str) -> Result<String, Failure> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| bad(format!("the body is not JSON: {e}")))?;
    let object = value.as_object().ok_or_else(|| bad("the body is not a JSON object"))?;
    only_keys(object, &[key]).map_err(bad)?;
    object
        .get(key)
        .and_then(|s| s.as_str())
        .map(str::to_owned)
        .ok_or_else(|| bad(format!("\"{key}\" is not a string")))
}

/// `POST /api/admin/search/indexing` `{"speed"}`: how fast photos are given their vectors, kept in
/// `settings.json`.
pub(crate) async fn indexing(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    let speed = Speed::named(&one_text(&body, "speed")?).ok_or_else(|| bad("\"speed\" is not paused, low, normal or full"))?;
    save_for(&app, move |s| s.speed = speed).await?;
    app.search.changed();
    Ok(no_store(admin_state(&app)))
}

/// Downloads `pack` on the helper's computer as a job of the desk, on a thread of its own (design
/// 3b); `then` runs once it is installed. `Err`: why it cannot start (another job runs).
fn start_download(
    app: &Arc<App>,
    helper: SearchHelper,
    pack: &PackInfo,
    then: impl FnOnce(&Arc<App>) + Send + 'static,
) -> Result<(), String> {
    let ticket = app.jobs.begin(Kind::Download, None)?;
    let cancel = Cancel::default();
    {
        let mut download = app.search.download.lock().unwrap_or_else(|p| p.into_inner());
        download.running = Some(Downloading {
            model: pack.id.clone(),
            done: 0,
            total: pack.size,
            cancel: cancel.clone(),
        });
        download.failed = None;
    }
    let (on, id, name) = (app.clone(), pack.id.clone(), pack.name.clone());
    let started = std::thread::Builder::new().name("search-download".into()).spawn(move || {
        let desk = &on.search;
        eprintln!("search: downloading {id}");
        let done = helper.download(&id, &cancel, &mut |done, total| {
            ticket.progress(done, total);
            if let Some(running) = desk.download.lock().unwrap_or_else(|p| p.into_inner()).running.as_mut() {
                (running.done, running.total) = (done, total);
            }
        });
        if let Err(failure) = desk.packs_now(&helper) {
            eprintln!("search: {failure}");
        }
        // What comes after the download is in place before its progress goes, so that no answer
        // between the two says neither (the page reads again only while something is under way).
        let ended = match done {
            Ok(identity) => {
                eprintln!("search: {id} was downloaded ({identity})");
                then(&on);
                // A pack installed: search is checked again, so one that was off for want of it
                // answers without a restart.
                desk.recheck.store(true, Ordering::SeqCst);
                desk.download.lock().unwrap_or_else(|p| p.into_inner()).running = None;
                (true, format!("{name} was downloaded"))
            }
            Err(failure) => {
                eprintln!("search: the download of {id} failed: {failure}");
                let why = download_said(&failure, cancel.is_cancelled());
                let mut download = desk.download.lock().unwrap_or_else(|p| p.into_inner());
                download.failed = Some((id, why.clone()));
                download.running = None;
                (false, why)
            }
        };
        ticket.end(ended.0, ended.1);
        desk.changed();
    });
    if let Err(e) = started {
        eprintln!("search: {e}");
        app.search.download.lock().unwrap_or_else(|p| p.into_inner()).running = None;
        return Err("the download could not be started; the server's log says why".into());
    }
    Ok(())
}

/// An upgrade's new pack, not installed, holds the switch to it. Where search is set up (a pack
/// answers searches), it is downloaded in the background as a job of the desk (the user,
/// 2026-12-17), again at most once an hour after a failure; then search is checked again and the
/// switch begins. A server that never set search up connects nowhere, and a computer with less
/// memory than the pack needs downloads nothing (the console says why).
fn download_upgrade(app: &Arc<App>, engines: &Engines) {
    let desk = &app.search;
    if engines.held != Some(Off::NotInstalled) || desk.shared() {
        return;
    }
    {
        let download = desk.download.lock().unwrap_or_else(|p| p.into_inner());
        if download.running.is_some() || download.tried.is_some_and(|t| t.elapsed() < DOWNLOAD_AGAIN) {
            return;
        }
    }
    let chosen = desk.settings().pack().to_owned();
    let pack = desk
        .packs
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|p| p.id == chosen && !p.installed)
        .cloned();
    let (Some(helper), Some(pack)) = (desk.helper(), pack) else {
        return;
    };
    let memory = desk.about().and_then(|a| a.memory);
    if too_little_memory(memory, &pack.id).is_some() {
        return;
    }
    // Another job runs: tried again on a later turn.
    if start_download(app, helper, &pack, |_| {}).is_ok() {
        eprintln!("search: {} is downloaded in the background, for the upgrade", pack.id);
        desk.download.lock().unwrap_or_else(|p| p.into_inner()).tried = Some(Instant::now());
    }
}

/// What a person is told of a download that failed: what went wrong with the files or the
/// connection, never a path of this computer (the log has the rest).
fn download_said(failure: &HelperFailure, cancelled: bool) -> String {
    if cancelled {
        return "The download was cancelled.".into();
    }
    if failure.trouble.is_some() {
        return "The search helper on another computer cannot be reached.".into();
    }
    // The helper's own words about the files and the network name a file, never a path; the rest
    // (a folder that cannot be written) stays in the log.
    let message = failure.message.strip_prefix("fotela-search: ").unwrap_or(&failure.message);
    let about_the_files = message.starts_with("cannot download ")
        || message.starts_with("cannot read ")
        || message.starts_with("this computer has no certificates")
        || message.contains(" is not the published file");
    if !about_the_files {
        return "The model could not be downloaded; the server's log says why.".into();
    }
    let mut said = message[..1].to_uppercase() + &message[1..];
    if !said.ends_with('.') {
        said.push('.');
    }
    said
}

/// Saves `id` as the chosen pack. Another pack than the one searches are answered with starts a
/// switch; the one searches are answered with gives a switch up.
fn chosen_now(app: &Arc<App>, id: &str) -> Result<(), Unsaved> {
    if app.search.settings().pack() == id {
        return Ok(());
    }
    let serving = match app.search.engine() {
        Engine::Ready(engines) => Some(Serving {
            pack: engines.serving.pack.clone(),
            identity: engines.serving.identity().to_owned(),
            upgrade: false,
        }),
        _ => None,
    };
    let chosen = id.to_owned();
    save(app, move |s| {
        s.pack = Some(chosen.clone());
        match serving {
            // Back to what search answers with: the worker gives the switch up.
            Some(was) if was.pack == chosen => {}
            Some(was) if s.serving.is_none() => s.serving = Some(was),
            _ => {}
        }
    })?;
    app.search.changed();
    Ok(())
}

/// `POST /api/admin/search/model` `{"model"}`: the pack search uses. Another pack than the one
/// searches are answered with starts a switch: its photos are given their vectors under it while
/// search answers as before, and search moves once every photo has one. The one searches are
/// answered with gives a switch up. A pack not installed is downloaded first, a job of the desk
/// (202), and chosen once it is installed; refused (409) while another job runs. On a computer with
/// less memory than it needs a pack is refused (409), installed or not, but for the one that answers:
/// choosing that gives a switch up.
pub(crate) async fn choose(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    let id = one_text(&body, "model")?;
    let helper = app.search.helper().ok_or_else(|| off(Off::NoHelper.reason()))?;
    let asking = app.clone();
    let packs = match tokio::task::spawn_blocking(move || asking.search.packs_now(&helper)).await {
        Ok(Ok(packs)) => packs,
        Ok(Err(failure)) => {
            eprintln!("search: {failure}");
            return Err(off("The search helper cannot be asked which models it has."));
        }
        Err(_) => return Err(abandoned()),
    };
    let pack = packs
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| bad(format!("{id:?} is not a search model this server knows")))?;
    if !pack.installed && app.search.shared() {
        return Err(operators_only());
    }
    let memory = app.search.about().and_then(|a| a.memory);
    let short = match pack.installed {
        false => too_little_memory(memory, &id),
        true if app.search.ready().is_ok_and(|side| side.pack == id) => None,
        true => app.search.too_small_for(&id),
    };
    if let Some(minimum) = short {
        let said = memory.filter(|_| !app.fixed.holds(fotela_core::Fixable::Computer));
        return Err(Failure(StatusCode::CONFLICT, too_small(&pack.name, minimum, said).into()));
    }
    if !pack.installed {
        let helper = app.search.helper().ok_or_else(|| off(Off::NoHelper.reason()))?;
        let chosen = id.clone();
        start_download(&app, helper, pack, move |app| {
            let _ = chosen_now(app, &chosen);
        })
        .map_err(|sentence| Failure(StatusCode::CONFLICT, sentence.into()))?;
        let mut answer = no_store(admin_state(&app));
        *answer.status_mut() = StatusCode::ACCEPTED;
        return Ok(answer);
    }
    let on = app.clone();
    match tokio::task::spawn_blocking(move || chosen_now(&on, &id)).await {
        Ok(Ok(())) => {}
        Ok(Err(Unsaved::Failed)) => {
            return Err(Failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the setting could not be saved; the server's log says why".into(),
            ));
        }
        Ok(Err(Unsaved::Stopped(e))) => return Err(crate::serve::fail_stop(&app, &e)),
        Err(_) => return Err(abandoned()),
    }
    Ok(no_store(admin_state(&app)))
}

/// `POST /api/admin/search/download/cancel`: ends the download that runs (409 when none does);
/// what it had written is removed at the next download.
pub(crate) async fn cancel_download(State(app): State<Arc<App>>) -> Result<Response, Failure> {
    match app.search.download.lock().unwrap_or_else(|p| p.into_inner()).running.as_ref() {
        Some(running) => running.cancel.cancel(),
        None => {
            return Err(Failure(StatusCode::CONFLICT, "no search model is being downloaded".into()));
        }
    }
    Ok(no_store(admin_state(&app)))
}

/// `POST /api/admin/search/packs/remove` `{"model"}`: deletes an installed pack that search does
/// not use, is not switched to and is not chosen (409 for those), through the helper; the worker
/// then removes its vectors. A pack is installed again from its files, as at first.
pub(crate) async fn remove_pack(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    let id = one_text(&body, "model")?;
    let helper = app.search.helper().ok_or_else(|| off(Off::NoHelper.reason()))?;
    let asking = app.clone();
    let removed = tokio::task::spawn_blocking(move || {
        let desk = &asking.search;
        let packs = desk.packs_now(&helper).map_err(|failure| {
            eprintln!("search: {failure}");
            off("The search helper cannot be asked which models it has.")
        })?;
        if desk.shared() {
            return Err(operators_only());
        }
        let pack = packs
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| bad(format!("{id:?} is not a search model this server knows")))?;
        if !pack.installed {
            return Err(bad(format!("{} is not installed", pack.name)));
        }
        if in_use(&asking).contains(&id) {
            return Err(Failure(
                StatusCode::CONFLICT,
                format!(
                    "{} is in use: choose another model and let the switch finish first",
                    pack.name
                )
                .into(),
            ));
        }
        let removed = helper.remove(&id);
        let _ = desk.packs_now(&helper);
        removed.map_err(|why| {
            eprintln!("search: {id} cannot be removed: {why}");
            Failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the model could not be deleted; the server's log says why".into(),
            )
        })
    })
    .await
    .map_err(|_| abandoned())?;
    removed?;
    app.search.retidy.store(true, Ordering::SeqCst);
    app.search.changed();
    Ok(no_store(admin_state(&app)))
}

/// `POST /api/admin/search/helper` `{"password", "where": "this"}` or `{"password", "address",
/// "code"}`, with the password again: the helper beside fotela, or one on another computer, paired
/// with the code it printed. A remote helper is tried (reached, its certificate, its token, its
/// packs) before it is kept; the code and the token are never answered or logged.
pub(crate) async fn pair(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Asked {
        password: String,
        #[serde(rename = "where")]
        place: Option<String>,
        address: Option<String>,
        code: Option<String>,
    }
    if app.search.operator.is_some() {
        return Failure(
            StatusCode::CONFLICT,
            "where search runs is set in config.toml ([search_helper]) by whoever runs this server".into(),
        )
        .into_response();
    }
    // A fixed message: what serde says may quote the body, and the body holds the code.
    let shape = "the body is {\"password\", \"where\": \"this\"} or {\"password\", \"address\", \"code\"}";
    let Ok(asked) = serde_json::from_slice::<Asked>(&body) else {
        return bad_request(shape.into());
    };
    let pairing = match (asked.place.as_deref(), asked.address, asked.code) {
        (Some("this"), None, None) => None,
        (None | Some("remote"), Some(address), Some(code)) => match Pairing::new(&address, &code) {
            Ok(pairing) => Some(pairing),
            Err(why) => return bad_request(why),
        },
        _ => return bad_request(shape.into()),
    };
    let refused = "log in to choose where search runs";
    if let Some(refusal) = password_again(&app, &identity, &peer, &headers, asked.password, refused).await {
        return refusal;
    }
    if let Some(pairing) = &pairing {
        let helper = SearchHelper::remote(pairing.clone(), app.search.folder.for_helper());
        let tried = tokio::task::spawn_blocking(move || helper.packs()).await;
        match tried {
            Ok(Ok(_)) => {}
            Ok(Err(failure)) => return bad_request(failure.message),
            Err(_) => return abandoned().into_response(),
        }
    }
    let kept = pairing.clone();
    let save = move |s: &mut Settings| {
        if kept.is_none() {
            // Also a pairing this build could not read.
            s.object.remove("helper");
        }
        s.helper = kept;
    };
    if let Err(failure) = save_for(&app, save).await {
        return failure.into_response();
    }
    let desk = &app.search;
    let helper = helper_for(&desk.folder, &desk.settings());
    *desk.helper.write().unwrap_or_else(|p| p.into_inner()) = helper;
    match &pairing {
        Some(pairing) => eprintln!("search: the helper at {} is paired", pairing.address()),
        None => eprintln!("search: the helper beside fotela is used"),
    }
    desk.recheck.store(true, Ordering::SeqCst);
    desk.changed();
    no_store(admin_state(&app))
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
        let s = Settings::parse(Some(
            br#"{"model":"eg2q8","speed":"warp","later":{"a":"x"},"helper":{"address":"x"}}"#,
        ));
        assert_eq!(s.speed, Speed::Low, "an unknown speed is the default");
        assert!(s.helper.is_none(), "a pairing that cannot be read: the helper here");
        let written = s.with(|s| s.speed = Speed::Full).bytes();
        let back: serde_json::Value = serde_json::from_slice(&written).unwrap();
        assert_eq!(back["speed"], "full");
        assert_eq!(back["later"]["a"], "x");
        assert_eq!(back["helper"]["address"], "x", "kept as it was");
        assert_eq!(back["model"], "eg2q8");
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

/// A switch from one pack to another, run by the worker against a stand-in helper whose packs are
/// taken without their check (the real binary is not killed mid-switch: a switch's state is
/// `settings.json`, read again at start by [`check`]).
#[cfg(all(test, unix))]
mod switching {
    use super::{Engine, Off, Ordering, Pairing, Record, SearchDesk, SearchFolder, SearchHelper, SearchHelperSettings, check};
    use crate::serve::tests::{Library, Searching};
    use fotela_core::WorkerSettings;
    use fotela_job::{Can, Job, Made, Pack};
    use fotela_media::testkit::worker::{self, Said, StandIn, TOKEN};
    use fotela_protocol::accounts::Role;
    use serde_json::Value;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    /// A helper with two packs, `eg2q8` (`eg2q8-1`) and `b` (`b-1`): a pack is installed while
    /// `installed-<id>` is beside it, and fails on every photo while `fail-<id>` is. Each photo's
    /// vector says the pack, and so does each text's. It writes what it removed to `removed.log`.
    fn stand_in() -> (tempfile::TempDir, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let script = r#"#!/usr/bin/perl
use strict;
use warnings;
use File::Basename;
my $dir = dirname($0);
binmode STDIN;
binmode STDOUT;
$| = 1;
# Upgraded: eg2q8's pipeline is new (eg2q8-2), and the one before (eg2q8-1) is kept.
sub ident { my $id = shift; return $id eq 'eg2q8' ? (-e "$dir/upgraded" ? 'eg2q8-2' : 'eg2q8-1') : "$id-1"; }
sub previous { my $id = shift; return ($id eq 'eg2q8' && -e "$dir/upgraded") ? '["eg2q8-1"]' : '[]'; }
my %axis = ('eg2q8' => 0, 'b' => 1, 'eg2' => 2);
my ($loaded, $as);
my $low = (grep { $_ eq '--low-priority' } @ARGV) ? 'low' : 'normal';
# Stuck: at the lowest priority a photo or a text does not end while the file is there, as on a
# computer whose every core is busy.
sub stuck {
  return unless $low eq 'low' && -e "$dir/stuck";
  open(my $f, '>', "$dir/stuck-pid") or die; print $f $$; close $f;
  select(undef, undef, undef, 0.05) while -e "$dir/stuck";
}
sub vec_of { my @v = (0) x 8; $v[$axis{$_[0]}] = 1; return '[' . join(',', @v) . ']'; }
sub pack_json {
  my $id = shift;
  my $installed = -e "$dir/installed-$id" ? 'true' : 'false';
  my ($i, $p) = (ident($id), previous($id));
  return qq({"id":"$id","name":"$id","family":"$id","dim":8,"licence":"Apache-2.0","size":1,"identity":"$i","previous":$p,"installed":$installed) . ($id eq 'eg2' ? ',"replaced_by":"eg2q8"}' : '}');
}
# The packs it knows: with `before` beside it also eg2, which eg2q8 took the place of; with
# `not-upgraded`, eg2 alone.
sub packs_json {
  my @known = -e "$dir/not-upgraded" ? ('eg2') : -e "$dir/before" ? ('eg2q8', 'eg2') : ('eg2q8', 'b');
  return join(',', map { pack_json($_) } @known);
}
# Each process with a pack loaded is listed in alive/; one that finds another, of another pack,
# still running writes it down: two models in memory together.
mkdir "$dir/alive";
sub together {
  opendir(my $d, "$dir/alive") or return;
  for my $pid (grep { /^\d+$/ } readdir $d) {
    next if $pid == $$ || !kill(0, $pid);
    open(my $f, '<', "$dir/alive/$pid") or next; my $other = <$f>; close $f;
    if ($other ne $as) { open(my $l, '>>', "$dir/together.log") or die; print $l "$as $other\n"; close $l; }
  }
}
while (my $line = <STDIN>) {
  if ($line =~ /"hello"/) {
    # Sold with 2 GB: 1.86 of them are said.
    my $memory = -e "$dir/tiny-memory" ? 1073741824 : -e "$dir/sold-with-2" ? 1997159792 : -e "$dir/small-memory" ? 4294967296 : 17179869184;
    my $slow = -e "$dir/slow-cpu" ? ',"slow_cpu":true' : '';
    $slow .= ',"shared":true,"max_characters":100' if -e "$dir/shared";
    print '{"helper":"0","pipeline":"p","memory":' . $memory . $slow . ',"packs":[' . packs_json() . "]}\n";
  } elsif ($line =~ /"load":"(\w+)"/) {
    $loaded = $1;
    my ($asked) = $line =~ /"identity":"([\w-]+)"/;
    if (defined $asked && $asked ne ident($loaded) && index(previous($loaded), qq("$asked")) < 0) {
      print qq({"error":"cannot load $asked"}\n); next;
    }
    $as = $asked // ident($loaded);
    # Slow load: at the lowest priority a model takes a second and a half to load.
    select(undef, undef, undef, 1.5) if $low eq 'low' && -e "$dir/slow-load";
    open(my $f, '>', "$dir/alive/$$") or die; print $f $as; close $f;
    open(my $l, '>>', "$dir/loads.log") or die; print $l "$as\n"; close $l;
    open(my $p, '>>', "$dir/priority.log") or die; print $p "$as $low\n"; close $p;
    together();
    print qq({"identity":"$as","dim":8}\n);
  } elsif ($line =~ /"remove":"(\w+)"/) {
    my $id = $1;
    open(my $f, '>>', "$dir/removed.log") or die; print $f "$id\n"; close $f;
    my $was = unlink("$dir/installed-$id") ? 'true' : 'false';
    print qq({"removed":$was}\n);
  } elsif ($line =~ /"download":"(\w+)"/) {
    # A download: its progress, then the pack installed. Held while download-hold is there; fails
    # while download-fails is.
    my $id = $1;
    open(my $f, '>>', "$dir/downloads.log") or die; print $f "$id\n"; close $f;
    if (-e "$dir/download-fails") { print qq({"error":"cannot download $id.bin: the server answered 404"}\n); next; }
    for my $done (0, 5, 10) {
      print qq({"progress":{"done":$done,"total":10}}\n);
      select(undef, undef, undef, 0.1);
      select(undef, undef, undef, 0.05) while -e "$dir/download-hold";
    }
    open(my $i, '>', "$dir/installed-$id") or die; close $i;
    print qq({"downloaded":"$id","identity":") . ident($id) . qq("}\n);
  } elsif ($line =~ /"threads":(\d+)/) {
    print "{\"threads\":$1}\n";
  } elsif ($line =~ /"photo":\[(\d+),(\d+)\]/) {
    my ($n) = $line =~ /"bytes":(\d+)/;
    my ($got, $buf) = (0, '');
    while ($got < $n) { my $r = read(STDIN, $buf, $n - $got); die "short" unless $r; $got += $r; }
    if (-e "$dir/fail-$loaded") { print qq({"error":"it cannot"}\n); next; }
    select(undef, undef, undef, 0.3) if -e "$dir/slow-$loaded";
    stuck();
    together();
    print qq({"identity":"$as","vector":) . vec_of($loaded) . "}\n";
  } elsif ($line =~ /"text"/) {
    stuck();
    together();
    print qq({"identity":"$as","vector":) . vec_of($loaded) . "}\n";
  } else {
    print qq({"error":"not understood"}\n);
  }
}
"#;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("fotela-search");
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        for id in ["eg2q8", "b"] {
            std::fs::write(dir.path().join(format!("installed-{id}")), "").unwrap();
        }
        (dir, program)
    }

    /// Who gives the photos their vectors.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum By {
        /// The helper, as it does the texts'.
        Helper,
        /// A photo worker; the helper is this server's own and is asked texts only.
        Worker,
        /// A photo worker; the helper is shared by several households.
        WorkerBesideShared,
    }

    impl By {
        // A worker does the same beside either helper: a test names the kinds that can make a
        // difference to it, since each takes ten seconds or more.
        const ALL: [By; 3] = [By::Helper, By::Worker, By::WorkerBesideShared];
    }

    /// What a photo worker with the helper's two packs offers, `upgraded` as the helper's is.
    fn offered(upgraded: bool) -> Can {
        let pack = |id: &str, identity: &str, previous: &[&str]| Pack {
            id: id.into(),
            dim: 8,
            identity: identity.into(),
            previous: previous.iter().map(|&i| i.to_owned()).collect(),
        };
        let eg2q8 = if upgraded {
            pack("eg2q8", "eg2q8-2", &["eg2q8-1"])
        } else {
            pack("eg2q8", "eg2q8-1", &[])
        };
        Can {
            search: vec![eg2q8, pack("b", "b-1", &[])],
            ..worker::can()
        }
    }

    /// As [`worker::honest`], with vectors as long as the two packs' are.
    fn honest(job: &Job, original: &[u8]) -> Vec<Said> {
        let vector: Vec<u8> = (worker::vector_as_long(&job.hash, 8).iter())
            .flat_map(|n| n.to_le_bytes())
            .collect();
        let as_long = |said| match said {
            Said::Made(made @ Made::Vector { .. }, _) => Said::Made(made, vector.clone()),
            other => other,
        };
        worker::honest(job, original).into_iter().map(as_long).collect()
    }

    struct World {
        lib: Library,
        helper: tempfile::TempDir,
        admin: String,
        /// The photo worker, when one gives the photos their vectors.
        worker: Option<StandIn>,
        /// The helper `config.toml` names, when it names one.
        shared: Option<Remote>,
    }

    impl World {
        fn new() -> World {
            World::by(By::Helper)
        }

        fn by(by: By) -> World {
            World::by_from(by, None)
        }

        fn by_from(by: By, left: Option<tempfile::TempDir>) -> World {
            eprintln!("photos get their vectors by: {by:?}");
            let shared = (by == By::WorkerBesideShared).then(|| {
                let remote = shared_remote();
                remote.both.store(true, Ordering::SeqCst);
                remote
            });
            World::start((by != By::Helper).then(StandIn::start), shared, left)
        }

        /// A server started on what this one, which does nothing now, has on its disk: as after it was
        /// killed. Its helper and its worker are new ones.
        fn killed_and_started(&self, by: By) -> World {
            let left = tempfile::tempdir().unwrap();
            let copied = std::process::Command::new("cp")
                .args(["-R", "-p", &self.lib.app.started.data_dir])
                .arg(left.path().join("data"))
                .status();
            assert!(copied.unwrap().success());
            World::by_from(by, Some(left))
        }

        /// `config.toml` names `remote`, and no worker.
        fn naming(remote: Remote) -> World {
            World::start(None, Some(remote), None)
        }

        fn start(worker: Option<StandIn>, shared: Option<Remote>, left: Option<tempfile::TempDir>) -> World {
            let (helper, program) = stand_in();
            let token_of = |name: &str, token: &str| {
                let file = helper.path().join(name);
                std::fs::write(&file, token).unwrap();
                file
            };
            let named = shared.as_ref().map(|r| r.named(&token_of("token", &r.token)));
            let workers = worker.iter().map(|worker| {
                worker.offers(offered(false));
                worker.answers(honest);
                WorkerSettings {
                    address: worker.address.clone(),
                    fingerprint: worker.fingerprint.clone(),
                    token_file: token_of("worker-token", TOKEN),
                    connections: 1,
                }
            });
            let searching = Searching {
                program,
                shared: named,
                workers: workers.collect(),
                left,
            };
            let lib = Library::searching(vec![(1, Role::Administrator, vec![])], searching);
            let admin = lib.session(1);
            // Photos wait for searches at normal priority this long, not a minute.
            lib.app.search.quiet_ms.store(300, Ordering::SeqCst);
            World {
                lib,
                helper,
                admin,
                worker,
                shared,
            }
        }

        fn worker(&self) -> &StandIn {
            self.worker.as_ref().expect("a photo worker is set up")
        }

        /// The helper is upgraded, and the server checks search again as when it starts.
        fn upgrade_helper(&self) {
            match &self.shared {
                Some(remote) => remote.upgrade(),
                None => self.touch("upgraded"),
            }
            self.check_again();
        }

        fn check_again(&self) {
            self.lib.app.search.recheck.store(true, Ordering::SeqCst);
            self.lib.app.search.changed();
        }

        /// The photos the worker was sent for their vector under `identity`, as often as it was.
        fn described(&self, identity: &str) -> Vec<String> {
            let asked = |job: &Job| job.want.vector.as_ref().is_some_and(|v| v.identity == identity);
            let mut photos: Vec<String> = (self.worker.iter().flat_map(StandIn::jobs))
                .filter(asked)
                .map(|job| job.hash)
                .collect();
            photos.sort();
            photos
        }

        /// The worker described `photos` photos under `identity`, none of them twice.
        #[track_caller]
        fn described_once(&self, identity: &str, photos: usize) {
            let mut described = self.described(identity);
            if self.worker.is_none() {
                return;
            }
            assert_eq!(described.len(), photos, "under {identity}");
            described.dedup();
            assert_eq!(described.len(), photos, "one was sent twice under {identity}");
            if let Some(remote) = &self.shared {
                assert_eq!(remote.asked("photo"), 0);
            }
        }

        fn get(&self, path: &str) -> (u16, Value) {
            self.lib.get(path, &self.admin)
        }

        fn post(&self, path: &str, body: &str) -> (u16, Value) {
            let (status, body) = self.lib.send("POST", path, &self.admin, Some(body));
            (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
        }

        fn model(&self) -> Value {
            let (status, body) = self.get("/api/admin/search/model");
            assert_eq!(status, 200, "{body}");
            body
        }

        #[track_caller]
        fn until(&self, what: &str, done: impl Fn(&Value) -> bool) -> Value {
            let began = Instant::now();
            loop {
                let model = self.model();
                if done(&model) {
                    return model;
                }
                assert!(began.elapsed() < Duration::from_secs(60), "{what}: {model}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        /// `n` more photos in `family`; the ones of an earlier call are among them.
        fn more_photos(&self, n: usize) {
            use fotela_media::testkit::{JpegSpec, photo_jpeg};
            for i in 0..n {
                let payload = format!("more {i}");
                let spec = JpegSpec {
                    date_time_original: Some("2022:05:01 10:00:00"),
                    payload: payload.as_bytes(),
                    ..Default::default()
                };
                self.put(&format!("more-{i}.jpg"), &photo_jpeg(&spec, 64, 32));
            }
            self.import();
        }

        /// A file to be imported.
        fn put(&self, name: &str, bytes: &[u8]) {
            let src = self.helper.path().join("more");
            std::fs::create_dir_all(&src).unwrap();
            std::fs::write(src.join(name), bytes).unwrap();
        }

        fn import(&self) {
            let src = self.helper.path().join("more");
            self.lib.app.writer.run_mut(move |inst| inst.import("family", &src)).unwrap();
        }

        /// Search answers under `identity`, and every photo has a vector under it.
        #[track_caller]
        fn serving(&self, identity: &str) {
            self.serving_all(identity, 1);
        }

        /// As [`World::serving`], with `family` holding `photos`.
        #[track_caller]
        fn serving_all(&self, identity: &str, photos: u64) {
            self.until(&format!("serving {identity}"), |m| {
                m["identity"] == identity && m.get("switch").is_none()
            });
            let began = Instant::now();
            for slug in ["family", "trips"] {
                loop {
                    let (_, state) = self.get(&format!("/api/v1/libraries/{slug}/search/state"));
                    let want = if slug == "family" { photos } else { 1 };
                    if state["progress"]["done"] == want && state["progress"]["running"] == false {
                        break;
                    }
                    assert!(began.elapsed() < Duration::from_secs(60), "{slug} not indexed: {state}");
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }

        fn speed(&self, speed: &str) {
            let (status, body) = self.post("/api/admin/search/indexing", &format!(r#"{{"speed":"{speed}"}}"#));
            assert_eq!(status, 200, "{body}");
        }

        fn choose(&self, model: &str) -> (u16, Value) {
            self.post("/api/admin/search/model", &format!(r#"{{"model":"{model}"}}"#))
        }

        /// The search's first page, with `after`.
        fn search(&self, after: &str) -> (u16, Value) {
            self.get(&format!("/api/v1/libraries/family/search?q=a+cat&after={after}"))
        }

        fn settings_file(&self) -> Option<Value> {
            let path = Path::new(&self.lib.app.started.data_dir).join("db/models/settings.json");
            std::fs::read(path).ok().map(|b| serde_json::from_slice(&b).unwrap())
        }

        fn settings(&self) -> Value {
            let path = Path::new(&self.lib.app.started.data_dir).join("db/models/settings.json");
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        }

        fn vectors(&self, identity: &str) -> bool {
            Path::new(&self.lib.app.started.data_dir)
                .join(format!("derived/family/vectors-{identity}"))
                .is_dir()
        }

        fn removed(&self) -> String {
            std::fs::read_to_string(self.helper.path().join("removed.log")).unwrap_or_default()
        }

        /// The packs downloaded, one a line.
        fn downloads(&self) -> String {
            std::fs::read_to_string(self.helper.path().join("downloads.log")).unwrap_or_default()
        }

        /// A file beside the stand-in that changes what it does (`download-hold`, …).
        fn touch(&self, name: &str) {
            std::fs::write(self.helper.path().join(name), "").unwrap();
        }

        fn untouch(&self, name: &str) {
            std::fs::remove_file(self.helper.path().join(name)).unwrap();
        }

        /// How the last download job ended: whether it did, and its summary.
        fn last_download(&self) -> (Value, Value) {
            let (_, jobs) = self.get("/api/admin/jobs");
            let last = &jobs["last"]["download"];
            (last["ok"].clone(), last["summary"].clone())
        }
    }

    const CURSOR: &str = "3f800000.01JDXK3M8Q4T7W2N5R9B6C0FHZ";

    #[test]
    fn a_switch_answers_with_the_old_model_until_every_photo_has_the_new_ones_then_moves_and_keeps_the_old() {
        for by in By::ALL {
            let w = World::by(by);
            w.serving("eg2q8-1");
            let (status, found) = w.search("");
            assert_eq!((status, found["items"].as_array().map(Vec::len)), (200, Some(1)), "{found}");
            assert!(w.vectors("eg2q8-1"));
            // What the console shows of memory: the helper's computer's, and what each model needs.
            let model = w.model();
            let memory = if w.shared.is_some() {
                Value::Null
            } else {
                17_179_869_184_u64.into()
            };
            assert_eq!(model["helper"]["memory"], memory, "{model}");
            assert_eq!(
                model["packs"][0]["memory"],
                serde_json::json!({ "minimum": 2_u64 << 30, "recommended": 4_u64 << 30 }),
                "{model}"
            );
            assert!(
                model["packs"][1].get("memory").is_none(),
                "a family with no figures says none"
            );

            // Paused, the switch waits with search answering as before.
            w.speed("paused");
            let (status, body) = w.choose("b");
            assert_eq!(status, 200, "{body}");
            // Its photos are counted a moment after it begins.
            let model = w.until("the switch begun", |m| {
                m["switch"]["model"] == "b" && m["switch"]["progress"]["total"] == 2
            });
            assert_eq!(model["model"], "b", "the chosen pack");
            assert_eq!(
                (model["serving"].clone(), model["identity"].clone()),
                ("eg2q8".into(), "eg2q8-1".into())
            );
            assert_eq!(model["switch"]["progress"]["done"], 0, "{model}");
            let settings = w.settings();
            assert_eq!(settings["model"], "b");
            assert_eq!(
                settings["serving"],
                serde_json::json!({ "pack": "eg2q8", "identity": "eg2q8-1" })
            );
            assert_eq!(w.search("").0, 200, "search goes on");
            assert_eq!(
                w.search(&format!("eg2q8-1.{CURSOR}")).0,
                200,
                "a cursor of the model searches use"
            );
            let (_, state) = w.get("/api/v1/libraries/family/search/state");
            assert_eq!(state["switch"]["model"], "b", "{state}");
            assert_eq!(state["switch"]["progress"]["running"], false, "paused: {state}");

            w.speed("low");
            w.serving("b-1");
            let settings = w.settings();
            assert!(settings.get("serving").is_none(), "{settings}");
            assert_eq!(settings["model"], "b");
            let (status, gone) = w.search(&format!("eg2q8-1.{CURSOR}"));
            assert_eq!(
                (status, gone["start_over"].clone()),
                (410, true.into()),
                "a search begun under the old model starts again"
            );
            let (status, found) = w.search("");
            assert_eq!((status, found["items"].as_array().map(Vec::len)), (200, Some(1)), "{found}");
            let next = found["next"].as_str().map(str::to_owned);
            assert!(next.as_deref().is_none_or(|n| n.starts_with("b-1.")), "{next:?}");

            // The old pack stays installed, with its vectors.
            assert!(w.vectors("eg2q8-1") && w.vectors("b-1"));
            assert_eq!(w.removed(), "");
            let model = w.model();
            let eg2q8 = model["packs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == "eg2q8")
                .unwrap();
            assert_eq!(
                (eg2q8["installed"].clone(), eg2q8["removable"].clone()),
                (true.into(), w.shared.is_none().into()),
                "{model}"
            );
            let b = model["packs"].as_array().unwrap().iter().find(|p| p["id"] == "b").unwrap();
            assert_eq!(b["removable"], false, "in use: {model}");
            w.described_once("eg2q8-1", 2);
            w.described_once("b-1", 2);
        }
    }

    #[test]
    fn a_switch_over_more_photos_than_one_round_takes_moves_once_the_last_has_its_vector() {
        for by in By::ALL {
            let w = World::by(by);
            w.more_photos(11);
            w.serving_all("eg2q8-1", 12);
            assert_eq!(w.choose("b").0, 200);
            w.serving_all("b-1", 12);
            assert!(w.settings().get("serving").is_none());
            w.described_once("eg2q8-1", 13);
            w.described_once("b-1", 13);
        }
    }

    #[test]
    fn a_switch_given_up_keeps_what_it_made_and_going_back_to_a_kept_model_is_at_once() {
        for by in By::ALL {
            let w = World::by(by);
            w.serving("eg2q8-1");
            w.speed("paused");
            assert_eq!(w.choose("b").0, 200);
            w.until("the switch begun", |m| m["switch"]["model"] == "b");
            // Given up: nothing is removed.
            assert_eq!(w.choose("eg2q8").0, 200);
            w.until("given up", |m| m.get("switch").is_none() && m["identity"] == "eg2q8-1");
            let settings = w.settings();
            assert_eq!(settings["model"], "eg2q8");
            assert!(settings.get("serving").is_none(), "{settings}");
            assert_eq!(w.removed(), "");

            w.speed("low");
            assert_eq!(w.choose("b").0, 200);
            w.serving("b-1");
            // Every photo has its vector under eg2q8 still: back at once, even paused.
            w.speed("paused");
            assert_eq!(w.choose("eg2q8").0, 200);
            w.until("back", |m| m.get("switch").is_none() && m["identity"] == "eg2q8-1");
            assert!(w.settings().get("serving").is_none());
            assert!(w.vectors("eg2q8-1") && w.vectors("b-1"));
            assert_eq!(w.removed(), "");
            assert_eq!(w.search("").0, 200);
            w.described_once("eg2q8-1", 2);
            w.described_once("b-1", 2);
        }
    }

    #[test]
    fn an_administrator_deletes_a_model_search_does_not_use_and_its_vectors_go() {
        for by in [By::Helper, By::Worker] {
            let w = World::by(by);
            w.serving("eg2q8-1");
            let remove = |model: &str| w.post("/api/admin/search/packs/remove", &format!(r#"{{"model":"{model}"}}"#));
            assert_eq!(remove("eg2q8").0, 409, "the model in use");
            w.speed("paused");
            assert_eq!(w.choose("b").0, 200);
            w.until("the switch begun", |m| m["switch"]["model"] == "b");
            assert_eq!(remove("b").0, 409, "the model switched to");
            assert_eq!(remove("eg2q8").0, 409, "the model searches are answered with");
            w.speed("low");
            w.serving("b-1");
            assert!(w.vectors("eg2q8-1"));

            let (status, model) = remove("eg2q8");
            assert_eq!(status, 200, "{model}");
            assert_eq!(w.removed(), "eg2q8\n");
            let eg2q8 = model["packs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == "eg2q8")
                .unwrap();
            assert_eq!(
                (eg2q8["installed"].clone(), eg2q8["removable"].clone()),
                (false.into(), false.into()),
                "{model}"
            );
            let began = Instant::now();
            while w.vectors("eg2q8-1") {
                assert!(began.elapsed() < Duration::from_secs(30), "its vectors stay");
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(w.vectors("b-1"));
            assert_eq!(remove("eg2q8").0, 400, "not installed");
            assert_eq!(remove("zz").0, 400, "not known");
            assert_eq!(w.post("/api/admin/search/packs/remove", r#"{"model":"eg2q8","x":1}"#).0, 400);
            assert_eq!(w.search("").0, 200, "search goes on");
        }
    }

    #[test]
    fn a_model_that_fails_holds_the_switch_and_search_goes_on_with_the_old_one() {
        let w = World::new();
        w.serving("eg2q8-1");
        std::fs::write(w.helper.path().join("fail-b"), "").unwrap();
        assert_eq!(w.choose("b").0, 200);
        let model = w.until("held", |m| m["switch"]["held"].is_string());
        assert_eq!(
            (model["identity"].clone(), model["switch"]["model"].clone()),
            ("eg2q8-1".into(), "b".into())
        );
        assert_eq!(model["ready"], true, "{model}");
        assert_eq!(w.search("").0, 200, "search goes on");
        assert_eq!(w.settings()["serving"]["pack"], "eg2q8", "the switch is still asked for");
        assert_eq!(w.removed(), "", "nothing is removed");
        assert!(w.vectors("eg2q8-1"));
    }

    #[test]
    fn a_model_not_installed_is_downloaded_as_a_job_then_chosen_and_switched_to() {
        let w = World::new();
        w.serving("eg2q8-1");
        w.untouch("installed-b");
        w.touch("download-hold");
        let (status, model) = w.choose("b");
        assert_eq!(status, 202, "{model}");
        assert_eq!(model["download"]["model"], "b", "{model}");
        let (_, jobs) = w.get("/api/admin/jobs");
        assert_eq!(jobs["running"]["kind"], "download", "{jobs}");
        let (status, again) = w.choose("b");
        assert_eq!(status, 409, "one download at a time: {again}");
        assert_eq!(again["error"], "the search model is being downloaded");
        let model = w.until("its progress", |m| m["download"]["total"] == 10);
        assert!(
            model.get("switch").is_none(),
            "nothing is chosen before it is installed: {model}"
        );
        assert_ne!(w.settings_file().unwrap_or_default()["model"], "b");

        w.untouch("download-hold");
        w.serving("b-1");
        let model = w.model();
        let b = model["packs"].as_array().unwrap().iter().find(|p| p["id"] == "b").unwrap();
        assert_eq!(b["installed"], true, "{model}");
        assert!(
            model.get("download").is_none() && model.get("download_failed").is_none(),
            "{model}"
        );
        assert_eq!(w.settings()["model"], "b");
        assert_eq!(w.last_download(), (true.into(), "b was downloaded".into()));
        assert_eq!(w.downloads(), "b\n");
    }

    /// The first setting up, the one a new server meets: the chosen model is the default and is
    /// not installed, so search is off; downloading it makes search answer, without a restart.
    #[test]
    fn the_chosen_model_not_yet_installed_is_downloaded_and_search_then_answers() {
        let w = World::new();
        w.untouch("installed-eg2q8");
        w.lib.app.search.recheck.store(true, Ordering::SeqCst);
        w.lib.app.search.changed();
        let model = w.until("off", |m| m["ready"] == false && m.get("reason").is_some());
        assert_eq!(model["model"], "eg2q8", "{model}");
        assert_eq!(w.search("").0, 503);
        let (status, model) = w.choose("eg2q8");
        assert_eq!(status, 202, "the chosen one, not installed, is downloaded: {model}");
        assert_eq!(model["download"]["model"], "eg2q8", "{model}");
        // Every answer until search is ready says something is under way, so the page, which reads
        // again only then, sees it become ready.
        let began = Instant::now();
        loop {
            let model = w.model();
            if model["ready"] == true {
                break;
            }
            assert!(
                model.get("download").is_some() || model["checking"] == true,
                "nothing under way, so the page would stop asking: {model}"
            );
            assert!(began.elapsed() < Duration::from_secs(20), "never ready: {model}");
            std::thread::sleep(Duration::from_millis(2));
        }
        w.serving("eg2q8-1");
        let model = w.until("the check to be over", |m| m.get("checking").is_none());
        assert_eq!(model["ready"], true, "{model}");
        assert!(model.get("switch").is_none(), "{model}");
        assert_eq!(w.downloads(), "eg2q8\n");
        assert_eq!(w.search("").0, 200);
        assert!(
            w.settings_file().is_none(),
            "the default stays a default: nothing was written"
        );
    }

    #[test]
    fn a_download_that_fails_chooses_nothing_says_why_and_can_be_asked_again() {
        let w = World::new();
        w.serving("eg2q8-1");
        w.untouch("installed-b");
        w.touch("download-fails");
        assert_eq!(w.choose("b").0, 202);
        let model = w.until("the failure", |m| m.get("download_failed").is_some());
        let said = "Cannot download b.bin: the server answered 404.";
        assert_eq!(model["download_failed"], serde_json::json!({ "model": "b", "reason": said }));
        assert!(model.get("switch").is_none(), "{model}");
        assert_eq!(w.last_download(), (false.into(), said.into()));

        w.untouch("download-fails");
        let (status, model) = w.choose("b");
        assert_eq!(status, 202);
        assert!(
            model.get("download_failed").is_none(),
            "a new download forgets the failure: {model}"
        );
        w.serving("b-1");
        assert_eq!(w.downloads(), "b\nb\n");
    }

    #[test]
    fn a_download_is_cancelled_on_request_and_installs_nothing() {
        let w = World::new();
        w.serving("eg2q8-1");
        w.untouch("installed-b");
        w.touch("download-hold");
        assert_eq!(w.choose("b").0, 202);
        w.until("its progress", |m| m["download"]["total"] == 10);
        let (status, model) = w.post("/api/admin/search/download/cancel", "{}");
        assert_eq!(status, 200, "{model}");
        let model = w.until("cancelled", |m| m.get("download_failed").is_some());
        assert_eq!(model["download_failed"]["reason"], "The download was cancelled.");
        assert!(model.get("download").is_none() && model.get("switch").is_none(), "{model}");
        assert!(!w.helper.path().join("installed-b").exists());
        assert_eq!(w.last_download().0, false);
        let (status, said) = w.post("/api/admin/search/download/cancel", "{}");
        assert_eq!(
            (status, said["error"].clone()),
            (409, "no search model is being downloaded".into())
        );
    }

    #[test]
    fn a_model_is_not_downloaded_to_a_computer_with_less_memory_than_it_needs() {
        let w = World::new();
        w.speed("paused");
        assert_eq!(w.choose("b").0, 200);
        w.speed("low");
        w.serving("b-1");
        w.untouch("installed-eg2q8");
        w.touch("tiny-memory");
        let (status, said) = w.choose("eg2q8");
        assert_eq!(status, 409, "{said}");
        assert_eq!(
            said["error"],
            "eg2q8 needs at least 2 GB of memory, and the computer search runs on has 1.0 GB"
        );
        assert_eq!(w.downloads(), "");
        assert!(w.model().get("download").is_none());
    }

    #[test]
    fn where_photo_workers_look_only_the_download_is_refused() {
        let w = World::by(By::Worker);
        w.serving("eg2q8-1");
        assert_eq!(w.choose("b").0, 200);
        w.serving("b-1");
        w.touch("tiny-memory");
        assert_eq!(w.choose("eg2q8").0, 200, "installed: the helper reads texts with it");
        w.serving("eg2q8-1");
        assert_eq!(w.choose("b").0, 200);
        w.serving("b-1");
        w.untouch("installed-eg2q8");
        let (status, said) = w.choose("eg2q8");
        assert_eq!(status, 409, "{said}");
        assert_eq!(w.downloads(), "");
    }

    #[test]
    fn a_model_installed_from_its_files_is_refused_below_its_minimum() {
        let w = World::new();
        assert_eq!(w.choose("b").0, 200);
        w.serving("b-1");
        w.touch("tiny-memory");
        let (status, said) = w.choose("eg2q8");
        assert_eq!(status, 409, "{said}");
        assert_eq!(
            said["error"],
            "eg2q8 needs at least 2 GB of memory, and the computer search runs on has 1.0 GB"
        );
        w.serving("b-1");
        assert_eq!(w.model()["packs"][0]["memory"]["short"], true);
    }

    #[test]
    fn a_computer_sold_with_the_minimum_may_use_the_model() {
        let w = World::new();
        w.speed("paused");
        assert_eq!(w.choose("b").0, 200);
        w.speed("low");
        w.serving("b-1");
        w.untouch("installed-eg2q8");
        w.touch("sold-with-2");
        let (status, said) = w.choose("eg2q8");
        assert_eq!(status, 202, "{said}");
        w.serving("eg2q8-1");
        assert!(w.model()["packs"][0]["memory"].get("short").is_none());
    }

    #[test]
    fn a_model_in_use_is_not_turned_off_for_memory_and_a_switch_is_given_up_whatever_the_memory() {
        let w = World::new();
        w.serving("eg2q8-1");
        w.touch("tiny-memory");
        w.check_again();
        let model = w.until("checked again", |m| m["packs"][0]["memory"]["short"] == true);
        assert_eq!(
            (&model["ready"], &model["identity"]),
            (&true.into(), &"eg2q8-1".into()),
            "{model}"
        );
        w.serving("eg2q8-1");
        w.speed("paused");
        assert_eq!(w.choose("b").0, 200);
        w.until("the switch begun", |m| m["switch"]["model"] == "b");
        let (status, said) = w.choose("eg2q8");
        assert_eq!(status, 200, "{said}");
        w.serving("eg2q8-1");
    }

    #[test]
    fn the_default_model_installed_by_hand_is_off_below_its_minimum() {
        let (_helper, checked) = checked_with("tiny-memory");
        assert_eq!(checked(false, 0), Err(Off::Memory(2 << 30)));
        assert_eq!(
            Off::Memory(2 << 30).reason(),
            "The search model needs at least 2 GB of memory, and the computer search runs on has less."
        );
        assert_eq!(checked(false, 3), Ok("eg2q8-1".into()), "photos have vectors under it");
        assert_eq!(checked(true, 0), Ok("eg2q8-1".into()), "photo workers look at the photos");
        let (_helper, checked) = checked_with("sold-with-2");
        assert_eq!(checked(false, 0), Ok("eg2q8-1".into()));
    }

    /// What the check finds with a helper beside which `mark` is, with photo workers or without, and
    /// so many photos with a vector.
    fn checked_with(mark: &str) -> (tempfile::TempDir, impl Fn(bool, u64) -> Result<String, Off>) {
        let (dir, program) = stand_in();
        std::fs::write(dir.path().join(mark), "").unwrap();
        let cache = dir.path().to_path_buf();
        let checked = move |workers: bool, photos: u64| {
            let helper = SearchHelper::stand_in(&program, &[], &cache);
            let desk = SearchDesk::with(
                SearchFolder::in_cache(&cache, false),
                Some(helper),
                SearchHelper::unchecked_as,
            )
            .beside_workers(workers);
            match check(&desk, &|_, _| photos).0 {
                Engine::Ready(engines) => Ok(engines.serving.identity().to_owned()),
                Engine::Off(off) => Err(off),
                Engine::Checking => unreachable!(),
            }
        };
        (dir, checked)
    }

    #[test]
    fn a_slow_processor_is_said_only_of_the_helper_that_looks_at_the_photos() {
        for by in [By::Helper, By::Worker] {
            let w = World::by(by);
            w.serving("eg2q8-1");
            assert!(
                w.model()["helper"].get("slow_cpu").is_none(),
                "one that does not say is not called slow"
            );
            w.touch("slow-cpu");
            w.check_again();
            if by == By::Helper {
                w.until("the processor said", |m| m["helper"]["slow_cpu"] == true);
            } else {
                std::thread::sleep(Duration::from_millis(500));
                assert!(w.model()["helper"].get("slow_cpu").is_none(), "{by:?}");
            }
        }
    }

    #[test]
    fn an_upgrades_new_model_is_downloaded_in_the_background_only_where_search_is_set_up() {
        let w = World::new();
        w.serving("eg2q8-1");
        w.untouch("installed-b");
        // An upgrade whose default is a new pack: chosen without an administrator.
        super::save(&w.lib.app, |s| s.pack = Some("b".into())).ok().unwrap();
        w.lib.app.search.changed();
        w.serving("b-1");
        assert_eq!(w.downloads(), "b\n");
        assert_eq!(w.last_download(), (true.into(), "b was downloaded".into()));

        // Nothing installed: search was never set up here, and nothing is downloaded.
        let fresh = World::new();
        fresh.untouch("installed-eg2q8");
        fresh.untouch("installed-b");
        fresh.lib.app.search.recheck.store(true, Ordering::SeqCst);
        fresh.lib.app.search.changed();
        fresh.until("off", |m| m["ready"] == false);
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(fresh.downloads(), "");
        assert!(fresh.model().get("download").is_none());
    }

    impl World {
        /// A server that used the model from before by default, its photos looked at with it, whose
        /// helper then learns of the smaller one: upgraded, but not checked again yet.
        fn from_before(by: By) -> World {
            let w = World::by(by);
            if let Some(worker) = &w.worker {
                worker.offers(from_before(false));
            }
            w.touch("before");
            w.untouch("installed-eg2q8");
            w.touch("installed-eg2");
            w.use_by_choice(Some("eg2"));
            w.check_again();
            w.serving("eg2-1");
            w
        }

        /// `model` in the settings, as an administrator's choice leaves it, or as none does.
        fn use_by_choice(&self, model: Option<&'static str>) {
            super::save(&self.lib.app, move |s| {
                s.pack = model.map(str::to_owned);
                s.object.remove("model");
            })
            .ok()
            .unwrap();
        }
    }

    #[test]
    fn a_server_that_uses_the_default_moves_to_the_smaller_form_without_search_stopping() {
        let w = World::from_before(By::Helper);
        w.more_photos(3);
        w.serving_all("eg2-1", 4);
        w.touch("download-hold");
        w.use_by_choice(None);
        w.check_again();
        let model = w.until("the download", |m| m["download"]["model"] == "eg2q8");
        assert_eq!(
            (&model["ready"], &model["identity"]),
            (&true.into(), &"eg2-1".into()),
            "{model}"
        );
        assert_eq!(model["switch"]["why"], "upgrade", "{model}");
        assert_eq!(w.search("").0, 200);
        w.touch("slow-eg2q8");
        w.untouch("download-hold");
        // Until every photo has the new vector, the old ones alone answer, with every photo.
        w.until("some have the new vector", |m| {
            let done = m["switch"]["progress"]["done"].as_u64().unwrap_or(0);
            if m["identity"] == "eg2-1" {
                let (status, found) = w.search("");
                assert_eq!((status, &found["searched"]), (200, &4.into()), "{found}");
            }
            done > 0 || m["identity"] == "eg2q8-1"
        });
        w.serving_all("eg2q8-1", 4);
        assert_eq!(w.downloads(), "eg2q8\n");
        assert!(w.settings().get("model").is_none(), "nobody chose");
        assert!(w.settings().get("serving").is_none());
        // The one from before stays until an administrator deletes it.
        let packs = w.model()["packs"].clone();
        assert_eq!(
            (&packs[1]["id"], &packs[1]["replaced_by"]),
            (&"eg2".into(), &"eg2q8".into()),
            "{packs}"
        );
        assert_eq!(
            (&packs[1]["installed"], &packs[1]["removable"]),
            (&true.into(), &true.into()),
            "{packs}"
        );
    }

    /// What a photo worker with the model from before offers, once `upgraded` also with the smaller.
    fn from_before(upgraded: bool) -> Can {
        let mut can = offered(false);
        let mut eg2 = can.search[0].clone();
        (eg2.id, eg2.identity) = ("eg2".into(), "eg2-1".into());
        can.search.truncate(usize::from(upgraded));
        can.search.push(eg2);
        can
    }

    #[test]
    fn a_photo_worker_without_the_smaller_form_goes_on_with_the_one_from_before_and_the_page_says_why() {
        let w = World::from_before(By::Worker);
        w.use_by_choice(None);
        w.check_again();
        let model = w.until("why it waits", |m| m["switch"]["waiting"].is_object());
        assert_eq!(
            model["switch"]["waiting"]["reason"], "No photo worker has this search model.",
            "{model}"
        );
        assert_eq!(
            (&model["ready"], &model["identity"]),
            (&true.into(), &"eg2-1".into()),
            "{model}"
        );
        assert_eq!(w.search("").0, 200);
        w.worker().offers(from_before(true));
        w.serving("eg2q8-1");
        w.described_once("eg2q8-1", 2);
    }

    #[test]
    fn choosing_the_model_from_before_ends_the_move_also_while_the_smaller_one_is_downloaded() {
        let w = World::from_before(By::Helper);
        w.touch("download-hold");
        w.use_by_choice(None);
        w.check_again();
        w.until("the download", |m| m["download"]["model"] == "eg2q8");
        assert_eq!(w.choose("eg2").0, 200);
        w.untouch("download-hold");
        w.until("the download over", |m| m.get("download").is_none());
        w.check_again();
        std::thread::sleep(Duration::from_secs(2));
        w.serving("eg2-1");
        let model = w.model();
        assert_eq!((&model["model"], model.get("switch")), (&"eg2".into(), None), "{model}");
        assert_eq!(w.settings()["model"], "eg2");
        assert_eq!(w.described("eg2q8-1"), Vec::<String>::new());
        assert_eq!(w.search("").0, 200);
    }

    #[test]
    fn a_chosen_model_is_kept_when_the_default_changes() {
        let w = World::from_before(By::Helper);
        w.check_again();
        std::thread::sleep(Duration::from_secs(3));
        w.serving("eg2-1");
        assert_eq!((w.downloads(), w.model().get("switch")), (String::new(), None));
    }

    #[test]
    fn a_helper_not_upgraded_yet_goes_on_with_the_model_from_before_until_it_is() {
        let w = World::from_before(By::Helper);
        w.touch("not-upgraded");
        w.use_by_choice(None);
        w.check_again();
        let model = w.until("held", |m| m["switch"]["held"].is_string());
        assert_eq!(
            (&model["ready"], &model["identity"]),
            (&true.into(), &"eg2-1".into()),
            "{model}"
        );
        assert_eq!((w.search("").0, w.downloads()), (200, String::new()));
        w.untouch("not-upgraded");
        w.check_again();
        w.serving("eg2q8-1");
    }

    #[test]
    fn a_model_from_before_with_no_vectors_yet_answers_until_the_smaller_one_is_installed() {
        // As the check finds it: eg2 installed, eg2q8 not, and no photo with a vector.
        let (dir, checked) = checked_with("before");
        std::fs::write(dir.path().join("installed-eg2"), "").unwrap();
        assert_eq!(checked(false, 0), Ok("eg2q8-1".into()), "both installed: nothing to wait for");
        std::fs::remove_file(dir.path().join("installed-eg2q8")).unwrap();
        assert_eq!(checked(false, 0), Ok("eg2-1".into()));
        // Another model, which the default did not take the place of, is not used for it.
        std::fs::remove_file(dir.path().join("before")).unwrap();
        assert_eq!(checked(false, 0), Err(Off::NotInstalled));
    }

    #[test]
    fn a_remote_helper_not_upgraded_yet_goes_on_with_the_model_from_before_until_it_is() {
        for by in [By::Helper, By::WorkerBesideShared] {
            let mut w = World::by(by);
            let own = match w.shared.take() {
                Some(shared) => shared,
                None => {
                    w = w.with_password();
                    Remote::start()
                }
            };
            own.before.store(1, Ordering::SeqCst);
            own.restart();
            w.worker.iter().for_each(|worker| worker.offers(from_before(false)));
            w.use_by_choice(Some("eg2"));
            if by == By::Helper {
                w.pair_with(&own);
            }
            w.check_again();
            w.serving("eg2-1");
            // A server that follows the default, whose helper on another computer is the old one.
            w.use_by_choice(None);
            w.check_again();
            let model = w.until("held", |m| m["switch"]["held"].is_string());
            assert_eq!(
                (&model["ready"], &model["identity"]),
                (&true.into(), &"eg2-1".into()),
                "{model}"
            );
            let (status, found) = w.search("");
            assert_eq!((status, &found["searched"]), (200, &1.into()), "{by:?}: {found}");
            assert_eq!(w.downloads(), "");
            // Upgraded: noticed at the next look, ten minutes later at most.
            own.before.store(2, Ordering::SeqCst);
            own.restart();
            w.worker.iter().for_each(|worker| worker.offers(from_before(true)));
            w.check_again();
            w.serving("eg2q8-1");
            assert_eq!(w.search("").0, 200);
        }
    }

    #[test]
    fn a_server_set_up_on_the_page_with_the_default_follows_it_as_one_that_chose_nothing() {
        // `POST /api/admin/search/model` naming the default, as "Download and use" sends it.
        let w = World::new();
        w.serving("eg2q8-1");
        w.untouch("installed-eg2q8");
        w.check_again();
        w.until("off", |m| m["ready"] == false);
        assert_eq!(w.choose("eg2q8").0, 202);
        w.serving("eg2q8-1");
        assert_eq!(w.downloads(), "eg2q8\n");
        let chosen = w.settings_file().and_then(|s| s.get("model").cloned());
        assert_eq!(chosen, None, "a name saved here would keep it from the next default");
    }

    #[test]
    fn workers_and_a_shared_helper_not_upgraded_yet_go_on_with_the_model_from_before() {
        let old = |workers: bool, shared: Option<&str>| {
            let (dir, program) = stand_in();
            for mark in ["installed-eg2", "not-upgraded"].into_iter().chain(shared) {
                std::fs::write(dir.path().join(mark), "").unwrap();
            }
            let helper = SearchHelper::stand_in(&program, &[], dir.path());
            let desk = SearchDesk::with(
                SearchFolder::in_cache(dir.path(), false),
                Some(helper),
                SearchHelper::unchecked_as,
            )
            .beside_workers(workers);
            let vectors = |identity: &str, _: usize| if identity == "eg2-1" { 5 } else { 0 };
            match check(&desk, &vectors).0 {
                Engine::Ready(engines) => (engines.serving.identity().to_owned(), engines.held),
                _ => panic!("search is off"),
            }
        };
        for (workers, shared) in [(false, None), (true, None), (false, Some("shared")), (true, Some("shared"))] {
            assert_eq!(
                old(workers, shared),
                ("eg2-1".into(), Some(Off::Unknown)),
                "with workers: {workers}, {shared:?}"
            );
        }
    }

    #[test]
    fn only_a_pack_the_helper_knows_can_be_chosen() {
        let w = World::new();
        w.serving("eg2q8-1");
        for (body, said) in [
            (r#"{"model":"zz"}"#, "not a search model"),
            (r#"{"model":"b","x":1}"#, "x"),
            (r#"{"model":1}"#, "not a string"),
        ] {
            let (status, answer) = w.post("/api/admin/search/model", body);
            assert_eq!(status, 400, "{body}: {answer}");
            assert!(answer["error"].as_str().unwrap_or("").contains(said), "{body}: {answer}");
        }
        assert_eq!(w.choose("eg2q8").0, 200, "the pack in use, again: nothing changes");
        let settings = Path::new(&w.lib.app.started.data_dir).join("db/models/settings.json");
        assert!(!settings.exists(), "nothing was written");
        assert!(w.model().get("switch").is_none());
    }

    #[test]
    fn a_switch_while_no_worker_can_be_reached_says_so_and_ends_once_one_can() {
        let w = World::by(By::Worker);
        w.serving("eg2q8-1");
        w.worker().set_down(true);
        assert_eq!(w.choose("b").0, 200);
        let model = w.until("why it waits", |m| m["switch"]["waiting"].is_object());
        let waiting = &model["switch"]["waiting"];
        assert_eq!(waiting["reason"], "The photo worker cannot be reached.", "{model}");
        assert!(waiting["since"].as_str().unwrap().starts_with("20"), "{model}");
        let said = model.to_string();
        assert!(!said.contains(&w.worker().address) && !said.contains(TOKEN), "{said}");
        let (_, state) = w.get("/api/v1/libraries/family/search/state");
        assert_eq!(&state["switch"]["waiting"], waiting, "{state}");
        assert!(state.get("waiting").is_none(), "every photo has the vector in use: {state}");
        assert_eq!(w.search("").0, 200);

        w.worker().set_down(false);
        w.serving("b-1");
        w.described_once("b-1", 2);
    }

    #[test]
    fn a_server_upgraded_before_its_worker_says_why_the_switch_waits_and_ends_it_once_the_worker_is_upgraded() {
        const NONE_HAS_IT: &str = "No photo worker has this search model.";
        let w = World::by(By::Worker);
        w.more_photos(2);
        w.serving_all("eg2q8-1", 3);
        w.upgrade_helper();
        let model = w.until("why it waits", |m| m["switch"]["waiting"].is_object());
        assert_eq!(
            model["switch"]["waiting"],
            serde_json::json!({ "reason": NONE_HAS_IT }),
            "{model}"
        );
        assert_eq!(
            (&model["switch"]["why"], &model["identity"]),
            (&"upgrade".into(), &"eg2q8-1".into())
        );
        let state = w.state(|s| s["switch"]["waiting"].is_object());
        assert_eq!(state["switch"]["waiting"]["reason"], NONE_HAS_IT, "{state}");
        assert!(state.get("waiting").is_none(), "no photo waits for the model in use: {state}");

        // A new photo is found under the model in use.
        w.more_photos(3);
        w.state(|s| s["progress"]["done"] == 4 && s["progress"]["running"] == false);
        let (status, found) = w.search("");
        assert_eq!((status, found["items"].as_array().map(Vec::len)), (200, Some(4)), "{found}");
        assert_eq!(w.described("eg2q8-2"), Vec::<String>::new());

        w.speed("paused");
        let model = w.model();
        assert_eq!(model["switch"]["identity"], "eg2q8-2", "{model}");
        assert!(model["switch"].get("waiting").is_none(), "paused is why: {model}");
        w.speed("low");

        // Noticed by itself: an idle worker is asked again what it can do.
        w.worker().offers(offered(true));
        w.serving_all("eg2q8-2", 4);
        w.described_once("eg2q8-1", 5);
        w.described_once("eg2q8-2", 5);
    }

    #[test]
    fn a_photo_no_worker_reads_is_passed_over_during_a_switch_and_does_not_hold_it() {
        let w = World::by(By::Worker);
        w.worker().answers(|job, original| {
            let unsupported = |what| {
                let code = fotela_job::Code::Unsupported;
                Said::Message(fotela_job::FromWorker::NotMade { what, code })
            };
            if job.mime == "image/png" {
                return job.want.each().into_iter().map(unsupported).collect();
            }
            honest(job, original)
        });
        w.serving("eg2q8-1");
        w.put("odd.png", &fotela_media::testkit::picture_png(b"", 60, 40));
        w.import();
        let over = |s: &Value| s["progress"]["passed_over"] == 1 && s["progress"]["running"] == false;
        w.state(over);
        assert_eq!(w.choose("b").0, 200);
        w.serving_all("b-1", 1);
        let state = w.state(over);
        assert_eq!(
            (&state["progress"]["done"], &state["progress"]["total"]),
            (&1.into(), &2.into())
        );
        w.described_once("b-1", 3);
    }

    #[test]
    fn a_server_killed_in_the_middle_of_a_switch_over_a_worker_goes_on_with_it_when_it_starts() {
        let before = World::by(By::Worker);
        before.more_photos(11);
        before.serving_all("eg2q8-1", 12);
        // Slowly enough to be stopped in the middle.
        before.worker().answers(|job, original| {
            std::thread::sleep(Duration::from_millis(400));
            honest(job, original)
        });
        assert_eq!(before.choose("b").0, 200);
        let model = before.until("the first photos under the new model", |m| {
            m["switch"]["progress"]["done"].as_u64() > Some(0)
        });
        assert!(model["switch"].get("waiting").is_none(), "a worker has the model: {model}");
        before.speed("paused");
        // What was away has come back.
        let done = |m: &Value| m["switch"]["progress"]["done"].as_u64().map(|n| n as usize);
        let left = before.until("the last photo is kept", |m| done(m) == Some(before.described("b-1").len()));
        let made = done(&left).unwrap();
        assert!(made < 13, "{left}");

        let w = before.killed_and_started(By::Worker);
        let model = w.until("the switch goes on", |m| m["switch"]["progress"]["total"] == 13);
        assert_eq!(
            (done(&model), &model["switch"]["model"]),
            (Some(made), &"b".into()),
            "{model}"
        );
        assert_eq!(model["identity"], "eg2q8-1", "{model}");
        let (status, found) = w.search("");
        assert_eq!((status, found["items"].as_array().map(Vec::len)), (200, Some(12)), "{found}");
        w.speed("low");
        w.serving_all("b-1", 12);
        assert_eq!(w.described("eg2q8-1"), Vec::<String>::new());
        let mut photos = [before.described("b-1"), w.described("b-1")].concat();
        assert_eq!(photos.len(), 13);
        photos.sort();
        photos.dedup();
        assert_eq!(photos.len(), 13, "one was described before and after");
    }

    #[test]
    fn what_a_worker_made_while_search_was_off_is_kept_and_not_asked_for_again() {
        let w = World::by(By::Worker);
        w.serving("eg2q8-1");
        let held = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let holds = held.clone();
        w.worker().answers(move |job, original| {
            while holds.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(20));
            }
            honest(job, original)
        });
        w.more_photos(1);
        soon("the photo is away", || w.described("eg2q8-1").len() == 3);
        let (program, aside) = (w.helper.path().join("fotela-search"), w.helper.path().join("aside"));
        std::fs::rename(&program, &aside).unwrap();
        w.check_again();
        w.state(|s| s["ready"] == false);
        held.store(false, Ordering::SeqCst);
        // Longer than search, while it is off, looks for something to do.
        std::thread::sleep(Duration::from_millis(3000));
        std::fs::rename(&aside, &program).unwrap();
        w.check_again();
        w.serving_all("eg2q8-1", 2);
        w.described_once("eg2q8-1", 3);
    }

    /// What `check` finds at start, `settings.json` saying `settings`: the identity searches are
    /// answered with, the one switched to, and whether the settings are settled.
    fn at_start(settings: &str, installed: &[&str]) -> (Option<String>, Option<String>, bool) {
        let (serving, target, record) = at_start_with(settings, installed, false, &|_, _| 0);
        (serving, target, matches!(record, Record::Settle))
    }

    /// The same, with `vectors` photos counted under each identity.
    fn at_start_with(
        settings: &str,
        installed: &[&str],
        upgraded: bool,
        vectors: &dyn Fn(&str, usize) -> u64,
    ) -> (Option<String>, Option<String>, Record) {
        let (helper, program) = stand_in();
        if upgraded {
            std::fs::write(helper.path().join("upgraded"), "").unwrap();
        }
        for id in ["eg2q8", "b"] {
            if !installed.contains(&id) {
                std::fs::remove_file(helper.path().join(format!("installed-{id}"))).unwrap();
            }
        }
        let cache = tempfile::tempdir().unwrap();
        let folder = SearchFolder::in_cache(cache.path(), false);
        folder.replace_settings(settings.as_bytes()).unwrap();
        let models = folder.for_helper().to_path_buf();
        let stand_in = SearchHelper::stand_in(&program, &[], &models);
        let desk = SearchDesk::with(folder, Some(stand_in), SearchHelper::unchecked_as);
        let (engine, settle) = check(&desk, vectors);
        match engine {
            Engine::Ready(e) => (
                Some(e.serving.identity().to_owned()),
                e.target
                    .as_ref()
                    .map(|t| t.identity().to_owned())
                    .or(e.held.map(|o| format!("held {o:?}"))),
                settle,
            ),
            Engine::Off(off) => (Some(format!("off {off:?}")), None, settle),
            Engine::Checking => unreachable!(),
        }
    }

    #[test]
    fn an_upgrade_is_noticed_at_start_from_the_vectors_and_goes_on_after_a_crash() {
        let s = |x: &str| Some(x.to_owned());
        let had = |of: &'static str| move |identity: &str, _: usize| if identity == of { 5 } else { 0 };
        let begun = |record: Record| match record {
            Record::Begin(serving) => Some((serving.pack, serving.identity, serving.upgrade)),
            _ => None,
        };
        // A new pipeline: the old one answers, the new one is made.
        let (serving, target, record) = at_start_with("{}", &["eg2q8", "b"], true, &had("eg2q8-1"));
        assert_eq!((serving, target), (s("eg2q8-1"), s("eg2q8-2")));
        assert_eq!(begun(record), Some(("eg2q8".into(), "eg2q8-1".into(), true)));
        // Not upgraded, or a first start: nothing to switch from.
        let (serving, target, record) = at_start_with("{}", &["eg2q8", "b"], false, &had("eg2q8-1"));
        assert_eq!((serving, target, begun(record)), (s("eg2q8-1"), None, None));
        let (serving, target, record) = at_start_with("{}", &["eg2q8", "b"], true, &|_, _| 0);
        assert_eq!((serving, target, begun(record)), (s("eg2q8-2"), None, None));
        // Some vectors under the new one already: no upgrade (it was one that finished).
        let both = |identity: &str, _: usize| if identity.starts_with("eg2q8") { 5 } else { 0 };
        let (serving, target, record) = at_start_with("{}", &["eg2q8", "b"], true, &both);
        assert_eq!((serving, target, begun(record)), (s("eg2q8-2"), None, None));
        // A new pack by default that is not installed: the old one answers, the switch held.
        let (serving, target, record) = at_start_with(r#"{"model":"b"}"#, &["eg2q8"], false, &had("eg2q8-1"));
        assert_eq!((serving, target), (s("eg2q8-1"), s("held NotInstalled")));
        assert_eq!(begun(record), Some(("eg2q8".into(), "eg2q8-1".into(), true)));
        // A crash during the upgrade: the settings name it, and it goes on.
        let recorded = r#"{"serving":{"pack":"eg2q8","identity":"eg2q8-1","why":"upgrade"}}"#;
        let (serving, target, record) = at_start_with(recorded, &["eg2q8", "b"], true, &both);
        assert_eq!((serving, target), (s("eg2q8-1"), s("eg2q8-2")));
        assert!(matches!(record, Record::Keep));
    }

    #[test]
    fn an_upgrade_answers_under_the_old_pipeline_until_every_photo_has_the_new_ones_then_moves() {
        for by in [By::Helper, By::WorkerBesideShared] {
            let w = World::by(by);
            w.more_photos(2);
            w.serving_all("eg2q8-1", 3);
            w.speed("paused");
            w.upgrade_helper();
            w.worker.iter().for_each(|worker| worker.offers(offered(true)));
            let model = w.until("the upgrade begun", |m| m["switch"]["identity"] == "eg2q8-2");
            assert_eq!(model["switch"]["why"], "upgrade", "{model}");
            assert_eq!(model["identity"], "eg2q8-1", "searches answered as before: {model}");
            assert_eq!(
                w.settings()["serving"],
                serde_json::json!({ "pack": "eg2q8", "identity": "eg2q8-1", "why": "upgrade" })
            );
            let (status, found) = w.search("");
            assert_eq!((status, found["items"].as_array().map(Vec::len)), (200, Some(3)), "{found}");
            w.speed("low");
            w.serving_all("eg2q8-2", 3);
            assert!(w.settings().get("serving").is_none());
            assert!(w.model().get("switch").is_none());
            // The pipeline before is still the helper's: its vectors stay until it is not.
            assert!(w.vectors("eg2q8-1") && w.vectors("eg2q8-2"));
            w.described_once("eg2q8-1", 4);
            w.described_once("eg2q8-2", 4);
        }
    }

    #[test]
    fn below_8_gb_the_two_models_are_never_in_memory_together_and_a_search_is_answered_by_the_old() {
        let w = World::new();
        w.more_photos(3);
        w.serving_all("eg2q8-1", 4);
        let desk = &w.lib.app.search;
        desk.rest_ms.store(300, Ordering::SeqCst);
        std::fs::write(w.helper.path().join("small-memory"), "").unwrap();
        w.speed("paused");
        let (status, body) = w.choose("b");
        assert_eq!(status, 200, "{body}");
        w.until("the switch begun", |m| m["switch"]["model"] == "b");
        let loads = || {
            let log = std::fs::read_to_string(w.helper.path().join("loads.log")).unwrap_or_default();
            log.lines().filter(|l| *l == "eg2q8-1").count()
        };
        let before = loads();
        std::fs::write(w.helper.path().join("slow-b"), "").unwrap();
        w.speed("normal");
        // A search while the new model indexes ends its helper and is answered by the old; the new
        // one goes on once the old one rested.
        for done in 1..=2 {
            let model = w.until("the new model indexing", |m| {
                m["switch"]["progress"]["done"].as_u64() >= Some(done)
            });
            assert_eq!(model["identity"], "eg2q8-1", "{model}");
            let (status, found) = w.get(&format!("/api/v1/libraries/family/search?q=search+{done}"));
            assert_eq!(status, 200, "{found}");
        }
        // A photo imported while the new model is in memory is taken by it, not by the old one.
        w.until("the new model indexing", |m| {
            m["switch"]["progress"]["done"].as_u64() >= Some(3)
        });
        w.more_photos(4); // the first three are those imported above: one more
        w.serving_all("b-1", 5);
        assert_eq!(loads() - before, 2, "the old model loaded for the two searches only");
        let together = std::fs::read_to_string(w.helper.path().join("together.log")).unwrap_or_default();
        assert_eq!(together, "", "two models were in memory together");
    }

    #[test]
    fn below_8_gb_a_search_ends_the_new_models_photo_at_the_lowest_priority_and_is_answered_by_the_old_at_normal() {
        let w = World::new();
        w.more_photos(3);
        w.serving_all("eg2q8-1", 4);
        let desk = &w.lib.app.search;
        desk.rest_ms.store(300, Ordering::SeqCst);
        desk.quiet_ms.store(1500, Ordering::SeqCst);
        let helper = w.helper.path().to_owned();
        std::fs::write(helper.join("small-memory"), "").unwrap();
        w.speed("paused");
        let (status, body) = w.choose("b");
        assert_eq!(status, 200, "{body}");
        w.until("the switch begun", |m| m["switch"]["model"] == "b");
        std::fs::write(helper.join("stuck"), "").unwrap();
        w.speed("normal");
        soon("the new model's photo is taken", || helper.join("stuck-pid").exists());
        let pid = std::fs::read_to_string(helper.join("stuck-pid")).unwrap();
        let began = Instant::now();
        let (status, found) = w.search("");
        let took = began.elapsed();
        assert_eq!(status, 200, "{found}");
        assert!(
            took >= super::PATIENCE && took < Duration::from_secs(5),
            "answered in {took:?}"
        );
        assert!(!alive(&pid), "the new model's helper was ended");
        let priorities = std::fs::read_to_string(helper.join("priority.log")).unwrap();
        assert_eq!(priorities.lines().last(), Some("eg2q8-1 normal"), "{priorities}");
        std::fs::remove_file(helper.join("stuck")).unwrap();
        w.serving_all("b-1", 4);
        let together = std::fs::read_to_string(helper.join("together.log")).unwrap_or_default();
        assert_eq!(together, "", "two models were in memory together");
    }

    #[test]
    fn a_switch_under_way_when_the_server_stopped_goes_on_when_it_starts() {
        let switching = r#"{"model":"b","serving":{"pack":"eg2q8","identity":"eg2q8-1"}}"#;
        let s = |x: &str| Some(x.to_owned());
        assert_eq!(at_start(switching, &["eg2q8", "b"]), (s("eg2q8-1"), s("b-1"), false));
        assert_eq!(
            at_start(switching, &["eg2q8"]),
            (s("eg2q8-1"), s("held NotInstalled"), false),
            "held, search goes on"
        );
        assert_eq!(
            at_start(switching, &["b"]),
            (s("b-1"), None, true),
            "the old pack gone: the chosen one answers with what it has"
        );
        assert_eq!(at_start(switching, &[]), (s("off NotInstalled"), None, false));
        let another = r#"{"model":"b","serving":{"pack":"eg2q8","identity":"eg2q8-9"}}"#;
        assert_eq!(
            at_start(another, &["eg2q8", "b"]),
            (s("b-1"), None, true),
            "the pack searches were answered with is another model now: its vectors cannot be used"
        );
        let back = r#"{"model":"eg2q8","serving":{"pack":"eg2q8","identity":"eg2q8-1"}}"#;
        assert_eq!(
            at_start(back, &["eg2q8", "b"]),
            (s("eg2q8-1"), None, true),
            "switched back: settled"
        );
        assert_eq!(at_start(r#"{"model":"b"}"#, &["eg2q8", "b"]), (s("b-1"), None, false));
    }

    /// A helper on "another computer": TLS 1.3 on the loopback, with the same two packs as the
    /// stand-in above. While `down`, it closes every connection, as one that cannot be reached.
    struct Remote {
        address: String,
        code: String,
        token: String,
        down: std::sync::Arc<std::sync::atomic::AtomicBool>,
        /// Raised to close every connection open, as a helper started again does.
        generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
        /// eg2q8's pipeline is new (eg2q8-2) on connections from now on, the one before (eg2q8-1) kept.
        upgraded: std::sync::Arc<std::sync::atomic::AtomicBool>,
        /// The kinds of request it was asked, in order, each with "low" when its connection asked
        /// for the lowest priority.
        asked: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        /// A photo on a connection at the lowest priority does not end while it is set; a shared
        /// helper cannot load the model from before.
        stuck: std::sync::Arc<std::sync::atomic::AtomicBool>,
        /// It is shared by several households (decision 12 of `derived-workers`): it says so,
        /// refuses everything but texts, and takes a second and a half for one that says "slow".
        shared: std::sync::Arc<std::sync::atomic::AtomicBool>,
        /// Shared, it has `b` installed as well.
        both: std::sync::Arc<std::sync::atomic::AtomicBool>,
        /// Upgraded, it does not list the pipeline before.
        forgot: std::sync::Arc<std::sync::atomic::AtomicBool>,
        /// 1: it knows eg2 alone, which eg2q8 took the place of. 2: both.
        before: std::sync::Arc<std::sync::atomic::AtomicU8>,
        /// The token it takes now.
        now: std::sync::Arc<std::sync::Mutex<String>>,
    }

    impl Remote {
        fn start() -> Remote {
            use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
            use std::sync::Arc;
            let key = rcgen::KeyPair::generate().unwrap();
            let certificate = rcgen::CertificateParams::new(vec!["fotela-search".to_owned()])
                .unwrap()
                .self_signed(&key)
                .unwrap();
            let token = "ab".repeat(16);
            let code = fotela_media::remote::code(&token, certificate.der());
            let config = rustls::ServerConfig::builder_with_provider(fotela_media::remote::provider())
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![certificate.der().clone()],
                    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
                )
                .unwrap();
            let config = Arc::new(config);
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let remote = Remote {
                address: listener.local_addr().unwrap().to_string(),
                code,
                token: token.clone(),
                down: Arc::default(),
                generation: Arc::default(),
                upgraded: Arc::default(),
                asked: Arc::default(),
                stuck: Arc::default(),
                shared: Arc::default(),
                both: Arc::default(),
                forgot: Arc::default(),
                before: Arc::default(),
                now: Arc::new(std::sync::Mutex::new(token)),
            };
            let (down, generation, asked) = (remote.down.clone(), remote.generation.clone(), remote.asked.clone());
            let (upgraded, stuck, shared) = (remote.upgraded.clone(), remote.stuck.clone(), remote.shared.clone());
            let (both, forgot, before) = (remote.both.clone(), remote.forgot.clone(), remote.before.clone());
            let token = remote.now.clone();
            std::thread::spawn(move || {
                for tcp in listener.incoming() {
                    let Ok(tcp) = tcp else { return };
                    let (config, token, down, generation, asked) =
                        (config.clone(), token.clone(), down.clone(), generation.clone(), asked.clone());
                    let upgraded = upgraded.load(std::sync::atomic::Ordering::SeqCst);
                    let stuck = stuck.clone();
                    let shared = shared.load(std::sync::atomic::Ordering::SeqCst);
                    let both = both.load(std::sync::atomic::Ordering::SeqCst);
                    let before = before.load(std::sync::atomic::Ordering::SeqCst);
                    let keeps = upgraded && !forgot.load(std::sync::atomic::Ordering::SeqCst);
                    std::thread::spawn(move || {
                        let is = (upgraded, keeps, shared, both, before);
                        Remote::serve(tcp, config, &token, (&down, &generation, &stuck), is, &asked)
                    });
                }
            });
            remote
        }

        fn serve(
            tcp: std::net::TcpStream,
            config: std::sync::Arc<rustls::ServerConfig>,
            token: &std::sync::Mutex<String>,
            (down, generation, stuck): (
                &std::sync::atomic::AtomicBool,
                &std::sync::atomic::AtomicU64,
                &std::sync::atomic::AtomicBool,
            ),
            (upgraded, keeps, shared, both, knows): (bool, bool, bool, bool, u8),
            asked: &std::sync::Mutex<Vec<String>>,
        ) {
            let born = generation.load(std::sync::atomic::Ordering::SeqCst);
            use std::io::{BufRead, Read, Write};
            use std::sync::atomic::Ordering;
            if down.load(Ordering::SeqCst) {
                return;
            }
            let tls = rustls::ServerConnection::new(config).unwrap();
            let mut stream = std::io::BufReader::new(rustls::StreamOwned::new(tls, tcp));
            let say = |stream: &mut std::io::BufReader<rustls::StreamOwned<_, _>>, line: String| {
                let s = stream.get_mut();
                s.write_all(line.as_bytes())
                    .and_then(|()| s.write_all(b"\n"))
                    .and_then(|()| s.flush())
            };
            let mut line = String::new();
            if stream.read_line(&mut line).is_err() {
                return;
            }
            let first: Value = serde_json::from_str(&line).unwrap_or_default();
            let known = |first: &Value| first["token"] == token.lock().unwrap().as_str();
            if !known(&first) {
                let _ = say(&mut stream, r#"{"error":"refused"}"#.into());
                return;
            }
            let _ = say(&mut stream, r#"{"paired":"stand-in"}"#.into());
            let low = first["low_priority"] == true;
            let identity = |pack: &str| match pack {
                "eg2q8" if upgraded => "eg2q8-2",
                "eg2q8" => "eg2q8-1",
                "eg2" => "eg2-1",
                _ => "b-1",
            };
            let previous = |pack: &str| if pack == "eg2q8" && keeps { vec!["eg2q8-1"] } else { vec![] };
            let mut as_identity = String::new();
            let vector = |pack: &str, as_identity: &str| {
                let mut v = [0; 8];
                v[["eg2q8", "b", "eg2"].iter().position(|p| *p == pack).unwrap()] = 1;
                serde_json::json!({ "identity": as_identity, "vector": v }).to_string()
            };
            let mut loaded = String::new();
            loop {
                line.clear();
                if !matches!(stream.read_line(&mut line), Ok(n) if n > 0)
                    || down.load(Ordering::SeqCst)
                    || generation.load(Ordering::SeqCst) != born
                {
                    return;
                }
                let request: Value = serde_json::from_str(&line).unwrap_or_default();
                let kind = ["hello", "load", "photo", "text", "threads", "remove"]
                    .into_iter()
                    .find(|k| request.get(k).is_some())
                    .unwrap_or("?");
                asked
                    .lock()
                    .unwrap()
                    .push(if low { format!("{kind} low") } else { kind.to_owned() });
                let answer = match kind {
                    "photo" | "threads" | "remove" if shared => {
                        let _ = say(
                            &mut stream,
                            r#"{"error":"refused: a shared search helper takes search texts only"}"#.into(),
                        );
                        return;
                    }
                    "text" if shared && !known(&first) => {
                        let _ = say(&mut stream, r#"{"error":"refused: not a household of this helper"}"#.into());
                        return;
                    }
                    "text" if shared => {
                        if request["text"].as_str().unwrap().contains("slow") {
                            std::thread::sleep(std::time::Duration::from_millis(1500));
                        }
                        let mut answer: Value = serde_json::from_str(&vector(&loaded, &as_identity)).unwrap();
                        answer["n"] = request["n"].clone();
                        answer.to_string()
                    }
                    "hello" => {
                        let pack = |id: &str| {
                            serde_json::json!({ "id": id, "name": id, "family": id, "dim": 8, "licence": "Apache-2.0",
                                "size": 1, "identity": identity(id), "previous": previous(id), "installed": true })
                        };
                        let mut hello = serde_json::json!({ "helper": "0", "pipeline": "p", "memory": 17_179_869_184_u64, "packs": [pack("eg2q8"), pack("b")] });
                        if shared {
                            hello["shared"] = true.into();
                            hello["max_characters"] = 100.into();
                            // Its container's limit: not a reason to spare it here.
                            hello["memory"] = 2_147_483_648_u64.into();
                            hello["packs"][1]["installed"] = both.into();
                        }
                        if knows > 0 {
                            let mut eg2 = pack("eg2");
                            hello["packs"] = serde_json::json!([eg2.clone()]);
                            if knows == 2 {
                                eg2["replaced_by"] = "eg2q8".into();
                                hello["packs"] = serde_json::json!([pack("eg2q8"), eg2]);
                            }
                        }
                        hello.to_string()
                    }
                    "load" => {
                        let pack = request["load"].as_str().unwrap_or_default().to_owned();
                        let asked_as = request["identity"].as_str().unwrap_or(identity(&pack)).to_owned();
                        let before = asked_as != identity(&pack);
                        if before && (shared && stuck.load(Ordering::SeqCst) || !previous(&pack).contains(&asked_as.as_str())) {
                            format!(r#"{{"error":"cannot load {asked_as}"}}"#)
                        } else {
                            loaded = pack;
                            as_identity = asked_as;
                            serde_json::json!({ "identity": as_identity, "dim": 8 }).to_string()
                        }
                    }
                    "photo" | "text" if loaded.is_empty() => {
                        if kind == "photo" {
                            let mut body = vec![0; request["bytes"].as_u64().unwrap_or(0) as usize];
                            if stream.read_exact(&mut body).is_err() {
                                return;
                            }
                        }
                        r#"{"error":"no pack is loaded"}"#.to_owned()
                    }
                    "photo" => {
                        let mut body = vec![0; request["bytes"].as_u64().unwrap_or(0) as usize];
                        if stream.read_exact(&mut body).is_err() {
                            return;
                        }
                        while low && stuck.load(Ordering::SeqCst) {
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                        vector(&loaded, &as_identity)
                    }
                    "text" => vector(&loaded, &as_identity),
                    "threads" => serde_json::json!({ "threads": request["threads"] }).to_string(),
                    "remove" => r#"{"removed":true}"#.to_owned(),
                    _ => r#"{"error":"not understood"}"#.to_owned(),
                };
                if say(&mut stream, answer).is_err() {
                    return;
                }
            }
        }

        /// The requests of `kind`, at any priority.
        fn asked(&self, kind: &str) -> usize {
            let low = format!("{kind} low");
            self.asked
                .lock()
                .unwrap()
                .iter()
                .filter(|k| **k == kind || **k == low)
                .count()
        }

        /// The requests of `kind` on connections at normal priority.
        fn asked_at_normal(&self, kind: &str) -> usize {
            self.asked.lock().unwrap().iter().filter(|k| *k == kind).count()
        }

        /// Every connection open is closed at its next request, as by a helper started again.
        fn restart(&self) {
            self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }

        fn upgrade(&self) {
            self.upgraded.store(true, std::sync::atomic::Ordering::SeqCst);
            self.restart();
        }

        /// As `config.toml` names it.
        fn named(&self, token_file: &Path) -> SearchHelperSettings {
            SearchHelperSettings {
                address: self.address.clone(),
                fingerprint: Pairing::new(&self.address, &self.code).unwrap().parts().2,
                token_file: token_file.to_path_buf(),
            }
        }

        /// Another token from now on: the one before is refused, on a connection open too.
        fn retoken(&self, token: &str) {
            *self.now.lock().unwrap() = token.to_owned();
        }

        fn set_down(&self, down: bool) {
            self.down.store(down, std::sync::atomic::Ordering::SeqCst);
        }
    }

    impl World {
        /// The administrator's password made "correct horse", for the routes that ask it again.
        fn with_password(self) -> World {
            let mut doc = (*self.lib.app.auth.accounts()).clone();
            let cost = fotela_core::accounts::PasswordCost {
                memory_kib: 64,
                passes: 1,
            };
            doc.accounts[0].password = fotela_core::accounts::hash_password("correct horse", cost).unwrap();
            self.lib.app.auth.replace(doc);
            World {
                admin: self.lib.session(1),
                ..self
            }
        }

        fn pair(&self, body: Value) -> (u16, Value) {
            self.post("/api/admin/search/helper", &body.to_string())
        }

        fn pair_with(&self, remote: &Remote) {
            let body = serde_json::json!({ "password": "correct horse", "address": remote.address, "code": remote.code });
            let (status, answer) = self.pair(body);
            assert_eq!(status, 200, "{answer}");
        }

        #[track_caller]
        fn state(&self, done: impl Fn(&Value) -> bool) -> Value {
            let began = Instant::now();
            loop {
                let (_, state) = self.get("/api/v1/libraries/family/search/state");
                if done(&state) {
                    return state;
                }
                assert!(began.elapsed() < Duration::from_secs(60), "{state}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    #[test]
    fn a_remote_helper_is_paired_with_its_code_and_answers_as_the_one_here() {
        let w = World::new().with_password();
        w.serving("eg2q8-1");
        let remote = Remote::start();
        let good = |extra: Value| {
            let mut body = serde_json::json!({ "password": "correct horse", "address": remote.address, "code": remote.code });
            body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            body
        };
        let wrong = serde_json::json!({ "password": "wrong", "address": remote.address, "code": remote.code });
        assert_eq!(w.pair(wrong).0, 403);
        let (status, answer) = w.pair(good(serde_json::json!({ "code": "fs1.nothing" })));
        assert_eq!(status, 400, "{answer}");
        assert!(!answer.to_string().contains("nothing"), "the code is not said back: {answer}");
        let gone = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .to_string();
        let (status, answer) = w.pair(good(serde_json::json!({ "address": gone })));
        assert_eq!(status, 400, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("cannot be reached"), "{answer}");
        let other_token = remote.code.replace(&remote.token, &"cd".repeat(16));
        let (status, answer) = w.pair(good(serde_json::json!({ "code": other_token })));
        assert_eq!(status, 400, "{answer}");
        assert!(answer["error"].as_str().unwrap().contains("refused the pairing"), "{answer}");
        assert_eq!(w.pair(good(serde_json::json!({ "x": 1 }))).0, 400);
        assert!(w.settings_file().is_none_or(|s| s.get("helper").is_none()), "nothing kept");

        let (status, answer) = w.pair(good(serde_json::json!({})));
        assert_eq!(status, 200, "{answer}");
        assert_eq!(
            (&answer["helper"]["where"], &answer["helper"]["address"]),
            (&Value::from("remote"), &Value::from(remote.address.as_str()))
        );
        assert!(!answer.to_string().contains(&remote.token), "never the token: {answer}");
        assert_eq!(w.settings()["helper"]["address"], remote.address.as_str());
        // Checked again with the remote helper: the same model, so every vector is kept.
        let began = Instant::now();
        while remote.asked("load") == 0 {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "not checked with the remote helper"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        // The check goes on after the load (on Linux CI, about 200 ms over two connections):
        // searches use the remote helper once it is over.
        w.until("checked with the remote helper", |m| m.get("checking").is_none());
        w.serving("eg2q8-1");
        assert_eq!(remote.asked("photo"), 0, "nothing indexed again");
        let (status, _) = w.search("");
        assert_eq!(status, 200);
        assert_eq!(remote.asked("text"), 1, "the query went to the remote helper");
        w.more_photos(1);
        w.serving_all("eg2q8-1", 2);
        assert_eq!(remote.asked("photo"), 1, "a new photo is indexed there");

        // And back to the one here.
        let (status, answer) = w.pair(serde_json::json!({ "password": "correct horse", "where": "this" }));
        assert_eq!(status, 200, "{answer}");
        assert_eq!(answer["helper"]["where"], "this");
        assert!(w.settings().get("helper").is_none());
        // The remote one is not asked any more. Beside a test there is no helper, or one with no model.
        let asked = remote.asked("hello");
        w.until("checked with the helper here", |m| m["ready"] == false);
        assert_eq!(remote.asked("hello"), asked);
    }

    fn shared_remote() -> Remote {
        let remote = Remote::start();
        remote.shared.store(true, Ordering::SeqCst);
        remote
    }

    #[test]
    fn with_a_shared_helper_and_no_worker_no_photo_is_sent_and_search_stays_on() {
        let w = World::new().with_password();
        w.serving("eg2q8-1");
        let (_, state) = w.get("/api/v1/libraries/family/search/state");
        assert_eq!(state["max_characters"], 1000, "a helper of one's own takes what it took");
        let long = |n: usize| format!("/api/v1/libraries/family/search?q={}", "%E7%8B%97".repeat(n));
        assert_eq!(w.get(&long(101)).0, 200);

        let remote = shared_remote();
        w.pair_with(&remote);
        w.until("checked with the shared helper", |m| {
            m["helper"]["shared"] == true && m.get("checking").is_none()
        });
        w.more_photos(2);
        let state = w.state(|s| s["progress"]["total"] == 3);
        // Longer than five photos refused would take to turn search off.
        std::thread::sleep(Duration::from_millis(1500));
        let (_, later) = w.get("/api/v1/libraries/family/search/state");
        for state in [state, later] {
            assert_eq!(state["ready"], true, "{state}");
            assert_eq!(
                state["progress"],
                serde_json::json!({ "done": 1, "total": 3, "passed_over": 0, "running": false }),
                "the new photos wait, none passed over"
            );
        }
        assert_eq!((remote.asked("photo"), remote.asked("threads")), (0, 0));

        // The photo with a vector is found, the others are said to wait.
        let (status, found) = w.search("");
        assert_eq!(
            (status, &found["searched"], &found["waiting"]),
            (200, &1.into(), &2.into()),
            "{found}"
        );
        // Characters, not bytes.
        assert_eq!(w.get(&long(100)).0, 200);
        let (status, refused) = w.get(&long(101));
        assert_eq!(status, 400);
        assert!(
            refused["error"].as_str().unwrap().contains("longer than 100 characters"),
            "{refused}"
        );
        assert_eq!(w.state(|_| true)["max_characters"], 100);
    }

    #[test]
    fn a_token_replaced_in_its_file_is_taken_at_the_next_search_without_a_restart() {
        let w = World::naming(shared_remote());
        let remote = w.shared.as_ref().unwrap();
        w.state(|s| s["ready"] == true && s.get("checking").is_none());
        let search = |text: &str| w.get(&format!("/api/v1/libraries/family/search?q={text}"));
        assert_eq!(search("one").0, 200);

        // Refused on the connection open, and on one made again.
        remote.retoken(&"cd".repeat(16));
        let (status, answer) = search("two");
        assert_eq!(status, 503, "{answer}");
        assert!(
            answer["error"]
                .as_str()
                .unwrap()
                .contains("does not take this server's token"),
            "{answer}"
        );
        let state = w.state(|s| s["ready"] == false && s.get("checking").is_none());
        assert!(
            state["reason"]
                .as_str()
                .unwrap()
                .contains("does not take this server's token"),
            "{state}"
        );

        // Back by itself once its file has the new one (tried again after 10 s).
        std::fs::write(w.helper.path().join("token"), "cd".repeat(16)).unwrap();
        w.state(|s| s["ready"] == true && s.get("checking").is_none());
        assert_eq!(search("three").0, 200);

        // Replaced in the file first: the search refused has it read.
        std::fs::write(w.helper.path().join("token"), "ef".repeat(16)).unwrap();
        remote.retoken(&"ef".repeat(16));
        assert_eq!(search("four").0, 503);
        w.state(|s| s["ready"] == true && s.get("checking").is_none());
        assert_eq!(search("four").0, 200);
        assert!(
            w.settings_file().is_none_or(|s| s.get("helper").is_none()),
            "the token is in its file only"
        );
    }

    #[test]
    fn a_search_that_waits_its_turn_at_a_shared_helper_is_not_cut_and_asked_again() {
        let w = World::new().with_password();
        w.serving("eg2q8-1");
        let remote = shared_remote();
        w.pair_with(&remote);
        w.until("checked with the shared helper", |m| {
            m["helper"]["shared"] == true && m.get("checking").is_none()
        });
        // The connection of the check is closed when nobody searched: this search opens the next.
        assert_eq!(w.search("").0, 200);
        let before = (remote.asked("text"), remote.asked("load"));
        let (status, answer) = w.get("/api/v1/libraries/family/search?q=a+slow+dog");
        assert_eq!(status, 200, "{answer}");
        assert_eq!(
            (remote.asked("text"), remote.asked("load")),
            (before.0 + 1, before.1),
            "asked once, on the connection it had"
        );
    }

    #[test]
    fn a_shared_helpers_models_are_not_deleted_or_downloaded_from_here() {
        let w = World::new().with_password();
        w.serving("eg2q8-1");
        let remote = shared_remote();
        w.pair_with(&remote);
        let model = w.until("checked with the shared helper", |m| {
            m["helper"]["shared"] == true && m.get("checking").is_none()
        });
        assert!(
            model["packs"].as_array().unwrap().iter().all(|p| p["removable"] == false),
            "{model}"
        );
        assert!(
            model["helper"].get("memory").is_none(),
            "its memory is not ours to judge: {model}"
        );
        for (path, body) in [("model", r#"{"model":"b"}"#), ("packs/remove", r#"{"model":"eg2q8"}"#)] {
            let (status, answer) = w.post(&format!("/api/admin/search/{path}"), body);
            assert_eq!(status, 409, "{path}: {answer}");
            assert!(
                answer["error"].as_str().unwrap().contains("shared by several households"),
                "{answer}"
            );
        }
        assert_eq!(remote.asked("remove"), 0);
        assert_eq!(w.model()["model"], "eg2q8");
    }

    #[test]
    fn the_helper_config_toml_names_is_used_once_its_token_can_be_read_and_before_a_paired_one() {
        let remote = shared_remote();
        let paired = Remote::start();
        let dir = tempfile::tempdir().unwrap();
        let folder = SearchFolder::in_cache(dir.path(), false);
        let (_, token, fingerprint) = {
            let pairing = Pairing::new(&paired.address, &paired.code).unwrap();
            let (address, token, fingerprint) = pairing.parts();
            (address.to_owned(), token.to_owned(), fingerprint)
        };
        let settings = serde_json::json!({ "helper": { "address": paired.address, "token": token, "fingerprint": fingerprint } });
        folder.replace_settings(settings.to_string().as_bytes()).unwrap();
        let token_file = dir.path().join("token");
        let desk = SearchDesk::with(folder, None, SearchHelper::unchecked_as).naming(Some(remote.named(&token_file)));
        let off = |desk: &SearchDesk| match check(desk, &|_, _| 0).0 {
            Engine::Off(off) => Some(off),
            _ => None,
        };
        assert_eq!(off(&desk), Some(Off::NoToken), "no file");
        std::fs::write(&token_file, "not a token\n").unwrap();
        assert_eq!(off(&desk), Some(Off::NoToken));
        std::fs::write(&token_file, "0".repeat(32)).unwrap();
        assert_eq!(off(&desk), Some(Off::NoHousehold), "another household's, or a removed one");
        std::fs::write(&token_file, format!("{}\n", remote.token)).unwrap();
        assert_eq!(off(&desk), None, "read again at each check");
        assert!(desk.shared());
        assert_eq!((desk.max_query(), desk.small_memory()), (100, false));
        assert_eq!(paired.asked("hello"), 0, "the one paired on the page is not used");
    }

    #[test]
    fn a_shared_helper_that_cannot_load_the_model_from_before_does_not_leave_search_empty() {
        let remote = shared_remote();
        remote.upgrade();
        let dir = tempfile::tempdir().unwrap();
        let folder = SearchFolder::in_cache(dir.path(), false);
        let token_file = dir.path().join("token");
        std::fs::write(&token_file, &remote.token).unwrap();
        // Every photo has its vector under the model from before, none under the one now.
        let vectors = |identity: &str, _: usize| if identity == "eg2q8-1" { 5 } else { 0 };
        let begun = r#"{"serving":{"pack":"eg2q8","identity":"eg2q8-1","why":"upgrade"}}"#;
        for settings in ["{}", begun] {
            folder.replace_settings(settings.as_bytes()).unwrap();
            let folder = SearchFolder::in_cache(dir.path(), false);
            let desk = SearchDesk::with(folder, None, SearchHelper::unchecked_as).naming(Some(remote.named(&token_file)));
            remote.stuck.store(true, Ordering::SeqCst);
            let (engine, record) = check(&desk, &vectors);
            assert!(matches!(engine, Engine::Off(_)), "{settings}: search would find nothing");
            assert!(matches!(record, Record::Keep), "{settings}: the switch is not forgotten");
            // Loaded the next time: answered as before the upgrade.
            remote.stuck.store(false, Ordering::SeqCst);
            let (engine, _) = check(&desk, &vectors);
            let Engine::Ready(engines) = engine else {
                panic!("{settings}: off")
            };
            assert_eq!(engines.serving.identity(), "eg2q8-1", "{settings}");
        }
    }

    #[test]
    fn search_goes_on_when_a_shared_helper_drops_the_model_from_before_and_a_worker_gives_the_photos_the_rest() {
        let w = World::by(By::WorkerBesideShared);
        w.more_photos(2);
        w.serving_all("eg2q8-1", 3);
        w.speed("paused");
        w.upgrade_helper();
        w.until("the upgrade begun", |m| m["switch"]["identity"] == "eg2q8-2");
        let remote = w.shared.as_ref().unwrap();
        remote.forgot.store(true, Ordering::SeqCst);
        remote.restart();
        w.check_again();
        let model = w.until("the model now is used", |m| m["identity"] == "eg2q8-2");
        assert_eq!(model["ready"], true, "{model}");
        w.worker().offers(offered(true));
        w.speed("low");
        w.serving_all("eg2q8-2", 3);
        w.described_once("eg2q8-2", 4);
        assert_eq!(w.search("").0, 200);
        assert!(!w.vectors("eg2q8-1"), "nothing can use them any more");
    }

    #[test]
    fn beside_a_shared_helper_the_vectors_of_a_model_that_is_gone_are_removed_where_a_worker_can_make_them_again() {
        let w = World::by(By::WorkerBesideShared);
        w.serving("eg2q8-1");
        assert_eq!(w.choose("b").0, 200);
        w.serving("b-1");
        assert_eq!(w.choose("eg2q8").0, 200);
        w.serving("eg2q8-1");
        assert!(w.vectors("b-1"), "it is still installed there");
        let remote = w.shared.as_ref().unwrap();
        remote.both.store(false, Ordering::SeqCst);
        remote.restart();
        w.check_again();
        soon("the vectors of the model that is gone are removed", || !w.vectors("b-1"));
        assert!(w.vectors("eg2q8-1"));
        w.described_once("eg2q8-1", 2);
    }

    #[test]
    fn beside_workers_a_shared_helper_is_asked_again_only_for_a_model_from_before_that_it_still_has() {
        let remote = shared_remote();
        remote.upgrade();
        let dir = tempfile::tempdir().unwrap();
        let token_file = dir.path().join("token");
        std::fs::write(&token_file, &remote.token).unwrap();
        // Every photo has its vector under a model from before, none under the one now.
        let vectors = |identity: &str, _: usize| if identity == "eg2q8-2" { 0 } else { 5 };
        let checked = |settings: &str, workers: bool| {
            let folder = SearchFolder::in_cache(dir.path(), false);
            folder.replace_settings(settings.as_bytes()).unwrap();
            let desk = SearchDesk::with(folder, None, SearchHelper::unchecked_as)
                .naming(Some(remote.named(&token_file)))
                .beside_workers(workers);
            let (engine, record) = check(&desk, &vectors);
            let found = match engine {
                Engine::Ready(engines) => Ok(engines.serving.identity().to_owned()),
                Engine::Off(off) => Err(off),
                Engine::Checking => unreachable!(),
            };
            (found, matches!(record, Record::Settle))
        };
        // It has the model and cannot load it now.
        let kept = r#"{"serving":{"pack":"eg2q8","identity":"eg2q8-1","why":"upgrade"}}"#;
        remote.stuck.store(true, Ordering::SeqCst);
        for settings in ["{}", kept] {
            assert_eq!(checked(settings, true), (Err(Off::Before), false), "{settings}");
        }
        remote.stuck.store(false, Ordering::SeqCst);
        for settings in ["{}", kept] {
            assert_eq!(checked(settings, true), (Ok("eg2q8-1".into()), false), "{settings}");
        }
        // A pipeline two releases old, and a pack that is not installed there: it never can. The
        // workers give the photos the rest, where nobody would without them.
        let forgotten = r#"{"serving":{"pack":"eg2q8","identity":"eg2q8-0"}}"#;
        let missing = r#"{"model":"eg2q8","serving":{"pack":"b","identity":"b-1"}}"#;
        for settings in [forgotten, missing] {
            assert_eq!(checked(settings, true), (Ok("eg2q8-2".into()), true), "{settings}");
            assert_eq!(checked(settings, false), (Err(Off::Before), false), "{settings}");
        }
    }

    #[test]
    fn vectors_a_shared_helper_does_not_know_are_kept_because_it_cannot_make_them_again() {
        let w = World::new().with_password();
        w.serving("eg2q8-1");
        assert_eq!(w.choose("b").0, 200);
        w.serving("b-1");
        assert_eq!(w.choose("eg2q8").0, 200);
        w.serving("eg2q8-1");
        assert!(w.vectors("b-1"));
        let remote = shared_remote();
        w.pair_with(&remote);
        w.until("checked with the shared helper", |m| {
            m["helper"]["shared"] == true && m.get("checking").is_none()
        });
        std::thread::sleep(Duration::from_millis(1000));
        assert!(w.vectors("b-1") && w.vectors("eg2q8-1"));
    }

    #[test]
    fn a_token_refused_while_photos_are_looked_at_is_not_said_to_be_paired_on_the_page() {
        // `config.toml` names a helper of this household's own.
        let w = World::naming(Remote::start());
        let remote = w.shared.as_ref().unwrap();
        w.state(|s| s["ready"] == true && s["progress"]["done"] == 1);
        remote.retoken(&"cd".repeat(16));
        remote.restart();
        w.more_photos(1);
        let state = w.state(|s| s["ready"] == false && s.get("checking").is_none());
        assert!(
            state["reason"]
                .as_str()
                .unwrap()
                .contains("does not take this server's token"),
            "{state}"
        );
        // Tried again after 10 s, not 10 minutes.
        std::fs::write(w.helper.path().join("token"), "cd".repeat(16)).unwrap();
        w.state(|s| s["ready"] == true && s["progress"]["done"] == 2);
    }

    #[test]
    fn a_remote_helper_started_again_is_reconnected_with_its_model_loaded_again() {
        let w = World::new().with_password();
        w.serving("eg2q8-1");
        let remote = Remote::start();
        w.pair_with(&remote);
        let began = Instant::now();
        while remote.asked("load") == 0 {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "not checked with the remote helper"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        // The check goes on after the load (on Linux CI, about 200 ms over two connections):
        // searches use the remote helper once it is over.
        w.until("checked with the remote helper", |m| m.get("checking").is_none());
        w.serving("eg2q8-1");
        assert_eq!(w.search("").0, 200);
        let loads = remote.asked("load");
        remote.restart();
        let (status, answer) = w.get("/api/v1/libraries/family/search?q=a+dog");
        assert_eq!(status, 200, "{answer}");
        assert!(remote.asked("load") > loads, "the model is loaded on the new connection");
        w.more_photos(1);
        let state = w.state(|s| s["progress"]["done"] == 2 && s["progress"]["running"] == false);
        assert_eq!(state["progress"]["passed_over"], 0, "{state}");
        assert_eq!(state["ready"], true, "{state}");
    }

    #[test]
    fn a_remote_helper_upgraded_while_the_server_runs_answers_under_the_old_pipeline_then_moves() {
        for by in [By::Helper, By::Worker] {
            let w = World::by(by).with_password();
            w.serving("eg2q8-1");
            let remote = Remote::start();
            w.pair_with(&remote);
            let began = Instant::now();
            while remote.asked("load") == 0 {
                assert!(
                    began.elapsed() < Duration::from_secs(30),
                    "not checked with the remote helper"
                );
                std::thread::sleep(Duration::from_millis(50));
            }
            // The check goes on after the load (on Linux CI, about 200 ms over two connections):
            // searches use the remote helper once it is over.
            w.until("checked with the remote helper", |m| m.get("checking").is_none());
            w.serving("eg2q8-1");
            assert_eq!(w.search("").0, 200);
            remote.upgrade();
            w.worker.iter().for_each(|worker| worker.offers(offered(true)));
            let (status, answer) = w.get("/api/v1/libraries/family/search?q=a+dog");
            assert_eq!(status, 200, "answered under the pipeline kept from before: {answer}");
            let model = w.until("the upgrade begun or done", |m| {
                m["switch"]["why"] == "upgrade" || m["identity"] == "eg2q8-2"
            });
            assert_eq!(
                w.settings()
                    .get("serving")
                    .map(|s| s["why"].clone())
                    .unwrap_or("upgrade".into()),
                "upgrade",
                "{model}"
            );
            w.serving("eg2q8-2");
            let (status, _) = w.search("");
            assert_eq!(status, 200);
            w.described_once("eg2q8-2", 2);
        }
    }

    #[test]
    fn a_remote_helper_that_cannot_be_reached_passes_nothing_over_and_is_tried_again() {
        let w = World::new().with_password();
        w.serving("eg2q8-1");
        let remote = Remote::start();
        w.pair_with(&remote);
        let began = Instant::now();
        while remote.asked("load") == 0 {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "not checked with the remote helper"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        // The check goes on after the load (on Linux CI, about 200 ms over two connections):
        // searches use the remote helper once it is over.
        w.until("checked with the remote helper", |m| m.get("checking").is_none());
        w.serving("eg2q8-1");
        remote.set_down(true);
        w.more_photos(2);
        let state = w.state(|s| s["ready"] == false);
        assert!(state["reason"].as_str().unwrap().contains("cannot be reached"), "{state}");
        assert_eq!(state["progress"]["passed_over"], 0, "{state}");
        let (status, answer) = w.search("");
        assert_eq!(status, 503, "{answer}");
        remote.set_down(false);
        // Tried again after 10 s at first.
        let state = w.state(|s| s["ready"] == true && s["progress"]["done"] == 3 && s["progress"]["running"] == false);
        assert_eq!(state["progress"]["passed_over"], 0, "{state}");
    }

    fn alive(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[track_caller]
    fn soon(what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(30), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_search_waits_at_most_a_second_for_the_lowest_priority_then_is_answered_at_normal_priority_and_no_photo_is_passed_over() {
        let w = World::new();
        w.serving("eg2q8-1");
        w.lib.app.search.quiet_ms.store(1500, Ordering::SeqCst);
        let helper = w.helper.path().to_owned();
        let priorities = || std::fs::read_to_string(helper.join("priority.log")).unwrap_or_default();
        let last = || priorities().lines().last().unwrap_or_default().to_owned();
        assert_eq!(last(), "eg2q8-1 low", "indexing is at the lowest priority");
        std::fs::write(helper.join("stuck"), "").unwrap();
        w.more_photos(1);
        soon("the photo is taken", || helper.join("stuck-pid").exists());
        let pid = std::fs::read_to_string(helper.join("stuck-pid")).unwrap();
        std::fs::remove_file(helper.join("stuck-pid")).unwrap();

        let began = Instant::now();
        let (status, found) = w.search("");
        let took = began.elapsed();
        assert_eq!(status, 200, "{found}");
        assert!(
            took >= super::PATIENCE && took < Duration::from_secs(5),
            "answered in {took:?}"
        );
        assert!(!alive(&pid), "the photo's helper was ended");
        assert_eq!(last(), "eg2q8-1 normal");
        // The searches after it are answered at normal priority at once, photos waiting.
        let began = Instant::now();
        let (status, _) = w.get("/api/v1/libraries/family/search?q=a+dog");
        assert_eq!((status, began.elapsed() < super::PATIENCE), (200, true));

        // Once searches are quiet, photos go on at the lowest priority, the cut one taken again;
        // cut once more, it is still not passed over.
        soon("back at the lowest priority", || last() == "eg2q8-1 low");
        soon("the photo taken again", || helper.join("stuck-pid").exists());
        let (status, found) = w.get("/api/v1/libraries/family/search?q=a+bird");
        assert_eq!(status, 200, "{found}");
        soon("back at the lowest priority again", || last() == "eg2q8-1 low");
        std::fs::remove_file(helper.join("stuck")).unwrap();
        w.serving_all("eg2q8-1", 2);
        let (_, state) = w.get("/api/v1/libraries/family/search/state");
        assert_eq!(state["progress"]["passed_over"], 0, "{state}");
    }

    #[test]
    fn a_search_finding_the_helper_resting_loads_the_model_once_at_normal_priority_and_it_stays_loaded() {
        let w = World::new();
        w.serving("eg2q8-1");
        let desk = &w.lib.app.search;
        let helper = w.helper.path().to_owned();
        let loads = || std::fs::read_to_string(helper.join("priority.log")).unwrap_or_default();
        desk.rest_ms.store(300, Ordering::SeqCst);
        soon("the helper rests", || match desk.engine() {
            Engine::Ready(engines) => !engines.serving.engine.awake(),
            _ => false,
        });
        desk.rest_ms.store(super::REST.as_millis() as u64, Ordering::SeqCst);
        // At the lowest priority the model takes longer to load than a search waits.
        std::fs::write(helper.join("slow-load"), "").unwrap();
        let before = loads();
        let began = Instant::now();
        let (status, found) = w.search("");
        let took = began.elapsed();
        assert_eq!(status, 200, "{found}");
        assert!(took < super::PATIENCE, "answered in {took:?}");
        assert_eq!(
            &loads()[before.len()..],
            "eg2q8-1 normal\n",
            "loaded once, at normal priority"
        );
        // With nothing to index, the quiet time passing does not end it, the worker looking.
        std::thread::sleep(Duration::from_millis(500));
        for _ in 0..3 {
            desk.changed();
            std::thread::sleep(Duration::from_millis(300));
        }
        let (status, _) = w.get("/api/v1/libraries/family/search?q=a+dog");
        assert_eq!(status, 200);
        assert_eq!(&loads()[before.len()..], "eg2q8-1 normal\n", "not loaded again");
    }

    #[test]
    fn a_search_whose_own_text_is_not_answered_within_a_second_is_asked_again_at_normal_priority() {
        let w = World::new();
        w.serving("eg2q8-1");
        let helper = w.helper.path().to_owned();
        std::fs::write(helper.join("stuck"), "").unwrap();
        let began = Instant::now();
        let (status, found) = w.search("");
        let took = began.elapsed();
        assert_eq!(status, 200, "{found}");
        assert!(
            took >= super::PATIENCE && took < Duration::from_secs(5),
            "answered in {took:?}"
        );
        let priorities = std::fs::read_to_string(helper.join("priority.log")).unwrap();
        assert_eq!(priorities.lines().last(), Some("eg2q8-1 normal"), "{priorities}");
    }

    #[test]
    fn a_search_ends_a_remote_helpers_photo_at_the_lowest_priority_and_is_answered_at_normal_priority() {
        let w = World::new().with_password();
        w.serving("eg2q8-1");
        let remote = Remote::start();
        w.pair_with(&remote);
        soon("checked with the remote helper", || remote.asked("load") > 0);
        w.serving("eg2q8-1");
        w.lib.app.search.quiet_ms.store(1500, Ordering::SeqCst);
        remote.stuck.store(true, Ordering::SeqCst);
        let photos = remote.asked("photo");
        w.more_photos(1);
        soon("the photo is sent", || remote.asked("photo") > photos);
        let began = Instant::now();
        let (status, found) = w.search("");
        let took = began.elapsed();
        assert_eq!(status, 200, "{found}");
        assert!(
            took >= super::PATIENCE && took < Duration::from_secs(5),
            "answered in {took:?}"
        );
        assert_eq!(
            remote.asked_at_normal("text"),
            1,
            "the text asked on a connection at normal priority: {:?}",
            remote.asked.lock().unwrap()
        );
        remote.stuck.store(false, Ordering::SeqCst);
        let state = w.state(|s| s["progress"]["done"] == 2 && s["progress"]["running"] == false);
        assert_eq!(state["progress"]["passed_over"], 0, "{state}");
    }
}
