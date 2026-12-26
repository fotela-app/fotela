//! Search vectors through the `fotela-search` helper program.
//!
//! The helper turns a photo or a search text into a vector with a model pack
//! (`crates/fotela-search`); the neural network runs in that process only.
//! Like the face helper, it is looked for only next to the executable (or in
//! the folder `FOTELA_SEARCH_DIR` names), never on `PATH`. The packs it can
//! use are installed in a models folder that fotela gives it; the list of
//! packs, with each file's SHA-256, is the helper's own.
//!
//! One helper process is kept running and answers request after request.
//! A pack is used only after it has passed [`SearchHelper::works`]: the
//! photos and texts of [`KNOWN`] give the vectors stored for its identity
//! (within [`KNOWN_COSINE`], as the matrix kernels differ between
//! processors), and each photo is nearer its own description than the other
//! photo's.

use crate::helper::{HelperCommand, HelperSession, Stopper};
use crate::remote::{Pairing, RemoteSession, Trouble};
use image::{ImageFormat, RgbImage};
use serde::Deserialize;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Names the folder holding the helper (for packagers and tests). When set
/// and not empty, it is the only place looked in.
pub const DIR_ENV: &str = "FOTELA_SEARCH_DIR";
/// For a helper that hangs, not for a slow request: loading a pack takes
/// about a second and a photo well under one, on one thread.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// An installation copies and hashes about 1.8 GB.
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(1800);
/// A download says how far it has come about every second; the helper itself gives up after 30 s
/// without a connection or 60 s without a byte, so this is only for a helper that hangs.
pub const DOWNLOAD_WAIT: Duration = Duration::from_secs(150);
/// The pixels fotela sends: the 1440-pixel preview's size.
pub const PHOTO_EDGE: u32 = crate::PREVIEW_EDGE;
/// The version of the decoding of the pixels a vector is made from, kept
/// with each vector: a later change of decoding can find the vectors an
/// older one made and make them again, deliberately.
pub const PIXELS: u8 = 1;
/// The longest side the helper takes.
pub const MAX_SIDE: u32 = 4096;
/// An answer is a vector of at most a few thousand numbers.
const MAX_ANSWER: u64 = 1 << 20;
/// The least cosine between a known vector and the one the helper gives.
pub const KNOWN_COSINE: f32 = 0.999;

/// What a shared helper says to one whose token it does not know, or no longer.
pub const NOT_A_HOUSEHOLD: &str = "refused: not a household of this helper";

/// A photo and a text that describes it, for the check.
pub struct KnownPair {
    pub file: &'static str,
    pub jpeg: &'static [u8],
    pub text: &'static str,
}

/// Public-domain photographs (`assets/faces/README.md`), each with a text
/// that describes it and not the other.
pub const KNOWN: [KnownPair; 2] = [
    KnownPair {
        file: "apollo11.jpg",
        jpeg: include_bytes!("../assets/faces/apollo11.jpg"),
        text: "three men",
    },
    KnownPair {
        file: "williams-2004.jpg",
        jpeg: include_bytes!("../assets/faces/williams-2004.jpg"),
        text: "a woman astronaut in front of a flag",
    },
];

/// The vectors the known photos and texts give, by pack identity: written
/// by the helper on the machine the pack was made on
/// (`assets/search/README.md`). A pack without an entry is not used.
const EXPECTED: &[(&str, &str)] = &[
    ("eg2q8-86e5e51a", include_str!("../assets/search/eg2q8-86e5e51a.json")),
    ("eg2-6fdcc303", include_str!("../assets/search/eg2-6fdcc303.json")),
];

#[derive(Debug, Deserialize)]
struct Expected {
    photos: Vec<Vec<f32>>,
    texts: Vec<Vec<f32>>,
}

fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// A pack the helper knows, as it says in its answer to hello.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct PackInfo {
    pub id: String,
    pub name: String,
    pub family: String,
    pub dim: usize,
    pub licence: String,
    /// The bytes of all its files.
    pub size: u64,
    pub identity: String,
    /// Its identities under the pipelines the helper keeps from before (one release), which it
    /// still loads.
    #[serde(default)]
    pub previous: Vec<String>,
    pub installed: bool,
    /// The pack that took its place, which is offered instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<String>,
    /// The names of its files; a helper before this said none.
    #[serde(default, skip_serializing)]
    pub files: Vec<String>,
}

impl PackInfo {
    /// Whether every file of the pack is among `files`, by name, as `fotela-search install` looks for them.
    pub fn made_of(&self, files: &[PathBuf]) -> bool {
        let given = |name: &String| files.iter().any(|f| f.file_name().is_some_and(|n| n == name.as_str()));
        !self.files.is_empty() && self.files.iter().all(given)
    }
}

/// What the helper says of itself and its packs.
#[derive(Debug, Clone, Deserialize)]
pub struct HelperInfo {
    /// Its version.
    #[serde(rename = "helper")]
    pub version: String,
    /// The memory of the computer it runs on (its container's when that has less), in bytes; a
    /// helper before this said none.
    #[serde(default)]
    pub memory: Option<u64>,
    /// Its processor lacks the instructions the model needs to run at full speed, as it found out
    /// itself; a helper before this said nothing.
    #[serde(default)]
    pub slow_cpu: bool,
    /// One model for several households: it takes search texts only, and nobody changes its models
    /// from here.
    #[serde(default)]
    pub shared: bool,
    /// The longest text it takes, in characters, when it says so.
    #[serde(default)]
    pub max_characters: Option<usize>,
    /// It can load a pack without its photo encoder; a helper before this refuses to be asked.
    #[serde(default)]
    pub loads_texts_only: bool,
    pub packs: Vec<PackInfo>,
}

#[derive(Debug, Deserialize)]
struct LoadAnswer {
    identity: String,
    dim: usize,
}

#[derive(Debug, Deserialize)]
struct VectorAnswer {
    identity: String,
    vector: Vec<f32>,
    /// The number of the text it answers, from a shared helper.
    #[serde(default)]
    n: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct Installed {
    installed: String,
}

/// Where the helper is, where its packs are installed, and how it is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHelper {
    program: PathBuf,
    /// Arguments before the helper's own (stand-ins in tests only).
    prefix: Vec<OsString>,
    models: PathBuf,
    low_priority: bool,
    timeout: Duration,
    /// A helper on another computer: no program is started here, and its packs are its own.
    remote: Option<Pairing>,
    /// It is asked texts only: photos get their vectors elsewhere.
    texts_only: bool,
}

/// Why the helper could not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperFailure {
    /// When it is the connection to a remote helper's fault.
    pub trouble: Option<Trouble>,
    pub message: String,
}

impl std::fmt::Display for HelperFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HelperFailure {}

impl HelperFailure {
    /// A failure that is not the connection's.
    fn of(message: String) -> HelperFailure {
        HelperFailure { trouble: None, message }
    }
}

impl From<HelperFailure> for String {
    fn from(failure: HelperFailure) -> String {
        failure.message
    }
}

impl SearchHelper {
    /// `dir/fotela-search` (+ EXE_SUFFIX), its packs in `models`, at the
    /// lowest CPU priority. Whether it exists is not checked here.
    pub fn in_folder(dir: &Path, models: &Path) -> SearchHelper {
        SearchHelper {
            program: dir.join(executable("fotela-search")),
            prefix: Vec::new(),
            models: models.to_path_buf(),
            low_priority: true,
            timeout: TIMEOUT,
            remote: None,
            texts_only: false,
        }
    }

    /// The helper `pairing` names, on another computer; `models` is this computer's, unused.
    pub fn remote(pairing: Pairing, models: &Path) -> SearchHelper {
        SearchHelper {
            remote: Some(pairing),
            ..SearchHelper::in_folder(Path::new(""), models)
        }
    }

    /// The remote helper's pairing, when it is one.
    pub fn pairing(&self) -> Option<&Pairing> {
        self.remote.as_ref()
    }

    /// Whether there is a helper to ask: a remote one, or the program here.
    pub fn is_present(&self) -> bool {
        self.remote.is_some() || self.program.is_file()
    }

    /// The same helper at normal priority (the Full speed).
    pub fn at_normal_priority(self) -> SearchHelper {
        SearchHelper {
            low_priority: false,
            ..self
        }
    }

    /// The same helper for search texts only: it leaves the photo encoder out of memory, takes no
    /// photo, and runs at normal priority, as somebody waits for each text.
    pub fn for_texts_only(self) -> SearchHelper {
        SearchHelper {
            texts_only: true,
            low_priority: false,
            ..self
        }
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn models(&self) -> &Path {
        &self.models
    }

    /// The packs the helper knows and whether each is installed.
    pub fn packs(&self) -> Result<Vec<PackInfo>, HelperFailure> {
        self.hello().map(|h| h.packs)
    }

    /// What the helper says of itself and its packs.
    pub fn hello(&self) -> Result<HelperInfo, HelperFailure> {
        let mut session = SearchSession::new(self.clone());
        session.hello().map_err(|e| session.failure(e))
    }

    /// Installs a pack from its files (offline): the helper checks each
    /// against its SHA-256. Returns the pack's id.
    pub fn install(&self, files: &[PathBuf]) -> Result<String, String> {
        if let Some(pairing) = &self.remote {
            return Err(format!(
                "the search helper runs on {}: install the pack there, with fotela-search install",
                pairing.address()
            ));
        }
        let mut args = self.prefix.clone();
        args.extend(["install".into(), "--models".into(), self.models.clone().into_os_string()]);
        args.extend(files.iter().map(|f| f.clone().into_os_string()));
        let (status, stdout, stderr) = run_for(&self.program, &args, INSTALL_TIMEOUT)?;
        if !status.success() {
            let said = String::from_utf8_lossy(&stderr);
            return Err(said.lines().last().unwrap_or("fotela-search install failed").to_owned());
        }
        let installed: Installed =
            serde_json::from_slice(&stdout).map_err(|e| format!("fotela-search install answered oddly: {e}"))?;
        Ok(installed.installed)
    }

    /// Whether it runs on another computer.
    pub fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    /// Removes pack `id`'s folder; says whether it was installed.
    pub fn remove(&self, id: &str) -> Result<bool, HelperFailure> {
        let mut session = SearchSession::new(self.clone());
        let removed = session
            .process
            .ask(line(serde_json::json!({ "remove": id })))
            .and_then(|answer| parse::<Removed>(&answer));
        removed.map(|r| r.removed).map_err(|e| session.failure(e))
    }

    /// Downloads pack `id` from its fixed addresses and installs it, on the helper's computer
    /// (design 3b): `progress` is told the bytes so far and the pack's size about every second.
    /// Returns the identity it is installed under. A session of its own: here its own process,
    /// there its own connection, which `cancel` ends.
    pub fn download(&self, id: &str, cancel: &Cancel, progress: &mut dyn FnMut(u64, u64)) -> Result<String, HelperFailure> {
        let helper = SearchHelper {
            timeout: DOWNLOAD_WAIT,
            ..self.clone()
        };
        let mut link = process_of(&helper);
        let failed = |link: &Link, message: String| HelperFailure {
            trouble: link.trouble(),
            message,
        };
        let cancelled = || HelperFailure::of("the download was cancelled".into());
        link.start().map_err(|e| failed(&link, e))?;
        if !cancel.arm(link.stopper()) {
            link.end();
            return Err(cancelled());
        }
        let mut answer = link.ask(line(serde_json::json!({ "download": id })));
        let done = loop {
            let said = match answer {
                Ok(said) => said,
                Err(_) if cancel.is_cancelled() => break Err(cancelled()),
                Err(e) => break Err(failed(&link, e)),
            };
            if let Ok(p) = serde_json::from_slice::<Progress>(&said) {
                progress(p.progress.done, p.progress.total);
                answer = link.next_answer();
                continue;
            }
            break parse::<Downloaded>(&said).map(|d| d.identity).map_err(HelperFailure::of);
        };
        cancel.arm(None);
        link.end();
        done
    }

    /// Loads pack `id` and checks it on [`KNOWN`]. The helper is kept running
    /// for the engine's first request.
    pub fn works(&self, id: &str) -> Result<SearchEngine, HelperFailure> {
        self.works_as(id, None)
    }

    /// The same under `identity`, one of the pack's [`PackInfo::previous`]; none is its own.
    pub fn works_as(&self, id: &str, identity: Option<&str>) -> Result<SearchEngine, HelperFailure> {
        let mut session = SearchSession::new(self.clone());
        match session.checked(id, identity) {
            Ok(loaded) => Ok(SearchEngine::of(loaded, session)),
            Err(e) => Err(session.failure(e)),
        }
    }

    /// Pack `id`, loaded under `identity`, which another process of this program found to work: it
    /// is not checked again. An answer under another identity is refused.
    pub fn checked_before(&self, id: &str, identity: Option<&str>) -> Result<SearchEngine, HelperFailure> {
        let mut session = SearchSession::new(self.clone());
        session.acquaint().map_err(|e| session.failure(e))?;
        let loaded = session.load(id, identity).map_err(|e| session.failure(e))?;
        Ok(SearchEngine::of(loaded, session))
    }
}

impl SearchSession {
    /// Loads pack `id` and checks it on [`KNOWN`].
    fn checked(&mut self, id: &str, identity: Option<&str>) -> Result<LoadAnswer, String> {
        let session = self;
        session.acquaint()?;
        let loaded = session.load(id, identity)?;
        let expected = EXPECTED
            .iter()
            .find(|(identity, _)| *identity == loaded.identity)
            .ok_or_else(|| format!("{} has no known vectors to be checked against", loaded.identity))?;
        let expected: Expected =
            serde_json::from_str(expected.1).map_err(|e| format!("the known vectors cannot be read: {e}"))?;
        if session.shared || session.helper.texts_only {
            let texts = session.known_texts(&loaded)?;
            check_texts(&texts, &expected)?;
        } else {
            let (photos, texts) = session.known(&loaded)?;
            check(&photos, &texts, &expected)?;
        }
        Ok(loaded)
    }
}

#[cfg(any(test, feature = "testkit"))]
impl SearchHelper {
    /// A stand-in program, for tests: `program prefix… serve --models …`.
    pub fn stand_in(program: &Path, prefix: &[&str], models: &Path) -> SearchHelper {
        SearchHelper {
            program: program.to_path_buf(),
            prefix: prefix.iter().map(OsString::from).collect(),
            ..SearchHelper::in_folder(Path::new(""), models)
        }
    }

    /// For tests: pack `id` loaded with no check, as a stand-in helper has
    /// no known vectors.
    pub fn unchecked(&self, id: &str) -> Result<SearchEngine, HelperFailure> {
        self.unchecked_as(id, None)
    }

    /// For tests: the same under `identity`.
    pub fn unchecked_as(&self, id: &str, identity: Option<&str>) -> Result<SearchEngine, HelperFailure> {
        self.checked_before(id, identity)
    }
}

/// Runs `program args`, ended if it runs longer than `timeout`; its status
/// and what it wrote.
fn run_for(program: &Path, args: &[OsString], timeout: Duration) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>), String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("fotela-search cannot be started: {e}"))?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| format!("fotela-search: {e}"))? {
            Some(status) => break status,
            None if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("fotela-search: gave up after {} s", timeout.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    Ok((status, out.join().unwrap_or_default(), err.join().unwrap_or_default()))
}

/// Whether the vectors the helper gave are the ones expected, and each photo
/// nearer its own text than the other's.
fn check(photos: &[Vec<f32>], texts: &[Vec<f32>], expected: &Expected) -> Result<(), String> {
    let given = photos.iter().chain(texts);
    let wanted = expected.photos.iter().chain(&expected.texts);
    if photos.len() != expected.photos.len() || texts.len() != expected.texts.len() {
        return Err("the known vectors are not one per photo and text".into());
    }
    for ((got, want), what) in given
        .zip(wanted)
        .zip(KNOWN.iter().map(|k| k.file).chain(KNOWN.iter().map(|k| k.text)))
    {
        as_known(got, want, what)?;
    }
    for (i, photo) in photos.iter().enumerate() {
        for (j, text) in texts.iter().enumerate() {
            if i != j && dot(photo, text) >= dot(photo, &texts[i]) {
                return Err(format!(
                    "{} is nearer {:?} than {:?}",
                    KNOWN[i].file, KNOWN[j].text, KNOWN[i].text
                ));
            }
        }
    }
    Ok(())
}

/// Whether `got` is the vector `what` should give.
fn as_known(got: &[f32], want: &[f32], what: &str) -> Result<(), String> {
    let cosine = dot(got, want);
    if got.len() != want.len() || cosine.is_nan() || cosine < KNOWN_COSINE {
        return Err(format!("{what} gives another vector than it should (cosine {cosine:.4})"));
    }
    Ok(())
}

/// [`check`] for a helper that takes texts only.
fn check_texts(texts: &[Vec<f32>], expected: &Expected) -> Result<(), String> {
    if texts.len() != KNOWN.len() || expected.texts.len() != KNOWN.len() {
        return Err("the known vectors are not one per text".into());
    }
    (texts.iter().zip(&expected.texts).zip(&KNOWN)).try_for_each(|((got, want), known)| as_known(got, want, known.text))
}

/// One vector each.
type Vectors = Vec<Vec<f32>>;

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// How requests reach the helper: a process here, or a connection to another computer.
#[derive(Debug)]
enum Link {
    Local(HelperSession),
    Remote(Box<RemoteSession>),
}

impl Link {
    fn ask(&mut self, request: Vec<u8>) -> Result<Vec<u8>, String> {
        match self {
            Link::Local(process) => process.ask(request),
            Link::Remote(remote) => remote.ask(&request),
        }
    }

    /// The next answer to the request last sent.
    fn next_answer(&mut self) -> Result<Vec<u8>, String> {
        match self {
            Link::Local(process) => process.next_answer(),
            Link::Remote(remote) => remote.next_answer(),
        }
    }

    /// Starts the helper, or connects to it.
    fn start(&mut self) -> Result<(), String> {
        match self {
            Link::Local(process) => process.start(),
            Link::Remote(remote) => remote.start(),
        }
    }

    fn stopper(&self) -> Option<Stopper> {
        match self {
            Link::Local(process) => process.stopper(),
            Link::Remote(remote) => remote.stopper(),
        }
    }

    /// Ends the helper's process, here or for this connection there.
    fn end(&mut self) {
        match self {
            Link::Local(process) => process.end(),
            Link::Remote(remote) => remote.end(),
        }
    }

    fn is_running(&self) -> bool {
        match self {
            Link::Local(process) => process.is_running(),
            Link::Remote(remote) => remote.is_running(),
        }
    }

    fn trouble(&self) -> Option<Trouble> {
        match self {
            Link::Local(_) => None,
            Link::Remote(remote) => remote.trouble(),
        }
    }
}

/// The request a session is waiting on, for [`SearchEngine::cut`] from another thread.
#[derive(Debug, Default)]
struct InFlight {
    /// What ends it, while one is in flight.
    stopper: Option<Stopper>,
    /// Whether the helper runs at the lowest priority.
    low: bool,
    /// It was ended by a cut.
    cut: bool,
    /// When a search last cut in, until a search takes the helper at normal priority.
    search_waits: Option<Instant>,
}

/// A helper kept running between requests.
#[derive(Debug)]
pub struct SearchSession {
    helper: SearchHelper,
    process: Link,
    in_flight: Arc<Mutex<InFlight>>,
    /// The last request failed because a search cut it short.
    cut: bool,
    /// Searches are answered at normal priority, one having cut in, since this was set at the
    /// lowest one: the last search then ([`SearchEngine::searches_hold`]).
    searched: Option<Instant>,
    /// The pack asked for, the identity it was loaded under, and whether that identity was asked
    /// for (one kept from before): loaded again when the process is started again.
    pack: Option<(String, String, bool)>,
    /// A remote helper, connected to again, gives the pack another identity now: it was upgraded.
    upgraded: bool,
    threads: usize,
    /// The helper said it is shared by several households: it takes no photo, no threads and no
    /// priority, and numbers its answers.
    shared: bool,
    /// It can load a pack without its photo encoder: the one beside fotela is of its own version.
    loads_texts_only: bool,
    /// The number of the last text asked of a shared helper.
    asked: u64,
}

impl SearchSession {
    pub fn new(helper: SearchHelper) -> SearchSession {
        SearchSession {
            process: process_of(&helper),
            in_flight: Arc::new(Mutex::new(InFlight {
                low: helper.low_priority,
                ..InFlight::default()
            })),
            cut: false,
            searched: None,
            pack: None,
            upgraded: false,
            threads: 1,
            shared: false,
            loads_texts_only: helper.remote.is_none(),
            helper,
            asked: 0,
        }
    }

    /// Ends the helper and starts it again at the lowest CPU priority or at
    /// the normal one, with its pack and threads, at the next request; the
    /// pack is not checked again, as the program and its files are the same.
    fn reprioritise(&mut self, low: bool) {
        if self.helper.low_priority != low {
            self.process.end();
            self.helper.low_priority = low;
            self.process = process_of(&self.helper);
            lock(&self.in_flight).low = low;
        }
    }

    fn failure(&self, message: String) -> HelperFailure {
        HelperFailure {
            trouble: if self.cut {
                Some(Trouble::Cut)
            } else {
                self.process.trouble()
            },
            message,
        }
    }

    /// Sends `request`, the helper started first, while [`SearchEngine::cut`] can end it. A request
    /// cut short fails, the helper ended, even if its answer came just then.
    fn send(&mut self, request: Vec<u8>) -> Result<Vec<u8>, String> {
        self.process.start()?;
        {
            let mut in_flight = lock(&self.in_flight);
            in_flight.stopper = self.process.stopper();
            in_flight.cut = false;
        }
        let answer = self.process.ask(request);
        let cut = {
            let mut in_flight = lock(&self.in_flight);
            in_flight.stopper = None;
            std::mem::take(&mut in_flight.cut)
        };
        if cut {
            self.process.end();
            self.cut = true;
            return Err("fotela-search: ended for a search".into());
        }
        answer
    }

    /// Sends `request`. A connection to a remote helper kept from before that turns out closed
    /// (the helper there started again, or it closed an idle connection) is made again once, with
    /// the pack and threads loaded on it first: each connection there is a helper process of its
    /// own.
    fn ask(&mut self, request: Vec<u8>) -> Result<Vec<u8>, String> {
        self.cut = false;
        let again = matches!(self.process, Link::Remote(_)) && self.process.is_running();
        let kept = again.then(|| request.clone());
        match (self.send(request), kept) {
            (Err(_), Some(request)) if !self.cut && self.process.trouble().is_some() => {
                self.ready()?;
                self.send(request)
            }
            (answered, _) => answered,
        }
    }

    fn hello(&mut self) -> Result<HelperInfo, String> {
        let info: HelperInfo = parse(&self.ask(line(serde_json::json!({ "hello": 1 })))?)?;
        self.shared = info.shared;
        self.loads_texts_only = info.loads_texts_only;
        if info.shared {
            // It has no priority of each connection's own: a search waits its turn there, and
            // cutting it short to ask again would only put it at the end of the queue.
            self.helper.low_priority = false;
            self.searched = None;
            lock(&self.in_flight).low = false;
        }
        Ok(info)
    }

    /// Learns what a remote helper is before anything else is asked of it.
    fn acquaint(&mut self) -> Result<(), String> {
        if matches!(self.process, Link::Remote(_)) {
            self.hello()?;
        }
        Ok(())
    }

    fn load(&mut self, id: &str, identity: Option<&str>) -> Result<LoadAnswer, String> {
        let mut request = serde_json::json!({ "load": id });
        if let Some(identity) = identity {
            request["identity"] = identity.into();
        }
        if self.helper.texts_only && self.loads_texts_only && !self.shared {
            request["texts_only"] = true.into();
        }
        let answer: LoadAnswer = parse(&self.ask(line(request))?)?;
        if identity.is_some_and(|i| i != answer.identity) {
            return Err(format!(
                "fotela-search loaded {} when {} was asked for",
                answer.identity,
                identity.unwrap_or_default()
            ));
        }
        self.pack = Some((id.to_owned(), answer.identity.clone(), identity.is_some()));
        Ok(answer)
    }

    /// Starts the helper again with its pack and threads when it was ended.
    fn ready(&mut self) -> Result<(), String> {
        if !self.process.is_running()
            && let Some((id, identity, asked)) = self.pack.clone()
        {
            let remote = matches!(self.process, Link::Remote(_));
            if remote {
                // A helper there may have been upgraded since: it is loaded under the identity in
                // use (one it keeps from before), and the upgrade is said.
                let now = self.hello()?.packs.into_iter().find(|p| p.id == id).map(|p| p.identity);
                self.upgraded |= now.is_some_and(|now| now != identity);
            }
            // The program here is the same: its pack's own identity, unless another was asked.
            self.load(&id, (remote || asked).then_some(identity.as_str()))?;
            if self.threads > 1 && !self.shared {
                let threads = self.threads;
                self.send(line(serde_json::json!({ "threads": threads })))?;
            }
        }
        Ok(())
    }

    fn photo(&mut self, picture: &RgbImage) -> Result<VectorAnswer, String> {
        let (width, height) = picture.dimensions();
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(format!(
                "fotela-search: a {width} x {height} picture is refused; each side must be 1 to {MAX_SIDE}"
            ));
        }
        self.ready()?;
        if self.shared {
            return Err("fotela-search: this helper is shared and takes no photos".into());
        }
        if self.helper.texts_only {
            return Err("fotela-search: this helper is asked texts only".into());
        }
        let mut request = line(serde_json::json!({ "photo": [width, height], "bytes": picture.as_raw().len() }));
        request.extend_from_slice(picture.as_raw());
        parse(&self.ask(request)?)
    }

    fn text(&mut self, text: &str) -> Result<VectorAnswer, String> {
        self.ready()?;
        if !self.shared {
            return parse(&self.ask(line(serde_json::json!({ "text": text })))?);
        }
        // Its answers carry their request's number: one that is not this text's is somebody's
        // else or an earlier search's, and the ones after it cannot be trusted either.
        self.asked += 1;
        let n = self.asked;
        let answer = match self.ask(line(serde_json::json!({ "text": text, "n": n }))) {
            Ok(answer) => parse::<VectorAnswer>(&answer),
            Err(why) => {
                if why.contains(NOT_A_HOUSEHOLD) {
                    // Its token was taken back while the connection was open: connecting again says
                    // so as any refused pairing does ([`Trouble::NotPaired`]).
                    self.process.end();
                    self.ready()?;
                }
                return Err(why);
            }
        };
        match answer {
            Ok(answer) if answer.n == Some(n) => Ok(answer),
            _ => {
                self.process.end();
                Err("fotela-search: the shared helper answered another search than the one asked".into())
            }
        }
    }

    fn threads(&mut self, threads: usize) -> Result<(), String> {
        // Kept first: a helper that does not take them now (ended, or cut) is started again with them.
        self.threads = threads;
        if self.process.is_running() && !self.shared {
            self.ask(line(serde_json::json!({ "threads": threads })))?;
        }
        Ok(())
    }

    /// The known photos' and texts' vectors under `loaded`.
    fn known(&mut self, loaded: &LoadAnswer) -> Result<(Vectors, Vectors), String> {
        let mut photos = Vec::new();
        let mut texts = Vec::new();
        for known in &KNOWN {
            let picture = image::load_from_memory_with_format(known.jpeg, ImageFormat::Jpeg)
                .map_err(|e| format!("{}: {e}", known.file))?
                .into_rgb8();
            photos.push(vector(self.photo(&picture)?, &loaded.identity, loaded.dim)?);
            texts.push(vector(self.text(known.text)?, &loaded.identity, loaded.dim)?);
        }
        Ok((photos, texts))
    }

    /// The known texts' vectors under `loaded`.
    fn known_texts(&mut self, loaded: &LoadAnswer) -> Result<Vectors, String> {
        (KNOWN.iter())
            .map(|known| vector(self.text(known.text)?, &loaded.identity, loaded.dim))
            .collect()
    }
}

#[derive(Deserialize)]
struct Removed {
    removed: bool,
}

#[derive(Deserialize)]
struct Progress {
    progress: Done,
}

#[derive(Deserialize)]
struct Done {
    done: u64,
    total: u64,
}

#[derive(Deserialize)]
struct Downloaded {
    #[allow(dead_code, reason = "its presence is the answer; the identity is read from the pack")]
    downloaded: String,
    identity: String,
}

/// Ends a download from another thread: the helper's process for it is ended (here) or its
/// connection closed (there), and its staging folder is removed at the next download.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<Mutex<Cancelling>>);

#[derive(Debug, Default)]
struct Cancelling {
    stopper: Option<Stopper>,
    cancelled: bool,
}

impl Cancel {
    pub fn cancel(&self) {
        let mut now = lock(&self.0);
        now.cancelled = true;
        if let Some(stopper) = &now.stopper {
            stopper.stop();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        lock(&self.0).cancelled
    }

    /// What ends the download now; `false` when it was cancelled already.
    fn arm(&self, stopper: Option<Stopper>) -> bool {
        let mut now = lock(&self.0);
        now.stopper = stopper;
        !now.cancelled
    }
}

fn process_of(helper: &SearchHelper) -> Link {
    if let Some(pairing) = &helper.remote {
        return Link::Remote(Box::new(RemoteSession::new(
            pairing.clone(),
            helper.low_priority,
            helper.timeout,
            MAX_ANSWER,
        )));
    }
    let mut args = helper.prefix.clone();
    args.extend(["serve".into(), "--models".into(), helper.models.clone().into_os_string()]);
    if helper.low_priority {
        args.push("--low-priority".into());
    }
    Link::Local(HelperSession::new(HelperCommand {
        name: "fotela-search",
        program: helper.program.clone(),
        args,
        timeout: helper.timeout,
        max_answer: MAX_ANSWER,
        idle: helper.low_priority,
    }))
}

fn line(request: serde_json::Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&request).expect("a request serialises");
    bytes.push(b'\n');
    bytes
}

fn parse<T: for<'a> Deserialize<'a>>(answer: &[u8]) -> Result<T, String> {
    serde_json::from_slice(answer).map_err(|e| format!("fotela-search answered something it should not: {e}"))
}

/// The answer's vector, when it is under `identity`, of length `dim` and of
/// unit length.
fn vector(answer: VectorAnswer, identity: &str, dim: usize) -> Result<Vec<f32>, String> {
    if answer.identity != identity {
        return Err(format!(
            "fotela-search answered under {}, not {identity}: its pack changed",
            answer.identity
        ));
    }
    if !is_vector(&answer.vector, dim) {
        return Err("fotela-search gave a vector of another length, or not of unit length".into());
    }
    Ok(answer.vector)
}

/// Whether `vector` has `dim` numbers, all finite, and is of unit length.
pub(crate) fn is_vector(vector: &[f32], dim: usize) -> bool {
    let length = vector.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>().sqrt();
    vector.len() == dim && vector.iter().all(|v| v.is_finite()) && (length - 1.0).abs() <= 1e-3
}

/// A helper whose pack passed its check, kept running for the next request.
/// Shared between threads, it answers one at a time.
#[derive(Debug)]
pub struct SearchEngine {
    identity: String,
    dim: usize,
    /// The session's, reached without it.
    in_flight: Arc<Mutex<InFlight>>,
    session: Mutex<SearchSession>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SearchEngine {
    fn of(loaded: LoadAnswer, session: SearchSession) -> SearchEngine {
        SearchEngine {
            identity: loaded.identity,
            dim: loaded.dim,
            in_flight: Arc::clone(&session.in_flight),
            session: Mutex::new(session),
        }
    }

    /// The pack's identity: every vector it gives is of this space.
    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    /// Whether its helper takes no photos: it is shared by several households, or asked texts only.
    pub fn texts_only(&self) -> bool {
        let session = self.session();
        session.shared || session.helper.texts_only
    }

    pub fn helper(&self) -> SearchHelper {
        self.session().helper.clone()
    }

    /// The vector of a photo, upright, at most [`MAX_SIDE`] a side.
    /// A failure says whether the connection to a remote helper was at fault.
    pub fn photo(&self, picture: &RgbImage) -> Result<Vec<f32>, HelperFailure> {
        let mut session = self.session();
        let answer = session.photo(picture).map_err(|why| session.failure(why))?;
        vector(answer, &self.identity, self.dim).map_err(HelperFailure::of)
    }

    /// The vector of a search text.
    pub fn text(&self, text: &str) -> Result<Vec<f32>, HelperFailure> {
        let mut session = self.session();
        // A search cut in while this one waited for the session (it may be this one), or the
        // helper rests and would load the model at the lowest priority (a second or more even on
        // an idle computer): searches are answered at normal priority from now on.
        let waited = lock(&self.in_flight).search_waits.take().is_some();
        if (waited || !session.process.is_running()) && session.helper.low_priority {
            session.reprioritise(false);
            session.searched = Some(Instant::now());
        }
        if session.searched.is_some() {
            session.searched = Some(Instant::now());
        }
        let answer = session.text(text).map_err(|why| session.failure(why))?;
        vector(answer, &self.identity, self.dim).map_err(HelperFailure::of)
    }

    /// The threads of the matrix products, from the next request on.
    pub fn set_threads(&self, threads: usize) -> Result<(), String> {
        self.session().threads(threads.max(1))
    }

    /// Runs the helper at the lowest CPU priority (`true`) or at the normal
    /// one, from the next request on: a change ends the helper, which the
    /// next request starts again with the same pack and threads. Searches
    /// answered at normal priority after a cut are so no more.
    pub fn set_low_priority(&self, low: bool) {
        let mut session = self.session();
        session.searched = None;
        if !session.shared {
            session.reprioritise(low);
        }
    }

    /// For a search that waited too long, when the helper runs at the lowest priority: ends the
    /// request in flight, if any, which fails with [`Trouble::Cut`], the helper ended; and the next
    /// search text is asked at normal priority, as are those after it until a quiet time passes
    /// with none ([`SearchEngine::searches_hold`]). Called from another thread than the one
    /// waiting, without the session. Whether a request was ended.
    pub fn cut(&self) -> bool {
        let mut in_flight = lock(&self.in_flight);
        if !in_flight.low {
            return false;
        }
        in_flight.search_waits = Some(Instant::now());
        let Some(stopper) = &in_flight.stopper else {
            return false;
        };
        stopper.stop();
        in_flight.cut = true;
        true
    }

    /// While a search waits after a cut, or searches are answered at normal priority, how much of
    /// `quiet` is left since: photos wait. Once it has passed with no search, the helper goes back
    /// to the lowest priority.
    pub fn searches_hold(&self, quiet: Duration) -> Option<Duration> {
        let waits = lock(&self.in_flight).search_waits;
        let mut session = self.session();
        let since = waits.into_iter().chain(session.searched).max()?;
        let left = quiet.checked_sub(since.elapsed()).filter(|d| !d.is_zero());
        if left.is_none() {
            lock(&self.in_flight).search_waits = None;
            if session.searched.take().is_some() {
                session.reprioritise(true);
            }
        }
        left
    }

    /// Ends the helper while there is nothing to ask it, to give its memory
    /// back; the next request starts it again with the same pack.
    pub fn rest(&self) {
        self.session().process.end();
    }

    /// Whether a remote helper, connected to again, was found upgraded since the last time this
    /// was asked: it still answers under this engine's identity, a pipeline it keeps from before.
    pub fn upgraded(&self) -> bool {
        std::mem::take(&mut self.session().upgraded)
    }

    /// Whether the helper is running.
    pub fn awake(&self) -> bool {
        self.session().process.is_running()
    }

    fn session(&self) -> MutexGuard<'_, SearchSession> {
        // A panic while the session was held leaves nothing half done that
        // matters: at worst its helper is ended and started again.
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The helper in the folder `set` (the value of `FOTELA_SEARCH_DIR`) names,
/// or else beside `exe`, with its packs in `models`.
pub fn helper_in(set: Option<&OsStr>, exe: Option<&Path>, models: &Path) -> Option<SearchHelper> {
    crate::raw::helper_folder(set, exe).map(|dir| SearchHelper::in_folder(&dir, models))
}

/// The helper this program uses, with its packs in `models`: in
/// `FOTELA_SEARCH_DIR`, or else beside the running program after symbolic
/// links.
pub fn this_helper(models: &Path) -> Option<SearchHelper> {
    helper_in(std::env::var_os(DIR_ENV).as_deref(), crate::running_exe().as_deref(), models)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(n: usize, at: usize) -> Vec<f32> {
        let mut v = vec![0.0; n];
        v[at] = 1.0;
        v
    }

    /// Writes `assets/search/<identity>.json` from the helper in
    /// `FOTELA_SEARCH_DIR` and the pack `FOTELA_SEARCH_PACK` installed in
    /// `FOTELA_SEARCH_MODELS`.
    #[test]
    #[ignore = "writes the known vectors of a pack; run by hand on the machine the pack was made on"]
    fn write_the_known_vectors() {
        let var = |name: &str| std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set"));
        let helper = SearchHelper::in_folder(Path::new(&var(DIR_ENV)), Path::new(&var("FOTELA_SEARCH_MODELS")));
        let mut session = SearchSession::new(helper);
        let loaded = session.load(var("FOTELA_SEARCH_PACK").to_str().unwrap(), None).unwrap();
        let (photos, texts) = session.known(&loaded).unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("assets/search/{}.json", loaded.identity));
        let json = serde_json::json!({ "photos": photos, "texts": texts });
        std::fs::write(&path, format!("{json}\n")).unwrap();
        eprintln!("written: {}", path.display());
    }

    /// `FOTELA_TEST_SEARCH=works` says the helper beside the test programs
    /// (or in `FOTELA_SEARCH_DIR`) and every pack installed in
    /// `FOTELA_SEARCH_MODELS`, one at least, must pass; without it a missing
    /// one prints NOT TESTED.
    #[test]
    fn the_helper_that_comes_with_fotela_passes_its_check_when_said_to() {
        let promised = std::env::var("FOTELA_TEST_SEARCH").is_ok_and(|v| v == "works");
        let found = std::env::var_os("FOTELA_SEARCH_MODELS")
            .ok_or_else(|| "FOTELA_SEARCH_MODELS is not set".to_owned())
            .and_then(|models| {
                helper_in(
                    std::env::var_os(DIR_ENV).as_deref(),
                    std::env::current_exe().ok().as_deref(),
                    Path::new(&models),
                )
                .ok_or_else(|| "no folder to look in".to_owned())
            })
            .and_then(|helper| {
                let installed: Vec<PackInfo> = (helper.packs().map_err(String::from)?.into_iter())
                    .filter(|p| p.installed)
                    .collect();
                match installed.is_empty() {
                    true => Err("no pack is installed".to_owned()),
                    false => Ok((helper, installed)),
                }
            });
        match found {
            Ok((helper, installed)) => {
                for pack in installed {
                    let engine = helper.works(&pack.id).unwrap();
                    assert_eq!(engine.identity(), pack.identity);
                    // Every pipeline the helper keeps from before gives its own known vectors.
                    for identity in &pack.previous {
                        let kept = helper.works_as(&pack.id, Some(identity)).unwrap();
                        assert_eq!(kept.identity(), identity);
                    }
                    eprintln!(
                        "fotela-search: checked {} under {} pipeline(s) kept from before",
                        pack.id,
                        pack.previous.len()
                    );
                    let a = engine.text("three men").unwrap();
                    // Without its photo encoder it passes on the texts, which get the same vectors.
                    let texts = helper.clone().for_texts_only().works(&pack.id).unwrap();
                    assert!(dot(&a, &texts.text("three men").unwrap()) > 0.9999);
                    assert!(texts.photo(&RgbImage::new(2, 1)).is_err());
                    texts.rest();
                    engine.rest();
                    // Started again with its pack.
                    let b = engine.text("three men").unwrap();
                    assert!(dot(&a, &b) > 0.9999);
                }
            }
            Err(why) => {
                assert!(!promised, "FOTELA_TEST_SEARCH says the helper works: {why}");
                eprintln!("fotela-search: NOT TESTED ({why})");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_helper_is_given_its_pack_again_when_it_is_started_again() {
        // Answers only when its arguments and requests are as fotela-search
        // expects them: the pack first, then a photo of 2 x 1 pixels.
        let script = r#"[ "$*" = "serve --models /m --low-priority" ] || exit 3
            IFS= read -r request
            [ "$request" = '{"load":"eg2"}' ] || exit 4
            echo '{"identity":"eg2-00000000","dim":2}'
            IFS= read -r request
            [ "$request" = '{"bytes":6,"photo":[2,1]}' ] || exit 5
            [ "$(head -c 6 | od -An -tu1 | tr -d ' \n')" = "123456" ] || exit 6
            echo '{"identity":"eg2-00000000","vector":[0.6,0.8]}'
            cat >/dev/null"#;
        let helper = SearchHelper::stand_in(Path::new("/bin/sh"), &["-c", script, "fotela-search"], Path::new("/m"));
        let mut session = SearchSession::new(helper);
        session.load("eg2", None).unwrap();
        session.process.end();
        let engine = SearchEngine::of(
            LoadAnswer {
                identity: "eg2-00000000".into(),
                dim: 2,
            },
            session,
        );
        let picture = RgbImage::from_raw(2, 1, vec![1, 2, 3, 4, 5, 6]).unwrap();
        assert_eq!(engine.photo(&picture).unwrap(), vec![0.6, 0.8]);
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_asked_texts_only_leaves_the_photo_encoder_out_when_it_can_and_is_sent_no_photo() {
        let answers = |asked: &str| {
            let script = format!(
                r#"[ "$*" = "serve --models /m" ] || exit 3
                IFS= read -r request
                [ "$request" = '{asked}' ] || exit 4
                echo '{{"identity":"eg2-00000000","dim":2}}'
                cat >/dev/null"#
            );
            let helper = SearchHelper::stand_in(Path::new("/bin/sh"), &["-c", &script, "fotela-search"], Path::new("/m"));
            SearchSession::new(helper.for_texts_only())
        };
        let mut session = answers(r#"{"load":"eg2","texts_only":true}"#);
        let loaded = session.load("eg2", None).unwrap();
        let engine = SearchEngine::of(loaded, session);
        assert!(engine.texts_only());
        let refused = engine.photo(&RgbImage::new(2, 1)).unwrap_err();
        assert!(refused.message.contains("texts only"), "{refused}");

        // One on another computer from before this: it would refuse the word.
        let mut session = answers(r#"{"load":"eg2"}"#);
        session.loads_texts_only = false;
        session.load("eg2", None).unwrap();
    }

    #[test]
    fn a_pack_passes_with_the_known_vectors_and_each_photo_nearest_its_own_text() {
        let expected = Expected {
            photos: vec![unit(4, 0), unit(4, 1)],
            texts: vec![unit(4, 0), unit(4, 1)],
        };
        assert!(check(&expected.photos, &expected.texts, &expected).is_ok());
        // Another vector for the first text.
        let texts = vec![unit(4, 2), unit(4, 1)];
        assert!(check(&expected.photos, &texts, &expected).unwrap_err().contains("three men"));
        // The right vectors but the texts swapped.
        let swapped = Expected {
            photos: expected.photos.clone(),
            texts: vec![unit(4, 1), unit(4, 0)],
        };
        assert!(
            check(&expected.photos, &swapped.texts, &swapped)
                .unwrap_err()
                .contains("nearer")
        );
    }

    #[test]
    fn every_file_of_known_vectors_is_listed() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/search");
        for entry in std::fs::read_dir(&dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if let Some(identity) = name.strip_suffix(".json") {
                assert!(EXPECTED.iter().any(|(i, _)| *i == identity), "{name} is not in EXPECTED");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_install_that_takes_too_long_is_ended() {
        let args: Vec<OsString> = vec!["-c".into(), "sleep 5".into()];
        let started = std::time::Instant::now();
        let ended = run_for(Path::new("/bin/sh"), &args, Duration::from_millis(300));
        assert!(ended.unwrap_err().contains("gave up"));
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn the_known_vectors_of_every_pack_listed_can_be_read() {
        for (identity, json) in EXPECTED {
            let expected: Expected = serde_json::from_str(json).unwrap();
            assert_eq!(
                (expected.photos.len(), expected.texts.len()),
                (KNOWN.len(), KNOWN.len()),
                "{identity}"
            );
            assert!(check(&expected.photos, &expected.texts, &expected).is_ok(), "{identity}");
        }
    }

    #[test]
    fn an_answer_under_another_identity_or_not_of_unit_length_is_refused() {
        let answer = |identity: &str, vector: Vec<f32>| VectorAnswer {
            identity: identity.into(),
            vector,
            n: None,
        };
        assert!(vector(answer("eg2-00000000", unit(4, 0)), "eg2-00000000", 4).is_ok());
        assert!(vector(answer("eg2-11111111", unit(4, 0)), "eg2-00000000", 4).is_err());
        assert!(vector(answer("eg2-00000000", unit(3, 0)), "eg2-00000000", 4).is_err());
        assert!(
            vector(
                answer("eg2-00000000", vec![0.5; 4].into_iter().map(|x| x * 1.5).collect()),
                "eg2-00000000",
                4
            )
            .is_err()
        );
    }
}
