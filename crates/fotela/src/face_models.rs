//! The server's face model (the face-model-choice change): which one it is, the download of one
//! that does not ship with fotela, its deletion, and the routes of Administration → Faces.
//!
//! The choice is the journal's: `faces.model`, recorded in every library whose own is another. The
//! server's model is read back from the libraries ([`chosen`]), so that it is in every backup and
//! needs no document of its own. Libraries that differ, from before the choice was the server's,
//! each keep their own until an administrator chooses.
//!
//! A model is downloaded only when an administrator chooses one that is not here, on a thread of
//! its own. It is used, and the choice recorded, only once it found the known faces correctly; the
//! model in use goes on meanwhile. Whoever checks, installs, chooses or deletes holds
//! [`FaceDesk::changing`](crate::faces::FaceDesk::changing).

use crate::auth::Identity;
use crate::faces::{clause, model_of, unavailable};
use crate::serve::{App, Failure, fail_stop, only_keys};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::faces::{FaceModel, FaceSettings, published};
use fotela_core::{Error, FaceModelFile, FaceModelsFolder, InstallError, PublishedSource};
use fotela_protocol::{LibraryId, Op};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// How a model is fetched: from its address in `serve`, from bytes at hand in tests. The function
/// it is given hears the bytes read so far; false from it stops the download.
pub(crate) type Fetch =
    Box<dyn Fn(&FaceModelsFolder, &FaceModelFile, &mut dyn FnMut(u64) -> bool) -> Result<(), InstallError> + Send + Sync>;

const FAILED_CHECK: &str = "the downloaded model did not find the known faces correctly, so it is not used";

/// A download under way.
struct Downloading {
    model: FaceModel,
    /// Bytes of the gzipped file read so far.
    done: u64,
    total: u64,
    /// Everything has come, and the model is checked.
    checking: bool,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Status {
    running: Option<Downloading>,
    /// Why the last download did not end with its model in use, until another change.
    failed: Option<(FaceModel, String)>,
}

/// The downloaded models, between the routes and the download.
pub(crate) struct ModelsDesk {
    folder: FaceModelsFolder,
    /// What fotela publishes of a model.
    known: fn(FaceModel) -> Option<FaceModelFile>,
    fetch: Fetch,
    status: Mutex<Status>,
}

impl ModelsDesk {
    /// The models in `folder`, and the ones this build knows fetched from their addresses.
    pub(crate) fn new(folder: FaceModelsFolder) -> ModelsDesk {
        let fetch: Fetch = Box::new(|folder, model, progress| {
            let source = PublishedSource::system().map_err(InstallError::Failed)?;
            folder.install(model, &source, progress)
        });
        ModelsDesk::with(folder, published, fetch)
    }

    pub(crate) fn with(folder: FaceModelsFolder, known: fn(FaceModel) -> Option<FaceModelFile>, fetch: Fetch) -> ModelsDesk {
        ModelsDesk {
            folder,
            known,
            fetch,
            status: Mutex::new(Status::default()),
        }
    }

    /// Removes what an interrupted download left. Nothing here stops the server.
    pub(crate) fn open(&self) {
        if let Err(e) = self.folder.tidy() {
            eprintln!("faces: the downloaded models cannot be looked at: {e}");
        }
    }

    fn status(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Bytes the downloaded `model` takes; none when it was not downloaded.
    fn size(&self, model: FaceModel) -> Option<u64> {
        self.folder.size(model.file()).unwrap_or_else(|e| {
            eprintln!("faces: {e}");
            None
        })
    }
}

/// One library and its settings.
struct Of {
    id: LibraryId,
    slug: String,
    name: String,
    settings: FaceSettings,
}

impl Of {
    /// The model its record names, or the standard one.
    fn model(&self) -> &str {
        self.settings.model.as_deref().unwrap_or(FaceModel::SFace.name())
    }
}

fn libraries(app: &App) -> Result<Vec<Of>, Failure> {
    let mut all = Vec::new();
    for doc in app.libraries.now().iter() {
        all.push(Of {
            id: doc.library_id.clone(),
            slug: doc.slug.as_str().to_owned(),
            name: doc.name.clone(),
            settings: app.viewer.face_settings(doc.slug.as_str())?,
        });
    }
    Ok(all)
}

/// The server's model: what the libraries with faces on agree on; where none has them on, what
/// those with a record agree on, and otherwise the standard one. `None`: libraries with faces on
/// differ.
fn chosen(all: &[FaceSettings]) -> Option<String> {
    let standard = FaceModel::SFace.name();
    let agreed = |names: &[&str]| names.iter().all(|n| *n == names[0]).then(|| names[0].to_owned());
    let on: Vec<&str> = (all.iter().filter(|s| s.enabled))
        .map(|s| s.model.as_deref().unwrap_or(standard))
        .collect();
    if !on.is_empty() {
        return agreed(&on);
    }
    let recorded: Vec<&str> = all.iter().filter_map(|s| s.model.as_deref()).collect();
    let said = if recorded.is_empty() { None } else { agreed(&recorded) };
    Some(said.unwrap_or_else(|| standard.to_owned()))
}

/// The server's model; `None` while its libraries differ. Blocks.
pub(crate) fn of_server(app: &App) -> Result<Option<String>, Failure> {
    Ok(chosen_of(&libraries(app)?))
}

fn chosen_of(all: &[Of]) -> Option<String> {
    let settings: Vec<FaceSettings> = all.iter().map(|l| l.settings.clone()).collect();
    chosen(&settings)
}

/// Records `op` in `slug`. Blocks.
pub(crate) fn record(app: &App, slug: &str, op: Op, actor: &str) -> Result<(), Failure> {
    match app.writer.submit(slug, op, None, actor) {
        Ok(_) => Ok(()),
        Err(Error::Rejected(message)) => Err(bad(message)),
        Err(e) => Err(fail_stop(app, &e)),
    }
}

/// Makes `model` every library's. One that stops half way leaves libraries that differ, which is
/// said, and choosing again goes on. The caller holds the desk's `changing`.
fn choose_for_all(app: &App, model: FaceModel, actor: &str) -> Result<(), Failure> {
    for library in libraries(app)? {
        if library.model() != model.name() {
            let model = model.name().to_owned();
            record(app, &library.slug, Op::FacesModel { model }, actor)?;
        }
    }
    app.faces.changed();
    Ok(())
}

/// What could be downloaded for `model` now: it is published, not beside the helper, and not
/// usable, and there is a helper here that could use it. Photo workers have models of their own.
fn offered(app: &App, model: FaceModel) -> Option<FaceModelFile> {
    if app.workers.are_set_up() || app.faces.ships(model) || !app.faces.takes_models() {
        return None;
    }
    unavailable(app, model)?;
    (app.face_models.known)(model)
}

/// Starts the download of `model`, to be made every library's in the name of `actor`.
fn start_download(app: &Arc<App>, model: FaceModel, file: FaceModelFile, actor: String) -> Result<(), Failure> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut status = app.face_models.status();
        if status.running.is_some() {
            return Err(under_way());
        }
        status.failed = None;
        status.running = Some(Downloading {
            model,
            done: 0,
            total: file.published.size,
            checking: false,
            cancel: cancel.clone(),
        });
    }
    let on = app.clone();
    let spawned = std::thread::Builder::new()
        .name("face-model-download".into())
        .spawn(move || download(&on, model, &file, &cancel, &actor));
    if let Err(e) = spawned {
        eprintln!("faces: the download cannot be started: {e}");
        let mut status = app.face_models.status();
        status.running = None;
        status.failed = Some((model, "the download could not be started".into()));
    }
    Ok(())
}

/// Fetches `model`, checks it, and makes it every library's. Whatever goes wrong before the choice
/// is recorded leaves the model in use as it was, and nothing of the download.
fn download(app: &App, model: FaceModel, file: &FaceModelFile, cancel: &AtomicBool, actor: &str) {
    let desk = &app.face_models;
    let name = model.name();
    eprintln!("faces: downloading {name}");
    let fetched = (desk.fetch)(&desk.folder, file, &mut |done| {
        if let Some(running) = &mut desk.status().running {
            running.done = done;
        }
        !cancel.load(Ordering::SeqCst)
    });
    let ended = match fetched {
        Err(InstallError::Cancelled) => Ok(false),
        Err(InstallError::Failed(why)) => Err(why),
        Ok(()) => {
            if let Some(running) = &mut desk.status().running {
                running.checking = true;
            }
            use_downloaded(app, model, cancel, actor)
        }
    };
    match &ended {
        Ok(true) => eprintln!("faces: {name} was downloaded and is in use"),
        Ok(false) => eprintln!("faces: the download was cancelled"),
        Err(why) => eprintln!("faces: {name} is not in use: {why}"),
    }
    let mut status = desk.status();
    status.failed = ended.err().map(|why| (model, why));
    status.running = None;
}

/// Takes up the model that just came; false when that was cancelled, and why not when it failed.
fn use_downloaded(app: &App, model: FaceModel, cancel: &AtomicBool, actor: &str) -> Result<bool, String> {
    let _changing = app.faces.changing();
    let taken = app.faces.take_up(model);
    let cancelled = cancel.load(Ordering::SeqCst);
    if cancelled || taken.is_err() {
        app.faces.give_up(model);
        if let Err(e) = app.face_models.folder.remove(model.file()) {
            eprintln!("faces: the model could not be deleted: {e}");
        }
    }
    if cancelled {
        return Ok(false);
    }
    // The reason names folders of the server: it goes to the log, and a person is told which step.
    taken.map_err(|why| {
        eprintln!("faces: {why}");
        FAILED_CHECK.to_owned()
    })?;
    match choose_for_all(app, model, actor) {
        Ok(()) => Ok(true),
        Err(Failure(_, why)) => Err(format!("it was downloaded, but could not be chosen: {}", why.text)),
    }
}

/// Deletes the downloaded `model` and what it found. Blocks.
fn remove(app: &App, model: FaceModel) -> Result<(), Failure> {
    let desk = &app.face_models;
    if app.workers.are_set_up() {
        return Err(bad("photo workers look at the photos, with models of their own"));
    }
    if desk.status().running.as_ref().is_some_and(|r| r.model == model) {
        return Err(Failure(StatusCode::CONFLICT, "it is being downloaded".into()));
    }
    let _changing = app.faces.changing();
    if desk.size(model).is_none() {
        return Err(bad(if app.faces.ships(model) {
            "this model came with fotela"
        } else {
            "this model is not on this server"
        }));
    }
    let all = libraries(app)?;
    if all.iter().any(|l| l.model() == model.name()) {
        return Err(bad("this model is in use; choose another one first"));
    }
    desk.folder.remove(model.file()).map_err(|e| {
        eprintln!("faces: the model could not be deleted: {e}");
        Failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the model could not be deleted; the server's log says why".into(),
        )
    })?;
    eprintln!("faces: {} was deleted", model.name());
    let mut status = desk.status();
    if status.failed.as_ref().is_some_and(|(m, _)| *m == model) {
        status.failed = None;
    }
    drop(status);
    if !app.faces.ships(model) {
        app.faces.give_up(model);
        // Nothing can use it without the model; what a person decided is in the journal.
        for library in &all {
            if let Err(e) = app.viewer.clear_faces_of(&library.id, model) {
                eprintln!(
                    "faces: what {} found in {} could not be removed: {e}",
                    model.name(),
                    library.slug
                );
            }
        }
    }
    Ok(())
}

fn licence(model: FaceModel) -> &'static str {
    match model {
        FaceModel::SFace => "Apache-2.0",
        FaceModel::EdgeFace => "CC BY-NC-SA 4.0",
    }
}

/// Where the face models stand, as the page reads it. Blocks.
fn answer(app: &App) -> Result<Response, Failure> {
    let desk = &app.face_models;
    // Read before the libraries: a download that ends in between is then still shown, and asked
    // about again, rather than gone with nothing chosen.
    let (download, failed) = {
        let status = desk.status();
        let download = status
            .running
            .as_ref()
            .map(|r| serde_json::json!({ "model": r.model.name(), "done": r.done, "total": r.total, "checking": r.checking }));
        let failed = (status.failed.as_ref()).map(|(m, why)| serde_json::json!({ "model": m.name(), "reason": why }));
        (download, failed)
    };
    let all = libraries(app)?;
    let models: Vec<serde_json::Value> = FaceModel::ALL
        .into_iter()
        .map(|m| {
            let why = unavailable(app, m);
            let mut entry = serde_json::json!({
                "name": m.name(),
                "available": why.is_none(),
                "licence": licence(m),
            });
            if m == FaceModel::EdgeFace {
                entry["personal_use_only"] = true.into();
            }
            if let Some(why) = why {
                entry["reason"] = why.into();
            }
            if app.workers.are_set_up() {
                return entry;
            }
            entry["ships"] = app.faces.ships(m).into();
            if let Some(size) = desk.size(m) {
                entry["downloaded"] = size.into();
                entry["removable"] = (!all.iter().any(|l| l.model() == m.name())).into();
            }
            if let Some(file) = offered(app, m) {
                entry["offer"] = serde_json::json!({ "download": file.published.size, "size": file.published.unpacked });
            }
            entry
        })
        .collect();
    let mut to_fetch = 0;
    let mut shown = Vec::new();
    for library in &all {
        if library.settings.enabled {
            to_fetch += app.viewer.bytes_to_fetch(&library.id)?;
        }
        let usable = library.settings.enabled && model_of(Some(library.model())).is_some_and(|m| unavailable(app, m).is_none());
        let (done, total, running) = app.faces.progress(&library.id, library.model(), usable);
        shown.push(serde_json::json!({
            "slug": library.slug,
            "name": library.name,
            "enabled": library.settings.enabled,
            "model": library.model(),
            "progress": { "done": done, "total": total, "running": running },
        }));
    }
    let mut body = serde_json::json!({
        "models": models,
        "libraries": shown,
        "workers": app.workers.are_set_up(),
        "checking": !app.workers.are_set_up() && app.faces.is_checking(),
    });
    if let Some(model) = chosen_of(&all) {
        body["model"] = model.into();
    }
    if let Some(download) = download {
        body["download"] = download;
    }
    if let Some(failed) = failed {
        body["failed"] = failed;
    }
    if to_fetch > 0 {
        body["fetch_bytes"] = to_fetch.into();
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

fn bad(message: impl Into<String>) -> Failure {
    Failure(StatusCode::BAD_REQUEST, message.into().into())
}

fn object(body: &[u8], keys: &[&str]) -> Result<serde_json::Map<String, serde_json::Value>, Failure> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| bad(format!("the body is not JSON: {e}")))?;
    let serde_json::Value::Object(object) = value else {
        return Err(bad("the body is not a JSON object"));
    };
    only_keys(&object, keys).map_err(bad)?;
    Ok(object)
}

fn under_way() -> Failure {
    Failure(StatusCode::CONFLICT, "a download is under way".into())
}

/// The model a body of `{"model"}` names.
fn named(body: &[u8]) -> Result<FaceModel, Failure> {
    let object = object(body, &["model"])?;
    let name = object
        .get("model")
        .and_then(|v| v.as_str())
        .ok_or_else(|| bad("\"model\" is not a string"))?;
    (FaceModel::ALL.into_iter().find(|m| m.name() == name))
        .ok_or_else(|| bad(format!("{name:?} is not a face model: sface or edgeface")))
}

/// Runs `change`, which blocks, and answers where things stand then.
async fn done(
    app: Arc<App>,
    change: impl FnOnce(&Arc<App>) -> Result<(), Failure> + Send + 'static,
) -> Result<Response, Failure> {
    let ran = tokio::task::spawn_blocking(move || {
        change(&app)?;
        answer(&app)
    });
    match ran.await {
        Ok(answered) => answered,
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
}

/// `GET /api/admin/faces`: the server's face model, the models there are, a download as it goes,
/// and each library's switch and progress.
pub(crate) async fn state(State(app): State<Arc<App>>) -> Result<Response, Failure> {
    done(app, |_| Ok(())).await
}

/// `POST /api/admin/faces/model` `{"model"}`: makes it every library's model; one that is not here
/// is downloaded first, and chosen when it passed its check.
pub(crate) async fn choose(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    body: Bytes,
) -> Result<Response, Failure> {
    let model = named(&body)?;
    let actor = identity.actor();
    done(app, move |app| {
        if let Some(file) = offered(app, model) {
            return start_download(app, model, file, actor);
        }
        if app.face_models.status().running.is_some() {
            return Err(under_way());
        }
        let _changing = app.faces.changing();
        if let Some(why) = unavailable(app, model) {
            return Err(bad(format!(
                "{} cannot be used on this server: {}",
                model.name(),
                clause(why)
            )));
        }
        choose_for_all(app, model, &actor)?;
        app.face_models.status().failed = None;
        Ok(())
    })
    .await
}

/// `POST /api/admin/faces/download/cancel`: ends a download; the model in use stays.
pub(crate) async fn cancel(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    object(&body, &[])?;
    if let Some(running) = &app.face_models.status().running {
        running.cancel.store(true, Ordering::SeqCst);
    }
    done(app, |_| Ok(())).await
}

/// `POST /api/admin/faces/models/remove` `{"model"}`: deletes a downloaded model no library uses,
/// and the faces it found.
pub(crate) async fn delete(State(app): State<Arc<App>>, body: Bytes) -> Result<Response, Failure> {
    let model = named(&body)?;
    done(app, move |app| remove(app, model)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(enabled: bool, model: Option<&str>) -> FaceSettings {
        FaceSettings {
            enabled,
            model: model.map(str::to_owned),
        }
    }

    #[test]
    fn the_servers_model_is_what_the_libraries_with_faces_on_agree_on() {
        let (on, off) = (|m| settings(true, m), |m| settings(false, m));
        let said = |all: &[FaceSettings]| chosen(all);
        let (sface, edgeface) = (Some("sface".to_owned()), Some("edgeface".to_owned()));
        assert_eq!(said(&[]), sface);
        assert_eq!(said(&[off(None), off(None)]), sface);
        assert_eq!(said(&[on(None), off(Some("edgeface"))]), sface);
        assert_eq!(said(&[on(Some("edgeface")), off(None)]), edgeface);
        assert_eq!(said(&[on(Some("sface")), on(None)]), sface);
        // None has them on: what was chosen once still stands, also beside a new library.
        assert_eq!(said(&[off(Some("edgeface")), off(None)]), edgeface);
        assert_eq!(said(&[off(Some("edgeface")), off(Some("sface"))]), sface);
        assert_eq!(said(&[on(Some("edgeface")), on(None)]), None, "they differ");
    }

    /// The server with a stand-in for the face helper, which is a shell script.
    #[cfg(unix)]
    mod serving {
        use super::*;
        use crate::serve::tests::{Facing, Library};
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use fotela_core::PublishedFile;
        use fotela_core::faces::FaceHelper;
        use fotela_media::faces::{DETECTOR_FILE, KNOWN_FACES};
        use fotela_protocol::Role;
        use serde_json::{Value, json};
        use std::io::Write as _;
        use std::sync::atomic::AtomicUsize;
        use std::time::{Duration, Instant};

        const STATE: &str = "/api/admin/faces";
        const MODEL: &str = "/api/admin/faces/model";
        const CANCEL: &str = "/api/admin/faces/download/cancel";
        const REMOVE: &str = "/api/admin/faces/models/remove";
        const EDGEFACE: &str = r#"{"model":"edgeface"}"#;
        const SFACE: &str = r#"{"model":"sface"}"#;
        const REFUSED: &str = "the download failed: the server answered 404";

        /// Answers as the helper does for the four known photographs, in their order, from the
        /// files beside it; EdgeFace only when its file, in either folder, is not a broken one.
        const HELPER: &str = r#"
            here=$0; models=$3; more=$5; n=0
            while IFS= read -r line; do
                bytes=${line##*\"bytes\":}; bytes=${bytes%%[!0-9]*}
                head -c "$bytes" >/dev/null
                case "$line" in
                    *edgeface*)
                        which=edgeface
                        if grep -qs broken "$models/edgeface_base.onnx" "$more/edgeface_base.onnx"; then
                            echo '{"error":"broken"}'
                            continue
                        fi ;;
                    *) which=sface ;;
                esac
                n=$((n % 4 + 1))
                cat "$here/$which-$n"
            done"#;

        /// What the stand-in download does.
        #[derive(Clone, Copy, PartialEq)]
        enum Plan {
            Give,
            Fail,
            /// Says it is half way, again and again, until the plan changes.
            Hold,
        }

        fn gzipped(bytes: &[u8]) -> Vec<u8> {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(bytes).unwrap();
            encoder.finish().unwrap()
        }

        fn file(model: FaceModel, bytes: &[u8]) -> Option<FaceModelFile> {
            let gz = gzipped(bytes);
            let digest = ring::digest::digest(&ring::digest::SHA256, &gz);
            (model == FaceModel::EdgeFace).then(|| FaceModelFile {
                name: model.file().into(),
                published: PublishedFile {
                    id: "test-1".into(),
                    url: String::new(),
                    size: gz.len() as u64,
                    sha256: digest.as_ref().iter().map(|b| format!("{b:02x}")).collect(),
                    unpacked: bytes.len() as u64,
                },
                notice: "whose it is".into(),
            })
        }

        fn whole(model: FaceModel) -> Option<FaceModelFile> {
            file(model, b"whole")
        }

        fn broken(model: FaceModel) -> Option<FaceModelFile> {
            file(model, b"broken")
        }

        struct World {
            lib: Library,
            token: String,
            plan: Arc<Mutex<Plan>>,
            fetched: Arc<AtomicUsize>,
            /// The helper's folder.
            helper: tempfile::TempDir,
        }

        impl World {
            fn new() -> World {
                World::publishing(whole, b"whole")
            }

            fn publishing(known: fn(FaceModel) -> Option<FaceModelFile>, bytes: &'static [u8]) -> World {
                let helper = tempfile::tempdir().unwrap();
                for file in [DETECTOR_FILE, FaceModel::SFace.file()] {
                    std::fs::write(helper.path().join(file), b"x").unwrap();
                }
                let mut people: Vec<&str> = Vec::new();
                for (i, known) in KNOWN_FACES.iter().enumerate() {
                    for model in FaceModel::ALL {
                        let faces: Vec<Value> = (known.faces.iter())
                            .map(|(who, bbox)| {
                                let at = people.iter().position(|p| p == who).unwrap_or_else(|| {
                                    people.push(who);
                                    people.len() - 1
                                });
                                let vector: Vec<f32> = (0..model.dimensions()).map(|d| f32::from(d == at)).collect();
                                let landmarks = vec![[bbox[0] + 1.0, bbox[1] + 1.0]; 5];
                                json!({ "box": bbox, "landmarks": landmarks, "score": 0.9, "vector": vector })
                            })
                            .collect();
                        let answer = json!({ "model": format!("{}-00000001", model.name()), "faces": faces });
                        let name = format!("{}-{}", model.name(), i + 1);
                        std::fs::write(helper.path().join(name), format!("{answer}\n")).unwrap();
                    }
                }
                let here = helper.path().to_str().unwrap();
                let stand_in = FaceHelper::stand_in(std::path::Path::new("/bin/sh"), &["-c", HELPER, here]);
                let plan = Arc::new(Mutex::new(Plan::Give));
                let fetched = Arc::new(AtomicUsize::new(0));
                let (planned, counted, gz) = (plan.clone(), fetched.clone(), gzipped(bytes));
                let fetch: Fetch = Box::new(move |folder, file, progress| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    loop {
                        let now = *planned.lock().unwrap();
                        match now {
                            Plan::Give => return folder.install_from(file, &mut gz.as_slice(), progress),
                            Plan::Fail => return Err(InstallError::Failed(REFUSED.into())),
                            Plan::Hold if !progress(file.published.size / 2) => return Err(InstallError::Cancelled),
                            Plan::Hold => std::thread::sleep(Duration::from_millis(10)),
                        }
                    }
                });
                let facing = Facing {
                    helper: stand_in.with_models(helper.path()),
                    known,
                    fetch,
                };
                let accounts = vec![(1, Role::Administrator, vec![]), (2, Role::Member, vec![])];
                let lib = Library::facing(accounts, facing);
                let token = lib.session(1);
                crate::faces::start(lib.app.clone());
                let world = World {
                    lib,
                    token,
                    plan,
                    fetched,
                    helper,
                };
                world.when(|s| s["checking"] == false);
                world
            }

            fn plan(&self, plan: Plan) {
                *self.plan.lock().unwrap() = plan;
            }

            fn fetched(&self) -> usize {
                self.fetched.load(Ordering::SeqCst)
            }

            fn state(&self) -> Value {
                let (status, state) = self.lib.get(STATE, &self.token);
                assert_eq!(status, 200, "{state}");
                state
            }

            fn post(&self, path: &str, body: &str) -> (u16, Value) {
                let (status, answer) = self.lib.send("POST", path, &self.token, Some(body));
                (status, serde_json::from_slice(&answer).unwrap())
            }

            #[track_caller]
            fn done(&self, path: &str, body: &str) -> Value {
                let (status, answer) = self.post(path, body);
                assert_eq!(status, 200, "{path}: {answer}");
                answer
            }

            #[track_caller]
            fn refused(&self, path: &str, body: &str, status: u16, why: &str) {
                let (got, answer) = self.post(path, body);
                assert_eq!(got, status, "{path} {body}: {answer}");
                assert!(answer.to_string().contains(why), "{path} {body}: {answer}");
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

            #[track_caller]
            fn ended(&self) -> Value {
                self.when(|s| s.get("download").is_none())
            }

            /// What each library's record names.
            fn recorded(&self) -> Vec<Option<String>> {
                ["family", "trips"]
                    .map(|slug| self.lib.app.viewer.face_settings(slug).unwrap().model)
                    .to_vec()
            }

            /// Every file in the downloaded models' folder.
            fn files(&self) -> Vec<String> {
                let Ok(entries) = std::fs::read_dir(self.lib.app.face_models.folder.for_helper()) else {
                    return Vec::new();
                };
                let mut names: Vec<String> = entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
                names.sort();
                names
            }

            fn turn(&self, slug: &str, on: bool) -> (u16, Value) {
                self.post(
                    &format!("/api/admin/libraries/{slug}/faces"),
                    &json!({ "enabled": on }).to_string(),
                )
            }
        }

        fn model<'a>(state: &'a Value, name: &str) -> &'a Value {
            let models = state["models"].as_array().unwrap();
            models.iter().find(|m| m["name"] == name).unwrap()
        }

        const BOTH: [&str; 2] = ["edgeface_base.onnx", "edgeface_base.onnx.txt"];

        #[test]
        fn a_model_that_is_not_here_is_fetched_when_it_is_chosen_and_then_used_by_every_library() {
            let w = World::new();
            assert_eq!(w.turn("family", true).0, 200);
            let state = w.state();
            assert_eq!(state["model"], "sface");
            let edgeface = model(&state, "edgeface");
            assert_eq!((&edgeface["available"], &edgeface["ships"]), (&json!(false), &json!(false)));
            assert_eq!(edgeface["offer"]["size"], 5, "{edgeface}");
            assert_eq!(edgeface["personal_use_only"], true);
            assert!(model(&state, "sface").get("offer").is_none(), "{state}");
            assert_eq!(
                (w.fetched(), w.files().len()),
                (0, 0),
                "nothing is fetched before somebody asks"
            );

            w.done(MODEL, EDGEFACE);
            let state = w.ended();
            assert_eq!(state["model"], "edgeface", "{state}");
            assert!(state.get("failed").is_none(), "{state}");
            assert_eq!(model(&state, "edgeface")["available"], true);
            assert_eq!(model(&state, "edgeface")["downloaded"], 5);
            assert_eq!(w.files(), BOTH, "with the words its licence asks for");
            let edge = Some("edgeface".to_owned());
            assert_eq!(w.recorded(), [edge.clone(), edge], "also where faces are off");
            w.when(|s| s["libraries"][0]["progress"] == json!({ "done": 1, "total": 1, "running": false }));

            // Back, and again: the file is here, so nothing is fetched.
            assert_eq!(w.done(MODEL, SFACE)["model"], "sface");
            assert_eq!(w.done(MODEL, EDGEFACE)["model"], "edgeface");
            assert_eq!(w.fetched(), 1);
        }

        #[test]
        fn a_download_that_fails_or_is_cancelled_leaves_the_model_in_use() {
            let w = World::new();
            w.plan(Plan::Fail);
            w.done(MODEL, EDGEFACE);
            let state = w.ended();
            assert_eq!(state["failed"], json!({ "model": "edgeface", "reason": REFUSED }));
            assert_eq!(state["model"], "sface");

            w.plan(Plan::Hold);
            w.done(MODEL, EDGEFACE);
            let state = w.when(|s| s["download"]["done"].as_u64() > Some(0));
            assert!(state.get("failed").is_none(), "{state}");
            assert_eq!(state["download"]["checking"], false);
            for body in [EDGEFACE, SFACE] {
                w.refused(MODEL, body, 409, "a download is under way");
            }
            w.done(CANCEL, "{}");
            let state = w.ended();
            assert!(state.get("failed").is_none(), "{state}");
            assert_eq!(state["model"], "sface");
            assert_eq!(w.recorded(), [None, None]);
            assert!(w.files().is_empty());
        }

        #[test]
        fn a_model_that_fails_its_check_is_deleted_and_the_reason_names_no_folder() {
            let w = World::publishing(broken, b"broken");
            w.done(MODEL, EDGEFACE);
            let state = w.ended();
            assert_eq!(state["failed"]["reason"], FAILED_CHECK);
            assert_eq!(state["model"], "sface");
            assert_eq!(model(&state, "sface")["available"], true);
            assert_eq!(w.recorded(), [None, None]);
            assert!(w.files().is_empty());
            let root = w.helper.path().to_str().unwrap();
            assert!(!state.to_string().contains(root), "{state}");
        }

        #[test]
        fn a_model_in_use_is_not_deleted_and_one_that_is_not_goes_with_what_it_found() {
            let w = World::new();
            w.refused(REMOVE, EDGEFACE, 400, "not on this server");
            w.refused(REMOVE, SFACE, 400, "came with fotela");
            w.turn("family", true);
            w.done(MODEL, EDGEFACE);
            let state = w.ended();
            assert_eq!(model(&state, "edgeface")["removable"], false, "{state}");
            w.when(|s| s["libraries"][0]["progress"]["done"] == 1);
            w.refused(REMOVE, EDGEFACE, 400, "in use");
            assert_eq!(w.files(), BOTH);

            w.done(MODEL, SFACE);
            w.when(|s| s["libraries"][0]["progress"]["done"] == 1);
            let family = w.lib.app.viewer.library_id("family").unwrap();
            let kept = |m| w.lib.app.viewer.face_version_kept(&family, m).unwrap();
            assert!(kept(FaceModel::EdgeFace).is_some());
            let state = w.done(REMOVE, EDGEFACE);
            assert!(w.files().is_empty());
            assert_eq!(model(&state, "edgeface")["available"], false);
            assert!(model(&state, "edgeface").get("offer").is_some(), "{state}");
            assert_eq!(kept(FaceModel::EdgeFace), None);
            assert!(kept(FaceModel::SFace).is_some());
            assert_eq!(state["model"], "sface");
        }

        #[test]
        fn a_library_turned_on_gets_the_servers_model() {
            let w = World::new();
            w.turn("family", true);
            w.done(MODEL, EDGEFACE);
            w.ended();
            // As a library that was made since: nothing recorded but what it was made with.
            let writer = &w.lib.app.writer;
            let sface = Op::FacesModel { model: "sface".into() };
            writer.submit("trips", sface, None, "cli").unwrap();
            assert_eq!(w.state()["model"], "edgeface", "one with faces off does not count");
            assert_eq!(w.turn("trips", true).0, 200);
            assert_eq!(w.recorded()[1].as_deref(), Some("edgeface"));
        }

        #[test]
        fn libraries_that_differ_keep_their_own_until_one_is_chosen() {
            let w = World::new();
            w.turn("family", true);
            w.turn("trips", true);
            let edgeface = Op::FacesModel {
                model: "edgeface".into(),
            };
            w.lib.app.writer.submit("trips", edgeface, None, "cli").unwrap();
            let state = w.state();
            assert!(state.get("model").is_none(), "{state}");
            assert_eq!(state["libraries"][1]["model"], "edgeface");
            // One that is missing is said, and not fetched.
            assert_eq!(w.fetched(), 0);
            assert!(model(&state, "edgeface").get("offer").is_some());
            let state = w.done(MODEL, SFACE);
            assert_eq!(state["model"], "sface");
            assert_eq!(w.recorded()[1].as_deref(), Some("sface"));
        }

        #[test]
        fn a_body_that_is_not_the_routes_is_refused() {
            let w = World::new();
            for body in [
                "",
                "[]",
                "{}",
                r#"{"model":1}"#,
                r#"{"model":"arcface"}"#,
                r#"{"model":"sface","x":1}"#,
            ] {
                w.refused(MODEL, body, 400, "");
                w.refused(REMOVE, body, 400, "");
            }
            w.refused(CANCEL, r#"{"x":1}"#, 400, "");
            assert_eq!(w.recorded(), [None, None]);
        }
    }
}
