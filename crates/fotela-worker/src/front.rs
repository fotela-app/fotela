//! The connections: encryption, who asks, whose turn it is, and what is written of it all.
//!
//! The front receives a photo and passes on what was made of it. It never decodes one: that is done in
//! a process of the household alone ([`crate::session`]).

use crate::households::{self, Id};
use crate::identity::Identity;
use crate::places::{Asked, Places};
use crate::session::{Answer, Program, Session};
use fotela_job::{
    Can, Code, Credential, FromWorker, HELLO_WITHIN, Hello, Job, MAX_HELLO, MAX_LINE, PROTOCOL, ToWorker, Welcome, What,
};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Connections open at once.
const CONNECTIONS: usize = 256;
/// Of those, the ones with no token yet: from one address, and in all. One more than all ends the one
/// that has waited longest.
const UNKNOWN: usize = 32;
const UNKNOWN_IN_ALL: usize = 128;
/// How often a connection's household, turn and time are looked at.
const WATCH: Duration = Duration::from_millis(500);

/// How long the last word of a connection may take.
const LAST_WORD: Duration = Duration::from_secs(2);

/// How long things may take. Shorter in tests.
#[derive(Clone, Copy)]
pub struct Patience {
    /// With no job, before the place is given up although nobody waits.
    pub idle: Duration,
    /// With no byte of a message or a photo that has begun, or nobody taking a result.
    pub silent: Duration,
    /// One job, from its line to its end.
    pub job: Duration,
}

pub const PATIENCE: Patience = Patience {
    idle: Duration::from_secs(300),
    silent: Duration::from_secs(30),
    job: Duration::from_secs(600),
};

pub struct Front {
    pub config: Arc<ServerConfig>,
    pub data: PathBuf,
    pub program: Program,
    pub can: Can,
    pub places: Mutex<Places>,
    pub patience: Patience,
    open: Mutex<Open>,
}

impl Front {
    pub fn new(
        identity: &Identity,
        data: PathBuf,
        program: Program,
        can: Can,
        places: Places,
        patience: Patience,
    ) -> Result<Front, String> {
        Ok(Front {
            config: Arc::new(identity.config()?),
            data,
            program,
            can,
            places: Mutex::new(places),
            patience,
            open: Mutex::default(),
        })
    }
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Open {
    all: usize,
    unknown: VecDeque<Unknown>,
    last: u64,
}

/// A connection whose token has not come yet.
struct Unknown {
    number: u64,
    peer: IpAddr,
    /// To end it.
    tcp: TcpStream,
}

impl Open {
    /// A place for a connection of `peer` with no token yet, and its number.
    fn admit(&mut self, peer: IpAddr, tcp: TcpStream) -> Option<u64> {
        if self.all >= CONNECTIONS || self.unknown.iter().filter(|u| u.peer == peer).count() >= UNKNOWN {
            return None;
        }
        if self.unknown.len() >= UNKNOWN_IN_ALL
            && let Some(longest) = self.unknown.pop_front()
        {
            // Its thread finds it closed, and ends.
            let _ = longest.tcp.shutdown(Shutdown::Both);
        }
        self.all += 1;
        self.last += 1;
        let number = self.last;
        self.unknown.push_back(Unknown { number, peer, tcp });
        Some(number)
    }

    fn known(&mut self, number: u64) {
        self.unknown.retain(|u| u.number != number);
    }
}

/// Takes connections until the process is ended.
pub fn serve(listener: &TcpListener, front: &Arc<Front>) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let (Ok(peer), Ok(same)) = (stream.peer_addr(), stream.try_clone()) else {
            continue;
        };
        let Some(number) = lock(&front.open).admit(peer.ip(), same) else {
            eprintln!("fotela-worker: {peer}: a connection was closed: too many are open");
            continue;
        };
        let opened = Opened {
            front: front.clone(),
            number,
        };
        let spawned = std::thread::Builder::new().name("connection".into()).spawn(move || {
            if let Err(why) = connection(stream, &opened) {
                eprintln!("fotela-worker: {peer}: {why}");
            }
        });
        if spawned.is_err() {
            eprintln!("fotela-worker: no thread for a connection");
        }
    }
}

/// A connection's place among those open; given back when dropped, after a panic too.
struct Opened {
    front: Arc<Front>,
    number: u64,
}

impl Drop for Opened {
    fn drop(&mut self) {
        let mut open = lock(&self.front.open);
        open.known(self.number);
        open.all -= 1;
    }
}

/// A household's place at work; given back when dropped.
struct Placed<'a>(&'a Front, u64);

impl Drop for Placed<'_> {
    fn drop(&mut self) {
        lock(&self.0.places).give_up(self.1);
    }
}

/// A socket whose reads and writes must all be done by `until`, when it is set: the handshake and the
/// token together, however slowly they are sent.
struct Socket {
    tcp: TcpStream,
    until: Option<Instant>,
    /// The bytes written.
    sent: u64,
}

impl Socket {
    fn left(&self) -> std::io::Result<()> {
        if let Some(until) = self.until {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ErrorKind::TimedOut.into());
            }
            self.tcp.set_read_timeout(Some(left))?;
            self.tcp.set_write_timeout(Some(left))?;
        }
        Ok(())
    }
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.left()?;
        self.tcp.read(buf)
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.left()?;
        let n = self.tcp.write(buf)?;
        self.sent += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
    }
}

type Tls = BufReader<StreamOwned<ServerConnection, Socket>>;

fn say(stream: &mut Tls, message: &FromWorker, body: &[u8]) -> Result<(), String> {
    let mut line = serde_json::to_vec(message).map_err(|e| e.to_string())?;
    line.push(b'\n');
    let tls = stream.get_mut();
    tls.write_all(&line)
        .and_then(|()| tls.write_all(body))
        .and_then(|()| tls.flush())
        .map_err(|_| "the connection was lost".into())
}

/// The last thing said on a connection. Who does not take it at once does not get it.
fn refuse(stream: &mut Tls, code: Code, seconds: Option<u32>) {
    let socket = &mut stream.get_mut().sock;
    let soon = Instant::now() + LAST_WORD;
    socket.until = Some(socket.until.map_or(soon, |until| until.min(soon)));
    let _ = say(stream, &FromWorker::Error { code, seconds }, &[]);
}

/// Why a connection ends before the other side closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// The other side closed it, or it was lost.
    Closed,
    /// The household was removed.
    Removed,
    /// Another household waits.
    Turn,
    /// Nothing was asked for a long time.
    Idle,
    /// A message or a photo stopped coming, or a job took too long.
    Slow,
}

/// Looks after a connection between its messages and while a photo is worked on.
struct Watch<'a> {
    front: &'a Front,
    household: Id,
    place: u64,
    looked: Instant,
    /// When what is going on now began: the wait for a job, or the job.
    began: Instant,
    /// The last byte of a message or a photo, or of a result that was taken.
    heard: Instant,
    /// An answer was not sent whole.
    cut: bool,
}

impl Watch<'_> {
    fn begin(&mut self) {
        self.began = Instant::now();
        self.heard = self.began;
    }

    /// Whether the household is still one of this worker's: looked up twice a second at most.
    fn removed(&mut self) -> bool {
        if self.looked.elapsed() < WATCH {
            return false;
        }
        self.looked = Instant::now();
        households::named(&self.front.data, &self.household).is_none()
    }

    fn while_idle(&mut self) -> Option<Stop> {
        if self.removed() {
            Some(Stop::Removed)
        } else if lock(&self.front.places).must_leave(self.place, Instant::now()) {
            Some(Stop::Turn)
        } else {
            (self.began.elapsed() > self.front.patience.idle).then_some(Stop::Idle)
        }
    }

    fn in_a_message(&mut self) -> Option<Stop> {
        let patience = self.front.patience;
        if self.removed() {
            Some(Stop::Removed)
        } else {
            (self.heard.elapsed() > patience.silent || self.began.elapsed() > patience.job).then_some(Stop::Slow)
        }
    }
}

/// Sends an answer in the middle of a job. However slowly it is taken, the household and the time are
/// looked at. After an error nothing more may be said: a result may have been cut short, and what
/// followed would be read as the rest of it.
fn send(stream: &mut Tls, message: &FromWorker, body: &[u8], watch: &mut Watch) -> Result<(), Stop> {
    let mut line = serde_json::to_vec(message).map_err(|_| Stop::Closed)?;
    line.push(b'\n');
    watch.heard = Instant::now();
    watch.cut = true;
    for part in [&line, body] {
        let mut left = part;
        while !left.is_empty() {
            let n = attempt(stream, watch, |tls| tls.write(left))?;
            left = &left[n.unwrap_or(0)..];
        }
    }
    while attempt(stream, watch, |tls| tls.flush())?.is_none() {}
    watch.cut = false;
    let socket = &mut stream.get_mut().sock;
    socket.until = None;
    socket.tcp.set_read_timeout(Some(WATCH)).map_err(|_| Stop::Closed)
}

/// Lets `write` take [`WATCH`] at most: nothing when it has to go on. What it wrote is not lost then:
/// the encryption keeps what is still to be sent, and takes no more before that has gone.
fn attempt<T>(
    stream: &mut Tls,
    watch: &mut Watch,
    write: impl FnOnce(&mut StreamOwned<ServerConnection, Socket>) -> std::io::Result<T>,
) -> Result<Option<T>, Stop> {
    if let Some(stop) = watch.in_a_message() {
        return Err(stop);
    }
    let tls = stream.get_mut();
    let before = tls.sock.sent;
    tls.sock.until = Some(Instant::now() + WATCH);
    let written = write(tls);
    if tls.sock.sent != before {
        watch.heard = Instant::now();
    }
    match written {
        Ok(done) => Ok(Some(done)),
        Err(e) if is_wait(&e) => Ok(None),
        Err(_) => Err(Stop::Closed),
    }
}

fn is_wait(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted)
}

/// Waits for more to read, at most [`WATCH`]: whether there is some.
fn more(stream: &mut Tls) -> Result<bool, Stop> {
    match stream.fill_buf() {
        Ok([]) => Err(Stop::Closed),
        Ok(_) => Ok(true),
        Err(e) if is_wait(&e) => Ok(false),
        Err(_) => Err(Stop::Closed),
    }
}

/// The next line. However slowly it comes, the household and the time are looked at.
fn next_line(stream: &mut Tls, watch: &mut Watch) -> Result<Vec<u8>, Stop> {
    watch.begin();
    lock(&watch.front.places).idle(watch.place, Some(watch.began));
    let mut line = Vec::new();
    loop {
        let stop = if line.is_empty() {
            watch.while_idle()
        } else {
            watch.in_a_message()
        };
        if let Some(stop) = stop {
            return Err(stop);
        }
        if !more(stream)? {
            continue;
        }
        if line.is_empty() {
            watch.begin();
            lock(&watch.front.places).idle(watch.place, None);
        }
        watch.heard = Instant::now();
        let buf = stream.buffer();
        let (taken, done) = match buf.iter().position(|b| *b == b'\n') {
            Some(at) => (at + 1, true),
            None => (buf.len(), false),
        };
        if line.len() + taken > MAX_LINE {
            return Err(Stop::Closed);
        }
        line.extend_from_slice(&buf[..taken]);
        stream.consume(taken);
        if done {
            return Ok(line);
        }
    }
}

/// Writes the photo that follows a job's line into `file`, and says whether it is the one announced.
fn receive(stream: &mut Tls, job: &Job, file: &mut std::fs::File, watch: &mut Watch) -> Result<bool, Stop> {
    let mut hash = blake3::Hasher::new();
    let mut left = job.bytes;
    while left > 0 {
        if let Some(stop) = watch.in_a_message() {
            return Err(stop);
        }
        if !more(stream)? {
            continue;
        }
        watch.heard = Instant::now();
        let buf = stream.buffer();
        let taken = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        hash.update(&buf[..taken]);
        if let Err(e) = file.write_all(&buf[..taken]) {
            eprintln!("fotela-worker: the scratch folder cannot be written: {e}");
            return Err(Stop::Closed);
        }
        stream.consume(taken);
        left -= taken as u64;
    }
    Ok(hash.finalize().to_hex().as_str() == job.hash)
}

/// Whether the other side closed the connection, asked while it has nothing to say. It does not wait
/// for more than what has begun to come.
fn closed(stream: &mut Tls) -> bool {
    let tcp = &stream.get_ref().sock.tcp;
    if tcp.set_nonblocking(true).is_err() {
        return false;
    }
    let peeked = tcp.peek(&mut [0u8; 1]);
    let _ = tcp.set_nonblocking(false);
    match peeked {
        Ok(0) => true,
        // Perhaps the encrypted goodbye, and perhaps the next job already.
        Ok(_) => stream.buffer().is_empty() && more(stream).is_err(),
        Err(e) => !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
    }
}

fn connection(tcp: TcpStream, opened: &Opened) -> Result<(), String> {
    let front = &*opened.front;
    let _ = tcp.set_nodelay(true);
    let tls = ServerConnection::new(front.config.clone()).map_err(|e| e.to_string())?;
    let socket = Socket {
        tcp,
        until: Some(Instant::now() + HELLO_WITHIN),
        sent: 0,
    };
    let mut stream = BufReader::new(StreamOwned::new(tls, socket));
    let first = crate::session::read_line(&mut stream, MAX_HELLO).ok_or("no token")?;
    // Nothing of a line that cannot be read is said back or written: it may hold a token.
    let hello = match serde_json::from_slice(&first) {
        Ok(ToWorker::Hello(hello)) => Some(hello),
        _ => None,
    };
    let household = hello.as_ref().map(|Hello { credential, .. }| match credential {
        Credential::Token { token } => households::id_of(token),
    });
    let known = household.and_then(|id| Some((id, households::named(&front.data, &id)?)));
    let (Some((household, label)), Some(hello)) = (known, hello) else {
        refuse(&mut stream, Code::Refused, None);
        return Err("refused: not a household of this worker".into());
    };
    lock(&front.open).known(opened.number);
    if hello.protocol < PROTOCOL {
        refuse(&mut stream, Code::Protocol, None);
        return Err(format!("{label} speaks an older version"));
    }
    let asked = lock(&front.places).ask(household, Instant::now());
    let place = match asked {
        Asked::Granted(place) => Placed(front, place),
        Asked::Busy(seconds) => {
            refuse(&mut stream, Code::Busy, Some(seconds));
            return Ok(());
        }
    };
    let welcome = Welcome {
        protocol: PROTOCOL,
        worker: env!("CARGO_PKG_VERSION").into(),
        can: front.can.clone(),
    };
    say(&mut stream, &FromWorker::Welcome(welcome), &[])?;
    let socket = &mut stream.get_mut().sock;
    socket.until = None;
    (socket.tcp.set_read_timeout(Some(WATCH)))
        .and_then(|()| socket.tcp.set_write_timeout(Some(front.patience.silent)))
        .map_err(|e| e.to_string())?;

    let now = Instant::now();
    let mut watch = Watch {
        front,
        household,
        place: place.1,
        looked: now,
        began: now,
        heard: now,
        cut: false,
    };
    // Ended, with all it started, before the place is given back: dropped before `place`.
    let mut session: Option<Session> = None;
    let stopped = loop {
        match one(&mut stream, front, &label, &mut watch, &mut session) {
            Ok(()) => {}
            Err(stop) => break stop,
        }
    };
    drop(session);
    let cut = watch.cut;
    drop(place);
    match stopped {
        Stop::Closed | Stop::Idle => {}
        _ if cut => {}
        Stop::Removed => {
            refuse(&mut stream, Code::Refused, None);
            eprintln!("fotela-worker: {label} was removed: its connection was ended");
        }
        // After a job `done` has said it already.
        Stop::Turn => refuse(&mut stream, Code::Busy, Some(1)),
        Stop::Slow => refuse(&mut stream, Code::Failed, None),
    }
    Ok(())
}

/// One job, from the wait for it to its end.
fn one(stream: &mut Tls, front: &Front, label: &str, watch: &mut Watch, session: &mut Option<Session>) -> Result<(), Stop> {
    let line = next_line(stream, watch)?;
    let Ok(ToWorker::Job(job)) = serde_json::from_slice::<ToWorker>(&line) else {
        refuse(stream, Code::Refused, None);
        return Err(Stop::Closed);
    };
    let within = if job.bytes > front.can.max_bytes {
        Err(Code::TooLarge)
    } else if !front.can.types.contains(&job.mime) {
        // Before it is received: another decoder may well take it, and was not offered.
        Err(Code::Unsupported)
    } else {
        job.check()
    };
    if let Err(code) = within {
        refuse(stream, code, None);
        return Err(Stop::Closed);
    }
    let log = Log::new(label, &job);
    let done = work(stream, front, &job, watch, session);
    log.end(&done);
    match done {
        Ok(Done { leave: false, .. }) => Ok(()),
        Ok(Done { leave: true, .. }) => Err(Stop::Closed),
        Err(End::Stop(stop)) => Err(stop),
        Err(End::Code(code, _)) => {
            refuse(stream, code, None);
            Err(Stop::Closed)
        }
    }
}

struct Done {
    leave: bool,
    not_made: Vec<Code>,
}

/// Why a job did not end as it should.
enum End {
    Stop(Stop),
    Code(Code, String),
}

impl From<Stop> for End {
    fn from(stop: Stop) -> End {
        End::Stop(stop)
    }
}

fn work(stream: &mut Tls, front: &Front, job: &Job, watch: &mut Watch, session: &mut Option<Session>) -> Result<Done, End> {
    let failed = |why: String| End::Code(Code::Failed, why);
    let session = match session {
        Some(session) => session,
        None => session.insert(Session::start(&front.program).map_err(failed)?),
    };
    let mut file = session.original().map_err(failed)?;
    if !receive(stream, job, &mut file, watch)? {
        let _ = session.clear();
        return Err(End::Code(Code::WrongHash, "the photo came damaged".into()));
    }
    drop(file);
    session.give(job).map_err(failed)?;
    let mut left: Vec<What> = job.want.each();
    let mut not_made = Vec::new();
    let mut leaves = false;
    loop {
        let (said, body) = match session.answers.recv_timeout(WATCH) {
            Ok(Answer::Said(said, body)) => (said, body),
            Err(RecvTimeoutError::Timeout) => {
                if closed(stream) {
                    return Err(Stop::Closed.into());
                }
                if watch.removed() {
                    return Err(Stop::Removed.into());
                }
                if watch.began.elapsed() > front.patience.job {
                    return Err(failed("it took too long".into()));
                }
                continue;
            }
            Ok(Answer::Ended) | Err(RecvTimeoutError::Disconnected) => {
                return Err(failed("its process ended".into()));
            }
        };
        // Only what was asked for goes on, each once: the process may be a photo's by now.
        let what = match &said {
            FromWorker::Made { result, .. } if job.want.includes(result) => Some(result.what()),
            FromWorker::NotMade { what, code } => {
                not_made.push(*code);
                Some(*what)
            }
            FromWorker::Done { leave } if left.is_empty() => {
                // It needs to be started again.
                leaves = *leave;
                None
            }
            _ => return Err(failed("its process said something else".into())),
        };
        let Some(what) = what else { break };
        let Some(at) = left.iter().position(|w| *w == what) else {
            return Err(failed("its process said something else".into()));
        };
        left.remove(at);
        send(stream, &said, &body, watch)?;
        if watch.removed() {
            return Err(Stop::Removed.into());
        }
    }
    session.clear().map_err(failed)?;
    let leave = leaves || lock(&front.places).must_leave(watch.place, Instant::now());
    send(stream, &FromWorker::Done { leave }, &[], watch)?;
    Ok(Done { leave, not_made })
}

/// What is written of a job: a number that says nothing of the photo, the household, what was asked
/// for, how large, how long and how it ended.
struct Log {
    text: String,
    began: Instant,
}

impl Log {
    fn new(label: &str, job: &Job) -> Log {
        let number = crate::identity::new_token().unwrap_or_default();
        let number = number.get(..8).unwrap_or_default();
        let mut wants = Vec::new();
        if let Some(t) = &job.want.thumbnails {
            wants.push(format!("{} thumbnails", t.edges.len()));
        }
        wants.extend(job.want.vector.is_some().then(|| "vector".to_owned()));
        wants.extend(job.want.faces.is_some().then(|| "faces".to_owned()));
        Log {
            text: format!("job {number} of {label}: {}, {} bytes", wants.join(", "), job.bytes),
            began: Instant::now(),
        }
    }

    fn end(self, done: &Result<Done, End>) {
        let how = match done {
            Ok(done) if done.not_made.is_empty() => "done".to_owned(),
            Ok(done) => {
                let codes: Vec<&str> = done.not_made.iter().map(|c| c.as_str()).collect();
                format!("done, but for {}", codes.join(", "))
            }
            Err(End::Code(code, why)) => format!("{}: {why}", code.as_str()),
            Err(End::Stop(Stop::Closed)) => "the connection was closed".to_owned(),
            Err(End::Stop(Stop::Removed)) => "the household was removed".to_owned(),
            Err(End::Stop(_)) => "it came too slowly".to_owned(),
        };
        eprintln!(
            "fotela-worker: {}, {:.1} s: {how}",
            self.text,
            self.began.elapsed().as_secs_f32()
        );
    }
}

#[cfg(all(test, unix))]
mod tests;
