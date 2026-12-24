//! The photo workers of `config.toml` (OpenSpec `derived-workers`): `serve`
//! sends them each photo that lacks a thumbnail, its faces or its search
//! vector, and keeps what comes back.
//!
//! `serve` stays the only writer. The client checks every result
//! (`fotela_media::worker`); a thumbnail is kept here, and faces and vectors
//! go to the threads that keep them ([`crate::faces`], [`crate::search`]).
//! With no worker set up nothing here runs.
//!
//! One thread for each connection a worker may have, and one that lists the
//! photos ([`list`]). A connection is made when a photo waits and closed when
//! none has for a while, as a worker gives an idle place to somebody else.

mod board;

use crate::serve::App;
use board::Board;
pub(crate) use board::{Came, Delivery, Desk, Key, Thing};
use fotela_core::photo::{Chosen, Opened};
use fotela_core::remote::Pairing;
use fotela_core::worker::{Answer, Ended, Worker};
use fotela_core::{IndexReader, ThumbSize, Tuning, WorkerSettings};
use fotela_job::{Can, Code, Job};
use fotela_protocol::{LibraryId, Timestamp};
use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How often the index is looked at for new photos while it changes.
const REFRESH: Duration = Duration::from_secs(2);
/// After this many connections in a row that ended in the middle of a photo, or photos in a row
/// with a result that was not what it said, a worker is left alone for a while.
const FAILURES: u32 = 5;

/// How long things take ([`Tuning`]).
#[derive(Debug, Clone, Copy)]
struct Pace {
    /// How long a worker that cannot be used is left alone: the first time in a row, the second,
    /// and from then on.
    again: [Duration; 3],
    /// A connection with nothing to do is closed after this long.
    idle: Duration,
}

/// Why a worker is not used now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trouble {
    NoToken,
    Unreachable,
    NotPaired,
    Busy,
    Unusable,
    Failing,
}

impl Trouble {
    /// Why, for people: no address, nothing the worker said.
    fn reason(self) -> &'static str {
        match self {
            Trouble::NoToken => "The photo worker's token cannot be read; the server's log says why.",
            Trouble::Unreachable => "The photo worker cannot be reached.",
            Trouble::NotPaired => "The photo worker does not take this server's token, or is not the one config.toml names.",
            Trouble::Busy => "The photo worker is busy with another household's photos.",
            Trouble::Unusable => {
                "The photo worker does not answer as this version of fotela expects: upgrade the older of the two."
            }
            Trouble::Failing => "The photo worker failed on photo after photo.",
        }
    }
}

/// How a worker was last found.
#[derive(Debug, Clone, Default)]
struct Standing {
    /// What it could do when it was last reached.
    can: Option<Can>,
    looked: Option<Instant>,
    /// Why it is not used, and since when.
    trouble: Option<(Trouble, Timestamp)>,
    /// Not before this.
    again: Option<Instant>,
    /// Times in a row it could not be used.
    tries: u32,
    /// Connections or photos in a row that went wrong.
    failures: u32,
}

struct One {
    settings: WorkerSettings,
    standing: Mutex<Standing>,
}

/// The workers, and what the photos lack.
pub(crate) struct Workers {
    workers: Vec<One>,
    board: Mutex<Board>,
    /// Something was added to the board, or came back to it.
    changed: Condvar,
    pace: Pace,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Workers {
    pub(crate) fn new(settings: Vec<WorkerSettings>, tuning: &Tuning) -> Workers {
        let again = |times| Duration::from_millis(tuning.worker_again_ms * times);
        let one = |settings| One {
            settings,
            standing: Mutex::default(),
        };
        Workers {
            workers: settings.into_iter().map(one).collect(),
            board: Mutex::default(),
            changed: Condvar::new(),
            pace: Pace {
                again: [again(1), again(6), again(60)],
                idle: Duration::from_millis(tuning.worker_idle_ms),
            },
        }
    }

    /// Whether any is set up: `serve` then looks at no photo itself.
    pub(crate) fn are_set_up(&self) -> bool {
        !self.workers.is_empty()
    }

    /// What a library's photos lack for `desk`, read at `looked` or later; `None` when it wants
    /// nothing of them.
    pub(crate) fn wants(&self, library: &LibraryId, desk: Desk, looked: Instant, things: Option<Vec<(Key, Thing)>>) {
        lock(&self.board).wants(library, desk, looked, things);
        self.changed.notify_all();
    }

    /// The results for `desk` since it last took them.
    pub(crate) fn take(&self, desk: Desk) -> Vec<Delivery> {
        lock(&self.board).take(desk)
    }

    /// What each worker can do that was reached and can be used.
    fn reached(&self) -> Vec<Can> {
        (self.workers.iter())
            .filter_map(|one| {
                let standing = lock(&one.standing);
                standing
                    .can
                    .clone()
                    .filter(|_| standing.trouble.is_none_or(|(t, _)| t == Trouble::Busy))
            })
            .collect()
    }

    /// Whether any worker was reached since the server started, whatever became of it.
    pub(crate) fn any_was_reached(&self) -> bool {
        self.workers.iter().any(|one| lock(&one.standing).can.is_some())
    }

    /// The version of the face model `name` to look for faces under. The one `in_use` stays while a
    /// worker that is reached offers it, and while none is: another version begins every library
    /// again.
    pub(crate) fn face_version(&self, name: &str, in_use: Option<&str>) -> Option<String> {
        let of = |version: &&String| fotela_core::faces::model_of_version(version).is_some_and(|m| m.name() == name);
        let offered: Vec<String> = (self.reached().iter())
            .flat_map(|can| can.faces.iter().filter(of).cloned().collect::<Vec<_>>())
            .collect();
        if let Some(now) = in_use
            && (offered.is_empty() || offered.iter().any(|v| v == now))
        {
            return Some(now.to_owned());
        }
        // The one most of them offer.
        let count = |v: &String| offered.iter().filter(|o| *o == v).count();
        offered.iter().max_by_key(|v| (count(v), (*v).clone())).cloned()
    }

    /// Whether a worker offered the face model `name` when it was last reached.
    pub(crate) fn offers_faces(&self, name: &str) -> bool {
        (self.workers.iter()).any(|one| {
            let standing = lock(&one.standing);
            let faces = standing.can.iter().flat_map(|can| &can.faces);
            faces
                .into_iter()
                .any(|v| fotela_core::faces::model_of_version(v).is_some_and(|m| m.name() == name))
        })
    }

    /// Whether a worker that was reached makes vectors under `identity`.
    pub(crate) fn makes_vectors(&self, identity: &str) -> bool {
        let thing = Thing::Vector(identity.to_owned());
        self.reached().iter().any(|can| board::makes(can, &thing))
    }

    /// Why no worker can be used now, and since when; `None` when one can, or
    /// has not been tried yet.
    fn trouble(&self) -> Option<(Trouble, Timestamp)> {
        let each: Option<Vec<(Trouble, Timestamp)>> = self.workers.iter().map(|one| lock(&one.standing).trouble).collect();
        each?.into_iter().min_by_key(|(_, since)| *since)
    }

    /// What an answer says while photos wait for a worker that cannot be used: why, and since when.
    pub(crate) fn waiting(&self) -> Option<serde_json::Value> {
        let (trouble, since) = self.trouble()?;
        Some(serde_json::json!({ "reason": trouble.reason(), "since": since.to_string() }))
    }

    /// The worker answered, and can do `can`.
    fn is_reached(&self, one: &One, worker: &Worker) {
        let mut standing = lock(&one.standing);
        let known = standing.can.as_ref() == Some(worker.can());
        if standing.trouble.is_some_and(|(t, _)| t != Trouble::Busy) || !known {
            let can = worker.can();
            let search: Vec<&str> = can.search.iter().map(|p| p.identity.as_str()).collect();
            let makes: Vec<&str> = can.faces.iter().map(String::as_str).chain(search).collect();
            eprintln!(
                "workers: {} ({}) takes photos: thumbnails{}{}",
                one.settings.address,
                worker.version(),
                if makes.is_empty() { "" } else { ", " },
                makes.join(", ")
            );
        }
        standing.can = Some(worker.can().clone());
        standing.looked = Some(Instant::now());
        // One that failed on photo after photo has to make one first.
        if !matches!(standing.trouble, Some((Trouble::Failing, _))) {
            standing.tries = 0;
        }
        standing.trouble = None;
        standing.again = None;
    }

    /// The worker cannot be used, and is left alone for a while: for `wait`, when it said so.
    fn is_in_trouble(&self, one: &One, trouble: Trouble, why: &str, wait: Option<Duration>) {
        let mut standing = lock(&one.standing);
        let since = match standing.trouble {
            Some((was, since)) if was == trouble => since,
            _ => {
                if trouble != Trouble::Busy {
                    eprintln!("workers: {}: {why}; trying it again", one.settings.address);
                }
                Timestamp::from_unix_seconds((crate::auth::now_ms() / 1000) as i64)
            }
        };
        standing.trouble = Some((trouble, since));
        let wait = wait.unwrap_or(self.pace.again[(standing.tries as usize).min(2)]);
        standing.again = Some(Instant::now() + wait);
        if trouble != Trouble::Busy {
            standing.tries += 1;
        }
        standing.failures = 0;
    }

    /// Counts what went wrong with a worker, and leaves it alone after a few in a row.
    fn went_wrong(&self, one: &One, why: &str) {
        let failures = {
            let mut standing = lock(&one.standing);
            standing.failures += 1;
            standing.failures
        };
        if failures >= FAILURES {
            self.is_in_trouble(one, Trouble::Failing, why, None);
        }
    }

    /// Waits until the worker `n` may be asked again, and a photo waits that it makes something of.
    /// The first connection does not wait for that until it is known what the worker can do, and
    /// looks again now and then while other photos wait: it may have been upgraded.
    fn wait_for_work(&self, n: usize, first: bool) {
        let one = &self.workers[n];
        loop {
            let (left, can, looked) = {
                let standing = lock(&one.standing);
                let left = standing.again.map(|at| at.saturating_duration_since(Instant::now()));
                (left.filter(|l| !l.is_zero()), standing.can.clone(), standing.looked)
            };
            if let Some(left) = left {
                std::thread::sleep(left.min(REFRESH));
                continue;
            }
            let board = lock(&self.board);
            let again = || board.lacks_any() && looked.is_none_or(|t| t.elapsed() >= self.pace.again[2]);
            match &can {
                None if first => return,
                None => {}
                Some(can) if board.has_for(n, can) || (first && again()) => return,
                Some(_) => {}
            }
            drop(
                self.changed
                    .wait_timeout(board, REFRESH)
                    .unwrap_or_else(PoisonError::into_inner),
            );
        }
    }
}

/// The pairing of `[[workers]]` entry. The reason there is none never holds the token.
fn pairing(settings: &WorkerSettings) -> Result<Pairing, String> {
    let file = settings.token_file.display();
    let token =
        std::fs::read_to_string(&settings.token_file).map_err(|e| format!("its token file {file} cannot be read: {e}"))?;
    Pairing::from_parts(&settings.address, token.trim(), &settings.fingerprint)
        .map_err(|_| format!("its token file {file} holds no token: the second part of the pairing code"))
}

/// Starts a thread for each connection and the one that lists the photos.
pub(crate) fn start(app: &Arc<App>) {
    if !app.workers.are_set_up() {
        return;
    }
    let spawn = |name: String, run: Box<dyn FnOnce() + Send>| {
        if let Err(e) = std::thread::Builder::new().name(name).spawn(run) {
            eprintln!("workers: a thread cannot be started: {e}");
        }
    };
    let listing = Arc::clone(app);
    spawn("photos".into(), Box::new(move || list(&listing)));
    for (n, one) in app.workers.workers.iter().enumerate() {
        for connection in 0..one.settings.connections {
            let app = Arc::clone(app);
            let run = move || {
                loop {
                    connection_of(&app, n, connection == 0);
                }
            };
            spawn(format!("worker {n}.{connection}"), Box::new(run));
        }
    }
}

/// Lists every library's photos, and the thumbnails they lack, whenever the index changed.
fn list(app: &App) {
    let desk = &app.workers;
    let mut reader: Option<IndexReader> = None;
    let mut known: HashSet<Key> = HashSet::new();
    let mut listed: Vec<LibraryId> = Vec::new();
    loop {
        let mut once = || -> fotela_core::Result<()> {
            if reader.is_none() {
                reader = Some(app.viewer.reader()?);
            }
            let reader = reader.as_mut().expect("opened above");
            let libraries: Vec<LibraryId> = app.libraries.now().iter().map(|d| d.library_id.clone()).collect();
            if !reader.changed()? && libraries == listed {
                return Ok(());
            }
            for library in &libraries {
                let looked = Instant::now();
                let photos = board::list(&app.viewer, reader, library, &mut known)?;
                lock(&desk.board).photos(library, looked, photos);
                desk.changed.notify_all();
            }
            lock(&desk.board).only(&libraries);
            known.retain(|key| libraries.contains(&key.library));
            listed = libraries;
            Ok(())
        };
        if let Err(e) = once() {
            eprintln!("workers: the photos cannot be listed: {e}; trying again in a minute");
            reader = None;
            std::thread::sleep(Duration::from_secs(60));
        }
        std::thread::sleep(REFRESH);
    }
}

/// One connection to the worker `n`, from when there is something to do until it ends.
fn connection_of(app: &App, n: usize, first: bool) {
    let desk = &app.workers;
    let one = &desk.workers[n];
    desk.wait_for_work(n, first);
    let mut worker = match pairing(&one.settings).map(|pairing| Worker::connect(&pairing)) {
        Err(why) => return desk.is_in_trouble(one, Trouble::NoToken, &why, None),
        Ok(Err(ended)) => {
            let (trouble, wait) = match &ended {
                Ended::Unreachable(_) => (Trouble::Unreachable, None),
                Ended::NotPaired(_) => (Trouble::NotPaired, None),
                Ended::Busy(wait) => (Trouble::Busy, Some(*wait)),
                Ended::Unusable(_) | Ended::Said(_) | Ended::Original(_) => (Trouble::Unusable, None),
            };
            return desk.is_in_trouble(one, trouble, &ended.to_string(), wait);
        }
        Ok(Ok(worker)) => worker,
    };
    desk.is_reached(one, &worker);
    let mut reader = match app.viewer.reader() {
        Ok(reader) => reader,
        Err(e) => return desk.is_in_trouble(one, Trouble::Failing, &e.to_string(), None),
    };
    let mut worked = Instant::now();
    loop {
        if lock(&one.standing).again.is_some_and(|at| at > Instant::now()) {
            // Another connection found it failing.
            return;
        }
        let mut board = lock(&desk.board);
        let wait = match board.next(n, worker.can(), Instant::now()) {
            Ok(Some(sent)) => {
                drop(board);
                let goes_on = one_photo(app, one, &mut reader, &mut worker, &sent);
                worked = Instant::now();
                desk.changed.notify_all();
                if goes_on {
                    continue;
                }
                return;
            }
            Ok(None) => desk.pace.idle,
            Err(soon) => soon,
        };
        let left = desk.pace.idle.saturating_sub(worked.elapsed());
        if left.is_zero() {
            break;
        }
        let waits = desk
            .changed
            .wait_timeout(board, wait.min(left).max(Duration::from_millis(10)));
        drop(waits.unwrap_or_else(PoisonError::into_inner));
    }
}

/// Has one photo worked on, and says whether the connection takes another.
fn one_photo(app: &App, one: &One, reader: &mut IndexReader, worker: &mut Worker, sent: &board::Sent) -> bool {
    let desk = &app.workers;
    let photo = &sent.photo;
    let chosen = Chosen {
        asset_id: &photo.asset_id,
        content_hash: &photo.key.hash,
        orientation: photo.key.orientation,
    };
    let pass_over = || {
        let mut board = lock(&desk.board);
        sent.things.iter().for_each(|thing| board.pass_over(sent, thing));
        board.back(sent, None);
    };
    let mut original = match app.viewer.open_photo(reader, chosen) {
        Ok(Opened::Original(original)) => original,
        Ok(Opened::Gone) => {
            lock(&desk.board).gone(sent);
            return true;
        }
        Ok(Opened::Unreadable(_)) => {
            pass_over();
            return true;
        }
        Err(e) => {
            eprintln!("workers: an original cannot be opened: {e}");
            pass_over();
            return true;
        }
    };
    let side = |v: u32| v > 0;
    let job = Job {
        mime: original.mime.clone(),
        orientation: original.stored.orientation.filter(|o| (1..=8).contains(o)),
        size: original
            .stored
            .size
            .filter(|(w, h)| side(*w) && side(*h))
            .map(|(w, h)| [w, h]),
        bytes: original.bytes,
        hash: photo.key.hash.as_str().to_owned(),
        want: sent.want(),
    };
    let mut left = sent.things.clone();
    let mut wrong = false;
    let ended = worker.make(&job, &mut original.reader, &mut |answer| {
        let what = match &answer {
            Answer::Thumbnail { edge, .. } => fotela_job::What::Thumbnail { edge: *edge },
            Answer::Faces(_) => fotela_job::What::Faces,
            Answer::Vector(_) => fotela_job::What::Vector,
            Answer::Not(what, _) | Answer::Wrong(what) => *what,
        };
        // The client hands over nothing that was not asked for.
        let Some(thing) = sent.thing(what) else { return };
        left.retain(|t| t != thing);
        let not_made = |code| lock(&desk.board).not_made(sent, thing, code);
        match answer {
            // Another worker may have a decoder that hands over the colours.
            Answer::Thumbnail { provisional: true, .. } => not_made(Code::Unsupported),
            Answer::Thumbnail { edge, jpeg, .. } => {
                let Some(size) = ThumbSize::from_edge(edge) else { return };
                match app.viewer.keep_thumbnail(reader, &photo.key.library, chosen, size, &jpeg) {
                    Ok(_) => lock(&desk.board).thumbnail(sent, thing, Instant::now()),
                    Err(e) => {
                        eprintln!("workers: a thumbnail cannot be stored: {e}");
                        not_made(Code::Failed);
                    }
                }
            }
            Answer::Faces(entry) => lock(&desk.board).deliver(sent, thing, Came::Faces(entry.faces)),
            Answer::Vector(vector) => lock(&desk.board).deliver(sent, thing, Came::Vector(vector)),
            Answer::Not(_, code) => not_made(code),
            Answer::Wrong(_) => {
                wrong = true;
                not_made(Code::Failed);
            }
        }
    });
    let ended = match ended {
        Ok(goes_on) => {
            lock(&desk.board).back(sent, None);
            if wrong {
                desk.went_wrong(one, "it gives results that are not what they say");
            } else {
                let mut standing = lock(&one.standing);
                standing.failures = 0;
                standing.tries = 0;
            }
            return goes_on;
        }
        Err(ended) => ended,
    };
    match &ended {
        Ended::Busy(wait) => {
            lock(&desk.board).returned(sent);
            desk.is_in_trouble(one, Trouble::Busy, "", Some(*wait));
        }
        // The whole job, for this reason.
        Ended::Said(code) => {
            let mut board = lock(&desk.board);
            left.iter().for_each(|thing| board.not_made(sent, thing, *code));
            board.back(sent, None);
            drop(board);
            if !code.is_of_the_photo() {
                desk.went_wrong(one, &ended.to_string());
            }
        }
        // Not the worker's fault: the file was changed or cannot be read.
        Ended::Original(why) => {
            eprintln!("workers: an original cannot be sent: {why}");
            pass_over();
        }
        Ended::Unreachable(_) | Ended::NotPaired(_) | Ended::Unusable(_) => {
            if lock(&desk.board).back(sent, Some(&left)) {
                eprintln!("workers: a photo two connections in a row ended on is passed over until the server starts again");
            }
            desk.went_wrong(one, &ended.to_string());
        }
    }
    false
}
