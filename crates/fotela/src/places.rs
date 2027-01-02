//! Place names in `serve` (the place-names change): the setting, the
//! download that turns them on, the thread that looks every photo's position
//! up, and the routes of Administration → Place names.
//!
//! The border file is the setting: place names are on while the viewer has
//! one and off while it has none; there is no other flag. A file is fetched
//! only when an administrator asks, on a thread of its own, and the one in use
//! goes on being used until the new one takes its place. Whoever installs or
//! removes a file holds [`PlacesDesk::changing`].
//!
//! The worker is a thread of its own, as search's is: while place names are on
//! it stores what the file says of each position, and while they are off it
//! removes what was stored, so that a removal a restart interrupted goes on.
//! It writes nothing while the server is look only. No position and no name of
//! a photo's place is logged.
//!
//! Landmarks (the landmark-names change) are the same again with a file, a
//! desk and a worker of their own, so that either comes and goes without the
//! other. They are a part of place names: they are turned on only while those
//! are on, and turning place names off turns both off.

use crate::serve::{App, Failure};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::{
    Borders, IndexReader, InstallError, Instance, Landmarks, Looked, PlacesFile, PlacesFolder, PlacesSource, Viewer,
    known_landmarks, known_places,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Positions looked up, or stored places removed, at a time.
const PAGE: u32 = 300;
/// How long the worker waits for a wake before it looks again.
const AGAIN: Duration = Duration::from_secs(2);
/// How long it waits after something could not be read or written.
const AFTER_AN_ERROR: Duration = Duration::from_secs(60);

/// How a border file is fetched: from its address in `serve`, from bytes at hand in tests.
/// The function it is given hears the bytes read so far; false from it stops the download.
pub(crate) type Fetch =
    Box<dyn Fn(&PlacesFolder, &PlacesFile, &mut dyn FnMut(u64) -> bool) -> Result<(), InstallError> + Send + Sync>;

/// A download under way.
struct Downloading {
    /// Bytes of the gzipped file read so far.
    done: u64,
    total: u64,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Status {
    running: Option<Downloading>,
    /// Why the last download failed, until another one starts.
    failed: Option<String>,
    /// Why the file found at start cannot be used.
    damaged: Option<String>,
    /// Photos still to be looked up, once counted.
    waiting: Option<u64>,
    /// Place names are off and what was stored is still being removed.
    removing: bool,
}

/// Place names, or landmarks, between the routes, the download and the worker.
pub(crate) struct PlacesDesk {
    looked: Looked,
    folder: PlacesFolder,
    /// The file this build knows.
    known: PlacesFile,
    fetch: Fetch,
    status: Mutex<Status>,
    /// Held by whoever installs or removes a file.
    changing: Mutex<()>,
    /// Set by [`PlacesDesk::changed`]; the worker takes it.
    woken: Mutex<bool>,
    wake: Condvar,
}

impl PlacesDesk {
    /// The files in `folder`, and the one this build knows fetched from its address.
    pub(crate) fn new(looked: Looked, folder: PlacesFolder) -> PlacesDesk {
        let fetch: Fetch = Box::new(|folder, file, progress| {
            let source = PlacesSource::system().map_err(InstallError::Failed)?;
            folder.install(file, &source, progress)
        });
        let known = match looked {
            Looked::Places => known_places(),
            Looked::Landmarks => known_landmarks(),
        };
        PlacesDesk::with(looked, folder, known, fetch)
    }

    /// The desk that knows `known` and gets it by `fetch`.
    pub(crate) fn with(looked: Looked, folder: PlacesFolder, known: PlacesFile, fetch: Fetch) -> PlacesDesk {
        PlacesDesk {
            looked,
            folder,
            known,
            fetch,
            status: Mutex::new(Status::default()),
            changing: Mutex::new(()),
            woken: Mutex::new(false),
            wake: Condvar::new(),
        }
    }

    /// What the log calls it.
    fn called(&self) -> &'static str {
        match self.looked {
            Looked::Places => "places",
            Looked::Landmarks => "landmarks",
        }
    }

    /// The id and the release of the file in use. Copied, and the file let go at once: held on to,
    /// it could not be closed to be replaced.
    fn in_use(&self, viewer: &Viewer) -> Option<(String, String)> {
        match self.looked {
            Looked::Places => viewer.places().map(|f| (f.id().to_owned(), f.release().to_owned())),
            Looked::Landmarks => viewer.landmarks().map(|f| (f.id().to_owned(), f.release().to_owned())),
        }
    }

    fn uses(&self, viewer: &Viewer, id: &str) -> bool {
        self.in_use(viewer).is_some_and(|(used, _)| used == id)
    }

    /// Opens the installed file `id` and uses it from now on, or says why it cannot be used.
    fn take_up(&self, viewer: &Viewer, id: &str) -> Result<(), String> {
        let path = self.folder.for_reader(id);
        match self.looked {
            Looked::Places => viewer.replace_places(Some(Borders::open(&path)?)),
            Looked::Landmarks => viewer.replace_landmarks(Some(Landmarks::open(&path)?)),
        };
        Ok(())
    }

    fn let_go(&self, viewer: &Viewer) {
        match self.looked {
            Looked::Places => viewer.replace_places(None),
            Looked::Landmarks => viewer.replace_landmarks(None),
        };
    }

    /// Takes up what is installed, before the server answers: the known file, or else the last
    /// by name that opens. Nothing here stops the server.
    pub(crate) fn open(&self, viewer: &Viewer) {
        let _changing = self.changing();
        if let Err(e) = self.folder.tidy() {
            eprintln!("{}: {e}", self.called());
        }
        let mut ids = match self.folder.installed() {
            Ok(ids) => ids,
            Err(e) => {
                eprintln!("{}: off: its files cannot be listed: {e}", self.called());
                return;
            }
        };
        // Sorted by name already: the known one goes to the end, which is tried first.
        ids.sort_by_key(|id| *id == self.known.id);
        let mut why = None;
        for id in ids.iter().rev() {
            match self.take_up(viewer, id) {
                Ok(()) => {
                    self.remove_others(id);
                    return;
                }
                Err(e) => {
                    why.get_or_insert(e);
                }
            }
        }
        if let Some(why) = why {
            eprintln!("{}: off: the file cannot be used: {why}", self.called());
            self.status().damaged = Some(why);
        }
    }

    /// Something changed that the worker should see soon.
    pub(crate) fn changed(&self) {
        *self.woken.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.wake.notify_all();
    }

    /// Waits for [`PlacesDesk::changed`] or `at_most`.
    fn wait_wake(&self, at_most: Duration) {
        let woken = self.woken.lock().unwrap_or_else(|p| p.into_inner());
        let (mut woken, _) = self
            .wake
            .wait_timeout_while(woken, at_most, |w| !*w)
            .unwrap_or_else(|p| p.into_inner());
        *woken = false;
    }

    fn status(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn changing(&self) -> MutexGuard<'_, ()> {
        self.changing.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn remove(&self, id: &str) {
        if let Err(e) = self.folder.remove(id) {
            eprintln!("{}: a file could not be deleted: {e}", self.called());
        }
    }

    /// Removes every installed file but `keep`.
    fn remove_others(&self, keep: &str) {
        match self.folder.installed() {
            Ok(ids) => ids.iter().filter(|id| *id != keep).for_each(|id| self.remove(id)),
            Err(e) => eprintln!("{}: its files cannot be listed: {e}", self.called()),
        }
    }
}

/// Starts the download of the known file, unless it is the one in use.
fn start_download(app: &Arc<App>, looked: Looked) -> Result<(), Failure> {
    let desk = app.desk(looked);
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut status = desk.status();
        if status.running.is_some() {
            return Err(Failure(StatusCode::CONFLICT, "a download is under way".into()));
        }
        // Asked under this hold: turning place names off lets the borders go first and then ends what
        // is running here.
        if looked == Looked::Landmarks && app.viewer.places().is_none() {
            return Err(Failure(StatusCode::CONFLICT, "place names are off".into()));
        }
        if desk.uses(&app.viewer, &desk.known.id) {
            return Ok(());
        }
        status.running = Some(Downloading {
            done: 0,
            total: desk.known.size,
            cancel: cancel.clone(),
        });
        status.failed = None;
    }
    let on = app.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("{}-download", desk.called()))
        .spawn(move || download(&on, looked, &cancel));
    if let Err(e) = spawned {
        eprintln!("{}: the download cannot be started: {e}", desk.called());
        let mut status = desk.status();
        status.running = None;
        status.failed = Some("the download could not be started".into());
    }
    Ok(())
}

/// Fetches the known file and puts it in the old one's place.
fn download(app: &App, looked: Looked, cancel: &AtomicBool) {
    let desk = app.desk(looked);
    let id = desk.known.id.as_str();
    eprintln!("{}: downloading {id}", desk.called());
    let fetched = (desk.fetch)(&desk.folder, &desk.known, &mut |done| {
        if let Some(running) = &mut desk.status().running {
            running.done = done;
        }
        !cancel.load(Ordering::SeqCst)
    });
    let changing = desk.changing();
    let mut installed = false;
    let mut failed = None;
    if cancel.load(Ordering::SeqCst) || fetched == Err(InstallError::Cancelled) {
        if fetched.is_ok() && !desk.uses(&app.viewer, id) {
            desk.remove(id);
        }
        eprintln!("{}: the download was cancelled", desk.called());
    } else {
        match fetched.map(|()| desk.take_up(&app.viewer, id)) {
            Ok(Ok(())) => {
                desk.remove_others(id);
                installed = true;
                eprintln!("{}: {id} is in use", desk.called());
            }
            Ok(Err(why)) => {
                desk.remove(id);
                failed = Some(format!("the downloaded file cannot be used: {why}"));
            }
            Err(why) => failed = Some(why.to_string()),
        }
        if let Some(why) = &failed {
            eprintln!("{}: {why}", desk.called());
        }
    }
    // What the download changed is in place before its progress goes, so that no answer between
    // the two says neither.
    {
        let mut status = desk.status();
        if installed {
            status.damaged = None;
            status.waiting = None;
            status.removing = false;
        }
        status.failed = failed;
        status.running = None;
    }
    drop(changing);
    desk.changed();
}

/// Turns place names or landmarks off and deletes the files; whether they all could be. Blocks.
fn turn_off(app: &App, looked: Looked) -> bool {
    let desk = app.desk(looked);
    if let Some(running) = &desk.status().running {
        running.cancel.store(true, Ordering::SeqCst);
    }
    let _changing = desk.changing();
    desk.let_go(&app.viewer);
    let removed = desk
        .folder
        .installed()
        .and_then(|ids| ids.iter().try_for_each(|id| desk.folder.remove(id)));
    {
        let mut status = desk.status();
        status.removing = true;
        status.waiting = None;
        status.failed = None;
        status.damaged = None;
    }
    desk.changed();
    match removed {
        Ok(()) => eprintln!("{}: off", desk.called()),
        Err(e) => {
            eprintln!("{}: a file could not be deleted: {e}", desk.called());
            return false;
        }
    }
    true
}

/// Starts the workers.
pub(crate) fn start(app: &Arc<App>) {
    for looked in [Looked::Places, Looked::Landmarks] {
        let called = app.desk(looked).called();
        let app = app.clone();
        let spawned = std::thread::Builder::new().name(called.into()).spawn(move || {
            let mut worker = Worker {
                looked,
                reader: None,
                placed: None,
            };
            loop {
                worker.turn(&app);
            }
        });
        if let Err(e) = spawned {
            eprintln!("{called}: the worker cannot be started: {e}");
        }
    }
}

/// Stores what one page of positions was found to be.
type Store = Box<dyn FnOnce(&Instance) -> fotela_core::Result<()> + Send>;

struct Worker {
    looked: Looked,
    reader: Option<IndexReader>,
    /// The file every position was looked up in at the last pass.
    placed: Option<String>,
}

impl Worker {
    fn turn(&mut self, app: &App) {
        let desk = app.desk(self.looked);
        if app.look_only.is_on() || app.writer.stopped() {
            desk.wait_wake(AGAIN);
            return;
        }
        if let Err(why) = self.pass(app) {
            self.reader = None;
            self.placed = None;
            // Look only began meanwhile: nothing went wrong.
            if !app.look_only.is_on() {
                eprintln!("{}: {why}; trying again in a minute", desk.called());
                desk.wait_wake(AFTER_AN_ERROR);
            }
        }
    }

    /// Looks up what is left, or removes what was stored, and then waits.
    fn pass(&mut self, app: &App) -> Result<(), String> {
        let looked = self.looked;
        let desk = app.desk(looked);
        let reader = match &mut self.reader {
            Some(reader) => reader,
            None => self.reader.insert(app.viewer.reader().map_err(|e| e.to_string())?),
        };
        let Some((file, _)) = desk.in_use(&app.viewer) else {
            self.placed = None;
            while reader.has_looked(looked).map_err(|e| e.to_string())? {
                if desk.in_use(&app.viewer).is_some() || app.look_only.is_on() {
                    return Ok(());
                }
                // Also said of a removal that a restart interrupted.
                desk.status().removing = true;
                on_writer(app, move |inst| inst.looked_clear(looked, PAGE))?;
            }
            desk.status().removing = false;
            desk.wait_wake(AGAIN);
            return Ok(());
        };
        let changed = reader.changed().map_err(|e| e.to_string())?;
        if self.placed.as_ref() == Some(&file) && !changed {
            desk.wait_wake(AGAIN);
            return Ok(());
        }
        self.placed = None;
        let mut waiting = reader.positions_to_look_count(looked, &file).map_err(|e| e.to_string())?;
        desk.status().waiting = Some(waiting);
        let mut after = String::new();
        loop {
            app.requests.wait_quiet();
            if app.look_only.is_on() || !desk.uses(&app.viewer, &file) {
                return Ok(());
            }
            let page = reader
                .positions_to_look(looked, &file, &after, PAGE)
                .map_err(|e| e.to_string())?;
            let Some(last) = page.last() else {
                break;
            };
            after = last.asset_id.clone();
            let stored = page.len() as u64;
            let Some(store) = look_up(&app.viewer, looked, &file, page).map_err(|e| e.to_string())? else {
                return Ok(());
            };
            on_writer(app, store)?;
            waiting = waiting.saturating_sub(stored);
            desk.status().waiting = Some(waiting);
        }
        desk.status().waiting = Some(0);
        self.placed = Some(file);
        // A rest even while something commits all the time, as an import does: the index is
        // not counted and searched again at once.
        desk.wait_wake(AGAIN);
        Ok(())
    }
}

/// Looks `page` up in the file `file`; what stores it, or none when that file is no longer in use.
fn look_up(
    viewer: &Viewer,
    looked: Looked,
    file: &str,
    page: Vec<fotela_core::Position>,
) -> Result<Option<Store>, Box<dyn std::error::Error>> {
    Ok(match looked {
        Looked::Places => {
            let Some(borders) = viewer.places().filter(|f| f.id() == file) else {
                return Ok(None);
            };
            let found = page
                .into_iter()
                .map(|p| borders.find(p.lat, p.lon).map(|placed| (p, placed)))
                .collect::<Result<Vec<_>, _>>()?;
            Some(Box::new(move |inst| inst.places_put(&found)))
        }
        Looked::Landmarks => {
            let Some(landmarks) = viewer.landmarks().filter(|f| f.id() == file) else {
                return Ok(None);
            };
            let found = page
                .into_iter()
                .map(|p| landmarks.find(p.lat, p.lon).map(|marked| (p, marked)))
                .collect::<Result<Vec<_>, _>>()?;
            Some(Box::new(move |inst| inst.landmarks_put(&found)))
        }
    })
}

/// Runs `work` on the writer thread. Answered whatever happens, so that the writer goes on.
pub(crate) fn on_writer<T: Send + 'static>(
    app: &App,
    work: impl FnOnce(&Instance) -> fotela_core::Result<T> + Send + 'static,
) -> Result<T, String> {
    let done = app.writer.run(move |inst| {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(inst)));
        Ok(match done {
            Ok(done) => done.map_err(|e| e.to_string()),
            Err(_) => Err("a panic".to_owned()),
        })
    });
    done.map_err(|e| e.to_string())?
}

/// Where place names stand, as the page reads it: the borders, and the landmarks within.
fn answer(app: &App) -> Response {
    let mut body = stand(app, Looked::Places);
    body["landmarks"] = stand(app, Looked::Landmarks);
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// Where one of the two stands.
fn stand(app: &App, looked: Looked) -> serde_json::Value {
    let desk = app.desk(looked);
    let status = desk.status();
    let file = desk.in_use(&app.viewer);
    let known = &desk.known;
    let mut body = serde_json::json!({
        "on": file.is_some(),
        "offered": { "id": known.id, "download": known.size, "size": known.unpacked },
        "update": file.as_ref().is_some_and(|(id, _)| *id != known.id),
        "removing": file.is_none() && status.removing,
    });
    if let Some(running) = &status.running {
        body["download"] = serde_json::json!({ "done": running.done, "total": running.total });
    }
    if let Some(failed) = &status.failed {
        body["failed"] = failed.as_str().into();
    }
    if let Some(damaged) = &status.damaged {
        body["damaged"] = damaged.as_str().into();
    }
    if let (Some(waiting), true) = (status.waiting, file.is_some()) {
        body["waiting"] = waiting.into();
    }
    drop(status);
    if let Some((id, release)) = file {
        let size = desk.folder.size(&id).unwrap_or_else(|e| {
            eprintln!("{}: {e}", desk.called());
            0
        });
        body["file"] = serde_json::json!({ "id": id, "release": release, "size": size });
    }
    body
}

fn bad(message: impl Into<String>) -> Failure {
    Failure(StatusCode::BAD_REQUEST, message.into().into())
}

/// The body of a change is `{}`.
fn nothing_said(body: &[u8]) -> Result<(), Failure> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| bad(format!("the body is not JSON: {e}")))?;
    let object = value.as_object().ok_or_else(|| bad("the body is not a JSON object"))?;
    crate::serve::only_keys(object, &[]).map_err(bad)
}

/// `GET /api/admin/places`: whether place names and landmarks are on, their files, and a download
/// as it goes.
pub(crate) async fn state(State(app): State<Arc<App>>) -> Response {
    answer(&app)
}

fn turn_on(app: &Arc<App>, looked: Looked, body: &[u8]) -> Result<Response, Failure> {
    nothing_said(body)?;
    start_download(app, looked)?;
    Ok(answer(app))
}

fn cancel_download(app: &App, looked: Looked, body: &[u8]) -> Result<Response, Failure> {
    nothing_said(body)?;
    if let Some(running) = &app.desk(looked).status().running {
        running.cancel.store(true, Ordering::SeqCst);
    }
    Ok(answer(app))
}

/// Turns these off, in this order.
async fn turned_off(app: Arc<App>, which: &'static [Looked], body: &[u8]) -> Result<Response, Failure> {
    nothing_said(body)?;
    let off = tokio::task::spawn_blocking(move || {
        // Every one is turned off, whatever became of the one before.
        let mut deleted = true;
        for looked in which {
            deleted &= turn_off(&app, *looked);
        }
        (deleted, answer(&app))
    });
    match off.await {
        Ok((true, answered)) => Ok(answered),
        Ok((false, _)) => Err(Failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "a file could not be deleted; the server's log says why".into(),
        )),
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
}

/// `POST /api/admin/places/on`: turns place names on, updates the borders, or tries again.
pub(crate) async fn on(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    turn_on(&app, Looked::Places, &body)
}

/// `POST /api/admin/places/cancel`: ends a download; what was in use stays.
pub(crate) async fn cancel(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    cancel_download(&app, Looked::Places, &body)
}

/// `POST /api/admin/places/off`: deletes the border file, and the landmarks with it; the workers
/// then remove every name.
pub(crate) async fn off(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    turned_off(app, &[Looked::Places, Looked::Landmarks], &body).await
}

/// `POST /api/admin/places/landmarks/on`: turns landmarks on, updates them, or tries again. 409
/// while place names are off.
pub(crate) async fn landmarks_on(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    turn_on(&app, Looked::Landmarks, &body)
}

/// `POST /api/admin/places/landmarks/cancel`: ends a download of them.
pub(crate) async fn landmarks_cancel(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    cancel_download(&app, Looked::Landmarks, &body)
}

/// `POST /api/admin/places/landmarks/off`: deletes the landmark file; the towns stay.
pub(crate) async fn landmarks_off(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    turned_off(app, &[Looked::Landmarks], &body).await
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::serve::tests::Library;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use fotela_media::testkit::{JpegSpec, photo_jpeg};
    use fotela_protocol::Role;
    use serde_json::{Value, json};
    use std::io::Write as _;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    const STATE: &str = "/api/admin/places";
    const ON: &str = "/api/admin/places/on";
    const CANCEL: &str = "/api/admin/places/cancel";
    const OFF: &str = "/api/admin/places/off";
    const LANDMARKS_ON: &str = "/api/admin/places/landmarks/on";
    const LANDMARKS_CANCEL: &str = "/api/admin/places/landmarks/cancel";
    const LANDMARKS_OFF: &str = "/api/admin/places/landmarks/off";
    const REFUSED: &str = "the download failed: the server answered 404";

    /// What the stand-in download does.
    #[derive(Clone, Copy, PartialEq)]
    enum Plan {
        Give,
        Fail,
        /// Says it is half way, again and again, until the plan changes.
        Hold,
    }

    fn fixture(n: u32) -> Vec<u8> {
        fixture_of("small", n)
    }

    fn fixture_of(kind: &str, n: u32) -> Vec<u8> {
        let name = format!("../fotela-core/tests/fixtures/places/{kind}.{n}.db");
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
    }

    /// The fixture `<kind>.n` as it would be published, and its gzipped bytes.
    fn published(kind: &str, n: u32) -> (PlacesFile, Vec<u8>) {
        let bytes = fixture_of(kind, n);
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&bytes).unwrap();
        let gz = encoder.finish().unwrap();
        let sha256 = ring::digest::digest(&ring::digest::SHA256, &gz)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let file = PlacesFile {
            id: format!("{kind}.{n}"),
            url: String::new(),
            size: gz.len() as u64,
            sha256,
            unpacked: bytes.len() as u64,
        };
        (file, gz)
    }

    /// A server with an administrator, which knows the file `small.n` and downloads it from the
    /// test.
    struct Places {
        lib: Library,
        token: String,
        plan: Arc<Mutex<Plan>>,
        fetched: Arc<AtomicUsize>,
        size: u64,
    }

    impl Places {
        fn knowing(n: u32) -> Places {
            let plan = Arc::new(Mutex::new(Plan::Give));
            let fetched = Arc::new(AtomicUsize::new(0));
            let known = ["small", "landmarks"].map(|kind| {
                let (file, gz) = published(kind, n);
                let (planned, counted) = (plan.clone(), fetched.clone());
                let fetch: Fetch = Box::new(move |folder, file, progress| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    loop {
                        let now = *planned.lock().unwrap();
                        match now {
                            Plan::Give => return folder.install_from(file, &mut gz.as_slice(), progress),
                            Plan::Fail => return Err(InstallError::Failed(REFUSED.into())),
                            Plan::Hold if !progress(file.size / 2) => return Err(InstallError::Cancelled),
                            Plan::Hold => std::thread::sleep(Duration::from_millis(10)),
                        }
                    }
                });
                (file, fetch)
            });
            let size = known[0].0.size;
            let accounts = vec![(1, Role::Administrator, vec![]), (2, Role::Member, vec![])];
            let lib = Library::placing(accounts, known);
            start(&lib.app);
            let token = lib.session(1);
            Places {
                lib,
                token,
                plan,
                fetched,
                size,
            }
        }

        fn plan(&self, plan: Plan) {
            *self.plan.lock().unwrap() = plan;
        }

        /// The file `small.n` put there and taken up, as at a start.
        fn having(&self, n: u32) {
            self.put(n, &fixture(n));
        }

        fn put(&self, n: u32, bytes: &[u8]) {
            let path = self.lib.app.places.folder.for_reader(&format!("small.{n}"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
            self.lib.app.places.open(&self.lib.app.viewer);
            self.lib.app.places.changed();
        }

        fn installed(&self) -> Vec<String> {
            self.lib.app.places.folder.installed().unwrap()
        }

        fn state(&self) -> Value {
            let (status, state) = self.lib.get(STATE, &self.token);
            assert_eq!(status, 200, "{state}");
            state
        }

        /// The names of the photo's place, in English where there are, or null.
        fn called(&self, asset: &str) -> [Value; 3] {
            let (status, detail) = self.lib.get(&format!("/api/v1/assets/{asset}"), &self.token);
            assert_eq!(status, 200, "{detail}");
            ["near", "landmark", "town"].map(|part| {
                let name = &detail["place"][part];
                name.get("en").unwrap_or(&name["name"]).clone()
            })
        }

        #[track_caller]
        fn comes_to(&self, asset: &str, names: [Value; 3]) {
            let began = Instant::now();
            while self.called(asset) != names {
                assert!(began.elapsed() < Duration::from_secs(30), "{:?}", self.called(asset));
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn landmark_files(&self) -> Vec<String> {
            self.lib.app.landmarks.folder.installed().unwrap()
        }

        /// Landmarks turned on and looked up.
        #[track_caller]
        fn with_landmarks(&self) {
            self.done(LANDMARKS_ON);
            self.when(|s| s["landmarks"]["on"] == true && s["landmarks"]["waiting"] == 0);
        }

        fn post(&self, path: &str) -> (u16, Value) {
            let (status, body) = self.lib.send("POST", path, &self.token, Some("{}"));
            (status, serde_json::from_slice(&body).unwrap())
        }

        #[track_caller]
        fn done(&self, path: &str) -> Value {
            let (status, state) = self.post(path);
            assert_eq!(status, 200, "{path}: {state}");
            state
        }

        #[track_caller]
        fn when(&self, what: impl Fn(&Value) -> bool) -> Value {
            let began = Instant::now();
            loop {
                let state = self.state();
                if what(&state) {
                    return state;
                }
                assert!(began.elapsed() < Duration::from_secs(30), "{state}");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        /// The state once no download runs.
        #[track_caller]
        fn ended(&self) -> Value {
            self.when(|s| s.get("download").is_none())
        }

        /// Imports a photo taken in the fixtures' Harbour; its asset id.
        fn photo(&self) -> String {
            let src = tempfile::tempdir().unwrap();
            let spec = JpegSpec {
                date_time_original: Some("2024:05:05 10:00:00"),
                gps: Some((50.62, 10.2)),
                payload: b"at the harbour",
                ..Default::default()
            };
            std::fs::write(src.path().join("there.jpg"), photo_jpeg(&spec, 64, 32)).unwrap();
            let from = src.path().to_owned();
            self.lib
                .app
                .writer
                .run(move |inst| inst.import("family", &from).map(drop))
                .unwrap();
            let (_, timeline) = self.lib.get("/api/v1/libraries/family/timeline", &self.token);
            let items = timeline["items"].as_array().unwrap();
            let there = items.iter().find(|i| i["name"] == "there.jpg").unwrap();
            there["id"].as_str().unwrap().to_owned()
        }

        /// The English name of the photo's town, or null.
        fn town(&self, asset: &str) -> Value {
            let (status, detail) = self.lib.get(&format!("/api/v1/assets/{asset}"), &self.token);
            assert_eq!(status, 200, "{detail}");
            detail["place"]["town"]["en"].clone()
        }

        #[track_caller]
        fn named(&self, asset: &str, town: &str) {
            let began = Instant::now();
            while self.town(asset) != town {
                assert!(began.elapsed() < Duration::from_secs(30), "{}", self.town(asset));
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        fn stored(&self) -> bool {
            self.lib.app.viewer.reader().unwrap().has_looked(Looked::Places).unwrap()
        }
    }

    #[test]
    fn nothing_is_fetched_until_an_administrator_asks() {
        let places = Places::knowing(1);
        places.lib.app.places.open(&places.lib.app.viewer);
        let size = places.size;
        let unpacked = fixture(1).len() as u64;
        let (landmarks, _) = published("landmarks", 1);
        let off = json!({
            "on": false,
            "offered": { "id": "small.1", "download": size, "size": unpacked },
            "update": false,
            "removing": false,
            "landmarks": {
                "on": false,
                "offered": { "id": "landmarks.1", "download": landmarks.size, "size": landmarks.unpacked },
                "update": false,
                "removing": false,
            },
        });
        assert_eq!(places.state(), off);
        assert_eq!(places.done(CANCEL), off);
        places.done(OFF);
        let member = places.lib.session(2);
        let (status, _) = places.lib.send("POST", ON, &member, Some("{}"));
        assert_eq!(status, 403);
        let (status, _) = places.lib.send("POST", ON, &places.token, Some(r#"{"url":"elsewhere"}"#));
        assert_eq!(status, 400);
        assert_eq!(
            places.when(|s| s["removing"] == false && s["landmarks"]["removing"] == false),
            off
        );
        assert_eq!(places.fetched.load(Ordering::SeqCst), 0);
        assert!(places.installed().is_empty());
    }

    #[test]
    fn turned_on_the_file_is_installed_and_the_page_is_told_how_far_it_is() {
        let places = Places::knowing(1);
        places.plan(Plan::Hold);
        places.done(ON);
        let half = places.size / 2;
        let under_way = places.when(|s| s["download"]["done"] == half);
        assert_eq!(under_way["download"], json!({ "done": half, "total": places.size }));
        assert_eq!(under_way["on"], false);
        places.plan(Plan::Give);
        let on = places.ended();
        assert_eq!(
            (&on["on"], &on["update"], on.get("failed")),
            (&json!(true), &json!(false), None)
        );
        let size = fixture(1).len();
        assert_eq!(on["file"], json!({ "id": "small.1", "release": "none", "size": size }));
        assert_eq!(places.installed(), ["small.1"]);
        places.when(|s| s["waiting"] == 0);
        // The file in use is the known one: there is nothing to do.
        assert!(places.done(ON).get("download").is_none());
        assert_eq!(places.fetched.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_download_that_fails_says_why_and_leaves_what_was_there() {
        for older in [false, true] {
            let places = Places::knowing(2);
            if older {
                places.having(1);
            }
            places.plan(Plan::Fail);
            places.done(ON);
            let after = places.ended();
            assert_eq!(after["failed"], REFUSED, "{after}");
            assert_eq!(after["on"], older);
            assert_eq!(after["file"]["id"], if older { json!("small.1") } else { Value::Null });
            assert_eq!(places.installed(), if older { vec!["small.1"] } else { vec![] });
        }
    }

    #[test]
    fn a_cancelled_download_leaves_place_names_as_they_were() {
        for older in [false, true] {
            let places = Places::knowing(2);
            if older {
                places.having(1);
            }
            places.plan(Plan::Hold);
            places.done(ON);
            places.done(CANCEL);
            let after = places.ended();
            assert_eq!((after.get("failed"), &after["on"]), (None, &json!(older)), "{after}");
            assert_eq!(after["file"]["id"], if older { json!("small.1") } else { Value::Null });
            assert_eq!(places.installed(), if older { vec!["small.1"] } else { vec![] });
        }
    }

    #[test]
    fn an_update_is_offered_and_not_fetched_and_then_takes_the_old_files_place() {
        let places = Places::knowing(2);
        places.having(1);
        let photo = places.photo();
        places.named(&photo, "Harbour");
        let before = places.state();
        assert_eq!((&before["on"], &before["update"]), (&json!(true), &json!(true)), "{before}");
        assert_eq!(before["file"]["id"], "small.1");
        assert_eq!(before["offered"]["id"], "small.2");
        assert_eq!(places.fetched.load(Ordering::SeqCst), 0);

        places.done(ON);
        let after = places.ended();
        assert_eq!((&after["file"]["id"], &after["update"]), (&json!("small.2"), &json!(false)));
        assert_eq!(places.installed(), ["small.2"]);
        places.named(&photo, "New Harbour");
    }

    #[test]
    fn turned_off_the_file_is_gone_and_so_is_every_name() {
        let places = Places::knowing(2);
        places.having(1);
        let photo = places.photo();
        places.named(&photo, "Harbour");

        let off = places.done(OFF);
        assert_eq!(
            (&off["on"], off.get("file"), off.get("waiting")),
            (&json!(false), None, None),
            "{off}"
        );
        assert!(places.installed().is_empty());
        assert_eq!(places.town(&photo), Value::Null);
        places.when(|s| s["removing"] == false);
        assert!(!places.stored());

        // Also while a download runs, which is ended by it.
        places.having(1);
        places.named(&photo, "Harbour");
        places.plan(Plan::Hold);
        places.done(ON);
        places.done(OFF);
        let after = places.ended();
        assert_eq!((after.get("failed"), &after["on"]), (None, &json!(false)), "{after}");
        assert!(places.installed().is_empty());
        places.when(|s| s["removing"] == false);
        assert!(!places.stored());
    }

    #[test]
    fn a_second_download_is_refused_while_one_runs() {
        let places = Places::knowing(1);
        places.plan(Plan::Hold);
        places.done(ON);
        let (status, refused) = places.post(ON);
        assert_eq!(
            (status, &refused["error"]),
            (409, &json!("a download is under way")),
            "{refused}"
        );
        places.plan(Plan::Give);
        assert_eq!(places.ended()["on"], true);
        assert_eq!(places.fetched.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_damaged_file_turns_place_names_off_and_says_so() {
        let places = Places::knowing(1);
        places.put(1, b"not a database");
        let state = places.state();
        assert_eq!(state["on"], false, "{state}");
        assert!(state["damaged"].as_str().is_some_and(|why| !why.is_empty()), "{state}");
        assert_eq!(places.installed(), ["small.1"]);
        assert_eq!(places.fetched.load(Ordering::SeqCst), 0);

        places.done(ON);
        let after = places.ended();
        assert_eq!((&after["on"], after.get("damaged")), (&json!(true), None), "{after}");
    }

    #[test]
    fn landmarks_are_turned_on_only_while_place_names_are() {
        let places = Places::knowing(1);
        let (status, refused) = places.post(LANDMARKS_ON);
        assert_eq!((status, &refused["error"]), (409, &json!("place names are off")), "{refused}");
        assert_eq!(places.fetched.load(Ordering::SeqCst), 0);

        places.having(1);
        let photo = places.photo();
        places.named(&photo, "Harbour");
        assert_eq!(places.called(&photo), [Value::Null, Value::Null, json!("Harbour")]);
        places.with_landmarks();
        places.comes_to(&photo, [Value::Null, json!("King's Park"), json!("Harbour")]);
        assert_eq!(places.landmark_files(), ["landmarks.1"]);
        assert_eq!(places.installed(), ["small.1"], "each lists its own files");
    }

    #[test]
    fn landmarks_turned_off_leave_the_towns() {
        let places = Places::knowing(1);
        places.having(1);
        let photo = places.photo();
        places.with_landmarks();
        places.comes_to(&photo, [Value::Null, json!("King's Park"), json!("Harbour")]);
        let after = places.done(LANDMARKS_OFF);
        assert_eq!(
            (&after["on"], &after["landmarks"]["on"]),
            (&json!(true), &json!(false)),
            "{after}"
        );
        assert_eq!(places.called(&photo), [Value::Null, Value::Null, json!("Harbour")]);
        assert!(places.landmark_files().is_empty());
        places.when(|s| s["landmarks"]["removing"] == false);
        let reader = places.lib.app.viewer.reader().unwrap();
        assert!(!reader.has_looked(Looked::Landmarks).unwrap());
        assert!(places.stored());
    }

    #[test]
    fn turning_place_names_off_turns_landmarks_off_and_ends_their_download() {
        let places = Places::knowing(1);
        places.having(1);
        let photo = places.photo();
        places.with_landmarks();
        places.comes_to(&photo, [Value::Null, json!("King's Park"), json!("Harbour")]);
        let off = places.done(OFF);
        assert_eq!((&off["on"], &off["landmarks"]["on"]), (&json!(false), &json!(false)), "{off}");
        assert!(places.landmark_files().is_empty());
        assert_eq!(places.called(&photo), [Value::Null, Value::Null, Value::Null]);

        places.having(1);
        places.plan(Plan::Hold);
        places.done(LANDMARKS_ON);
        places.done(OFF);
        let after = places.when(|s| s["landmarks"].get("download").is_none());
        assert_eq!(
            (after["landmarks"].get("failed"), &after["landmarks"]["on"]),
            (None, &json!(false)),
            "{after}"
        );
        assert!(places.landmark_files().is_empty());
    }

    #[test]
    fn a_download_of_landmarks_is_cancelled_or_fails_without_the_towns() {
        let places = Places::knowing(1);
        places.having(1);
        for (plan, failed) in [(Plan::Hold, None), (Plan::Fail, Some(json!(REFUSED)))] {
            places.plan(plan);
            places.done(LANDMARKS_ON);
            if plan == Plan::Hold {
                places.done(LANDMARKS_CANCEL);
            }
            let after = places.when(|s| s["landmarks"].get("download").is_none());
            assert_eq!(after["landmarks"].get("failed"), failed.as_ref(), "{after}");
            assert_eq!((&after["on"], after.get("failed")), (&json!(true), None), "{after}");
        }
    }

    #[test]
    fn a_damaged_landmark_file_leaves_the_towns() {
        let places = Places::knowing(1);
        places.having(1);
        let photo = places.photo();
        // A border file is no landmark file, though both are of format 1.
        for bytes in [b"not a database".to_vec(), fixture(1)] {
            let path = places.lib.app.landmarks.folder.for_reader("landmarks.1");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
            places.lib.app.landmarks.open(&places.lib.app.viewer);
            let state = places.state();
            assert_eq!(
                (&state["on"], &state["landmarks"]["on"]),
                (&json!(true), &json!(false)),
                "{state}"
            );
            assert!(state["landmarks"]["damaged"].is_string(), "{state}");
        }
        places.named(&photo, "Harbour");
    }
}
