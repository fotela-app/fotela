//! Faces in `serve` (the face-clustering change): one background worker
//! finds faces on the photos of the libraries that have them on and keeps a
//! proposal of who is who, and the routes answer from what it published.
//!
//! The worker is a thread of its own, neither the writer thread nor a job of
//! the administrator's desk: it writes face data under `derived/` (through
//! [`LibraryFaces`]) and, through the writer thread, which faces are matched
//! to a named person ([`Library::keep_matches`]), and reads the index through
//! a connection of its own. It checks the helper after the server answers,
//! looks at a few photos of one library at a time, each once no request is
//! being answered and none has been for [`QUIET`](crate::quiet::QUIET), and recomputes a library's
//! proposal after new faces or a change to the index, no more often than
//! the last one took to make allows. A helper that keeps failing turns faces
//! off until it passes its check again, [`RECHECK`] later; one photo that
//! makes it fail twice is passed over until the server starts again.
//!
//! What the routes read is published whole, per library ([`Published`]):
//! nothing the worker holds is shared.

use crate::auth::Identity;
use crate::places::on_writer;
use crate::serve::{App, Failure, Path, Query, blocking, only_keys};
use crate::workers::{Came, Desk, Key, Thing};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::faces::{
    AssetFaces, FaceDecision, FaceDecisions, FaceEngine, FaceHelper, FaceModel, FaceSettings, Group, LibraryFaces, Looked,
    Person, Proposal, Verdict, difference, face_jpeg, matches, shown_faces, this_helper,
};
use fotela_core::family::{Actor, member_views, readable};
use fotela_core::{IndexReader, ThumbSize, Viewer};
use fotela_protocol::journal::{FaceBox, FaceRef};
use fotela_protocol::{LibraryId, MemberId, Op};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

/// Photos of one library looked at before the next library's turn.
const TURN: usize = 4;
/// How often the index is looked at for new photos and decisions while it changes.
const REFRESH: Duration = Duration::from_secs(2);
/// After this many photos in a row the helper failed on, faces are off until it passes again...
const FAILURES: u32 = 5;
/// ...which it is asked to do this long after.
const RECHECK: Duration = Duration::from_secs(600);
/// When a person did something, a proposal is not remade sooner than this after the last one, so
/// that answers given faster are taken in together and the time between goes to finding faces. It
/// spaces proposals and delays no answer that comes after a pause: that one is taken in at once.
/// One proposal of a real library of 905 photos took 15 ms (release build, 2026-12-07).
const SOON: Duration = Duration::from_millis(300);
/// Nor sooner than this after photos were looked at.
const LATER: Duration = Duration::from_secs(5);
/// The helper is ended after this long with nothing to do, to give its memory back.
const REST: Duration = Duration::from_secs(60);
/// Matches written in one job of the writer, which other writes wait for. 2,000 take it a few
/// hundredths of a second.
const MATCHES_AT_ONCE: usize = 2000;
/// Matches that could not be written (the server is look only, say) are tried again this long after.
const KEEP_AGAIN: Duration = Duration::from_secs(60);
/// A group in the queue lists this many of its faces at most.
const GROUP_FACES: usize = 24;
/// A group of fewer photos than this is asked about apart, in the queue's `few`: in a family's
/// library such a group is mostly strangers and acquaintances. On one real library (905 photos,
/// 2026-12-07) groups of 3 and 4 photos were the most common sizes, 6 and 9 of 73 groups, and every
/// size from 5 on had 4 groups or fewer.
const FEW_FROM: usize = 5;

/// Whether a group is one of a few photos, by its size in the proposal: answering some of its
/// faces does not move it to the other list.
fn few(group: &Group) -> bool {
    group.faces.len() < FEW_FROM
}

/// Where the face model stands for the whole server.
#[derive(Clone)]
enum Engine {
    /// The check runs (it starts once the server answers).
    Checking,
    /// The helper passed with these models.
    Ready(Arc<FaceEngine>),
    /// No helper, SFace failed its check, or the helper kept failing.
    Off(Off),
}

/// Why faces are off for the whole server.
#[derive(Clone, Copy)]
enum Off {
    /// No folder to look for the helper in.
    NoHelper,
    /// SFace, which every other model needs beside it, failed its check.
    Check,
    /// The helper failed on photo after photo.
    Failing,
}

/// A library's faces as the routes see them, replaced whole.
pub(crate) struct Published {
    model: FaceModel,
    version: String,
    done: u64,
    total: u64,
    /// Photos are left to look at, or faces were found that the proposal is not made from yet.
    running: bool,
    proposal: Arc<Proposal>,
    /// The decisions the proposal was made from, as the index gave them: the
    /// queue is `current` while the index gives the same.
    decisions: Arc<FaceDecisions>,
    /// The boxes found, each with whether it is clear enough to ask about, by asset.
    found: Arc<HashMap<String, Vec<(FaceBox, bool)>>>,
    /// The person each face is suggested for.
    suggested: Arc<HashMap<FaceRef, String>>,
}

/// The faces of every library, between the worker and the routes.
pub(crate) struct FaceDesk {
    helper: Option<FaceHelper>,
    engine: RwLock<Engine>,
    /// Held by whoever checks the helper, or puts a model there or takes one away.
    changing: Mutex<()>,
    published: RwLock<HashMap<LibraryId, Arc<Published>>>,
    /// Set by [`FaceDesk::changed`]; the worker takes it.
    woken: Mutex<bool>,
    wake: Condvar,
}

impl FaceDesk {
    /// The helper beside the executable (or in `FOTELA_FACES_DIR`), which finds downloaded
    /// models in `more`; it is checked by [`start`], not here.
    pub(crate) fn new(more: &std::path::Path) -> FaceDesk {
        FaceDesk::with(this_helper().map(|helper| helper.with_more_models(more)))
    }

    pub(crate) fn with(helper: Option<FaceHelper>) -> FaceDesk {
        FaceDesk {
            helper,
            engine: RwLock::new(Engine::Checking),
            changing: Mutex::new(()),
            published: RwLock::new(HashMap::new()),
            woken: Mutex::new(false),
            wake: Condvar::new(),
        }
    }

    /// Something a person did may change what to ask them: look soon.
    pub(crate) fn changed(&self) {
        *self.woken.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.wake.notify_all();
    }

    fn engine(&self) -> Engine {
        self.engine.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn set_engine(&self, engine: Engine) {
        let before = std::mem::replace(&mut *self.engine.write().unwrap_or_else(|p| p.into_inner()), engine);
        // Its helper holds the plans of models that may not be used any more: the memory goes now.
        if let Engine::Ready(before) = before {
            before.rest();
        }
    }

    pub(crate) fn changing(&self) -> std::sync::MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether the check at the start has not ended yet.
    pub(crate) fn is_checking(&self) -> bool {
        matches!(self.engine(), Engine::Checking)
    }

    /// Whether `model`'s file is beside the helper, so that nothing here put it there.
    pub(crate) fn ships(&self, model: FaceModel) -> bool {
        self.helper.as_ref().is_some_and(|h| h.ships(model))
    }

    /// Whether the helper could use another model if its file were there.
    pub(crate) fn takes_models(&self) -> bool {
        self.helper.as_ref().is_some_and(|h| h.program().is_file())
            && matches!(self.engine(), Engine::Checking | Engine::Ready(_))
    }

    /// Checks the models there are now while the ones in use go on, and uses those that pass;
    /// says whether `model` did. The caller holds [`FaceDesk::changing`].
    pub(crate) fn take_up(&self, model: FaceModel) -> Result<(), String> {
        let helper = self.helper.as_ref().ok_or("there is no folder to look for fotela-faces in")?;
        let engine = helper.works()?;
        if engine.version(model).is_none() {
            return Err(helper
                .check(model)
                .err()
                .unwrap_or_else(|| "it passed only when asked again".into()));
        }
        self.set_engine(Engine::Ready(Arc::new(engine)));
        self.changed();
        Ok(())
    }

    /// Stops using `model`, whose file is gone. The caller holds [`FaceDesk::changing`].
    pub(crate) fn give_up(&self, model: FaceModel) {
        if let Engine::Ready(engine) = self.engine() {
            let others = engine.models().iter().filter(|(m, _)| *m != model).cloned().collect();
            self.set_engine(Engine::Ready(Arc::new(engine.helper().checked_before(others))));
        }
        self.changed();
    }

    /// Why the helper beside fotela cannot use `model`, for people; `None` when it can: it passed its
    /// check, or, while the check runs, its files are there.
    fn unavailable(&self, model: FaceModel) -> Option<&'static str> {
        let missing = || !self.helper.as_ref().is_some_and(|h| h.has(model));
        let no_helper = !self.helper.as_ref().is_some_and(|h| h.program().is_file());
        match self.engine() {
            Engine::Ready(engine) if engine.version(model).is_some() => None,
            Engine::Off(Off::NoHelper) => Some("The face helper that comes with fotela is not beside it."),
            _ if no_helper => Some("The face helper that comes with fotela is not beside it."),
            _ if missing() => Some("Its model file is not on this server."),
            Engine::Checking => None,
            Engine::Off(Off::Check) if model != FaceModel::SFace => {
                Some("Faces are off: sface, which every model needs, did not pass its check.")
            }
            Engine::Ready(_) | Engine::Off(Off::Check) => Some("It did not find the known faces correctly when it was checked."),
            Engine::Off(Off::Failing) => {
                Some("The face helper failed on photo after photo; it is checked again within ten minutes.")
            }
        }
    }

    /// Whether the helper beside fotela still has photos to look at.
    pub(crate) fn is_looking(&self) -> bool {
        let published = self.published.read().unwrap_or_else(|p| p.into_inner());
        matches!(self.engine(), Engine::Ready(_)) && published.values().any(|p| p.done < p.total)
    }

    fn published(&self, lib: &LibraryId) -> Option<Arc<Published>> {
        self.published.read().unwrap_or_else(|p| p.into_inner()).get(lib).cloned()
    }

    /// Photos looked at under `model`, of how many, and whether more are; `usable`: it can look.
    pub(crate) fn progress(&self, lib: &LibraryId, model: &str, usable: bool) -> (u64, u64, bool) {
        let published = self.published(lib).filter(|p| usable && p.model.name() == model);
        published.map_or((0, 0, usable), |p| (p.done, p.total, p.running))
    }

    fn publish(&self, lib: &LibraryId, published: Option<Published>) {
        let mut all = self.published.write().unwrap_or_else(|p| p.into_inner());
        match published {
            Some(p) => all.insert(lib.clone(), Arc::new(p)),
            None => all.remove(lib),
        };
    }

    /// Whether [`FaceDesk::changed`] came since it was last taken; `take`
    /// takes it.
    fn woken(&self, take: bool) -> bool {
        let mut woken = self.woken.lock().unwrap_or_else(|p| p.into_inner());
        if take { std::mem::take(&mut *woken) } else { *woken }
    }

    /// Waits for [`FaceDesk::changed`] or `at_most`, and says whether it came.
    fn wait_wake(&self, at_most: Duration) -> bool {
        let woken = self.woken.lock().unwrap_or_else(|p| p.into_inner());
        let (mut woken, _) = self
            .wake
            .wait_timeout_while(woken, at_most, |w| !*w)
            .unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut *woken)
    }
}

/// Why `model` cannot be used, for people; `None` when it can. With photo workers it is theirs, and
/// while none was reached yet it is taken to be there.
pub(crate) fn unavailable(app: &App, model: FaceModel) -> Option<&'static str> {
    if !app.workers.are_set_up() {
        return app.faces.unavailable(model);
    }
    let lacks = app.workers.any_was_reached() && !app.workers.offers_faces(model.name());
    lacks.then_some("No photo worker has this face model.")
}

/// The model a library's record names; `sface` when none does, `None` for
/// one this build does not know.
pub(crate) fn model_of(recorded: Option<&str>) -> Option<FaceModel> {
    let name = recorded.unwrap_or(FaceModel::SFace.name());
    FaceModel::ALL.into_iter().find(|m| m.name() == name)
}

/// Starts the worker: the helper's check first, then the libraries.
pub(crate) fn start(app: Arc<App>) {
    let spawned = std::thread::Builder::new().name("faces".into()).spawn(move || {
        app.face_models.open();
        let mut worker = Worker::default();
        loop {
            worker.turn(&app);
        }
    });
    if let Err(e) = spawned {
        eprintln!("faces: off: the worker cannot be started: {e}");
    }
}

/// What the worker keeps of one library.
struct Library {
    faces: LibraryFaces,
    version: String,
    /// What the proposal is made of changed since it was last made.
    dirty: bool,
    /// Faces were found since it was last made: until it is made again, there may be more to ask.
    unproposed: bool,
    /// A person did something: remake it soon.
    soon: bool,
    /// When it was last made, and how long that took.
    made: Option<(Instant, Duration)>,
    proposal: Arc<Proposal>,
    decisions: Arc<FaceDecisions>,
    found: Arc<HashMap<String, Vec<(FaceBox, bool)>>>,
    suggested: Arc<HashMap<FaceRef, String>>,
    /// Times the helper failed on the photo that is next.
    failed: u32,
    /// Its photos have been listed once.
    listed: bool,
    /// The matches of the last proposal could not be written: when to try again.
    keep_at: Option<Instant>,
}

#[derive(Default)]
struct Worker {
    reader: Option<IndexReader>,
    libraries: HashMap<LibraryId, Library>,
    refreshed: Option<Instant>,
    /// The index changed since the libraries were last listed: kept until
    /// they are, however soon after the last listing the change came.
    stale: bool,
    /// Photos in a row the helper failed on.
    failures: u32,
    /// When faces were turned off for failing, to check the helper again.
    off_since: Option<Instant>,
    /// When the helper was last asked something.
    worked: Option<Instant>,
}

/// Who looks at the photos.
#[derive(Clone, Copy)]
enum Eyes<'a> {
    /// The helper beside fotela.
    Here(&'a FaceEngine),
    /// The photo workers: this thread says which photos lack their faces, and keeps what comes back.
    Workers,
    Nobody,
}

impl Worker {
    fn turn(&mut self, app: &App) {
        let desk = &app.faces;
        if app.workers.are_set_up() {
            // No helper is started beside `serve`, nor when a worker cannot be reached.
            return self.round(app, Eyes::Workers, None);
        }
        let engine = match desk.engine() {
            Engine::Off(Off::Check | Off::Failing) if self.off_since.is_some_and(|t| t.elapsed() >= RECHECK) => {
                self.off_since = None;
                self.check(desk);
                return;
            }
            Engine::Checking => {
                self.check(desk);
                return;
            }
            Engine::Ready(engine) => Some(engine),
            Engine::Off(_) => None,
        };
        let eyes = engine.as_deref().map_or(Eyes::Nobody, Eyes::Here);
        self.round(app, eyes, engine.as_deref());
    }

    fn round(&mut self, app: &App, eyes: Eyes, engine: Option<&FaceEngine>) {
        let desk = &app.faces;
        match self.step(app, eyes) {
            Ok(None) => {}
            Ok(Some(wait)) => {
                if let Some(engine) = engine
                    && engine.awake()
                    && self.worked.is_none_or(|t| t.elapsed() >= REST)
                {
                    engine.rest();
                }
                if desk.wait_wake(wait) {
                    self.wake_all();
                }
            }
            Err(e) => {
                // A cache that cannot be read or written now may be later; nothing
                // here is the truth, and nothing stops the server.
                eprintln!("faces: {e}; trying again in a minute");
                self.reader = None;
                std::thread::sleep(Duration::from_secs(60));
            }
        }
    }

    fn wake_all(&mut self) {
        // The index is read again at once, and the proposals remade soon.
        self.refreshed = None;
        for library in self.libraries.values_mut() {
            library.soon = true;
        }
    }

    /// Runs the helper's check, and, when it fails, checks again [`RECHECK`] later.
    fn check(&mut self, desk: &FaceDesk) {
        check(desk);
        if matches!(desk.engine(), Engine::Off(Off::Check)) {
            self.off_since = Some(Instant::now());
        }
    }

    /// One round: the libraries' settings, new photos, a few looked at, the
    /// proposals that are due. `None` when there is more to do at once, or
    /// how long to wait for something to do.
    fn step(&mut self, app: &App, eyes: Eyes) -> fotela_core::Result<Option<Duration>> {
        let desk = &app.faces;
        let viewer = &app.viewer;
        // Something was done while photos were being looked at, with no wait
        // between rounds to hear of it.
        if desk.woken(true) {
            self.wake_all();
        }
        if self.reader.is_none() {
            self.reader = Some(viewer.reader()?);
            self.refreshed = None;
        }
        let reader = self.reader.as_mut().expect("opened above");
        self.stale |= reader.changed()?;
        let due = self.refreshed.is_none_or(|t| t.elapsed() >= REFRESH);
        let refresh = due && (self.stale || self.refreshed.is_none());
        let reader = self.reader.as_ref().expect("opened above");

        // Which libraries have faces on, with which model.
        let mut on: Vec<LibraryId> = Vec::new();
        for doc in app.libraries.now().iter() {
            let lib = &doc.library_id;
            let settings = reader.face_settings(lib)?;
            if !settings.enabled && reader.has_face_matches(lib)? {
                let of = lib.clone();
                // Refused while the server is look only: they stay until it is not.
                let _ = on_writer(app, move |inst| inst.face_matches_clear(&of));
            }
            let model = model_of(settings.model.as_deref());
            let in_use = (self.libraries.get(lib))
                .filter(|l| Some(l.faces.model()) == model)
                .map(|l| l.version.clone());
            let version = match (model.filter(|_| settings.enabled), eyes) {
                (Some(m), Eyes::Here(engine)) => engine.version(m).map(str::to_owned),
                (Some(m), Eyes::Workers) => {
                    let kept = match &in_use {
                        Some(_) => None,
                        // Just started: what was found before is shown, and not begun again.
                        None => viewer.face_version_kept(lib, m)?,
                    };
                    app.workers.face_version(m.name(), in_use.as_deref().or(kept.as_deref()))
                }
                _ => None,
            };
            if version.is_some() || !settings.enabled || !app.workers.are_set_up() || app.workers.any_was_reached() {
                crate::wanted::faces(app, lib, version.as_deref());
            }
            let (Some(model), Some(version)) = (model, version) else {
                self.libraries.remove(lib);
                desk.publish(lib, None);
                // Until a worker is reached its version is not known: that is said by saying nothing.
                if !settings.enabled || app.workers.any_was_reached() {
                    app.workers.wants(lib, Desk::Faces, Instant::now(), None);
                }
                continue;
            };
            let same = self
                .libraries
                .get(lib)
                .is_some_and(|l| l.faces.model() == model && l.version == version);
            if !same {
                // A new switch or another model: detection starts again under
                // this version, and decisions land on what it finds (`attach`).
                self.libraries.insert(lib.clone(), Library::new(lib, model, &version));
            }
            on.push(lib.clone());
        }
        if matches!(eyes, Eyes::Nobody) {
            return Ok(Some(REFRESH));
        }
        let mut deliveries = app.workers.take(Desk::Faces).into_iter();
        while let Some(delivery) = deliveries.next() {
            let (key, Thing::Faces(version)) = (&delivery.key, &delivery.thing) else {
                continue;
            };
            // Faces were turned off, or another version is in use, since it was asked for.
            let Some(library) = self.libraries.get_mut(&key.library).filter(|l| l.version == *version) else {
                continue;
            };
            let Some(c) = library.faces.take(&key.hash, key.orientation) else {
                continue;
            };
            match &delivery.came {
                Came::Faces(found) => {
                    if let Err(e) = library.faces.store(viewer, reader, &c, found.clone()) {
                        library.faces.give_back(c);
                        app.workers.put_back(Desk::Faces, std::iter::once(delivery).chain(deliveries));
                        return Err(e);
                    }
                }
                Came::Nothing | Came::Vector(_) => library.faces.pass_over(&c),
            }
            library.dirty = true;
            library.unproposed = true;
        }

        let mut more = false;
        let mut wait = REFRESH;
        for lib in &on {
            let library = self.libraries.get_mut(lib).expect("kept above");
            if refresh || !library.listed {
                let looked = Instant::now();
                library.unproposed |= library.faces.refresh(viewer, reader)?;
                if matches!(eyes, Eyes::Workers) {
                    let lacks = library.faces.waiting().map(|c| {
                        let key = Key {
                            library: lib.clone(),
                            hash: c.content_hash.clone(),
                            orientation: c.orientation,
                        };
                        (key, Thing::Faces(library.version.clone()))
                    });
                    app.workers.wants(lib, Desk::Faces, looked, Some(lacks.collect()));
                }
                library.listed = true;
                // Decisions may have changed with anything else.
                library.dirty = true;
            }
            // What a person did is taken into the proposal before more photos
            // are looked at, and stops the looking.
            if library.soon && library.due() == Some(Duration::ZERO) {
                library.remake(app, lib, reader)?;
                desk.publish(lib, Some(library.published()));
            }
            for _ in 0..TURN {
                let Eyes::Here(engine) = eyes else { break };
                if !library.faces.has_next() || desk.woken(false) {
                    break;
                }
                app.requests.wait_quiet();
                self.worked = Some(Instant::now());
                match library.faces.look(viewer, reader, engine)? {
                    Looked::Stored(_) | Looked::Unreadable(_) | Looked::Gone => {
                        library.failed = 0;
                        self.failures = 0;
                        library.dirty = true;
                        library.unproposed = true;
                    }
                    Looked::Helper(why) => {
                        eprintln!("faces: {why}");
                        library.failed += 1;
                        self.failures += 1;
                        if library.failed >= 2 {
                            library.faces.skip();
                            library.failed = 0;
                        }
                        if self.failures >= FAILURES {
                            eprintln!(
                                "faces: off: the helper failed on {FAILURES} photos in a row; checking it again in {} minutes",
                                RECHECK.as_secs() / 60
                            );
                            desk.set_engine(Engine::Off(Off::Failing));
                            self.failures = 0;
                            self.off_since = Some(Instant::now());
                            return Ok(Some(REFRESH));
                        }
                    }
                    Looked::Nothing => break,
                }
            }
            more |= matches!(eyes, Eyes::Here(_)) && library.faces.has_next();
            match library.due() {
                Some(later) if !later.is_zero() => wait = wait.min(later),
                Some(_) => library.remake(app, lib, reader)?,
                None if library.keep_at.is_some_and(|at| Instant::now() >= at) => library.keep_matches(app, lib, reader)?,
                None => {}
            }
            desk.publish(lib, Some(library.published()));
        }
        if refresh {
            self.refreshed = Some(Instant::now());
            self.stale = false;
        }
        Ok((!more).then_some(wait))
    }
}

impl Library {
    fn new(lib: &LibraryId, model: FaceModel, version: &str) -> Library {
        Library {
            faces: LibraryFaces::new(lib.clone(), model, version),
            version: version.to_owned(),
            dirty: false,
            unproposed: false,
            soon: false,
            made: None,
            proposal: Arc::new(Proposal::default()),
            decisions: Arc::new(FaceDecisions::default()),
            found: Arc::new(HashMap::new()),
            suggested: Arc::new(HashMap::new()),
            failed: 0,
            listed: false,
            keep_at: None,
        }
    }

    /// When to remake the proposal: `None` when nothing changed, else how
    /// long from now (zero: now). Not sooner than [`SOON`] after the last one
    /// when a person did something or every photo has been looked at, else
    /// [`LATER`]; and never sooner than twice, while photos are being looked
    /// at four times, as long as the last one took, so that most of the
    /// worker's time goes to finding faces.
    fn due(&self) -> Option<Duration> {
        if !self.dirty {
            return None;
        }
        let Some((at, took)) = self.made else {
            return Some(Duration::ZERO);
        };
        let looking = self.faces.has_next();
        let wait = if self.soon || !looking {
            SOON.max(2 * took)
        } else {
            LATER.max(4 * took)
        };
        Some(wait.saturating_sub(at.elapsed()))
    }

    fn remake(&mut self, app: &App, lib: &LibraryId, reader: &IndexReader) -> fotela_core::Result<()> {
        let started = Instant::now();
        let decisions = reader.face_decisions(lib)?;
        let proposal = self.faces.proposal(&decisions);
        let mut suggested = HashMap::new();
        for s in &proposal.suggestions {
            for face in s.every_face() {
                suggested.insert(face.clone(), s.person_id.clone());
            }
        }
        self.proposal = Arc::new(proposal);
        self.decisions = Arc::new(decisions);
        self.suggested = Arc::new(suggested);
        self.found = Arc::new(self.faces.boxes());
        self.made = Some((Instant::now(), started.elapsed()));
        self.dirty = false;
        self.unproposed = false;
        self.soon = false;
        self.keep_matches(app, lib, reader)
    }

    /// Writes what the last proposal matches and is not stored so yet. It is compared with the index
    /// each time, so a rebuilt one gets its matches back.
    fn keep_matches(&mut self, app: &App, lib: &LibraryId, reader: &IndexReader) -> fotela_core::Result<()> {
        self.keep_at = None;
        let now = matches(&self.proposal, &self.decisions);
        let mut change = difference(&reader.face_matches(lib)?, now, &self.decisions, &self.faces.not_looked_at());
        while !(change.gone.is_empty() && change.found.is_empty()) {
            let gone: Vec<FaceRef> = change.gone.drain(..change.gone.len().min(MATCHES_AT_ONCE)).collect();
            let room = MATCHES_AT_ONCE - gone.len();
            let found: Vec<_> = change.found.drain(..change.found.len().min(room)).collect();
            let of = lib.clone();
            if on_writer(app, move |inst| inst.face_matches_put(&of, &gone, &found)).is_err() {
                // A cache: a person's photos lack some until it is written.
                self.keep_at = Some(Instant::now() + KEEP_AGAIN);
                break;
            }
        }
        Ok(())
    }

    fn published(&self) -> Published {
        let (done, total) = self.faces.progress();
        Published {
            model: self.faces.model(),
            version: self.version.clone(),
            done,
            total,
            // Until the proposal is made from every face found, the questions are not all known.
            running: self.faces.has_next() || self.unproposed,
            proposal: self.proposal.clone(),
            decisions: self.decisions.clone(),
            found: self.found.clone(),
            suggested: self.suggested.clone(),
        }
    }
}

/// Runs the helper's check, and says what it found.
fn check(desk: &FaceDesk) {
    let _changing = desk.changing();
    let checked = match &desk.helper {
        None => Err((Off::NoHelper, "there is no folder to look for fotela-faces in".to_owned())),
        Some(helper) => helper.works().map_err(|why| (Off::Check, why)),
    };
    match checked {
        Ok(engine) => {
            let models: Vec<&str> = engine.models().iter().map(|(_, v)| v.as_str()).collect();
            eprintln!("faces: {}", models.join(", "));
            desk.set_engine(Engine::Ready(Arc::new(engine)));
        }
        Err((off, why)) => {
            eprintln!("faces: off: {why}");
            desk.set_engine(Engine::Off(off));
        }
    }
    desk.changed();
}

// --- The routes.

/// What the face routes answer from: the library's switch and model, its people, its decisions as
/// recorded now, and the worker's latest proposal under that model while faces are on.
struct Now {
    settings: FaceSettings,
    people: Vec<Person>,
    recorded: FaceDecisions,
    published: Option<Arc<Published>>,
    /// What another model has to fetch from the storage of the originals.
    to_fetch: u64,
}

impl Now {
    async fn read(app: &Arc<App>, slug: &str, lib: &LibraryId) -> Result<Now, Failure> {
        let (slug, library) = (slug.to_owned(), lib.clone());
        let (settings, people, recorded, to_fetch) = blocking(app, move |v| {
            let to_fetch = v.bytes_to_fetch(&library)?;
            Ok((v.face_settings(&slug)?, v.people(&slug)?, v.face_decisions(&slug)?, to_fetch))
        })
        .await?;
        // What the worker published under another model is not this one's.
        let model = model_of(settings.model.as_deref());
        let published = app
            .faces
            .published(lib)
            .filter(|p| settings.enabled && Some(p.model) == model);
        Ok(Now {
            settings,
            people,
            recorded,
            published,
            to_fetch,
        })
    }

    /// Whether the library's model can be used to find faces now.
    fn usable(&self, app: &App) -> bool {
        self.settings.enabled && model_of(self.settings.model.as_deref()).is_some_and(|m| unavailable(app, m).is_none())
    }

    /// What to ask now: the latest proposal less what was decided since.
    fn questions(&self) -> Questions<'_> {
        static EMPTY: std::sync::LazyLock<Proposal> = std::sync::LazyLock::new(Proposal::default);
        let proposal = self.published.as_ref().map_or(&*EMPTY, |p| &p.proposal);
        questions(proposal, &self.recorded, &self.people)
    }
}

/// `GET /api/v1/libraries/{slug}/faces` and the answer of the administrator's route.
fn state(app: &App, now: &Now) -> serde_json::Value {
    let recorded = now.settings.model.as_deref();
    let enabled = now.settings.enabled;
    let model = recorded.unwrap_or(FaceModel::SFace.name());
    let models: Vec<serde_json::Value> = FaceModel::ALL
        .into_iter()
        .map(|m| {
            let why = unavailable(app, m);
            let mut entry = serde_json::json!({ "name": m.name(), "available": why.is_none() });
            if m == FaceModel::EdgeFace {
                entry["personal_use_only"] = true.into();
            }
            if let Some(why) = why {
                entry["reason"] = why.into();
            }
            entry
        })
        .collect();
    let usable = now.usable(app);
    let (done, total, running) = now
        .published
        .as_ref()
        .map_or((0, 0, usable), |p| (p.done, p.total, p.running && usable));
    let mut state = serde_json::json!({
        "enabled": enabled,
        "model": model,
        "models": models,
        "progress": { "done": done, "total": total, "running": running },
        "counts": now.questions().counts(),
    });
    if now.to_fetch > 0 {
        state["fetch_bytes"] = now.to_fetch.into();
    }
    let version = now.published.as_ref().map(|p| Thing::Faces(p.version.clone()));
    if running
        && let Some(waiting) = app
            .workers
            .waiting(version.as_ref(), "No photo worker has this version of the face model.")
    {
        state["waiting"] = waiting;
    }
    state
}

fn library_of(app: &App, slug: &str) -> Result<LibraryId, Failure> {
    app.auth
        .library(slug)
        .map(|l| l.library_id)
        .ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such library".into()))
}

fn no_store(body: serde_json::Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

pub(crate) async fn faces(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Result<Response, Failure> {
    let lib = library_of(&app, &slug)?;
    let now = Now::read(&app, &slug, &lib).await?;
    Ok(no_store(state(&app, &now)))
}

/// The member of the account that asks, when it has one.
fn own_member(app: &App, identity: &Identity) -> Option<MemberId> {
    match identity {
        Identity::Open => None,
        Identity::Account(a) => app.family().member_of(&a.account_id).map(|m| m.member_id.clone()),
    }
}

/// `GET /api/v1/libraries/{slug}/people`: every person, the most faces first. A person linked to a
/// family member has `member`, whoever may read the library (what a library holds is read with it).
pub(crate) async fn people(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(slug): Path<String>,
) -> Result<Response, Failure> {
    library_of(&app, &slug)?;
    let people = blocking(&app, move |v| v.people(&slug)).await?;
    let doc = app.family();
    let accounts = app.auth.accounts();
    let me = own_member(&app, &identity);
    let linked: BTreeSet<MemberId> = people
        .iter()
        .filter_map(|p| p.member_id.as_deref())
        .filter_map(|id| MemberId::parse(id).ok())
        .collect();
    let views = member_views(&doc, &accounts, me.as_ref(), &linked);
    let people: Vec<serde_json::Value> = people
        .iter()
        .map(|p| {
            let mut shown = serde_json::to_value(p).expect("a person serialises");
            let view = p
                .member_id
                .as_deref()
                .and_then(|id| views.iter().find(|v| v.member_id.as_str() == id));
            if let (Some(view), Some(object)) = (view, shown.as_object_mut()) {
                let mut member = serde_json::json!({
                    "member_id": view.member_id,
                    "name": view.name,
                    "has_account": view.has_account,
                });
                // What is not known is absent: an answer never says `null`.
                if let Some(relation) = &view.relation {
                    member["relation"] = serde_json::json!(relation);
                }
                if let Some(gender) = &view.gender {
                    member["gender"] = serde_json::json!(gender);
                }
                object.insert("member".into(), member);
            }
            shown
        })
        .collect();
    Ok(no_store(serde_json::json!({ "people": people, "more": false })))
}

#[derive(Deserialize)]
pub(crate) struct PictureQuery {
    size: Option<u32>,
}

/// `GET /api/v1/members/{member_id}/picture?size=`: the face a member shows as their picture, cut
/// as `crop` cuts one. 404 unless the account may read the member and the face is still assigned
/// to a person linked to them; nothing else of its photo or library is reached through it.
pub(crate) async fn picture(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(member_id): Path<String>,
    Query(q): Query<PictureQuery>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let missing = || Failure(StatusCode::NOT_FOUND, "no such picture".into());
    let size = q.size.unwrap_or(160);
    if !(96..=320).contains(&size) {
        return Err(Failure(StatusCode::BAD_REQUEST, "size is 96 to 320".into()));
    }
    let member_id = MemberId::parse(&member_id).map_err(|_| missing())?;
    let doc = app.family();
    let picture = doc.member(&member_id).and_then(|m| m.picture.clone()).ok_or_else(missing)?;
    // May this account read the member? An administrator reads all; otherwise the member is the
    // account's own, in its family, or linked to a person of a library it can read.
    let actor = if identity.is_administrator() {
        Actor::Administrator
    } else {
        Actor::Member(own_member(&app, &identity))
    };
    let may = match actor {
        Actor::Administrator => true,
        Actor::Member(_) => {
            let libraries: Vec<LibraryId> = app
                .auth
                .libraries()
                .iter()
                .filter(|l| identity.level(&l.library_id).is_some())
                .map(|l| l.library_id.clone())
                .collect();
            let linked = blocking(&app, move |v| {
                let mut found = Vec::new();
                for library in &libraries {
                    found.extend(v.members_of_library(library)?);
                }
                Ok(found)
            })
            .await?;
            let also: Vec<MemberId> = linked.iter().filter_map(|id| MemberId::parse(id).ok()).collect();
            readable(&doc, &actor, &also).contains(&member_id)
        }
    };
    if !may {
        return Err(missing());
    }
    // The face must still be assigned to a person linked to the member.
    let (asset, face_box) = (picture.asset_id.clone(), picture.face_box);
    let wanted = member_id.as_str().to_owned();
    let library = picture.library_id.clone();
    let held = blocking(&app, move |v| {
        let persons: HashSet<String> = v
            .persons_of_member(&wanted)?
            .into_iter()
            .filter(|(lib, _)| *lib == library)
            .map(|(_, person)| person)
            .collect();
        let Some(faces) = v.asset_faces(&asset)? else {
            return Ok(false);
        };
        Ok(faces.library == library
            && faces
                .recorded
                .decisions
                .iter()
                .any(|d| d.verdict == Verdict::Assign && d.face.face_box == face_box && persons.contains(&d.person_id)))
    })
    .await?;
    if !held {
        return Err(missing());
    }
    cut_face(
        &app,
        picture.asset_id,
        face_box,
        size,
        None,
        &headers,
        Some("private, no-store"),
    )
    .await
}

#[derive(Deserialize)]
pub(crate) struct QueueQuery {
    limit: Option<usize>,
}

/// `GET /api/v1/libraries/{slug}/faces/queue?limit=`: what to ask next, from the latest proposal.
pub(crate) async fn queue(
    State(app): State<Arc<App>>,
    Path(slug): Path<String>,
    Query(q): Query<QueueQuery>,
) -> Result<Response, Failure> {
    let lib = library_of(&app, &slug)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 500);
    let now = Now::read(&app, &slug, &lib).await?;
    let mut answer = now.questions().answer(limit);
    // Whether the proposal was made from every decision recorded; when it was not, or none was
    // made yet, a new one is coming, unless the model cannot be used to make it.
    answer["current"] = (!now.usable(&app) || now.published.as_ref().is_some_and(|p| *p.decisions == now.recorded)).into();
    Ok(no_store(answer))
}

/// What the queue asks: every question of a proposal less what was decided since it was made, in
/// the queue's order, each list whole; the queue's answer cuts each at its `limit`, and the counts
/// are of the whole lists, so that the two never disagree.
struct Questions<'a> {
    /// "Who is this?" about the groups of [`FEW_FROM`] photos or more, the largest first...
    groups: Vec<Asking<'a>>,
    /// ...and about the smaller ones.
    few: Vec<Asking<'a>>,
    /// The questions about faces skipped (`face.skip`), asked apart: "Is this …?" about those that
    /// match a person, person by person, each person's the most similar first...
    skipped: Vec<Asks<'a>>,
    /// ...and the skipped faces of each group, as a group.
    skipped_groups: Vec<Asking<'a>>,
    /// Recorded decisions that match no face found, still standing.
    unmatched: Vec<&'a FaceDecision>,
    /// How many people are named.
    people: usize,
}

/// One person's faces the queue asks about.
type Asks<'a> = (&'a Person, Vec<Ask<'a>>);

/// A face the queue asks about, and the faces alike that its answer answers too.
struct Ask<'a> {
    face: &'a FaceRef,
    similarity: f32,
    alike: Vec<&'a FaceRef>,
}

/// A group the queue asks about: its id in the proposal, its faces still open, and how many.
struct Asking<'a> {
    id: &'a FaceRef,
    faces: Vec<&'a FaceRef>,
}

/// What `proposal` asks, less what `recorded` decided since it was made.
///
/// Suggestions come person by person, the person with the most faces assigned (of `people`)
/// first, then the one whose best face is most similar, then by id; each person's faces the most
/// similar first. An order by similarity alone moved from person to person as answers landed.
/// Each face asked about lists the faces `alike` that its answer answers too, those still open;
/// when the face itself was decided since, those left are asked about one by one.
///
/// A skipped face takes part as any other; a question about one is in the skipped lists: a
/// suggestion by its face asked about, a group's skipped faces as a group of their own.
fn questions<'a>(proposal: &'a Proposal, recorded: &'a FaceDecisions, people: &'a [Person]) -> Questions<'a> {
    // The proposal may be a moment older than the last answers: a face
    // decided since is not asked about again, nor suggested for a person it
    // was said not to be.
    let mut settled: HashSet<&FaceRef> = recorded.ignored.iter().collect();
    let mut rejected: HashSet<(&FaceRef, &str)> = HashSet::new();
    for d in &recorded.decisions {
        match d.verdict {
            Verdict::Assign => settled.insert(&d.face),
            Verdict::Reject => rejected.insert((&d.face, d.person_id.as_str())),
        };
    }
    // Nor is a decision that was cleared since shown as unmatched.
    let standing: HashSet<(&FaceRef, &str, bool)> = recorded
        .decisions
        .iter()
        .map(|d| (&d.face, d.person_id.as_str(), d.verdict == Verdict::Assign))
        .collect();
    let open = |face: &FaceRef| !settled.contains(face);
    let known: HashMap<&str, &Person> = people.iter().map(|p| (p.person_id.as_str(), p)).collect();
    // Skipped as recorded now; under another model, by the face its skip landed on.
    let mut skip: HashSet<&FaceRef> = recorded.skipped.iter().collect();
    let landed: Vec<&FaceRef> = proposal
        .skipped
        .iter()
        .filter(|(_, as_recorded)| skip.contains(as_recorded))
        .map(|(found, _)| found)
        .collect();
    skip.extend(landed);

    // A face suggested for a person is matched to them, and not asked about unless it was skipped.
    let mut skipped_by_person: Vec<Asks> = Vec::new();
    for s in &proposal.suggestions {
        let Some(&person) = known.get(s.person_id.as_str()) else {
            continue;
        };
        let asked = |face: &FaceRef| skip.contains(face) && open(face) && !rejected.contains(&(face, s.person_id.as_str()));
        let mut faces: Vec<Ask> = Vec::new();
        for a in &s.faces {
            let alike = a.alike.iter().filter(|x| asked(&x.face));
            if asked(&a.face) {
                faces.push(Ask {
                    face: &a.face,
                    similarity: a.similarity,
                    alike: alike.map(|x| &x.face).collect(),
                });
            } else {
                faces.extend(alike.map(|x| Ask {
                    face: &x.face,
                    similarity: x.similarity,
                    alike: Vec::new(),
                }));
            }
        }
        faces.sort_by(|a, b| b.similarity.total_cmp(&a.similarity));
        if !faces.is_empty() {
            skipped_by_person.push((person, faces));
        }
    }
    skipped_by_person.sort_by(|(a, af), (b, bf)| {
        b.faces
            .cmp(&a.faces)
            .then_with(|| bf[0].similarity.total_cmp(&af[0].similarity))
            .then_with(|| a.person_id.cmp(&b.person_id))
    });

    let (mut groups, mut few_photos, mut skipped_groups) = (Vec::new(), Vec::new(), Vec::new());
    for g in &proposal.groups {
        let (later, faces): (Vec<&FaceRef>, Vec<&FaceRef>) = g.faces.iter().filter(|f| open(f)).partition(|f| skip.contains(f));
        let list = if few(g) { &mut few_photos } else { &mut groups };
        for (list, faces) in [(list, faces), (&mut skipped_groups, later)] {
            if !faces.is_empty() {
                list.push(Asking { id: g.id(), faces });
            }
        }
    }
    let unmatched = proposal
        .unmatched
        .decisions
        .iter()
        .filter(|d| standing.contains(&(&d.face, d.person_id.as_str(), d.verdict == Verdict::Assign)))
        .collect();
    Questions {
        groups,
        few: few_photos,
        skipped: skipped_by_person,
        skipped_groups,
        unmatched,
        people: people.len(),
    }
}

impl Questions<'_> {
    /// How many questions each list holds: a face and those alike it are one question.
    fn counts(&self) -> serde_json::Value {
        let asks = |list: &[Asks]| list.iter().map(|(_, faces)| faces.len()).sum::<usize>();
        serde_json::json!({
            "people": self.people,
            // Until 2027-01-01 each match was a question; apps from before read the field.
            "suggestions": 0,
            "groups": self.groups.len(),
            "few": self.few.len(),
            "skipped": asks(&self.skipped) + self.skipped_groups.len(),
            "unmatched": self.unmatched.len(),
        })
    }

    /// The queue's answer: at most `limit` suggestions, `limit` groups and `limit` groups of a few
    /// photos, as many of each skipped, every unmatched decision, and the counts of the whole lists.
    fn answer(&self, limit: usize) -> serde_json::Value {
        let mut more = false;
        let mut suggestions = |list: &[Asks]| -> Vec<serde_json::Value> {
            let (mut out, mut left) = (Vec::new(), limit);
            for (person, faces) in list {
                if left == 0 {
                    more = true;
                    break;
                }
                let shown: Vec<serde_json::Value> = faces
                    .iter()
                    .take(left)
                    .map(|f| {
                        let alike: Vec<serde_json::Value> = f
                            .alike
                            .iter()
                            .map(|x| serde_json::json!({ "asset": x.asset, "box": x.face_box }))
                            .collect();
                        serde_json::json!({ "asset": f.face.asset, "box": f.face.face_box, "similarity": f.similarity, "alike": alike })
                    })
                    .collect();
                more |= shown.len() < faces.len();
                left -= shown.len();
                out.push(serde_json::json!({ "person_id": person.person_id, "name": person.name, "faces": shown }));
            }
            out
        };
        let asked_later = suggestions(&self.skipped);
        let mut groups = |list: &[Asking]| -> Vec<serde_json::Value> {
            more |= list.len() > limit;
            list.iter()
                .take(limit)
                .map(|g| {
                    let [x, y, w, h] = <[u16; 4]>::from(g.id.face_box);
                    serde_json::json!({
                        "group_id": format!("{}:{x},{y},{w},{h}", g.id.asset),
                        "faces": g.faces.iter().take(GROUP_FACES).collect::<Vec<_>>(),
                        "size": g.faces.len(),
                    })
                })
                .collect()
        };
        let (big, few_photos, groups_later) = (groups(&self.groups), groups(&self.few), groups(&self.skipped_groups));
        let unmatched: Vec<serde_json::Value> = self
            .unmatched
            .iter()
            .map(|d| {
                let verdict = match d.verdict {
                    Verdict::Assign => "assign",
                    Verdict::Reject => "reject",
                };
                serde_json::json!({ "person_id": d.person_id, "verdict": verdict, "asset": d.face.asset, "box": d.face.face_box })
            })
            .collect();
        serde_json::json!({
            "suggestions": [],
            "groups": big,
            "few": few_photos,
            "skipped": { "suggestions": asked_later, "groups": groups_later },
            "unmatched": unmatched,
            "counts": self.counts(),
            "more": more,
        })
    }
}

/// The `faces` of an asset's detail (`asset_id` as the detail names it), for
/// a caller who may see faces (never one the asset is only shown to); `None`
/// when its library has faces off.
pub(crate) fn of_asset(app: &App, viewer: &Viewer, asset_id: &str) -> fotela_core::Result<Option<serde_json::Value>> {
    let Some(AssetFaces {
        library,
        recorded,
        matched,
        names,
    }) = viewer.asset_faces(asset_id)?
    else {
        return Ok(None);
    };
    let published = app.faces.published(&library);
    let found = published.as_ref().and_then(|p| p.found.get(asset_id)).map(Vec::as_slice);
    let suggested = |b: &FaceBox| {
        let face = FaceRef {
            asset: asset_id.to_owned(),
            face_box: *b,
        };
        // Somebody removed since the proposal was made is nobody.
        let person = published.as_ref()?.suggested.get(&face)?;
        names.contains_key(person).then(|| person.clone())
    };
    let shown = shown_faces(asset_id, found, &recorded, &matched, suggested, &names);
    Ok(Some(serde_json::to_value(shown).expect("faces serialise")))
}

#[derive(Deserialize)]
pub(crate) struct FaceQuery {
    #[serde(rename = "box")]
    face_box: String,
    size: Option<u32>,
    v: Option<String>,
}

/// `GET /t/{asset_id}/face?box=x,y,w,h&size=`: a square JPEG of one face, cut from the preview
/// with a margin. As `/t/`: 404 for what has no preview, immutable only at an address naming it.
pub(crate) async fn crop(
    State(app): State<Arc<App>>,
    Path(asset_id): Path<String>,
    Query(q): Query<FaceQuery>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let bad = |m: &str| Failure(StatusCode::BAD_REQUEST, m.to_owned().into());
    let numbers: Vec<u16> = q
        .face_box
        .split(',')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .map_err(|_| bad("box is x,y,w,h in whole numbers"))?;
    let face_box = <[u16; 4]>::try_from(numbers.as_slice())
        .ok()
        .and_then(|b| FaceBox::try_from(b).ok())
        .ok_or_else(|| bad("box is x,y,w,h, each from 0 to 10000, inside the picture"))?;
    let size = q.size.unwrap_or(160);
    if !(96..=320).contains(&size) {
        return Err(bad("size is 96 to 320"));
    }
    cut_face(&app, asset_id, face_box, size, q.v.as_deref(), &headers, None).await
}

/// The cut of `crop` and of a member's picture. With `private` the answer is never kept or
/// revalidated, and carries that header.
async fn cut_face(
    app: &Arc<App>,
    asset_id: String,
    face_box: FaceBox,
    size: u32,
    v: Option<&str>,
    headers: &HeaderMap,
    private: Option<&'static str>,
) -> Result<Response, Failure> {
    let missing = || Failure(StatusCode::NOT_FOUND, "no thumbnail".into());
    let thumb = {
        let _permit = app.decoders.acquire().await.map_err(|_| missing())?;
        blocking(app, move |v| v.thumbnail(&asset_id, ThumbSize::Preview)).await?
    };
    let thumb = thumb.ok_or_else(missing)?;
    let cut = |bytes: Vec<u8>| async move {
        tokio::task::spawn_blocking(move || face_jpeg(&bytes, face_box, size))
            .await
            .map_err(|_| Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()))?
            .ok_or_else(missing)
    };
    // Cut from a thumbnail made without the colour profile: as `/t/` does
    // with it, shown but never kept or revalidated.
    if thumb.provisional || private.is_some() {
        let jpeg = cut(thumb.bytes).await?;
        return Ok((
            [(header::CACHE_CONTROL, HeaderValue::from_static(private.unwrap_or("no-store")))],
            [(header::CONTENT_TYPE, "image/jpeg")],
            jpeg,
        )
            .into_response());
    }
    let [x, y, w, h] = <[u16; 4]>::from(face_box);
    let etag = format!("\"{}-face-{x}-{y}-{w}-{h}-{size}\"", thumb.version);
    let cache = if v == Some(thumb.version.as_str()) {
        crate::serve::IMMUTABLE
    } else {
        "no-cache"
    };
    let common = [
        (header::ETAG, HeaderValue::from_str(&etag).expect("an etag is ASCII")),
        (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
    ];
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(&etag) {
        return Ok((StatusCode::NOT_MODIFIED, common).into_response());
    }
    let jpeg = cut(thumb.bytes).await?;
    Ok((common, [(header::CONTENT_TYPE, "image/jpeg")], jpeg).into_response())
}

/// `POST /api/admin/libraries/{slug}/faces` `{"enabled"}`: turn faces on or off, by recording
/// `faces.enable` where it changes. A library turned on uses the server's model
/// ([`crate::face_models`]), recorded with it where its own is another; with one this server cannot
/// use, turning on is refused.
pub(crate) async fn set(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(slug): Path<String>,
    body: Bytes,
) -> Result<Response, Failure> {
    let bad = |m: String| Failure(StatusCode::BAD_REQUEST, m.into());
    let value: serde_json::Value = serde_json::from_slice(&body).map_err(|e| bad(format!("the body is not JSON: {e}")))?;
    let object = value.as_object().ok_or_else(|| bad("the body is not a JSON object".into()))?;
    only_keys(object, &["enabled"]).map_err(bad)?;
    let Some(enabled) = object.get("enabled").and_then(|v| v.as_bool()) else {
        return Err(bad("\"enabled\" is not true or false".into()));
    };
    let lib = library_of(&app, &slug)?;
    let turned = app.clone();
    let (s, actor) = (slug.clone(), identity.actor());
    let done = tokio::task::spawn_blocking(move || {
        // No model is chosen for the server, and none deleted, between reading which and using it.
        let _changing = turned.faces.changing();
        let settings = turned.viewer.face_settings(&s)?;
        if settings.enabled == enabled {
            return Ok(());
        }
        if enabled {
            let own = settings.model.as_deref().unwrap_or(FaceModel::SFace.name());
            let of_server = crate::face_models::of_server(&turned)?.unwrap_or_else(|| own.to_owned());
            let why = match model_of(Some(&of_server)) {
                None => Some("This server does not know the library's face model."),
                Some(m) => unavailable(&turned, m),
            };
            if let Some(why) = why {
                let why = format!("faces cannot be turned on: {}", clause(why));
                return Err(Failure(StatusCode::BAD_REQUEST, why.into()));
            }
            if own != of_server {
                crate::face_models::record(&turned, &s, Op::FacesModel { model: of_server }, &actor)?;
            }
        }
        crate::face_models::record(&turned, &s, Op::FacesEnable { value: enabled }, &actor)
    });
    match done.await {
        Ok(changed) => changed?,
        Err(_) => return Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
    app.faces.changed();
    let now = Now::read(&app, &slug, &lib).await?;
    Ok(no_store(state(&app, &now)))
}

/// A sentence as the end of an error message: lower case first, no full stop.
pub(crate) fn clause(sentence: &str) -> String {
    let mut chars = sentence.trim_end_matches('.').chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The queue's answer about `proposal`, less what `recorded` decided since.
    fn queue_of(proposal: &Proposal, recorded: &FaceDecisions, people: &[Person], limit: usize) -> serde_json::Value {
        questions(proposal, recorded, people).answer(limit)
    }

    #[test]
    fn a_reason_ends_an_error_message_in_lower_case_without_a_full_stop() {
        assert_eq!(clause("The helper is not there."), "the helper is not there");
        assert_eq!(clause(""), "");
    }

    fn face(asset: &str) -> FaceRef {
        FaceRef {
            asset: asset.into(),
            face_box: FaceBox::new(1000, 1000, 2000, 2000).unwrap(),
        }
    }

    fn person(id: &str, faces: u64) -> Person {
        Person {
            person_id: id.into(),
            name: id.to_uppercase(),
            faces,
            cover: None,
            member_id: None,
        }
    }

    fn suggestion(person_id: &str, faces: &[(&str, f32)]) -> fotela_core::faces::Suggestion {
        fotela_core::faces::Suggestion {
            person_id: person_id.into(),
            faces: faces
                .iter()
                .map(|&(asset, similarity)| fotela_core::faces::Asked {
                    face: face(asset),
                    similarity,
                    alike: Vec::new(),
                })
                .collect(),
        }
    }

    fn group(prefix: &str, size: usize) -> Group {
        Group {
            faces: (0..size).map(|i| face(&format!("{prefix}{i}"))).collect(),
            cohesion: 0.8,
        }
    }

    /// Every face `proposal` suggests, skipped.
    fn all_skipped(proposal: &Proposal) -> FaceDecisions {
        FaceDecisions {
            skipped: proposal.suggestions.iter().flat_map(|s| s.every_face().cloned()).collect(),
            ..FaceDecisions::default()
        }
    }

    /// The suggestions a queue's answer asks about among the skipped: each person, and the assets of
    /// their faces.
    fn asked(queue: &serde_json::Value) -> Vec<(String, Vec<String>)> {
        let text = |v: &serde_json::Value| v.as_str().unwrap().to_owned();
        queue["skipped"]["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    text(&s["person_id"]),
                    s["faces"].as_array().unwrap().iter().map(|f| text(&f["asset"])).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn skipped_matches_are_asked_about_from_the_person_with_the_most_photos_each_from_their_most_similar_face() {
        let proposal = Proposal {
            suggestions: vec![
                suggestion("ann", &[("a1", 0.95)]),
                suggestion("dad", &[("d1", 0.9), ("d2", 0.8)]),
                suggestion("mum", &[("m1", 0.7), ("m2", 0.6)]),
            ],
            ..Proposal::default()
        };
        let people = [person("dad", 3), person("mum", 40), person("ann", 3)];
        let queue = queue_of(&proposal, &all_skipped(&proposal), &people, 50);
        let s = |p: &str, faces: &[&str]| (p.to_owned(), faces.iter().map(|f| f.to_string()).collect::<Vec<_>>());
        // Dad and Ann have as many photos: Ann's best face is the more similar.
        assert_eq!(
            asked(&queue),
            [s("mum", &["m1", "m2"]), s("ann", &["a1"]), s("dad", &["d1", "d2"])]
        );

        // Mum's best face answered before the proposal is made again: she stays first, where an
        // order by similarity would have put her last.
        let answered = FaceDecisions {
            decisions: vec![fotela_core::faces::FaceDecision {
                face: face("m1"),
                person_id: "mum".into(),
                verdict: Verdict::Assign,
            }],
            ignored: Vec::new(),
            skipped: all_skipped(&proposal).skipped,
        };
        let people = [person("dad", 3), person("mum", 41), person("ann", 3)];
        let queue = queue_of(&proposal, &answered, &people, 50);
        assert_eq!(asked(&queue), [s("mum", &["m2"]), s("ann", &["a1"]), s("dad", &["d1", "d2"])]);

        // `limit` counts faces across people.
        let queue = queue_of(&proposal, &all_skipped(&proposal), &people, 2);
        assert_eq!(asked(&queue), [s("mum", &["m1", "m2"])]);
        assert_eq!(queue["more"], true);
    }

    #[test]
    fn a_face_asked_about_lists_its_open_faces_alike_and_once_it_is_answered_they_are_asked_one_by_one() {
        let scored = |asset: &str, similarity| fotela_core::faces::Scored {
            face: face(asset),
            similarity,
        };
        let mut mum = suggestion("mum", &[("m1", 0.9), ("m5", 0.6)]);
        mum.faces[0].alike = vec![scored("m2", 0.8), scored("m3", 0.85), scored("m4", 0.7)];
        let proposal = Proposal {
            suggestions: vec![mum],
            ..Proposal::default()
        };
        let people = [person("mum", 3)];
        let decided = |faces: &[(&str, Verdict)]| FaceDecisions {
            decisions: faces
                .iter()
                .map(|&(asset, verdict)| fotela_core::faces::FaceDecision {
                    face: face(asset),
                    person_id: "mum".into(),
                    verdict,
                })
                .collect(),
            ignored: Vec::new(),
            skipped: all_skipped(&proposal).skipped,
        };
        let alike = |queue: &serde_json::Value| -> Vec<(String, Vec<String>)> {
            let text = |v: &serde_json::Value| v.as_str().unwrap().to_owned();
            queue["skipped"]["suggestions"][0]["faces"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| {
                    (
                        text(&f["asset"]),
                        f["alike"].as_array().unwrap().iter().map(|x| text(&x["asset"])).collect(),
                    )
                })
                .collect()
        };
        let q = |asset: &str, alike: &[&str]| (asset.to_owned(), alike.iter().map(|a| a.to_string()).collect::<Vec<_>>());

        let queue = queue_of(&proposal, &all_skipped(&proposal), &people, 50);
        assert_eq!(alike(&queue), [q("m1", &["m2", "m3", "m4"]), q("m5", &[])]);
        // A face alike answered on its own (in the photo's detail, say) is no longer listed.
        let queue = queue_of(&proposal, &decided(&[("m3", Verdict::Reject)]), &people, 50);
        assert_eq!(alike(&queue), [q("m1", &["m2", "m4"]), q("m5", &[])]);
        // The face answered with two of those alike: the one left out is asked about on its own,
        // in its place by similarity, until the proposal is made again.
        let answered = decided(&[("m1", Verdict::Assign), ("m2", Verdict::Assign), ("m3", Verdict::Assign)]);
        let queue = queue_of(&proposal, &answered, &people, 50);
        assert_eq!(alike(&queue), [q("m4", &[]), q("m5", &[])]);
    }

    #[test]
    fn groups_of_a_few_photos_are_listed_apart_each_list_with_its_own_limit() {
        let proposal = Proposal {
            groups: vec![
                group("a", 7),
                group("b", FEW_FROM),
                group("c", 4),
                group("d", 3),
                group("e", 3),
            ],
            ..Proposal::default()
        };
        let ids = |list: &serde_json::Value| -> Vec<(String, u64)> {
            list.as_array()
                .unwrap()
                .iter()
                .map(|g| {
                    (
                        g["faces"][0]["asset"].as_str().unwrap().to_owned(),
                        g["size"].as_u64().unwrap(),
                    )
                })
                .collect()
        };
        let queue = queue_of(&proposal, &FaceDecisions::default(), &[], 50);
        let g = |asset: &str, size: u64| (asset.to_owned(), size);
        assert_eq!(ids(&queue["groups"]), [g("a0", 7), g("b0", 5)]);
        assert_eq!(ids(&queue["few"]), [g("c0", 4), g("d0", 3), g("e0", 3)]);
        assert_eq!(queue["more"], false);

        // Its size in the proposal says where a group is: one half answered stays where it was.
        let answered = FaceDecisions {
            decisions: Vec::new(),
            ignored: (0..3).map(|i| face(&format!("b{i}"))).collect(),
            skipped: Vec::new(),
        };
        let queue = queue_of(&proposal, &answered, &[], 2);
        assert_eq!(ids(&queue["groups"]), [g("a0", 7), g("b3", 2)]);
        assert_eq!(ids(&queue["few"]), [g("c0", 4), g("d0", 3)]);
        assert_eq!(queue["more"], true, "the last group of a few photos is cut");
    }

    #[test]
    fn every_count_is_of_the_whole_list_beyond_the_limit_and_reads_0_once_its_questions_are_answered() {
        let mut mum = suggestion("mum", &[("m1", 0.9), ("m2", 0.8), ("m3", 0.7)]);
        mum.faces[0].alike = vec![fotela_core::faces::Scored {
            face: face("m4"),
            similarity: 0.85,
        }];
        let gone = fotela_core::faces::FaceDecision {
            face: face("u1"),
            person_id: "mum".into(),
            verdict: Verdict::Assign,
        };
        let proposal = Proposal {
            suggestions: vec![mum],
            groups: vec![group("a", 7), group("c", 3), group("d", 3)],
            unmatched: FaceDecisions {
                decisions: vec![gone.clone()],
                ignored: Vec::new(),
                skipped: Vec::new(),
            },
            ..Proposal::default()
        };
        let people = [person("mum", 3)];
        let recorded = FaceDecisions {
            decisions: vec![gone],
            ignored: Vec::new(),
            skipped: Vec::new(),
        };
        let counts = |queue: &serde_json::Value| -> [u64; 5] {
            ["people", "suggestions", "groups", "few", "unmatched"].map(|k| queue["counts"][k].as_u64().unwrap())
        };
        let queue = queue_of(&proposal, &recorded, &people, 1);
        // Each list is cut at one, the counts are not; the faces that match mum are not asked about.
        assert_eq!(counts(&queue), [1, 0, 1, 2, 1]);
        assert_eq!(
            [&queue["suggestions"], &queue["groups"], &queue["few"]].map(|l| l.as_array().unwrap().len()),
            [0, 1, 1]
        );
        let skipped = FaceDecisions {
            skipped: all_skipped(&proposal).skipped,
            ..recorded.clone()
        };
        let queue_skipped = queue_of(&proposal, &skipped, &people, 1);
        // A face and the one alike it are one question.
        assert_eq!(queue_skipped["counts"]["skipped"], 3);
        assert_eq!(queue["more"], true);
        // What `GET …/faces` counts is the same.
        assert_eq!(questions(&proposal, &recorded, &people).counts(), queue["counts"]);

        // Every question answered before the proposal is made again: yes to each face (and the one
        // alike), "not a face" to every face of every group, and the unmatched decision forgotten.
        let assign = |asset: &str| fotela_core::faces::FaceDecision {
            face: face(asset),
            person_id: "mum".into(),
            verdict: Verdict::Assign,
        };
        let answered = FaceDecisions {
            decisions: ["m1", "m2", "m3", "m4"].map(assign).to_vec(),
            ignored: proposal.groups.iter().flat_map(|g| g.faces.clone()).collect(),
            skipped: Vec::new(),
        };
        let queue = queue_of(&proposal, &answered, &people, 1);
        assert_eq!(counts(&queue), [1, 0, 0, 0, 0], "{queue}");
        assert_eq!(queue["more"], false);
    }

    #[test]
    fn a_skipped_question_is_asked_apart_its_faces_alike_with_it_and_a_groups_skipped_faces_as_a_group() {
        let mut mum = suggestion("mum", &[("m1", 0.9), ("m3", 0.7), ("m4", 0.6)]);
        mum.faces[0].alike = vec![fotela_core::faces::Scored {
            face: face("m2"),
            similarity: 0.85,
        }];
        // m4's skip was recorded under another model, at a box a little off.
        let m4_as_recorded = FaceRef {
            asset: "m4".into(),
            face_box: FaceBox::new(1100, 1000, 2000, 2000).unwrap(),
        };
        let proposal = Proposal {
            suggestions: vec![mum],
            groups: vec![group("a", 7), group("c", 3)],
            skipped: vec![(face("m4"), m4_as_recorded.clone())],
            ..Proposal::default()
        };
        let recorded = FaceDecisions {
            skipped: vec![
                face("m1"),
                face("m2"),
                face("a0"),
                face("a1"),
                face("c0"),
                face("c1"),
                face("c2"),
                m4_as_recorded,
            ],
            ..FaceDecisions::default()
        };
        let queue = queue_of(&proposal, &recorded, &[person("mum", 3)], 50);
        let assets = |list: &serde_json::Value| -> Vec<Vec<String>> {
            list.as_array()
                .unwrap()
                .iter()
                .map(|q| {
                    let faces = q["faces"].as_array().unwrap();
                    faces.iter().map(|f| f["asset"].as_str().unwrap().to_owned()).collect()
                })
                .collect()
        };
        let v =
            |lists: &[&[&str]]| -> Vec<Vec<String>> { lists.iter().map(|l| l.iter().map(|a| a.to_string()).collect()).collect() };
        assert_eq!(assets(&queue["suggestions"]), v(&[]), "m3 is hers without a question");
        assert_eq!(assets(&queue["skipped"]["suggestions"]), v(&[&["m1", "m4"]]));
        assert_eq!(queue["skipped"]["suggestions"][0]["faces"][0]["alike"][0]["asset"], "m2");
        assert_eq!(assets(&queue["groups"]), v(&[&["a2", "a3", "a4", "a5", "a6"]]));
        assert_eq!(queue["few"], serde_json::json!([]));
        assert_eq!(assets(&queue["skipped"]["groups"]), v(&[&["a0", "a1"], &["c0", "c1", "c2"]]));
        let counts = ["suggestions", "groups", "few", "skipped"].map(|k| queue["counts"][k].as_u64().unwrap());
        assert_eq!(counts, [0, 1, 0, 4]);

        // Answered in the skipped list, the questions are gone from it.
        let answered = FaceDecisions {
            decisions: ["m1", "m2", "m4"]
                .map(|asset| fotela_core::faces::FaceDecision {
                    face: face(asset),
                    person_id: "mum".into(),
                    verdict: Verdict::Assign,
                })
                .to_vec(),
            ignored: ["a0", "a1", "c0", "c1", "c2"].map(face).to_vec(),
            skipped: Vec::new(),
        };
        let queue = queue_of(&proposal, &answered, &[person("mum", 6)], 50);
        assert_eq!(queue["skipped"], serde_json::json!({ "suggestions": [], "groups": [] }));
        assert_eq!(queue["counts"]["skipped"], 0);
    }

    #[test]
    fn a_library_without_a_model_record_uses_sface_and_an_unknown_model_none() {
        assert_eq!(model_of(None), Some(FaceModel::SFace));
        assert_eq!(model_of(Some("edgeface")), Some(FaceModel::EdgeFace));
        assert_eq!(model_of(Some("arcface")), None);
    }
}
