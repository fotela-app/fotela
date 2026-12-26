//! `fotela-search serve --listen <address> --shared`: one model for the fotelas of several
//! households on a server (OpenSpec `derived-workers`, decision 12). Plain `--listen` runs a
//! process, and so a copy of the model, for each connection; this one runs a single process
//! (`texts.rs`) for all of them.
//!
//! It takes search texts only. A photo would hold up everybody's searches, and a process several
//! households use at once must not see photos; what changes the model for everybody (`remove`,
//! `download`, `threads`) is refused too.
//!
//! **Nothing is mixed up between households.** One thread ([`Desk::run`]) owns the model process:
//! it writes one request, reads one answer and checks the answer's number before it takes the next.
//! The answer goes down a channel made for that request alone, so one nobody waits for any more is
//! lost, never passed on. A process that answered late, or with another number, is ended: its next
//! line can no longer be trusted to be the next request's.
//!
//! Texts are in no log, no file and no error message. They may stay in the process's memory until it
//! ends (its tokenizer keeps words it has seen).

use crate::households::{self, Id};
use crate::listen::{Ended, Identity, MAX_ANSWER, Tls, WATCH, answer, begin, closed, read_line, served};
use crate::{MAX_REQUEST_LINE, hello, pack, texts};
use rustls::ServerConfig;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::{BufReader, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The longest search text, in characters (the user, 2026-12-23): the time grows with the length,
/// and a long text holds up every household.
pub const MAX_CHARACTERS: usize = 100;
/// Connections in all, and of one household: a server uses one or two, a model switch two more.
const CONNECTIONS: usize = 256;
const OF_A_HOUSEHOLD: usize = 8;
/// Connections whose token has not come yet, of one address: enough for many households behind one
/// (a container network's proxy) that connect again at the same moment, and never every place.
const UNKNOWN: usize = 32;
/// The same of every address together. One more ends the one that has waited longest: a household
/// says its token within milliseconds, one that only takes places up does not.
const UNKNOWN_IN_ALL: usize = 128;
/// Models in memory at once: the one now, and one from before that a household still needs.
const MODELS: usize = 2;

/// How long the front waits, and when it lets a model go; shorter in tests.
#[derive(Clone, Copy)]
struct Patience {
    /// A text takes 0.1 to 0.3 s; this is for a model process that hangs.
    text: Duration,
    load: Duration,
    /// A model from before is let go after this long without a text.
    idle: Duration,
}

const PATIENCE: Patience = Patience {
    text: Duration::from_secs(30),
    load: Duration::from_secs(120),
    idle: Duration::from_secs(600),
};

const FAILED: &str = "fotela-search failed on this request";
const REFUSED: &str = "refused: not a household of this helper";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a connection asks of the model.
enum Ask {
    Load,
    Text(String),
}

struct Job {
    household: Id,
    /// The pack and the identity it is asked under.
    model: (String, String),
    ask: Ask,
    /// This request's alone: whatever is sent here can reach nobody else.
    reply: Sender<Result<Value, String>>,
    /// Its connection was closed: not worth asking the model.
    gone: Arc<AtomicBool>,
}

#[derive(Default)]
struct Waiting {
    jobs: VecDeque<Job>,
    /// When each household last had its turn.
    served: HashMap<Id, u64>,
    turns: u64,
}

impl Waiting {
    /// The next job: of the household whose last turn is the longest ago, the first it asked. So one
    /// that asks without pause costs another at most the text in the model now.
    fn next(&mut self) -> Option<Job> {
        let last = |job: &Job| self.served.get(&job.household).copied().unwrap_or(0);
        let at = (0..self.jobs.len()).min_by_key(|i| last(&self.jobs[*i]))?;
        let job = self.jobs.remove(at)?;
        self.turns += 1;
        self.served.insert(job.household, self.turns);
        Some(job)
    }
}

#[derive(Default)]
struct Queue {
    waiting: Mutex<Waiting>,
    wake: Condvar,
}

impl Queue {
    fn put(&self, job: Job) {
        lock(&self.waiting).jobs.push_back(job);
        self.wake.notify_one();
    }

    fn take(&self, at_most: Duration) -> Option<Job> {
        let waiting = lock(&self.waiting);
        let (mut waiting, _) = self
            .wake
            .wait_timeout_while(waiting, at_most, |w| w.jobs.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        waiting.next()
    }
}

/// Why the model process cannot be used any more; it is ended.
#[derive(Debug, PartialEq)]
enum Broken {
    /// It ended, or answered something that is not this request's answer.
    Ended,
    /// It did not answer in time.
    Late,
}

/// The model process.
struct Model {
    // Ended when dropped, whatever it was doing.
    _process: Ended,
    to: ChildStdin,
    answers: Receiver<Result<Vec<u8>, String>>,
    asked: u64,
    /// The identities loaded, and when each was last used.
    loaded: Vec<(String, Instant)>,
}

impl Model {
    fn start(helper: &Path, models: &Path) -> Result<Model, String> {
        let child = Command::new(helper)
            .args(["serve", "--texts", "--models"])
            .arg(models)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("the model process cannot be started: {e}"))?;
        let mut process = Ended(child);
        let (Some(to), Some(from)) = (process.0.stdin.take(), process.0.stdout.take()) else {
            return Err("the model process's pipes are missing".into());
        };
        // Read by a thread of its own, so that one that hangs can be given up.
        let (lines, answers) = channel();
        std::thread::spawn(move || {
            let mut from = BufReader::new(from);
            loop {
                let line = read_line(&mut from, MAX_ANSWER);
                let last = line.is_err();
                if lines.send(line).is_err() || last {
                    return;
                }
            }
        });
        Ok(Model {
            _process: process,
            to,
            answers,
            asked: 0,
            loaded: Vec::new(),
        })
    }

    /// One request and its own answer. After an `Err` the process must not be asked again.
    fn ask(&mut self, mut request: Value, within: Duration) -> Result<Value, Broken> {
        self.asked += 1;
        request["n"] = self.asked.into();
        let mut line = request.to_string();
        line.push('\n');
        self.to
            .write_all(line.as_bytes())
            .and_then(|()| self.to.flush())
            .map_err(|_| Broken::Ended)?;
        let line = match self.answers.recv_timeout(within) {
            Ok(Ok(line)) => line,
            Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => return Err(Broken::Ended),
            Err(RecvTimeoutError::Timeout) => return Err(Broken::Late),
        };
        let mut answer: Value = serde_json::from_slice(&line).map_err(|_| Broken::Ended)?;
        if answer["n"].as_u64() != Some(self.asked) {
            eprintln!("fotela-search: the model process answered another request than the one asked; it is started again");
            return Err(Broken::Ended);
        }
        if let Some(object) = answer.as_object_mut() {
            object.remove("n");
        }
        Ok(answer)
    }
}

/// The thread that owns the model process.
struct Desk {
    models: PathBuf,
    helper: PathBuf,
    queue: Arc<Queue>,
    patience: Patience,
    /// The pack and identity kept loaded.
    main: (String, String),
    model: Option<Model>,
}

impl Desk {
    fn run(mut self) {
        loop {
            // Loaded before anyone asks, and again at once when a text ended it: the next search does
            // not wait for it.
            if self.model.is_none()
                && let Err(why) = self.warm()
            {
                eprintln!("fotela-search: {why}; it is tried again when a household asks");
            }
            if let Some(job) = self.queue.take(self.patience.idle.min(Duration::from_secs(60))) {
                self.turn(job);
            }
            self.let_go();
        }
    }

    fn turn(&mut self, job: Job) {
        if job.gone.load(Ordering::SeqCst) {
            return;
        }
        // Removed while it waited.
        let answer = if households::known(&self.models, &job.household) {
            self.answer(&job)
        } else {
            Err(REFUSED.into())
        };
        // Nobody may be waiting any more: then the answer is lost here.
        let _ = job.reply.send(answer);
    }

    /// Asked again once when the process ended on it; one it ends on twice is refused.
    fn answer(&mut self, job: &Job) -> Result<Value, String> {
        for _ in 0..2 {
            let answered = self.ready(&job.model).and_then(|dim| match &job.ask {
                Ask::Load => Ok(json!({ "identity": job.model.1, "dim": dim })),
                Ask::Text(text) => {
                    let request = json!({ "text": text, "identity": job.model.1 });
                    let within = self.patience.text;
                    self.ask(request, within)
                }
            });
            match answered {
                Ok(answer) => {
                    return match answer["error"].as_str() {
                        Some(why) => Err(why.to_owned()),
                        None => Ok(answer),
                    };
                }
                Err(Stopped::Refused(why)) => return Err(why),
                Err(Stopped::Broken(Broken::Ended)) => eprintln!("fotela-search: the model process ended; it is started again"),
                Err(Stopped::Broken(Broken::Late)) => {
                    eprintln!("fotela-search: the model process did not answer; it is started again");
                    return Err(FAILED.into());
                }
            }
        }
        Err(FAILED.into())
    }

    fn ask(&mut self, request: Value, within: Duration) -> Result<Value, Stopped> {
        let Some(model) = self.model.as_mut() else {
            return Err(Stopped::Broken(Broken::Ended));
        };
        model.ask(request, within).map_err(|broken| {
            self.model = None;
            Stopped::Broken(broken)
        })
    }

    fn warm(&mut self) -> Result<(), String> {
        match self.ready(&self.main.clone()) {
            Ok(_) => Ok(()),
            Err(Stopped::Refused(why)) => Err(why),
            Err(Stopped::Broken(_)) => Err("the model could not be loaded".into()),
        }
    }

    /// The process runs with `wanted` loaded, the main model too; gives `wanted`'s length.
    fn ready(&mut self, wanted: &(String, String)) -> Result<usize, Stopped> {
        if self.model.is_none() {
            self.model = Some(Model::start(&self.helper, &self.models).map_err(Stopped::Refused)?);
        }
        let main = self.main.clone();
        if *wanted != main {
            // The main one first, so that there is always room for it. A main one that cannot be
            // loaded (not installed) does not keep another from being asked for.
            match self.load(&main) {
                Ok(_) | Err(Stopped::Refused(_)) => {}
                Err(broken) => return Err(broken),
            }
        }
        self.load(wanted)
    }

    fn load(&mut self, (pack, identity): &(String, String)) -> Result<usize, Stopped> {
        let dim = pack::Known::find(pack).map_err(Stopped::Refused)?.dim;
        if let Some(model) = self.model.as_mut() {
            if let Some((_, used)) = model.loaded.iter_mut().find(|(i, _)| i == identity) {
                *used = Instant::now();
                return Ok(dim);
            }
            let others = model.loaded.iter().filter(|(i, _)| *i != self.main.1).count();
            if *identity != self.main.1 && others >= MODELS - 1 {
                return Err(Stopped::Refused(
                    "busy: other households still use another model from before".into(),
                ));
            }
        }
        let within = self.patience.load;
        let answer = self.ask(json!({ "load": pack, "identity": identity }), within)?;
        if let Some(why) = answer["error"].as_str() {
            return Err(Stopped::Refused(why.to_owned()));
        }
        if let Some(model) = self.model.as_mut() {
            model.loaded.push((identity.clone(), Instant::now()));
        }
        Ok(dim)
    }

    /// Lets a model from before go once no household used it for a while.
    fn let_go(&mut self) {
        let Some(model) = &self.model else { return };
        let idle: Vec<String> = (model.loaded.iter())
            .filter(|(identity, used)| *identity != self.main.1 && used.elapsed() >= self.patience.idle)
            .map(|(identity, _)| identity.clone())
            .collect();
        for identity in idle {
            let within = self.patience.text;
            if self.ask(json!({ "drop": identity }), within).is_err() {
                return;
            }
            if let Some(model) = self.model.as_mut() {
                model.loaded.retain(|(i, _)| *i != identity);
            }
        }
    }
}

enum Stopped {
    Broken(Broken),
    /// Said to the one who asked: never with a text.
    Refused(String),
}

/// The connections open: how many in all, of each household, and with no token yet of each address.
#[derive(Default)]
struct Open {
    all: usize,
    households: HashMap<Id, usize>,
    unknown: VecDeque<Unknown>,
    last: u64,
}

/// A connection whose token has not come yet.
struct Unknown {
    number: u64,
    peer: IpAddr,
    /// Its connection, to end it.
    tcp: TcpStream,
}

impl Open {
    /// A place for a connection of `peer` with no token yet, and its number.
    fn admit(&mut self, peer: IpAddr, tcp: TcpStream) -> Option<u64> {
        if self.unknown.iter().filter(|u| u.peer == peer).count() >= UNKNOWN {
            return None;
        }
        if self.unknown.len() >= UNKNOWN_IN_ALL
            && let Some(longest) = self.unknown.pop_front()
        {
            // Its thread finds it closed, and ends.
            let _ = longest.tcp.shutdown(std::net::Shutdown::Both);
        }
        self.last += 1;
        self.unknown.push_back(Unknown {
            number: self.last,
            peer,
            tcp,
        });
        Some(self.last)
    }

    fn admitted(&mut self, number: u64) {
        self.unknown.retain(|u| u.number != number);
    }
}

struct Front {
    config: Arc<ServerConfig>,
    models: PathBuf,
    queue: Arc<Queue>,
    open: Mutex<Open>,
}

/// One more under `key`, unless it has `most`.
fn enter(places: &mut HashMap<Id, usize>, key: Id, most: usize) -> bool {
    let n = places.entry(key).or_default();
    let free = *n < most;
    *n += usize::from(free);
    free
}

fn leave(places: &mut HashMap<Id, usize>, key: &Id) {
    if let Some(n) = places.get_mut(key) {
        *n -= 1;
        if *n == 0 {
            places.remove(key);
        }
    }
}

/// Takes connections on `address` until the process is ended. `helper` is this program, run once as
/// `serve --texts`.
pub fn listen(address: &str, models: &Path, helper: &Path) -> Result<(), String> {
    let listener = TcpListener::bind(address).map_err(|e| format!("cannot listen on {address}: {e}"))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    texts::say_no_texts();
    let front = front(models)?;
    let households = households::labels(models)?.len();
    {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "fotela-search: listening on {bound}");
        let _ = writeln!(
            out,
            "shared by {households} household(s): add one with fotela-search household add <label> --models <dir>"
        );
        let _ = out.flush();
    }
    serve(listener, front, helper, PATIENCE)
}

fn front(models: &Path) -> Result<Arc<Front>, String> {
    Ok(Arc::new(Front {
        config: Arc::new(Identity::load_or_make(models)?.config()?),
        models: models.to_path_buf(),
        queue: Arc::default(),
        open: Mutex::default(),
    }))
}

/// The model that is loaded before anyone asks and never let go: the first pack this helper knows
/// that is installed. Another, which households on another version of fotela ask for, is loaded
/// beside it and let go when idle.
fn main_pack(models: &Path) -> Option<&'static pack::Known> {
    let installed = pack::KNOWN.iter().find(|k| k.installed(models));
    installed.or(pack::KNOWN.first())
}

fn serve(listener: TcpListener, front: Arc<Front>, helper: &Path, patience: Patience) -> Result<(), String> {
    let main = main_pack(&front.models).ok_or("this helper knows no pack")?;
    let desk = Desk {
        models: front.models.clone(),
        helper: helper.to_path_buf(),
        queue: front.queue.clone(),
        patience,
        main: (main.id.to_owned(), main.identity()),
        model: None,
    };
    let failed = |e| format!("a thread cannot be started: {e}");
    std::thread::Builder::new()
        .name("model".into())
        .spawn(move || {
            // Without it nothing is answered: the program ends, to be started again.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| desk.run()));
            std::process::exit(1);
        })
        .map_err(failed)?;
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let Ok(peer) = stream.peer_addr() else { continue };
        let Ok(same) = stream.try_clone() else { continue };
        let number = {
            let mut open = lock(&front.open);
            let number = (open.all < CONNECTIONS).then(|| open.admit(peer.ip(), same)).flatten();
            open.all += usize::from(number.is_some());
            number
        };
        let Some(number) = number else {
            eprintln!("fotela-search: {peer}: a connection was closed: too many are open");
            continue;
        };
        let front = front.clone();
        let on = front.clone();
        let spawned = std::thread::Builder::new().name("connection".into()).spawn(move || {
            // Given back even after a panic.
            let _place = Place { front: &front };
            if let Err(why) = connection(stream, number, &front) {
                eprintln!("fotela-search: {peer}: {why}");
            }
        });
        if spawned.is_err() {
            let mut open = lock(&on.open);
            open.all -= 1;
            open.admitted(number);
            eprintln!("fotela-search: no thread for a connection");
        }
    }
    Ok(())
}

struct Place<'a> {
    front: &'a Front,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        lock(&self.front.open).all -= 1;
    }
}

/// The place of a connection with no token yet, by its number; given back when dropped.
struct Waits<'a>(&'a Front, u64);

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        lock(&self.0.open).admitted(self.1);
    }
}

/// A connection's place among its household's; given back when dropped.
struct Held<'a>(&'a Front, Id);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        leave(&mut lock(&self.0.open).households, &self.1);
    }
}

/// A request of a household. `n`, its number, is said back with the answer.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    n: Option<u64>,
    hello: Option<u32>,
    load: Option<String>,
    identity: Option<String>,
    text: Option<String>,
}

fn connection(tcp: TcpStream, number: u64, front: &Front) -> Result<(), String> {
    let unknown = Waits(front, number);
    let (mut stream, first) = begin(tcp, front.config.clone())?;
    let household = first.map(|f| households::id_of(&f.token));
    let Some(household) = household.filter(|id| households::known(&front.models, id)) else {
        let _ = answer(&mut stream, json!({ "error": REFUSED }).to_string().as_bytes());
        return Err(REFUSED.into());
    };
    drop(unknown);
    if !enter(&mut lock(&front.open).households, household, OF_A_HOUSEHOLD) {
        let busy = "busy: this household has as many connections as it may";
        let _ = answer(&mut stream, json!({ "error": busy }).to_string().as_bytes());
        return Err(busy.into());
    }
    let _place = Held(front, household);
    let ready = json!({ "paired": format!("fotela-search {}", env!("CARGO_PKG_VERSION")) });
    answer(&mut stream, ready.to_string().as_bytes())?;
    served(&mut stream)?;

    let mut model: Option<(String, String)> = None;
    loop {
        // Closed, idle too long, or cut short: the connection ends here.
        let Ok(line) = read_line(&mut stream, MAX_REQUEST_LINE) else {
            return Ok(());
        };
        let Some(said) = one(front, household, &mut model, &mut stream, &line) else {
            return Ok(());
        };
        answer(&mut stream, said.body.to_string().as_bytes())?;
        if said.last {
            return Ok(());
        }
    }
}

struct Said {
    body: Value,
    /// The connection ends after it.
    last: bool,
}

/// The answer to one request; none when its connection was closed meanwhile.
fn one(front: &Front, household: Id, model: &mut Option<(String, String)>, stream: &mut Tls, line: &[u8]) -> Option<Said> {
    let refuse = |why: &str, last| {
        Some(Said {
            body: json!({ "error": why }),
            last,
        })
    };
    // Nothing of a line that cannot be read is said back or logged: it may hold a text.
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(line) else {
        return refuse("a request is not one this helper reads", true);
    };
    if ["photo", "remove", "download", "threads"]
        .iter()
        .any(|k| object.contains_key(*k))
    {
        // A photo's pixels follow its line: they are not read, so nothing after them can be.
        let last = object.contains_key("photo") || object.contains_key("bytes");
        return refuse("refused: a shared search helper takes search texts only", last);
    }
    let Ok(request) = serde_json::from_value::<Request>(Value::Object(object)) else {
        return refuse("a request is not one this helper reads", true);
    };
    if !households::known(&front.models, &household) {
        return refuse(REFUSED, true);
    }
    let asked = match request {
        Request {
            hello: Some(_),
            load: None,
            identity: None,
            text: None,
            ..
        } => {
            let mut said = hello(&front.models);
            said["shared"] = true.into();
            said["max_characters"] = MAX_CHARACTERS.into();
            Ok(said)
        }
        Request {
            hello: None,
            load: Some(id),
            identity,
            text: None,
            ..
        } => match named(&id, identity) {
            Ok(wanted) => {
                let loaded = wait(front, household, wanted.clone(), Ask::Load, stream)?;
                if loaded.is_ok() {
                    *model = Some(wanted);
                }
                loaded
            }
            Err(why) => Err(why),
        },
        Request {
            hello: None,
            load: None,
            identity: None,
            text: Some(text),
            ..
        } => {
            let characters = text.chars().count();
            match model {
                _ if text.trim().is_empty() || characters > MAX_CHARACTERS => {
                    Err(format!("a text must have 1 to {MAX_CHARACTERS} characters"))
                }
                None => Err("no pack is loaded: send load first".into()),
                Some(model) => wait(front, household, model.clone(), Ask::Text(text), stream)?,
            }
        }
        _ => Err("a request has one of hello, load or text".into()),
    };
    let last = asked.as_ref().is_err_and(|why| why == REFUSED);
    let mut body = asked.unwrap_or_else(|why| json!({ "error": why }));
    if let Some(n) = request.n {
        body["n"] = n.into();
    }
    Some(Said { body, last })
}

/// The pack and the identity a `load` names: its own, or one kept from before.
fn named(id: &str, identity: Option<String>) -> Result<(String, String), String> {
    let known = pack::Known::find(id)?;
    let identity = identity.unwrap_or_else(|| known.identity());
    if known.pipeline_of(&identity).is_none() {
        return Err(format!("this helper cannot load {id} under the identity asked for"));
    }
    Ok((id.to_owned(), identity))
}

/// Asks the model and waits for this request's answer; none when the connection was closed first.
fn wait(front: &Front, household: Id, model: (String, String), ask: Ask, stream: &Tls) -> Option<Result<Value, String>> {
    let (reply, answered) = channel();
    let gone = Arc::new(AtomicBool::new(false));
    front.queue.put(Job {
        household,
        model,
        ask,
        reply,
        gone: gone.clone(),
    });
    loop {
        match answered.recv_timeout(WATCH) {
            Ok(answer) => return Some(answer),
            Err(RecvTimeoutError::Disconnected) => return Some(Err(FAILED.into())),
            Err(RecvTimeoutError::Timeout) if closed(&stream.get_ref().sock.tcp) => {
                gone.store(true, Ordering::SeqCst);
                return None;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
