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
    /// Connections it has welcomed that are still open.
    open: u32,
}

/// A connection counted in [`Standing::open`] until it ends.
struct Open<'a>(&'a One);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        lock(&self.0.standing).open -= 1;
    }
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

    /// Results `desk` took and could not keep now: it takes them again later, and no photo is sent
    /// for them meanwhile.
    pub(crate) fn put_back(&self, desk: Desk, deliveries: impl Iterator<Item = Delivery>) {
        lock(&self.board).put_back(desk, deliveries);
    }

    /// What each worker can do that was reached and can be used, with its place in the list.
    fn usable(&self) -> Vec<(usize, Can)> {
        (self.workers.iter().enumerate())
            .filter_map(|(n, one)| {
                let standing = lock(&one.standing);
                let fine = standing.trouble.is_none_or(|(t, _)| t == Trouble::Busy);
                standing.can.clone().filter(|_| fine).map(|can| (n, can))
            })
            .collect()
    }

    /// What each worker could do when it was last reached; `None` while one of them never was.
    fn all_known(&self) -> Option<Vec<Can>> {
        self.workers.iter().map(|one| lock(&one.standing).can.clone()).collect()
    }

    /// Whether any worker was reached since the server started, whatever became of it.
    pub(crate) fn any_was_reached(&self) -> bool {
        self.workers.iter().any(|one| lock(&one.standing).can.is_some())
    }

    /// The version of the face model `name` to look for faces under. Another version begins every
    /// library again, so the one `in_use` (or kept from before) stays until every worker was heard
    /// from and none offers it any more: not for an outage, nor for which worker answers first.
    pub(crate) fn face_version(&self, name: &str, in_use: Option<&str>) -> Option<String> {
        let of = |version: &&String| fotela_core::faces::model_of_version(version).is_some_and(|m| m.name() == name);
        let offered: Vec<String> = (self.workers.iter())
            .filter_map(|one| lock(&one.standing).can.clone())
            .flat_map(|can| can.faces.iter().filter(of).cloned().collect::<Vec<_>>())
            .collect();
        if let Some(now) = in_use
            && (offered.is_empty() || offered.iter().any(|v| v == now) || self.all_known().is_none())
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

    /// Why no worker can be used now, and since when; `None` when one can, or has not been tried yet.
    fn trouble(&self) -> Option<(Trouble, Timestamp)> {
        let each: Option<Vec<(Trouble, Timestamp)>> = self.workers.iter().map(|one| lock(&one.standing).trouble).collect();
        each?.into_iter().min_by_key(|(_, since)| *since)
    }

    /// What an answer says of photos that wait for `thing`, once that is known: why, and since when.
    /// That no worker can be used, or those that can are of no use for what is left and another is
    /// away, or `lacks` when none has the model.
    pub(crate) fn waiting(&self, thing: Option<&Thing>, lacks: &str) -> Option<serde_json::Value> {
        let say = |(trouble, since): (Trouble, Timestamp)| serde_json::json!({ "reason": trouble.reason(), "since": since.to_string() });
        if let Some(trouble) = self.trouble() {
            return Some(say(trouble));
        }
        let (thing, usable) = (thing?, self.usable());
        let has_the_model = usable.iter().any(|(_, can)| board::makes(can, thing));
        if usable.is_empty() || (has_the_model && !lock(&self.board).is_stuck(thing, &usable)) {
            return None;
        }
        let away = (self.workers.iter())
            .filter_map(|one| lock(&one.standing).trouble)
            .min_by_key(|(_, since)| *since);
        match away {
            Some(trouble) => Some(say(trouble)),
            // One not reached yet may have it.
            None if has_the_model || self.all_known().is_none() => None,
            None => Some(serde_json::json!({ "reason": lacks })),
        }
    }

    /// The worker answered, and can do `can`.
    fn is_reached<'a>(&self, one: &'a One, worker: &Worker) -> Open<'a> {
        let mut standing = lock(&one.standing);
        standing.open += 1;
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
        Open(one)
    }

    /// The worker cannot be used, and is left alone for a while: for `wait`, when it said so. What
    /// several of its connections find at the same time counts once.
    fn is_in_trouble(&self, one: &One, trouble: Trouble, why: &str, wait: Option<Duration>) {
        let mut standing = lock(&one.standing);
        let found = standing.trouble.is_some_and(|(t, _)| t != Trouble::Busy);
        if found && standing.again.is_some_and(|at| at > Instant::now()) {
            return;
        }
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
                if let Some(cans) = desk.all_known() {
                    lock(&desk.board).give_up(&cans);
                }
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
            if let Ended::Busy(wait) = &ended
                && lock(&one.standing).open > 0
            {
                // The other connections have the places: only this one waits.
                std::thread::sleep(*wait);
                return;
            }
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
    let _open = desk.is_reached(one, &worker);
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
    // The storage of the originals is away: the photo keeps its place.
    let storage_is_away = || {
        lock(&desk.board).returned(sent);
        std::thread::sleep(desk.pace.idle.min(Duration::from_secs(10)));
        true
    };
    let before = app.viewer.failed_reads();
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
        Err(e) if e.is_storage_away() => return storage_is_away(),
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
                // Held against the worker and not the photo: another one may do it well.
                wrong = true;
                not_made(Code::Unsupported);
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
        Ended::Original(_) if app.viewer.failed_reads() != before => {
            storage_is_away();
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

#[cfg(test)]
mod tests {
    use super::*;
    use fotela_media::testkit::worker::{FACES, IDENTITY, can};

    const NEWER: &str = "sface-0000000b";
    const LACKS: &str = "none has it";

    fn workers(n: usize) -> Workers {
        let settings = (0..n).map(|n| WorkerSettings {
            address: format!("worker{n}:1"),
            fingerprint: "0".repeat(64),
            token_file: "/nowhere".into(),
            connections: 1,
        });
        let tuning = Tuning {
            worker_again_ms: 1000,
            ..Tuning::default()
        };
        Workers::new(settings.collect(), &tuning)
    }

    /// The worker `n` was reached, and offers this version of the face model.
    fn reached(workers: &Workers, n: usize, version: &str) {
        let mut standing = lock(&workers.workers[n].standing);
        standing.can = Some(Can {
            faces: vec![version.into()],
            ..can()
        });
        standing.trouble = None;
    }

    fn away(workers: &Workers, n: usize, trouble: Trouble) {
        workers.is_in_trouble(&workers.workers[n], trouble, "a reason", None);
    }

    /// How long the worker is left alone now, in whole seconds.
    fn left_alone(workers: &Workers) -> u64 {
        let again = lock(&workers.workers[0].standing).again.unwrap();
        again.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u64
    }

    #[test]
    fn a_worker_that_cannot_be_used_is_left_alone_longer_each_time_and_a_busy_one_as_long_as_it_says() {
        let workers = workers(1);
        let time_passes = || lock(&workers.workers[0].standing).again = Some(Instant::now());
        let mut waits = Vec::new();
        for _ in 0..4 {
            // Each of its connections finds the same outage.
            for _ in 0..4 {
                away(&workers, 0, Trouble::Unreachable);
            }
            waits.push(left_alone(&workers));
            time_passes();
        }
        assert_eq!(waits, [1, 6, 60, 60]);
        let since = workers.trouble().unwrap();
        away(&workers, 0, Trouble::Unreachable);
        assert_eq!(workers.trouble(), Some(since), "since the first time in a row");
        let one = &workers.workers[0];
        time_passes();
        workers.is_in_trouble(one, Trouble::Busy, "", Some(Duration::from_secs(20)));
        assert_eq!(left_alone(&workers), 20);
    }

    #[test]
    fn five_failures_in_a_row_leave_a_worker_alone_and_one_photo_made_between_them_does_not_count() {
        let workers = workers(1);
        let one = &workers.workers[0];
        for _ in 0..FAILURES - 1 {
            workers.went_wrong(one, "a reason");
        }
        assert_eq!(workers.trouble(), None);
        lock(&one.standing).failures = 0;
        for _ in 0..FAILURES {
            workers.went_wrong(one, "a reason");
        }
        assert_eq!(workers.trouble().unwrap().0, Trouble::Failing);
        assert_eq!(lock(&one.standing).failures, 0, "counted anew when it is asked again");
        assert_eq!(left_alone(&workers), 1);
    }

    #[test]
    fn nothing_is_said_to_wait_while_one_worker_can_do_it_or_was_not_tried_yet() {
        let workers = workers(2);
        let vector = Thing::Vector(IDENTITY.into());
        let says = |thing: &Thing| {
            let waiting = workers.waiting(Some(thing), LACKS)?;
            Some(waiting["reason"].as_str().unwrap().to_owned())
        };
        assert_eq!(says(&vector), None, "none was tried yet");
        away(&workers, 0, Trouble::NotPaired);
        assert_eq!(says(&vector), None, "the other was not");
        reached(&workers, 1, FACES);
        assert_eq!(says(&vector), None);
        // Another model, which only the one that is away may have.
        let other = Thing::Vector("other-0000000a".into());
        assert_eq!(says(&other).unwrap(), Trouble::NotPaired.reason());
        reached(&workers, 0, FACES);
        assert_eq!(says(&other).unwrap(), LACKS);
        assert_eq!(says(&vector), None);
        away(&workers, 0, Trouble::Unreachable);
        away(&workers, 1, Trouble::Busy);
        assert!(says(&vector).is_some());
    }

    #[test]
    fn faces_stay_with_the_version_in_use_until_no_worker_offers_it_whichever_answers_first() {
        let workers = workers(2);
        let version = |in_use| workers.face_version("sface", in_use);
        assert_eq!(version(None), None, "not known yet");
        assert_eq!(version(Some(FACES)).unwrap(), FACES);
        // The upgraded one answers first after a start.
        reached(&workers, 1, NEWER);
        assert_eq!(version(Some(FACES)).unwrap(), FACES);
        assert_eq!(version(None).unwrap(), NEWER, "nothing was found before");
        reached(&workers, 0, FACES);
        assert_eq!(version(Some(FACES)).unwrap(), FACES);
        // The one that is behind cannot be reached for a while.
        away(&workers, 0, Trouble::Unreachable);
        assert_eq!(version(Some(FACES)).unwrap(), FACES);
        reached(&workers, 0, NEWER);
        assert_eq!(version(Some(FACES)).unwrap(), NEWER);
    }
}
