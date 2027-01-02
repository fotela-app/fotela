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

use crate::serve::{App, Failure};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::{Borders, IndexReader, InstallError, Instance, PlacesFile, PlacesFolder, PlacesSource, known_places};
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

/// Place names, between the routes, the download and the worker.
pub(crate) struct PlacesDesk {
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
    pub(crate) fn new(folder: PlacesFolder) -> PlacesDesk {
        let fetch: Fetch = Box::new(|folder, file, progress| {
            let source = PlacesSource::system().map_err(InstallError::Failed)?;
            folder.install(file, &source, progress)
        });
        PlacesDesk::with(folder, known_places(), fetch)
    }

    /// The desk that knows `known` and gets it by `fetch`.
    pub(crate) fn with(folder: PlacesFolder, known: PlacesFile, fetch: Fetch) -> PlacesDesk {
        PlacesDesk {
            folder,
            known,
            fetch,
            status: Mutex::new(Status::default()),
            changing: Mutex::new(()),
            woken: Mutex::new(false),
            wake: Condvar::new(),
        }
    }

    /// Takes up what is installed, before the server answers: the known file, or else the last
    /// by name that opens. Nothing here stops the server.
    pub(crate) fn open(&self, viewer: &fotela_core::Viewer) {
        let _changing = self.changing();
        if let Err(e) = self.folder.tidy() {
            eprintln!("places: {e}");
        }
        let mut ids = match self.folder.installed() {
            Ok(ids) => ids,
            Err(e) => {
                eprintln!("places: off: the border files cannot be listed: {e}");
                return;
            }
        };
        // Sorted by name already: the known one goes to the end, which is tried first.
        ids.sort_by_key(|id| *id == self.known.id);
        let mut why = None;
        for id in ids.iter().rev() {
            match Borders::open(&self.folder.for_reader(id)) {
                Ok(borders) => {
                    viewer.replace_places(Some(borders));
                    self.remove_others(id);
                    return;
                }
                Err(e) => {
                    why.get_or_insert(e);
                }
            }
        }
        if let Some(why) = why {
            eprintln!("places: off: the border file cannot be used: {why}");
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
            eprintln!("places: a border file could not be deleted: {e}");
        }
    }

    /// Removes every installed file but `keep`.
    fn remove_others(&self, keep: &str) {
        match self.folder.installed() {
            Ok(ids) => ids.iter().filter(|id| *id != keep).for_each(|id| self.remove(id)),
            Err(e) => eprintln!("places: the border files cannot be listed: {e}"),
        }
    }
}

/// Starts the download of the known file, unless it is the one in use.
fn start_download(app: &Arc<App>) -> Result<(), Failure> {
    let desk = &app.places;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut status = desk.status();
        if status.running.is_some() {
            return Err(Failure(StatusCode::CONFLICT, "a download is under way".into()));
        }
        if app.viewer.places().is_some_and(|b| b.id() == desk.known.id) {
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
        .name("places-download".into())
        .spawn(move || download(&on, &cancel));
    if let Err(e) = spawned {
        eprintln!("places: the download cannot be started: {e}");
        let mut status = desk.status();
        status.running = None;
        status.failed = Some("the download could not be started".into());
    }
    Ok(())
}

/// Fetches the known file and puts it in the old one's place.
fn download(app: &App, cancel: &AtomicBool) {
    let desk = &app.places;
    let id = desk.known.id.as_str();
    eprintln!("places: downloading {id}");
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
        if fetched.is_ok() && app.viewer.places().is_none_or(|b| b.id() != id) {
            desk.remove(id);
        }
        eprintln!("places: the download was cancelled");
    } else {
        match fetched.map(|()| Borders::open(&desk.folder.for_reader(id))) {
            Ok(Ok(borders)) => {
                app.viewer.replace_places(Some(borders));
                desk.remove_others(id);
                installed = true;
                eprintln!("places: {id} is in use");
            }
            Ok(Err(why)) => {
                desk.remove(id);
                failed = Some(format!("the downloaded file cannot be used: {why}"));
            }
            Err(why) => failed = Some(why.to_string()),
        }
        if let Some(why) = &failed {
            eprintln!("places: {why}");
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

/// Turns place names off and deletes the files. The state to answer, or none when a file could
/// not be deleted. Blocks.
fn turn_off(app: &App) -> Option<Response> {
    let desk = &app.places;
    if let Some(running) = &desk.status().running {
        running.cancel.store(true, Ordering::SeqCst);
    }
    let _changing = desk.changing();
    app.viewer.replace_places(None);
    let removed = desk
        .folder
        .installed()
        .and_then(|ids| ids.iter().try_for_each(|id| desk.folder.remove(id)));
    // The answer is made under the same hold, so that the worker cannot clear `removing` first:
    // it says so, and the page asks again.
    let mut status = desk.status();
    status.removing = true;
    status.waiting = None;
    status.failed = None;
    status.damaged = None;
    let answered = answer_from(app, status);
    desk.changed();
    match removed {
        Ok(()) => {
            eprintln!("places: off");
            Some(answered)
        }
        Err(e) => {
            eprintln!("places: the border file could not be deleted: {e}");
            None
        }
    }
}

/// Starts the worker.
pub(crate) fn start(app: Arc<App>) {
    let spawned = std::thread::Builder::new().name("places".into()).spawn(move || {
        let mut worker = Worker::default();
        loop {
            worker.turn(&app);
        }
    });
    if let Err(e) = spawned {
        eprintln!("places: the worker cannot be started: {e}");
    }
}

#[derive(Default)]
struct Worker {
    reader: Option<IndexReader>,
    /// The file every position was looked up in at the last pass.
    placed: Option<String>,
}

impl Worker {
    fn turn(&mut self, app: &App) {
        let desk = &app.places;
        if app.look_only.is_on() || app.writer.stopped() {
            desk.wait_wake(AGAIN);
            return;
        }
        if let Err(why) = self.pass(app) {
            self.reader = None;
            self.placed = None;
            // Look only began meanwhile: nothing went wrong.
            if !app.look_only.is_on() {
                eprintln!("places: {why}; trying again in a minute");
                desk.wait_wake(AFTER_AN_ERROR);
            }
        }
    }

    /// Looks up what is left, or removes what was stored, and then waits.
    fn pass(&mut self, app: &App) -> Result<(), String> {
        let desk = &app.places;
        let reader = match &mut self.reader {
            Some(reader) => reader,
            None => self.reader.insert(app.viewer.reader().map_err(|e| e.to_string())?),
        };
        // Only the name: a border file held on to could not be closed to be replaced.
        let Some(file) = app.viewer.places().map(|b| b.id().to_owned()) else {
            self.placed = None;
            while reader.has_places().map_err(|e| e.to_string())? {
                if app.viewer.places().is_some() || app.look_only.is_on() {
                    return Ok(());
                }
                // Also said of a removal that a restart interrupted.
                desk.status().removing = true;
                on_writer(app, |inst| inst.places_clear(PAGE))?;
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
        let mut waiting = reader.positions_to_place_count(&file).map_err(|e| e.to_string())?;
        desk.status().waiting = Some(waiting);
        let mut after = String::new();
        loop {
            app.requests.wait_quiet();
            let Some(borders) = app.viewer.places().filter(|b| b.id() == file) else {
                return Ok(());
            };
            if app.look_only.is_on() {
                return Ok(());
            }
            let page = reader.positions_to_place(&file, &after, PAGE).map_err(|e| e.to_string())?;
            let Some(last) = page.last() else {
                break;
            };
            after = last.asset_id.clone();
            let found = page
                .into_iter()
                .map(|p| borders.find(p.lat, p.lon).map(|placed| (p, placed)))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            drop(borders);
            let stored = found.len() as u64;
            on_writer(app, move |inst| inst.places_put(&found))?;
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

/// Where place names stand, as the page reads it.
fn answer(app: &App) -> Response {
    answer_from(app, app.places.status())
}

/// [`answer`], from a hold of the status already taken, which it lets go.
fn answer_from(app: &App, status: MutexGuard<'_, Status>) -> Response {
    let desk = &app.places;
    // Copied, and the file let go at once: it could not be replaced while held.
    let file = app.viewer.places().map(|b| (b.id().to_owned(), b.release().to_owned()));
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
            eprintln!("places: {e}");
            0
        });
        body["file"] = serde_json::json!({ "id": id, "release": release, "size": size });
    }
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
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

/// `GET /api/admin/places`: whether place names are on, the border file, and a download as it
/// goes.
pub(crate) async fn state(State(app): State<Arc<App>>) -> Response {
    answer(&app)
}

/// `POST /api/admin/places/on`: turns place names on, updates the borders, or tries again.
pub(crate) async fn on(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    nothing_said(&body)?;
    start_download(&app)?;
    Ok(answer(&app))
}

/// `POST /api/admin/places/cancel`: ends a download; what was in use stays.
pub(crate) async fn cancel(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    nothing_said(&body)?;
    if let Some(running) = &app.places.status().running {
        running.cancel.store(true, Ordering::SeqCst);
    }
    Ok(answer(&app))
}

/// `POST /api/admin/places/off`: deletes the border file; the worker then removes every name.
pub(crate) async fn off(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    nothing_said(&body)?;
    match tokio::task::spawn_blocking(move || turn_off(&app)).await {
        Ok(Some(answered)) => Ok(answered),
        Ok(None) => Err(Failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the border file could not be deleted; the server's log says why".into(),
        )),
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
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
        let name = format!("../fotela-core/tests/fixtures/places/small.{n}.db");
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
    }

    /// The fixture `small.n` as it would be published, and its gzipped bytes.
    fn published(n: u32) -> (PlacesFile, Vec<u8>) {
        let bytes = fixture(n);
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&bytes).unwrap();
        let gz = encoder.finish().unwrap();
        let sha256 = ring::digest::digest(&ring::digest::SHA256, &gz)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let file = PlacesFile {
            id: format!("small.{n}"),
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
            let (file, gz) = published(n);
            let size = file.size;
            let plan = Arc::new(Mutex::new(Plan::Give));
            let fetched = Arc::new(AtomicUsize::new(0));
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
            let accounts = vec![(1, Role::Administrator, vec![]), (2, Role::Member, vec![])];
            let lib = Library::placing(accounts, file, fetch);
            start(lib.app.clone());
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
            self.lib.app.viewer.reader().unwrap().has_places().unwrap()
        }
    }

    #[test]
    fn nothing_is_fetched_until_an_administrator_asks() {
        let places = Places::knowing(1);
        places.lib.app.places.open(&places.lib.app.viewer);
        let size = places.size;
        let unpacked = fixture(1).len() as u64;
        let off = json!({
            "on": false,
            "offered": { "id": "small.1", "download": size, "size": unpacked },
            "update": false,
            "removing": false,
        });
        assert_eq!(places.state(), off);
        assert_eq!(places.done(CANCEL), off);
        places.done(OFF);
        let member = places.lib.session(2);
        let (status, _) = places.lib.send("POST", ON, &member, Some("{}"));
        assert_eq!(status, 403);
        let (status, _) = places.lib.send("POST", ON, &places.token, Some(r#"{"url":"elsewhere"}"#));
        assert_eq!(status, 400);
        assert_eq!(places.when(|s| s["removing"] == false), off);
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
}
