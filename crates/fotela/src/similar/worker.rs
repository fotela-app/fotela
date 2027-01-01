//! The thread that looks for similar photos.
//!
//! A turn reads the settings, brings what it knows of each library up to the index, publishes it,
//! and then does at most one part of one photo: a person's change, a new speed and a request are
//! all taken up between two parts. Fingerprints come first, of all libraries; the comparing waits
//! for the vectors on their way. The measuring of the photos in groups does not, so that plain
//! copies are listed while search still indexes.
//!
//! Nothing is written but under `derived/`, through [`LibrarySimilar`], and nothing goes through
//! the writer thread.

use super::settings::{SimilarSettings, similar_settings};
use super::{Count, Limited, Published, Waiting};
use crate::search::{Speed, vectors_now};
use crate::serve::App;
use fotela_core::search::{LibraryVectors, VectorSpace};
use fotela_core::similar::{Did, Group, LibrarySimilar, SimilarPhoto, near_limit};
use fotela_core::{IndexReader, Result};
use fotela_protocol::{LibraryDoc, LibraryId, Timestamp};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The index is read again at most this long after the last time, unless the worker is woken.
const REFRESH: Duration = Duration::from_secs(2);
/// How long the worker waits for a wake before it looks again.
const AGAIN: Duration = Duration::from_secs(2);
/// While photos are looked at, what is known is published this often: counting it goes through every
/// photo of a library, which for each photo looked at would cost more than the looking.
const TOLD: Duration = Duration::from_millis(500);
/// How long a library rests after something could not be read or written.
const AFTER_AN_ERROR: Duration = Duration::from_secs(60);
/// A library rests after this many errors with no photo finished between them, so that one photo
/// that cannot be had does not hold up the others.
const ERRORS: u32 = 3;
/// The photos timed at a speed before the time one takes is said.
const TIMED: u32 = 20;
/// The same where one takes long and there may be few: those measured at their full size.
const TIMED_MEASURED: u32 = 3;

/// Starts the worker.
pub(crate) fn start(app: Arc<App>) {
    start_keeping(app, None);
}

/// [`start`], making no thumbnail while less than `keep_free` bytes are free: by default the
/// space that uploads keep free.
fn start_keeping(app: Arc<App>, keep_free: Option<u64>) {
    let spawned = std::thread::Builder::new().name("similar".into()).spawn(move || {
        // Asked here, as the writer may be busy with an import when `serve` starts.
        let asked = || app.writer.run(|inst| Ok(inst.tuning().guest_floor_bytes));
        let keep_free = match keep_free.map_or_else(asked, Ok) {
            Ok(keep_free) => keep_free,
            Err(e) => return eprintln!("similar: off: {e}"),
        };
        let mut worker = Worker {
            keep_free,
            ..Worker::default()
        };
        loop {
            worker.turn(&app);
        }
    });
    if let Err(e) = spawned {
        eprintln!("similar: off: the worker cannot be started: {e}");
    }
}

/// One library as the worker holds it.
struct Library {
    similar: LibrarySimilar,
    /// The identity of the vectors it was last given.
    space: Option<String>,
    /// Whether its list was read.
    listed: bool,
    /// Whether the index is to be read again, which waits while the library rests.
    unread: bool,
    /// Whether the groups are to be made again.
    dirty: bool,
    /// Whether what [`LibrarySimilar::groups`] noted is still being measured.
    measuring: bool,
    /// Whether it is the turn of comparing: the two take turns, a photo each, so that groups come
    /// early and the count of photos compared goes on.
    compare_next: bool,
    /// When the groups were last made, and how long it took.
    grouped: Option<(Instant, Duration)>,
    /// The groups and the photos their places are places in, made together.
    photos: Arc<Vec<SimilarPhoto>>,
    groups: Arc<Vec<Group>>,
    rest_until: Option<Instant>,
    errors: u32,
    was_left: bool,
    last_looked: Option<Timestamp>,
}

impl Library {
    fn new(library_id: LibraryId) -> Library {
        Library {
            similar: LibrarySimilar::new(library_id),
            space: None,
            listed: false,
            unread: false,
            dirty: true,
            measuring: false,
            compare_next: false,
            grouped: None,
            photos: Arc::default(),
            groups: Arc::default(),
            rest_until: None,
            errors: 0,
            was_left: true,
            last_looked: None,
        }
    }

    fn resting(&self) -> bool {
        self.rest_until.is_some_and(|until| Instant::now() < until)
    }

    /// How long until the groups may be made again: twice as long as the last time took.
    fn regroup_in(&self) -> Duration {
        self.grouped
            .map_or(Duration::ZERO, |(at, took)| (2 * took).saturating_sub(at.elapsed()))
    }

    /// Whether a photo is to be fingerprinted now. `make`: a missing thumbnail may be made.
    fn has_fingerprinting(&self, make: bool) -> bool {
        !self.resting() && (self.similar.has_fingerprints_left() || (make && self.similar.lacks_thumbnails()))
    }

    /// Notes an error of this library, and rests it after a few.
    fn failed(&mut self, pause: Duration) {
        self.errors += 1;
        if self.errors >= ERRORS {
            self.errors = 0;
            self.rest_until = Some(Instant::now() + pause);
        }
    }

    /// Reads the list again when it is to be, and takes the vectors that can be used now.
    fn refresh(&mut self, app: &App, reader: &IndexReader, id: &LibraryId, space: Option<VectorSpace>) -> Result<()> {
        let identity = space.as_ref().map(|s| s.identity().to_owned());
        if !self.unread && self.listed && identity == self.space {
            return Ok(());
        }
        let vectors = space.map(|s| LibraryVectors::open(&app.viewer, id.clone(), &s)).transpose()?;
        let table = vectors.as_ref().map(LibraryVectors::table);
        self.dirty |= self.similar.refresh(&app.viewer, reader, table)? || identity != self.space;
        self.space = identity;
        self.listed = true;
        self.unread = false;
        Ok(())
    }

    fn regroup(&mut self, reader: &IndexReader) -> Result<()> {
        let began = Instant::now();
        let limit = self.space.as_deref().and_then(near_limit);
        self.groups = Arc::new(self.similar.groups(reader, limit)?);
        self.photos = Arc::clone(self.similar.photos());
        self.grouped = Some((Instant::now(), began.elapsed()));
        self.dirty = false;
        self.measuring = true;
        Ok(())
    }

    /// The next part of comparing or measuring, and which of them; `Nothing` when there is none to
    /// do now.
    fn compare(&mut self, app: &App, reader: &IndexReader, threads: usize, may_compare: bool) -> (Step, Result<Did>) {
        if may_compare && (self.compare_next || !self.measuring) {
            let did = self.similar.compare(&app.viewer, reader, threads);
            self.compare_next = matches!(did, Ok(Did::Part));
            if !matches!(did, Ok(Did::Nothing)) {
                return (Step::Compare, did);
            }
        }
        if self.measuring {
            let did = self.similar.measure(&app.viewer, reader);
            self.compare_next = true;
            if !matches!(did, Ok(Did::Nothing)) {
                return (Step::Measure, did);
            }
            self.measuring = false;
            if may_compare {
                return (Step::Compare, self.similar.compare(&app.viewer, reader, threads));
            }
        }
        (Step::Compare, Ok(Did::Nothing))
    }
}

/// What holds the work back this turn.
#[derive(Clone, PartialEq)]
struct Held {
    paused: bool,
    look_only: bool,
    backup: bool,
    /// A missing thumbnail may be made.
    make: bool,
    /// Faces are being looked for, and the speed is not `full`.
    faces: bool,
    /// Photo workers make the vectors, so that only a library's own are waited for.
    workers: bool,
}

impl Held {
    fn now(app: &App, speed: Speed, keep_free: u64) -> Held {
        let free = app.viewer.derived_space().ok().flatten();
        Held {
            paused: speed == Speed::Paused,
            look_only: app.look_only.is_on() || app.writer.stopped(),
            backup: app.backup.is_running(),
            make: free.is_none_or(|free| free >= keep_free),
            // With photo workers faces are not looked for on this computer.
            faces: speed != Speed::Full && !app.workers.are_set_up() && app.faces.is_looking(),
            workers: app.workers.are_set_up(),
        }
    }

    /// Whether nothing is looked at.
    fn all(&self) -> bool {
        self.paused || self.look_only || self.backup
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Fingerprint,
    Compare,
    Measure,
}

/// The time one photo takes in one step, at one speed.
#[derive(Default)]
struct Pace {
    /// Spent on the photo in hand.
    spent: Duration,
    timed: u32,
    average: Duration,
}

impl Pace {
    fn add(&mut self, took: Duration) {
        self.average = match self.timed {
            0 => took,
            _ => (self.average * 7 + took) / 8,
        };
        self.timed = self.timed.saturating_add(1);
    }

    /// What `photos` take; none when too few were timed to say.
    fn time(&self, photos: u64, enough: u32) -> Option<Duration> {
        match photos {
            0 => Some(Duration::ZERO),
            _ => (self.timed >= enough).then(|| self.average.mul_f64(photos as f64)),
        }
    }
}

#[derive(Default)]
struct Paces {
    fingerprint: Pace,
    compare: Pace,
    measure: Pace,
}

impl Paces {
    fn of(&mut self, step: Step) -> &mut Pace {
        match step {
            Step::Fingerprint => &mut self.fingerprint,
            Step::Compare => &mut self.compare,
            Step::Measure => &mut self.measure,
        }
    }

    fn time(&self, left: Left) -> Option<Duration> {
        let fingerprint = self.fingerprint.time(left.fingerprint, TIMED)?;
        let compare = self.compare.time(left.compare, TIMED)?;
        Some(fingerprint + compare + self.measure.time(left.measure, TIMED_MEASURED)?)
    }
}

/// Photos still to do, of each step.
#[derive(Clone, Copy, Default)]
struct Left {
    fingerprint: u64,
    compare: u64,
    measure: u64,
}

#[derive(Default)]
struct Worker {
    keep_free: u64,
    reader: Option<IndexReader>,
    libraries: HashMap<LibraryId, Library>,
    /// When the index was last read, and whether it changed since.
    refreshed: Option<Instant>,
    stale: bool,
    /// A wake that is not taken up yet.
    woken: bool,
    /// [`super::SimilarDesk::asked`] as it was before the index was last read.
    read: u64,
    chosen: Option<SimilarSettings>,
    paces: Paces,
    /// When it was last published, and what else than photos looked at it was made of.
    told: Option<(Instant, Outside)>,
    /// Whether the work went on since.
    untold: bool,
}

/// What can change what is published though no photo was looked at and no list was read.
#[derive(PartialEq)]
struct Outside {
    held: Held,
    /// Of each library: its vectors on their way, and why others get none.
    vectors: Vec<(LibraryId, u64, Option<Limited>)>,
}

impl Worker {
    fn wait(&mut self, app: &App, at_most: Duration) {
        self.woken |= app.similar.wait_wake(at_most);
    }

    fn turn(&mut self, app: &App) {
        let desk = &app.similar;
        self.woken |= desk.woken(true);
        let asked = desk.asked();
        let documents = app.libraries.now();
        let Some(settings) = similar_settings(app).filter(|s| s.on) else {
            self.libraries.clear();
            self.reader = None;
            self.refreshed = None;
            self.chosen = None;
            self.told = None;
            for doc in documents.iter() {
                desk.publish(&doc.library_id, None);
            }
            desk.made(asked);
            self.woken = false;
            self.wait(app, AGAIN);
            return;
        };
        if self.chosen != Some(settings) {
            self.chosen = Some(settings);
            self.paces = Paces::default();
        }
        let included: Vec<&LibraryDoc> = documents
            .iter()
            .filter(|doc| settings.external || doc.external_root.is_none())
            .collect();
        for doc in documents.iter() {
            if !included.iter().any(|d| d.library_id == doc.library_id) {
                self.libraries.remove(&doc.library_id);
                desk.publish(&doc.library_id, None);
            }
        }
        let mut reader = match self.reader.take().map_or_else(|| app.viewer.reader(), Ok) {
            Ok(reader) => reader,
            Err(e) => {
                eprintln!("similar: {e}; trying again in a minute");
                self.refreshed = None;
                self.wait(app, AFTER_AN_ERROR);
                return;
            }
        };
        match reader.changed() {
            Ok(changed) => self.stale |= changed,
            Err(e) => {
                eprintln!("similar: {e}; trying again in a minute");
                self.refreshed = None;
                self.wait(app, AFTER_AN_ERROR);
                return;
            }
        }
        let woken = std::mem::take(&mut self.woken);
        let again = woken || self.refreshed.is_none_or(|at| self.stale && at.elapsed() >= REFRESH);
        if again {
            self.refreshed = Some(Instant::now());
            self.stale = false;
            self.read = asked;
        }

        // The vectors on their way, of every library that search indexes.
        let on_way: u64 = documents
            .iter()
            .map(|doc| vectors_now(app, &doc.library_id).on_their_way)
            .sum();
        let mut made = true;
        let mut regrouped = false;
        for doc in &included {
            let id = &doc.library_id;
            let library = self.libraries.entry(id.clone()).or_insert_with(|| Library::new(id.clone()));
            library.unread |= again;
            if woken || !library.resting() {
                let space = vectors_now(app, id).space;
                let done = library.refresh(app, &reader, id, space).and_then(|()| {
                    match library.dirty && (woken || library.regroup_in().is_zero()) {
                        true => {
                            regrouped = true;
                            library.regroup(&reader)
                        }
                        false => Ok(()),
                    }
                });
                if let Err(e) = done {
                    say(app, doc, &e, "similar: a library could not be read");
                    library.listed = false;
                    library.rest_until = Some(Instant::now() + AFTER_AN_ERROR);
                }
            }
            made &= library.listed && !library.unread && !library.dirty;
        }

        let held = Held::now(app, settings.speed, self.keep_free);
        let vectors = included.iter().map(|doc| {
            let now = vectors_now(app, &doc.library_id);
            (doc.library_id.clone(), now.on_their_way, now.limited)
        });
        let outside = Outside {
            held: held.clone(),
            vectors: vectors.collect(),
        };
        let told = self.told.as_ref();
        if again || regrouped || told.is_none_or(|(at, before)| *before != outside || (self.untold && at.elapsed() >= TOLD)) {
            self.publish(app, &included, &held, on_way);
            self.told = Some((Instant::now(), outside));
        }
        if made {
            desk.made(self.read);
        }

        if held.all() || !self.work(app, &reader, &included, &held, on_way, settings.speed) {
            if self.untold {
                self.publish(app, &included, &held, on_way);
            }
            let regroup = self.libraries.values().filter(|l| l.dirty && !l.resting());
            let at_most = regroup.map(Library::regroup_in).fold(AGAIN, Duration::min);
            self.wait(app, at_most);
        }
        self.reader = Some(reader);
    }

    /// Does the next part of one photo; false when there is none to do now.
    fn work(
        &mut self,
        app: &App,
        reader: &IndexReader,
        included: &[&LibraryDoc],
        held: &Held,
        on_way: u64,
        speed: Speed,
    ) -> bool {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        let fingerprinting = included
            .iter()
            .find(|doc| self.libraries[&doc.library_id].has_fingerprinting(held.make));
        let mut next = fingerprinting.map(|doc| (*doc, true));
        if next.is_none() && !held.faces {
            next = included
                .iter()
                .find(|doc| {
                    let library = &self.libraries[&doc.library_id];
                    let may = may_compare(app, held, &doc.library_id, on_way);
                    !library.resting() && library.listed && (library.measuring || (may && library.similar.has_comparing_left()))
                })
                .map(|doc| (*doc, false));
        }
        let Some((doc, fingerprint)) = next else {
            return false;
        };
        app.requests.wait_quiet();
        // What was asked meanwhile comes first, and so does what began meanwhile to hold all work.
        if app.similar.woken(false) || Held::now(app, speed, self.keep_free).all() {
            return true;
        }
        let may = may_compare(app, held, &doc.library_id, on_way);
        let Some(library) = self.libraries.get_mut(&doc.library_id) else {
            return false;
        };
        let began = Instant::now();
        let (step, done) = match fingerprint {
            true => (Step::Fingerprint, library.similar.fingerprint(&app.viewer, reader, held.make)),
            false => library.compare(app, reader, speed.threads(cores), may),
        };
        let took = began.elapsed();
        // Also where nothing was done: that a photo lacks a thumbnail is learned then.
        self.untold = true;
        match done {
            Ok(Did::Nothing) => return false,
            Ok(Did::Part) => self.paces.of(step).spent += took,
            Ok(Did::One) => {
                library.errors = 0;
                library.dirty = true;
                let pace = self.paces.of(step);
                let spent = std::mem::take(&mut pace.spent) + took;
                let rested = speed == Speed::Low && {
                    let woken = app.similar.wait_wake(spent);
                    self.woken |= woken;
                    !woken
                };
                pace.add(if rested { 2 * spent } else { spent });
            }
            Err(e) if e.is_storage_away() => {
                say(app, doc, &e, "similar: a photo's storage does not answer");
                let pause = app.mover.as_ref().map_or(AFTER_AN_ERROR, |mover| mover.pause());
                library.failed(pause);
            }
            Err(e) => {
                say(app, doc, &e, "similar: a photo could not be looked at");
                library.failed(AFTER_AN_ERROR);
            }
        }
        true
    }

    /// Publishes every library as it is now, the first in line first.
    fn publish(&mut self, app: &App, included: &[&LibraryDoc], held: &Held, on_way: u64) {
        self.untold = false;
        let fingerprinting = included.iter().any(|doc| {
            let library = self.libraries.get(&doc.library_id);
            library.is_some_and(|l| l.has_fingerprinting(held.make))
        });
        // Of this library and those before it.
        let mut to_do = Left::default();
        for doc in included {
            let id = &doc.library_id;
            let vectors = vectors_now(app, id);
            let own_way = if held.workers { vectors.on_their_way } else { on_way };
            let Some(library) = self.libraries.get_mut(id) else {
                continue;
            };
            if !library.listed {
                continue;
            }
            let counts = library.similar.counts();
            let (prints, prints_total) = counts.fingerprints;
            // A photo whose vector is on its way is not done, and is not one without.
            let coming = if own_way > 0 { counts.without_vector } else { 0 };
            let compared = Count {
                done: counts.compared.0.saturating_sub(coming),
                total: counts.compared.1,
            };
            let lacking = library.similar.lacks_thumbnails();
            let comparing = library.similar.has_comparing_left();
            let left = library.similar.has_fingerprints_left() || lacking || comparing || library.dirty || own_way > 0;
            if library.was_left && !left {
                library.last_looked = Some(now());
            }
            library.was_left = left;
            let waiting = if !left || held.paused {
                None
            } else if held.look_only {
                Some(Waiting::LookOnly)
            } else if held.backup {
                Some(Waiting::Backup)
            } else if lacking && !held.make && !library.similar.has_fingerprints_left() {
                Some(Waiting::DiskFull)
            } else if fingerprinting {
                None
            } else if own_way > 0 {
                Some(Waiting::SearchIndexing(own_way))
            } else if held.faces && (comparing || library.measuring) {
                Some(Waiting::Faces)
            } else {
                None
            };
            let unmeasured = library.space.as_deref().is_some_and(|i| near_limit(i).is_none());
            let limited = match vectors.limited {
                Some(why) if counts.without_vector > 0 => Some(why),
                _ => unmeasured.then_some(Limited::ModelUnmeasured),
            };
            let (measured, measured_total) = counts.measured;
            to_do.fingerprint += prints_total - prints;
            to_do.compare += compared.total - compared.done;
            to_do.measure += measured_total - measured;
            app.similar.publish(
                id,
                Some(Published {
                    photos: Arc::clone(&library.photos),
                    groups: Arc::clone(&library.groups),
                    fingerprints: Count {
                        done: prints,
                        total: prints_total,
                    },
                    compared,
                    measured: Count {
                        done: measured,
                        total: measured_total,
                    },
                    passed_over: counts.passed_over,
                    without_vector: if own_way > 0 { 0 } else { counts.without_vector },
                    waiting,
                    limited,
                    left,
                    time_left: self.paces.time(to_do),
                    last_looked: library.last_looked,
                }),
            );
        }
    }
}

/// Whether no vector is on its way that the comparing of `lib` waits for.
fn may_compare(app: &App, held: &Held, lib: &LibraryId, on_way: u64) -> bool {
    match held.workers {
        true => vectors_now(app, lib).on_their_way == 0,
        false => on_way == 0,
    }
}

fn say(app: &App, doc: &LibraryDoc, e: &fotela_core::Error, what: &str) {
    let name = app.log_name(doc.slug.as_str());
    app.log(&format!("similar: {name}: {e}; trying again later"), what);
}

fn now() -> Timestamp {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    Timestamp::from_unix_seconds(since.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::quiet::PATIENCE;
    use crate::serve::tests::Library as Server;
    use fotela_core::similar::Kind;
    use fotela_protocol::Role;
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};

    const SETTINGS: &str = "/api/admin/similar";

    /// A picture of blocks of grey that `seed` decides: the same seed at another size is a copy.
    fn png(seed: u64, width: u32, height: u32) -> Vec<u8> {
        let grey = |column: u32, row: u32| {
            let cell = seed * 64 + u64::from(row * 8 + column);
            (blake3::hash(&cell.to_le_bytes()).as_bytes()[0] / 2) + 60
        };
        let mut raw = Vec::new();
        for y in 0..height {
            raw.push(0);
            for x in 0..width {
                let g = grey(x * 8 / width, y * 6 / height);
                raw.extend_from_slice(&[g, g, g]);
            }
        }
        let mut packed = vec![0x78, 0x01];
        let blocks = raw.chunks(65_535).count();
        for (i, block) in raw.chunks(65_535).enumerate() {
            packed.push(u8::from(i + 1 == blocks));
            let length = block.len() as u16;
            packed.extend_from_slice(&length.to_le_bytes());
            packed.extend_from_slice(&(!length).to_le_bytes());
            packed.extend_from_slice(block);
        }
        let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), &byte| {
            let a = (a + u32::from(byte)) % 65_521;
            (a, (b + a) % 65_521)
        });
        packed.extend_from_slice(&(b << 16 | a).to_be_bytes());

        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8], data: &[u8]| {
            png.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let body = [kind, data].concat();
            let crc = !body.iter().fold(!0u32, |mut crc, &byte| {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
                }
                crc
            });
            png.extend_from_slice(&body);
            png.extend_from_slice(&crc.to_be_bytes());
        };
        let header = [&width.to_be_bytes()[..], &height.to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
        chunk(b"IHDR", &header);
        chunk(b"IDAT", &packed);
        chunk(b"IEND", &[]);
        png
    }

    fn admin() -> Vec<crate::serve::tests::Person> {
        vec![(1, Role::Administrator, vec![])]
    }

    /// A server with the worker, and an administrator. `family` and `trips` have one photo each.
    struct World {
        lib: Server,
        token: String,
        src: tempfile::TempDir,
    }

    impl World {
        fn new() -> World {
            World::of(Server::new(admin()), 0)
        }

        fn of(lib: Server, keep_free: u64) -> World {
            let token = lib.session(1);
            start_keeping(lib.app.clone(), Some(keep_free));
            World {
                lib,
                token,
                src: tempfile::tempdir().unwrap(),
            }
        }

        fn post(&self, path: &str, body: Value) -> u16 {
            self.lib.send("POST", path, &self.token, Some(&body.to_string())).0
        }

        #[track_caller]
        fn choose(&self, body: Value) {
            assert_eq!(self.post(SETTINGS, body.clone()), 200, "{body}");
        }

        #[track_caller]
        fn import(&self, slug: &'static str, photos: &[(&str, Vec<u8>)]) {
            let folder = tempfile::tempdir_in(self.src.path()).unwrap().keep();
            for (name, bytes) in photos {
                std::fs::write(folder.join(name), bytes).unwrap();
            }
            self.lib.app.writer.run_mut(move |inst| inst.import(slug, &folder)).unwrap();
        }

        /// `n` photos in `family`, none like another.
        #[track_caller]
        fn more(&self, n: u64) {
            let photos: Vec<(String, Vec<u8>)> = (0..n).map(|i| (format!("{i}.png"), png(100 + i, 320, 240))).collect();
            let photos: Vec<(&str, Vec<u8>)> = photos.iter().map(|(name, b)| (name.as_str(), b.clone())).collect();
            self.import("family", &photos);
        }

        /// A photo and a smaller copy of it in `family`.
        #[track_caller]
        fn copies(&self) {
            self.import("family", &[("a.png", png(1, 640, 480)), ("b.png", png(1, 320, 240))]);
        }

        fn id(&self, slug: &str) -> LibraryId {
            self.lib.app.libraries.find(slug).unwrap().library_id
        }

        fn published(&self, slug: &str) -> Option<Arc<Published>> {
            self.lib.app.similar.published(&self.id(slug))
        }

        /// Waits until what is published of `slug` is so.
        #[track_caller]
        fn until(&self, slug: &str, what: &str, done: impl Fn(&Published) -> bool) -> Arc<Published> {
            let began = Instant::now();
            loop {
                let now = self.published(slug);
                if let Some(p) = now.as_ref().filter(|p| done(p)) {
                    return p.clone();
                }
                let seen = now.map(|p| (p.fingerprints, p.compared, p.waiting, p.limited, p.left, p.groups.len()));
                assert!(began.elapsed() < Duration::from_secs(60), "{what}: {seen:?}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// Waits until a turn that began after this call has published.
        #[track_caller]
        fn turned(&self) {
            let desk = &self.lib.app.similar;
            desk.changed();
            let asked = desk.asked();
            desk.fresh(Duration::from_secs(60));
            assert!(super::super::lock(&desk.wake).made >= asked, "the worker does not turn");
        }

        /// The entries kept of the library in the folder `slug`.
        fn entries(&self, slug: &str) -> usize {
            let folder = Path::new(&self.lib.app.started.data_dir).join(format!("derived/{slug}/similar-v1"));
            fn count(dir: &Path) -> usize {
                let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
                entries.map(|e| if e.path().is_dir() { count(&e.path()) } else { 1 }).sum()
            }
            count(&folder)
        }
    }

    #[test]
    fn the_time_left_goes_by_the_pace_of_each_step() {
        let mut paces = Paces::default();
        for _ in 0..TIMED {
            paces.fingerprint.add(Duration::from_millis(10));
        }
        let left = |fingerprint, compare, measure| Left {
            fingerprint,
            compare,
            measure,
        };
        assert_eq!(paces.time(left(100, 0, 0)), Some(Duration::from_secs(1)));
        // How fast fingerprints are made says nothing about the other steps.
        assert_eq!(paces.time(left(0, 100, 0)), None);
        assert_eq!(paces.time(left(100, 0, 1)), None);
        for _ in 0..TIMED {
            paces.compare.add(Duration::from_millis(500));
        }
        for _ in 0..TIMED_MEASURED {
            paces.measure.add(Duration::from_secs(2));
        }
        assert_eq!(paces.time(left(100, 100, 10)), Some(Duration::from_secs(71)));
        assert_eq!(paces.time(Left::default()), Some(Duration::ZERO));
    }

    #[test]
    fn nothing_is_looked_at_before_it_is_started() {
        let at = World::new();
        at.copies();
        at.turned();
        assert!(at.published("family").is_none() && at.published("trips").is_none());
        assert_eq!(at.entries("family") + at.entries("trips"), 0);
        at.choose(json!({ "speed": "full" }));
        at.turned();
        assert!(at.published("family").is_none(), "a speed alone does not start it");

        at.choose(json!({ "on": true }));
        at.until("family", "it is looked at", |p| p.fingerprints.done == 3);
        assert_eq!(at.entries("family"), 3);
    }

    #[test]
    fn pausing_stops_after_the_part_in_hand() {
        let at = World::new();
        at.more(6);
        // Every part waits for this request, so that the pause is chosen with most still to do.
        let asked = at.lib.app.requests.asked();
        at.choose(json!({ "on": true, "speed": "full" }));
        at.until("family", "the first photo", |p| p.fingerprints.done >= 1);
        at.choose(json!({ "speed": "paused" }));
        at.turned();
        let paused = at.published("family").unwrap();
        assert!(paused.fingerprints.done < paused.fingerprints.total);
        assert!(paused.left && paused.waiting.is_none());
        drop(asked);
        // A part takes milliseconds now: a second is room for many.
        std::thread::sleep(Duration::from_secs(1));
        at.turned();
        assert_eq!(at.published("family").unwrap().fingerprints, paused.fingerprints);
        assert_eq!(at.published("trips").unwrap().fingerprints.done, 0);

        at.choose(json!({ "speed": "full" }));
        at.until("trips", "the rest", |p| p.fingerprints.done == 1);
    }

    #[test]
    fn a_request_is_answered_between_two_parts_of_the_work() {
        let at = World::new();
        let asked = at.lib.app.requests.asked();
        let began = Instant::now();
        at.choose(json!({ "on": true, "speed": "full" }));
        // A request is answered while the work stands back for the one held.
        assert_eq!(at.lib.get(SETTINGS, &at.token).0, 200);
        at.until("family", "the first photo", |p| p.fingerprints.done == 1);
        // Two parts came before it, each after the wait.
        assert!(began.elapsed() >= 2 * PATIENCE, "{:?}", began.elapsed());
        drop(asked);
    }

    #[test]
    fn a_long_request_does_not_stop_the_work() {
        let at = World::new();
        let _asked = at.lib.app.requests.asked();
        at.choose(json!({ "on": true, "speed": "full" }));
        at.until("family", "family", |p| p.fingerprints.done == 1);
        at.until("trips", "trips", |p| p.fingerprints.done == 1);
    }

    #[test]
    fn plain_copies_are_found_while_search_indexes() {
        // Search is being checked for good here, so every library's vectors are on their way.
        let at = World::new();
        at.copies();
        at.choose(json!({ "on": true, "speed": "full" }));
        let p = at.until("family", "the copies", |p| !p.groups.is_empty());
        assert_eq!(p.groups.len(), 1);
        assert_eq!(p.groups[0].cluster.kind, Kind::Copies);
        assert_eq!(p.groups[0].cluster.photos.len(), 2);
        let p = at.until("family", "the wait", |p| p.waiting == Some(Waiting::SearchIndexing(2)));
        assert!(p.left && p.last_looked.is_none());
        assert_eq!((p.compared.done, p.compared.total, p.without_vector), (0, 3, 0));
    }

    #[test]
    fn it_stops_making_thumbnails_when_the_disk_is_nearly_full() {
        let lib = Server::new(admin());
        let reader = lib.app.viewer.reader().unwrap();
        let family = lib.app.libraries.find("family").unwrap().library_id;
        let mut similar = LibrarySimilar::new(family);
        similar.refresh(&lib.app.viewer, &reader, None).unwrap();
        let first = similar.photos()[0].asset_id.clone();
        lib.app.viewer.thumbnail(&first, fotela_core::ThumbSize::Tile).unwrap();
        let at = World::of(lib, u64::MAX);
        at.more(2);
        at.choose(json!({ "on": true, "speed": "full" }));
        // Not on Windows is the free space known, and there every thumbnail is made.
        if at.lib.app.viewer.derived_space().unwrap().is_none() {
            eprintln!("the free space is not known here: NOT TESTED");
            return;
        }
        let p = at.until("family", "the wait", |p| p.waiting == Some(Waiting::DiskFull));
        assert_eq!((p.fingerprints.done, p.fingerprints.total), (1, 3));
        assert!(p.left);
        assert_eq!(at.entries("family"), 1);
        assert_eq!(at.entries("trips"), 0);
    }

    /// An external library `shoebox` over a folder with a photo and a copy of it, scanned.
    fn shoebox(at: &World) -> PathBuf {
        let folder = at.src.path().join("shoebox");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("c.png"), png(2, 640, 480)).unwrap();
        std::fs::write(folder.join("d.png"), png(2, 320, 240)).unwrap();
        let made = at.post("/api/admin/libraries", json!({ "slug": "shoebox", "external_root": folder }));
        assert_eq!(made, 201);
        assert_eq!(at.post("/api/admin/libraries/shoebox/scan", json!({ "full": false })), 202);
        let began = Instant::now();
        while at.lib.app.jobs.hold().is_err() {
            assert!(began.elapsed() < Duration::from_secs(60), "the scan does not end");
            std::thread::sleep(Duration::from_millis(20));
        }
        folder
    }

    #[test]
    fn an_external_library_is_looked_at_only_when_included() {
        let at = World::new();
        shoebox(&at);
        at.choose(json!({ "on": true, "speed": "full" }));
        at.until("trips", "the libraries of fotela", |p| p.fingerprints.done == 1);
        at.turned();
        assert!(at.published("shoebox").is_none());
        assert_eq!(at.entries("shoebox"), 0);

        at.choose(json!({ "external": true }));
        at.until("shoebox", "the external one", |p| p.fingerprints.done == 2);
        assert_eq!(at.entries("shoebox"), 2);
    }

    #[test]
    fn leaving_external_libraries_out_hides_their_groups_and_keeps_what_was_found() {
        let at = World::new();
        shoebox(&at);
        at.choose(json!({ "on": true, "speed": "full", "external": true }));
        at.until("shoebox", "its copies", |p| p.groups.len() == 1);
        at.choose(json!({ "external": false }));
        at.turned();
        assert!(at.published("shoebox").is_none());
        assert!(at.published("family").is_some());
        assert_eq!(at.entries("shoebox"), 2);

        at.choose(json!({ "external": true }));
        at.until("shoebox", "its copies again", |p| p.groups.len() == 1);
    }

    #[cfg(unix)]
    mod with_search {
        use super::*;
        use crate::serve::tests::Searching;
        use fotela_job::{Can, Job, Made, Pack};
        use fotela_media::testkit::worker::{self, Said, StandIn, TOKEN};
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicBool, Ordering};

        /// A search helper with one pack, installed while a file `installed` is beside it. It
        /// fails on a picture 333 pixels wide.
        fn helper() -> (tempfile::TempDir, PathBuf) {
            use std::os::unix::fs::PermissionsExt;
            let script = r#"#!/usr/bin/perl
use strict;
use warnings;
use File::Basename;
my $dir = dirname($0);
binmode STDIN;
binmode STDOUT;
$| = 1;
while (my $line = <STDIN>) {
  if ($line =~ /"hello"/) {
    my $installed = -e "$dir/installed" ? 'true' : 'false';
    print '{"helper":"0","pipeline":"p","memory":17179869184,"packs":[{"id":"eg2q8","name":"eg2q8","family":"eg2","dim":8,"licence":"Apache-2.0","size":1,"identity":"eg2q8-1","previous":[],"installed":' . $installed . "}]}\n";
  } elsif ($line =~ /"load"/) {
    print '{"identity":"eg2q8-1","dim":8}' . "\n";
  } elsif ($line =~ /"threads":(\d+)/) {
    print "{\"threads\":$1}\n";
  } elsif ($line =~ /"photo":\[(\d+),(\d+)\]/) {
    my $width = $1;
    my ($left) = $line =~ /"bytes":(\d+)/;
    while ($left > 0) { my $read = read(STDIN, my $bytes, $left); die "short" unless $read; $left -= $read; }
    if ($width == 333) { print '{"error":"cannot describe it"}' . "\n"; next; }
    print '{"identity":"eg2q8-1","vector":[1,0,0,0,0,0,0,0]}' . "\n";
  } elsif ($line =~ /"text"/) {
    print '{"identity":"eg2q8-1","vector":[1,0,0,0,0,0,0,0]}' . "\n";
  } else {
    print '{"error":"not understood"}' . "\n";
  }
}
"#;
            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join("fotela-search");
            std::fs::write(&program, script).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            (dir, program)
        }

        fn searching(installed: bool, workers: Vec<fotela_core::WorkerSettings>) -> (World, tempfile::TempDir) {
            let (dir, program) = helper();
            if installed {
                std::fs::write(dir.path().join("installed"), "").unwrap();
            }
            let search = Searching {
                program,
                shared: None,
                workers,
                left: None,
            };
            (World::of(Server::searching(admin(), search), 0), dir)
        }

        /// Everything is done, and said to be limited so.
        #[track_caller]
        fn done_without(at: &World, why: Limited, without: u64) {
            let what = format!("done with {why:?}");
            let p = at.until("family", &what, |p| {
                !p.left && p.limited == Some(why) && p.without_vector == without
            });
            assert_eq!(p.waiting, None);
            assert_eq!(p.compared.done, p.compared.total);
            assert!(p.last_looked.is_some());
            assert_eq!(p.groups.len(), 1, "plain copies are found all the same");
        }

        #[test]
        fn it_does_not_wait_for_search_that_is_paused_off_or_passed_the_photo_over() {
            let (off, _dir) = searching(false, Vec::new());
            off.copies();
            off.choose(json!({ "on": true, "speed": "full" }));
            done_without(&off, Limited::SearchOff, 3);

            let (paused, _dir) = searching(true, Vec::new());
            assert_eq!(paused.post("/api/admin/search/indexing", json!({ "speed": "paused" })), 200);
            paused.copies();
            paused.choose(json!({ "on": true, "speed": "full" }));
            let without = |p: &Published| p.limited == Some(Limited::SearchPaused) && !p.left;
            let p = paused.until("family", "done while search is paused", without);
            assert_eq!((p.waiting, p.groups.len()), (None, 1));

            let (passed, _dir) = searching(true, Vec::new());
            passed.copies();
            passed.import("family", &[("odd.png", png(3, 333, 250))]);
            passed.choose(json!({ "on": true, "speed": "full" }));
            done_without(&passed, Limited::SearchPassedOver, 1);
        }

        #[test]
        fn with_photo_workers_it_waits_for_their_vectors_only() {
            let stand_in = StandIn::start();
            stand_in.offers(Can {
                search: vec![Pack {
                    id: "eg2q8".into(),
                    dim: 8,
                    identity: "eg2q8-1".into(),
                    previous: Vec::new(),
                }],
                ..worker::can()
            });
            // While `hold` is set, the jobs for the photos in `held` are not answered.
            let hold = Arc::new(AtomicBool::new(false));
            let held = Arc::new(Mutex::new(Vec::<String>::new()));
            let (holding, which) = (hold.clone(), held.clone());
            stand_in.answers(move |job: &Job, original: &[u8]| {
                while holding.load(Ordering::SeqCst) && which.lock().unwrap().contains(&job.hash) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let vector: Vec<u8> = (worker::vector_as_long(&job.hash, 8).iter())
                    .flat_map(|x| x.to_le_bytes())
                    .collect();
                let as_long = |said| match said {
                    Said::Made(made @ Made::Vector { .. }, _) => Said::Made(made, vector.clone()),
                    other => other,
                };
                worker::honest(job, original).into_iter().map(as_long).collect()
            });
            let token = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(token.path(), TOKEN).unwrap();
            let settings = fotela_core::WorkerSettings {
                address: stand_in.address.clone(),
                fingerprint: stand_in.fingerprint.clone(),
                token_file: token.path().to_owned(),
                connections: 1,
            };
            let (at, _dir) = searching(true, vec![settings]);
            let on_way = |slug: &str| vectors_now(&at.lib.app, &at.id(slug)).on_their_way;
            let until_way = |family: u64, trips: u64| {
                let began = Instant::now();
                while (on_way("family"), on_way("trips")) != (family, trips) {
                    assert!(began.elapsed() < Duration::from_secs(60), "the vectors do not come");
                    std::thread::sleep(Duration::from_millis(20));
                }
            };
            until_way(0, 0);

            let late = png(4, 320, 240);
            held.lock().unwrap().push(blake3::hash(&late).to_hex().to_string());
            hold.store(true, Ordering::SeqCst);
            at.import("trips", &[("late.png", late)]);
            until_way(0, 1);
            at.choose(json!({ "on": true, "speed": "full" }));
            at.until("family", "family is done", |p| {
                !p.left && p.waiting.is_none() && p.compared.done == 1
            });
            let trips = at.until("trips", "trips waits", |p| p.waiting == Some(Waiting::SearchIndexing(1)));
            assert_eq!(
                (trips.compared.done, trips.compared.total),
                (0, 2),
                "its own are not compared either"
            );

            hold.store(false, Ordering::SeqCst);
            at.until("trips", "trips is done", |p| !p.left && p.compared.done == 2);
        }
    }
}
