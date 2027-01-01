//! `fotela serve`: the timeline in the browser, and the changes made there.
//!
//! The server (design doc §10) reads through a [`Viewer`] and writes only
//! through the [`Writer`], one journal operation per request; the only other
//! things it writes are the thumbnail cache and what it imports from the
//! watched folders the data directory is configured with, which happens on the
//! writer thread through `fotela_core::watch`, and the account document and
//! `watch.json`, also on the writer thread (`login.rs`, `admin.rs`,
//! `watched.rs`; the full list is in `CLAUDE.md`). It listens where it is told
//! to (the loopback interface unless `--listen` says otherwise), answers only
//! requests addressed to it by a name it was given (the loopback names and
//! each `--origin`). There are two ways in, never mixed: the session cookie of
//! its own page, which takes changes only from that page, and a device token in
//! `Authorization: Bearer`, which skips the page's checks and is never taken from
//! a request that also carries the cookie. Every route is in one table that
//! says what it needs; the guard decides who may use it (`auth.rs`).

use crate::admin;
use crate::auth::{self, Access, Auth, Body as BodyKind, Decision, GuestCheck, Identity, Needs, Route, UploadOwner, Where};
use crate::device_code;
use crate::devices;
use crate::embedded;
use crate::family;
use crate::interface;
use crate::interim::{InterimListener, Peer};
use crate::invitations;
use crate::listening::{Listeners, Listening, Reach, ReachCell, Sources};
use crate::login::{self, Login};
use crate::range::{self, Range};
use crate::sharing;
use crate::sign_in;
use crate::upload;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, MatchedPath, Request, State};
use axum::http::header::{self, HeaderName, HeaderValue};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, delete, get, options, patch, post};
use axum::{Extension, Json, RequestExt, Router};
use fotela_core::upload::UploadId;
use fotela_core::{Error, Fixable, FixedSettings, Instance, Shown, ThumbSize, Viewer, Writer, time_zone};
use fotela_protocol::family::FamilyDoc;
use fotela_protocol::{AccountsDoc, ContentHash, LibraryDoc, LibraryId, LinksDoc, Op};
use serde::Deserialize;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::Semaphore;

/// The page's own addresses: its router decides in the browser what each of
/// them shows, so all are answered with the one document.
pub(crate) const PAGE_PATHS: [&str; 36] = [
    "/",
    "/welcome",
    "/login",
    "/more",
    "/photos/{slug}",
    "/photos/{slug}/{asset_id}",
    "/favorites/{slug}",
    "/favorites/{slug}/{asset_id}",
    "/tags/{slug}",
    "/tag/{slug}",
    "/tag/{slug}/{asset_id}",
    "/albums/{slug}",
    "/albums/{slug}/{album_id}",
    "/albums/{slug}/{album_id}/{asset_id}",
    "/people/{slug}",
    "/people/{slug}/{person_id}",
    "/people/{slug}/{person_id}/{asset_id}",
    "/faces/{slug}",
    "/no-date/{slug}",
    "/no-date/{slug}/{asset_id}",
    "/duplicates/{slug}",
    "/duplicates/{slug}/kept",
    "/trash/{slug}",
    "/trash/{slug}/{asset_id}",
    "/settings/{section}",
    "/admin",
    "/admin/{section}",
    "/admin/libraries/{library}",
    "/admin/imports/last",
    "/shared",
    "/shared/{album_id}",
    "/shared/{album_id}/{asset_id}",
    "/family",
    "/family/{account_id}",
    "/join",
    "/reset",
];

/// The address of a thumbnail or of one of the page's assets names its content,
/// so it never has to be asked for twice.
pub(crate) const IMMUTABLE: &str = "private, max-age=31536000, immutable";

/// The libraries the server has: one list, which the guard, backup and the
/// emptying of the trash read at each use, and which a library created while
/// the server runs joins ([`App::add_library`]). A reader takes the list as it
/// is now; a change replaces it whole. Sorted by slug, as the instance keeps it.
#[derive(Clone)]
pub(crate) struct Libraries(Arc<RwLock<Arc<Vec<LibraryDoc>>>>);

impl Libraries {
    pub(crate) fn new(mut list: Vec<LibraryDoc>) -> Self {
        list.sort_by(|a, b| a.slug.cmp(&b.slug));
        Libraries(Arc::new(RwLock::new(Arc::new(list))))
    }

    /// The list as it is now.
    pub(crate) fn now(&self) -> Arc<Vec<LibraryDoc>> {
        // A holder that panicked leaves a whole list: it is replaced in one assignment.
        self.0.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub(crate) fn find(&self, slug: &str) -> Option<LibraryDoc> {
        self.now().iter().find(|l| l.slug.as_str() == slug).cloned()
    }
}

/// Which address a request came to: the server's own, or the share address that only guests use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Door {
    Main,
    Share,
}

/// What `serve` built at startup from the library list, `watch.json` or the
/// address it listens on, and how each piece follows a change (OpenSpec
/// `admin-console`, task 1.1; `docs/architecture/serve.md`):
///
/// - the library list: [`App::libraries`], one cell that [`Auth`], the
///   backup desk and the trash emptying read at each use; the viewer's own
///   list and stores ([`Viewer::add_library`]); the upload desk
///   ([`App::uploads`], replaced whole). [`App::add_library`] updates all of
///   them, in that order.
/// - `watch.json`: the watcher ([`App::watch`]), which runs with no folder
///   too and reads it again on [`WatchHandle::reload`](fotela_core::watch::run::WatchHandle::reload),
///   sent once a route of `watched.rs` has changed it.
/// - the address: [`App::reach`] (the `Host` and `Origin` values answered,
///   the proxies believed, a change that waits to be kept), replaced whole
///   by a listening change, its keeping and its going back; and the
///   listeners ([`App::listeners`]). The session cookie's name is the port
///   each request came to.
pub(crate) struct App {
    pub(crate) viewer: Viewer,
    /// The one thread that records operations.
    pub(crate) writer: Writer,
    /// Imports from the watched folders; it runs with none as well, lives as
    /// long as the server, and reads `watch.json` again on `reload`.
    pub(crate) watch: fotela_core::watch::run::WatchHandle,
    pub(crate) wanted: crate::wanted::Wanted,
    /// Where the originals go to a storage.
    pub(crate) mover: Option<fotela_core::mover::MoverHandle>,
    /// Decoding a photo takes a core and tens of megabytes; a grid asks for
    /// dozens at once.
    pub(crate) decoders: Semaphore,
    /// What the server answers to, read once per request through [`App::reach`].
    pub(crate) reach: ReachCell,
    /// The listeners being served, and one change of them at a time.
    pub(crate) listeners: Listeners,
    /// Who may log in, who is logged in, and the libraries.
    pub(crate) auth: Auth,
    /// Logging in: the throttle, the hashing permits.
    pub(crate) login: Login,
    /// Browsers waiting for a phone to sign them in; in memory only.
    pub(crate) sign_ins: crate::sign_in::SignIns,
    /// One-time codes that log a phone in; in memory only.
    pub(crate) device_codes: device_code::DeviceCodes,
    /// The sign-in service of `config.toml`, when it names one, and the browsers sent to it.
    pub(crate) outside: Option<crate::outside::Outside>,
    /// How long one `wait` is held, in milliseconds.
    pub(crate) sign_in_wait_ms: u64,
    /// Uploads in progress: the guard finds who created one. Replaced whole
    /// when a library is added; read through [`App::uploads`].
    uploads: RwLock<fotela_core::upload::Desk>,
    /// What whoever runs the server has fixed, read once at start.
    pub(crate) fixed: FixedSettings,
    /// Whether nothing in a library can be changed for now, as whoever runs the server set it.
    pub(crate) look_only: fotela_core::LookOnly,
    /// The libraries, for everything that reads the list.
    pub(crate) libraries: Libraries,
    /// The backup that is running, and the last one.
    pub(crate) backup: Arc<crate::backup::BackupDesk>,
    /// The one long job that runs, and how the last of each kind ended.
    pub(crate) jobs: Arc<crate::console::Jobs>,
    /// Moving in from another photo service: the run that goes on, beside the desk, and the last one.
    pub(crate) moves: Arc<crate::moving::Moves>,
    /// What the server knew once it was listening, for `GET /api/admin/server`.
    pub(crate) started: crate::console::Started,
    /// The uploads being received now.
    pub(crate) receiving: upload::Receiving,
    /// What the share address answers to and takes changes from, when there is one: the guest
    /// routes are served there alone. Replaced whole when it changes (`listening::change`).
    share: RwLock<Option<Arc<Reach>>>,
    /// The guests' wrong links counted at the share address, so that a flood of them at one
    /// address leaves the other answering.
    share_throttle: crate::throttle::Throttle,
    /// What each route needs: the first halves of [`table`].
    routes: Vec<Route>,
    /// The identity of what the thumbnails and the feed are made of; read once at start, as it may run decoders.
    pub(crate) feed_view: String,
    /// What has been in the trash this long, or longer, is emptied: 30 days, unless tuned for tests.
    pub(crate) trash_retention_s: u64,
    /// The requests being answered, which background work gives way to.
    pub(crate) requests: crate::quiet::Requests,
    /// The faces found in the background, and the latest proposal of each library.
    pub(crate) faces: crate::faces::FaceDesk,
    /// The downloaded face models.
    pub(crate) face_models: crate::face_models::ModelsDesk,
    /// Search: the model's state, the settings, each library's progress, the query cache.
    pub(crate) search: crate::search::SearchDesk,
    /// Place names: the border files, the download as it goes, and what the worker has left.
    pub(crate) places: crate::places::PlacesDesk,
    /// Landmarks: the same of the landmark files.
    pub(crate) landmarks: crate::places::PlacesDesk,
    /// Similar photos: what the worker last found in each library.
    pub(crate) similar: crate::similar::SimilarDesk,
    /// The photo workers of `config.toml`, and what the photos lack.
    pub(crate) workers: crate::workers::Workers,
    /// Whether a folder dialog is open on this computer: one at a time.
    pub(crate) folder_dialog: crate::folder_dialog::Desk,
    /// The machine and the server's use of it, as last sampled.
    pub(crate) resources: crate::resources::Resources,
    /// The invitations and reset links (`links.json`), as last written; replaced whole inside
    /// the writer job that wrote it. Read through [`App::links`].
    pub(crate) links: RwLock<Arc<LinksDoc>>,
    /// The family (`family.json`), as last written; replaced whole inside the writer job that
    /// wrote it. Read through [`App::family`].
    pub(crate) family: RwLock<Arc<FamilyDoc>>,
}

impl App {
    /// The desk of place names, or of landmarks.
    pub(crate) fn desk(&self, looked: fotela_core::Looked) -> &crate::places::PlacesDesk {
        match looked {
            fotela_core::Looked::Places => &self.places,
            fotela_core::Looked::Landmarks => &self.landmarks,
        }
    }

    /// Whether the log must name no library, file, person or search: the data directory is
    /// encrypted, and the log is not.
    pub(crate) fn names_nothing(&self) -> bool {
        self.started.mode == fotela_protocol::Mode::Encrypted
    }

    /// A line of the log about something whose name or folder it says; where the log must name
    /// nothing, only `what`. For what the page says too.
    pub(crate) fn log(&self, line: &str, what: &str) {
        match self.names_nothing() {
            true => eprintln!("{what}; the page says why"),
            false => eprintln!("{line}"),
        }
    }

    /// What a line of the log calls the library `slug`: that, or its id where the log must name nothing.
    pub(crate) fn log_name(&self, slug: &str) -> String {
        if !self.names_nothing() {
            return slug.to_owned();
        }
        let libraries = self.auth.libraries();
        let lib = libraries.iter().find(|l| l.slug.as_str() == slug);
        lib.map_or_else(|| "?".to_owned(), |l| l.library_id.to_string())
    }

    /// `Err` when whoever runs the server has fixed `setting`: for the guard, by the route table,
    /// and for the handlers where only part of what a request asks is fixed.
    pub(crate) fn refuse_fixed(&self, setting: Fixable) -> Result<(), Failure> {
        match self.fixed.holds(setting) {
            true => Err(Failure(
                StatusCode::FORBIDDEN,
                Message::coded(code::FIXED, "this is set by whoever runs this server"),
            )),
            false => Ok(()),
        }
    }

    /// What the server answers to now.
    pub(crate) fn reach(&self) -> Arc<Reach> {
        self.reach.now()
    }

    /// What a request that came to `door` is judged by: the names and pages of that address.
    fn reach_of(&self, door: Door) -> Arc<Reach> {
        match (self.share(), door) {
            (Some(share), Door::Share) => share,
            _ => self.reach(),
        }
    }

    /// What the share address answers to now, when there is one.
    pub(crate) fn share(&self) -> Option<Arc<Reach>> {
        self.share.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub(crate) fn put_share(&self, share: Option<Arc<Reach>>) {
        *self.share.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = share;
    }

    /// Whether the guest routes are answered at the server's own address: when there is no share
    /// address, and while a change that adds or takes one away waits to be kept (the guests' links
    /// work wherever they come to).
    fn guests_at_main(&self) -> bool {
        match (self.share(), self.reach().pending.as_ref().and_then(|p| p.share.as_ref())) {
            (None, _) => true,
            (Some(_), Some(change)) => change.before.is_none() || change.after.is_none(),
            (Some(_), None) => false,
        }
    }

    /// Whether `request` is for a route this address does not have at present: a guest route at
    /// the server's own address while the share address has them, or anything at a share address
    /// that was taken away. It is answered as a path no route has.
    fn hidden(&self, request: &Request) -> bool {
        match request.extensions().get::<Door>().copied().unwrap_or(Door::Main) {
            Door::Main => guest_path(request.uri().path()) && !self.guests_at_main(),
            Door::Share => self.share().is_none(),
        }
    }

    /// The throttle of the guests' wrong links at `door`.
    pub(crate) fn guest_throttle(&self, door: Door) -> &crate::throttle::Throttle {
        match (self.share().is_some(), door) {
            (true, Door::Share) => &self.share_throttle,
            _ => &self.login.throttle,
        }
    }

    /// The origin a collect link's address is made from when the share address has one.
    pub(crate) fn share_origin(&self) -> Option<String> {
        self.share()
            .and_then(|share| share.setting.origins.first().map(|o| o.text.clone()))
    }

    /// The upload desk as it is now.
    pub(crate) fn uploads(&self) -> fotela_core::upload::Desk {
        self.uploads.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// The invitations and reset links as they are now.
    pub(crate) fn links(&self) -> Arc<LinksDoc> {
        // A holder that panicked leaves a whole document: it is replaced in one assignment.
        self.links.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// The family as it is now.
    pub(crate) fn family(&self) -> Arc<FamilyDoc> {
        // A holder that panicked leaves a whole document: it is replaced in one assignment.
        self.family.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// After `family.json` was written, inside the same writer job.
    pub(crate) fn replace_family(&self, doc: FamilyDoc) {
        *self.family.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Arc::new(doc);
    }

    /// After `links.json` was written, inside the same writer job.
    pub(crate) fn replace_links(&self, doc: LinksDoc) {
        *self.links.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Arc::new(doc);
    }

    /// Make a library the writer has just created known to everything that
    /// reads the library list: the viewer first, then the upload desk, and
    /// the list last, so that whoever finds it in the list can read it and
    /// upload to it. `uploads`: the desk taken from the instance once it had
    /// created the library (`Instance::upload_desk`, in the same writer job).
    pub(crate) fn add_library(&self, doc: LibraryDoc, uploads: fotela_core::upload::Desk) {
        self.viewer.add_library(&doc);
        *self.uploads.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = uploads;
        let mut list = self.libraries.0.write().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !list.iter().any(|l| l.library_id == doc.library_id) {
            let mut next = (**list).clone();
            next.push(doc);
            next.sort_by(|a, b| a.slug.cmp(&b.slug));
            *list = Arc::new(next);
        }
    }
}

/// A refused or failed request: `{"error": <sentence>, "code": <word>}`. Every error body the
/// server writes is made here, so that every one has both.
pub(crate) struct Failure(pub(crate) StatusCode, pub(crate) Message);

/// What a failure says: a sentence for people, and a code for programs. The code is the
/// status's own ([`code::of_status`]) unless the status alone covers cases a client must tell
/// apart; then the place that refuses names one ([`Message::coded`]).
pub(crate) struct Message {
    pub(crate) text: String,
    code: Option<&'static str>,
}

impl Message {
    pub(crate) fn coded(code: &'static str, text: impl Into<String>) -> Self {
        Message {
            text: text.into(),
            code: Some(code),
        }
    }
}

impl From<String> for Message {
    fn from(text: String) -> Self {
        Message { text, code: None }
    }
}

impl From<&str> for Message {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

/// The codes of error answers. Part of the app contract (`docs/reference/app-contract.md`):
/// a code, once given, keeps its meaning; new ones may be added, and a client that does not
/// know one acts on the status.
pub(crate) mod code {
    use axum::http::StatusCode;

    /// 401 on a login: a wrong password, an unknown login and a disabled account alike.
    pub(crate) const WRONG_LOGIN: &str = "wrong_login";
    /// 403 on a sign-in wait: the phone said no, or picked another number than the browser's.
    pub(crate) const REFUSED: &str = "refused";
    /// 403 on a sign-in approval with a number that is not the browser's.
    pub(crate) const WRONG_NUMBER: &str = "wrong_number";
    /// 403 for a change that carries neither a device token nor the page's own origin: to an
    /// app, the token was not sent.
    pub(crate) const NOT_FROM_PAGE: &str = "not_from_page";
    /// 403 for a request addressed to a name the server was not given.
    pub(crate) const WRONG_HOST: &str = "wrong_host";
    /// 409 on the device login when the server has no account.
    pub(crate) const NO_ACCOUNT: &str = "no_account";
    /// 409 on the device login when the account has 50 devices already.
    pub(crate) const TOO_MANY_DEVICES: &str = "too_many_devices";
    /// 409 when a code for a phone is asked for and no phone can reach the server.
    pub(crate) const NO_ADDRESS: &str = "no_address";
    /// 400 on a change that needs the asking account's current password and has none.
    pub(crate) const CURRENT_NEEDED: &str = "current_needed";
    /// 403 when the asking account's current password, asked for with a change, is wrong: an app
    /// tells it from an account that may not make the change.
    pub(crate) const WRONG_CURRENT: &str = "wrong_current";
    /// 409 when a login name is already an account's: the page tells it from the other 409s of joining.
    pub(crate) const LOGIN_TAKEN: &str = "login_taken";
    /// 409 where an account would get a password, or say its own, that signs in with the sign-in
    /// service (`[sign_in]`): it has none, and is given none while the server runs.
    pub(crate) const OUTSIDE_ACCOUNT: &str = "outside_account";
    /// 403 where the password is asked for again, to a person who signs in with the sign-in service
    /// and has not signed in there again in the last minutes (`/sign-in/start?again=1`).
    pub(crate) const SIGN_IN_AGAIN: &str = "sign_in_again";
    /// 409 when another request is receiving this upload right now.
    pub(crate) const UPLOAD_IN_USE: &str = "upload_in_use";
    /// 409 on a `PATCH` to an upload that is complete.
    pub(crate) const UPLOAD_COMPLETE: &str = "upload_complete";
    /// 409 on a `PATCH` at another offset than the upload's; `Upload-Offset` says the right one.
    pub(crate) const UPLOAD_OFFSET: &str = "upload_offset";
    /// 409 when a newer request on the same upload took it over.
    pub(crate) const TAKEN_OVER: &str = "taken_over";
    /// 400 when an upload's bytes do not match its `Fotela-Content-Hash`.
    pub(crate) const HASH_MISMATCH: &str = "hash_mismatch";
    /// 422 for an upload that is not a photo or video, or whose content was purged.
    pub(crate) const SKIPPED: &str = "skipped";
    /// 503 when this build has no backup program; waiting does not help.
    pub(crate) const NO_BACKUP_TOOL: &str = "no_backup_tool";
    /// 503 when search cannot be used now (no helper, no model, a model that failed its check);
    /// the message says why, and whether waiting helps.
    pub(crate) const SEARCH_OFF: &str = "search_off";
    /// 403 for a change to what whoever runs the server has fixed; asking again does not help.
    pub(crate) const FIXED: &str = "fixed";
    /// 503 for a change while whoever runs the server has it look only: nothing about what was
    /// asked, which can be asked again later.
    pub(crate) const LOOK_ONLY: &str = "look_only";
    /// The storage of the originals does not answer.
    pub(crate) const STORAGE_AWAY: &str = "storage_away";
    /// Too many originals wait for it.
    pub(crate) const STORAGE_BEHIND: &str = "storage_behind";
    /// 400 to a copy into a storage, about what was typed: nothing answers at the address ...
    pub(crate) const STORAGE_SILENT: &str = "storage_silent";
    /// ... or the address, the region or the bucket is wrong ...
    pub(crate) const STORAGE_ADDRESS: &str = "storage_address";
    pub(crate) const STORAGE_REGION: &str = "storage_region";
    pub(crate) const STORAGE_BUCKET: &str = "storage_bucket";
    /// ... or somebody's originals are in the folder, or it cannot be used ...
    pub(crate) const STORAGE_USED: &str = "storage_used";
    pub(crate) const STORAGE_FOLDER: &str = "storage_folder";
    /// ... or the key is refused ...
    pub(crate) const STORAGE_KEY: &str = "storage_key";
    /// ... or the storage writes over files it has.
    pub(crate) const STORAGE_REPLACES: &str = "storage_replaces";
    /// 403 to a guest whose collect link is switched off.
    pub(crate) const LINK_OFF: &str = "link_off";
    /// 403 to a guest whose collect link has ended.
    pub(crate) const LINK_ENDED: &str = "link_ended";
    /// 403 to a guest whose collect link was removed while a file was being sent (completing it).
    pub(crate) const LINK_GONE: &str = "link_gone";

    /// The code a status gives when the place that refuses names none.
    pub(crate) fn of_status(status: StatusCode) -> &'static str {
        match status.as_u16() {
            400 => "bad_request",
            401 => "log_in",
            403 => "not_allowed",
            404 => "not_found",
            409 => "conflict",
            410 => "start_over",
            405 => "method_not_allowed",
            411 => "length_required",
            413 => "too_large",
            415 => "not_json",
            429 => "too_many_attempts",
            503 => "busy",
            507 => "no_space",
            _ => "server_error",
        }
    }
}

/// `axum::extract::Query`, refusing as every other error does (`{"error", "code"}`) rather than
/// with axum's plain text.
pub(crate) struct Query<T>(pub(crate) T);

impl<T: serde::de::DeserializeOwned, S: Send + Sync> axum::extract::FromRequestParts<S> for Query<T> {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, state: &S) -> Result<Self, Failure> {
        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(value)) => Ok(Query(value)),
            Err(rejection) => Err(Failure(StatusCode::BAD_REQUEST, rejection.body_text().into())),
        }
    }
}

/// `axum::extract::Path`, refusing as every other error does.
pub(crate) struct Path<T>(pub(crate) T);

impl<T: serde::de::DeserializeOwned + Send, S: Send + Sync> axum::extract::FromRequestParts<S> for Path<T> {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, state: &S) -> Result<Self, Failure> {
        match axum::extract::Path::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Path(value)) => Ok(Path(value)),
            Err(rejection) => Err(Failure(rejection.status(), rejection.body_text().into())),
        }
    }
}

/// A path no route has: the same 404 as anything else not found.
async fn no_route() -> Failure {
    Failure(StatusCode::NOT_FOUND, "not found".into())
}

/// A route asked with a method it does not take.
async fn no_method() -> Failure {
    Failure(
        StatusCode::METHOD_NOT_ALLOWED,
        "this address does not take that method".into(),
    )
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let code = self.1.code.unwrap_or_else(|| code::of_status(self.0));
        let later = (code == code::LOOK_ONLY).then_some([(header::RETRY_AFTER, LOOK_ONLY_AGAIN_S)]);
        let mut body = serde_json::json!({ "error": self.1.text, "code": code });
        if self.0 == StatusCode::GONE {
            // Said before codes were: a client that reads it keeps working.
            body["start_over"] = true.into();
        }
        let named = [
            (header::CACHE_CONTROL, "no-store"),
            (HeaderName::from_static("fotela-code"), code),
        ];
        match later {
            Some(later) => (self.0, named, later, Json(body)).into_response(),
            None => (self.0, named, Json(body)).into_response(),
        }
    }
}

/// How long a client is asked to wait before it tries a change again on a server that is look only.
const LOOK_ONLY_AGAIN_S: &str = "300";

/// The answer to a change while the server is look only. It never has a `Fotela-Outcome`: to a
/// phone that is the end of a photo's upload, and this says nothing about the photo.
fn look_only() -> Failure {
    Failure(
        StatusCode::SERVICE_UNAVAILABLE,
        Message::coded(code::LOOK_ONLY, Error::LookOnly.to_string()),
    )
}

impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        match e {
            Error::LookOnly => look_only(),
            Error::StorageBehind => Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                Message::coded(code::STORAGE_BEHIND, e.to_string()),
            ),
            Error::Rejected(message) => Failure(StatusCode::BAD_REQUEST, message.into()),
            e if e.is_storage_away() => {
                eprintln!("error: {e}");
                Failure(
                    StatusCode::SERVICE_UNAVAILABLE,
                    Message::coded(
                        code::STORAGE_AWAY,
                        "the storage of the originals cannot be reached; try again later",
                    ),
                )
            }
            other => {
                eprintln!("error: {other}");
                Failure(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "the server could not read the library".into(),
                )
            }
        }
    }
}

/// Run something that reads files or the index off the async threads.
pub(crate) async fn blocking<T: Send + 'static>(
    app: &Arc<App>,
    f: impl FnOnce(&Viewer) -> fotela_core::Result<T> + Send + 'static,
) -> Result<T, Failure> {
    let app = app.clone();
    match tokio::task::spawn_blocking(move || f(&app.viewer)).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
}

/// The page's document, the same for everyone and for every address of the
/// page: what is in the library and who asks shows only in what the page then
/// asks for.
async fn document() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        embedded::DOCUMENT,
    )
        .into_response()
}

/// One of the files the document names, from the table in the executable and
/// nowhere else.
async fn page_asset(Path(file): Path<String>) -> Result<Response, Failure> {
    let (content_type, bytes) = embedded::asset(&file).ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such file".into()))?;
    Ok((
        [(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, IMMUTABLE)],
        bytes,
    )
        .into_response())
}

/// The guests' page, for `/c`: a document of its own, with none of the page's screens. The link's
/// token is in the address's fragment, which never reaches the server.
async fn guest_document() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        embedded::GUEST_DOCUMENT,
    )
        .into_response()
}

/// One of the files the guests' page names, under `/c/assets/` so that the share address, which
/// serves nothing outside `/c`, serves them.
async fn guest_asset(Path(file): Path<String>) -> Result<Response, Failure> {
    let (content_type, bytes) =
        embedded::guest_asset(&file).ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such file".into()))?;
    Ok((
        [(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, IMMUTABLE)],
        bytes,
    )
        .into_response())
}

/// The page's icon at the address everything looks for it, or nothing without a built page.
async fn favicon() -> Response {
    match embedded::favicon() {
        Some(bytes) => (
            [(header::CONTENT_TYPE, "image/x-icon"), (header::CACHE_CONTROL, "no-cache")],
            bytes,
        )
            .into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

/// What a client that does not ship with the server may rely on.
async fn supported() -> Response {
    let max = fotela_core::MAX_PAGE;
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({
            "versions": [1],
            "limits": { "timeline": max, "changes": max },
            // A word per set of routes a client may look for; only ever added. `sharing`: the albums
            // shown outside their library (`/api/v1/shared`, `/api/v1/people`, `/api/v1/albums/…`,
            // `album.share|grant|revoke`); `archive`: an album as a ZIP; `jpeg`: the JPEG copy.
            // `faces`: people and faces (`/api/v1/libraries/{slug}/faces`, `…/people`, `…/faces/queue`,
            // `?person=`, the detail's `faces`, `/t/{asset_id}/face`). `server`: `/api/v1/server`, the
            // server's resources for an administrator. `search`: `/api/v1/libraries/{slug}/search` and
            // `…/search/state`. `similar`: similar photos, their groups, the settling of them and the
            // kept list (`/api/v1/libraries/{slug}/similar…`).
            "features": ["timeline", "ops", "uploads", "assets", "changes", "months", "collections", "sharing", "archive", "jpeg", "faces", "server", "found", "search", "similar"],
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct ThumbQuery {
    v: Option<String>,
    /// Asks for an asset that is in the trash, and only for one.
    trash: Option<String>,
}

async fn thumbnail(
    State(app): State<Arc<App>>,
    Path((asset_id, edge)): Path<(String, u32)>,
    Query(q): Query<ThumbQuery>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let missing = || Failure(StatusCode::NOT_FOUND, "no thumbnail".into());
    let size = ThumbSize::from_edge(edge).ok_or_else(missing)?;
    let trashed = q.trash.as_deref() == Some("1");
    // Whoever waits for a decoder may wait for the storage of the originals. What is there does not.
    let id = asset_id.clone();
    let kept = blocking(&app, move |v| v.kept_thumbnail(&id, size, trashed)).await?;
    let thumb = if kept.is_some() {
        kept
    } else {
        let _permit = app.decoders.acquire().await.map_err(|_| missing())?;
        blocking(&app, move |v| {
            if trashed {
                v.trashed_thumbnail(&asset_id, size)
            } else {
                v.thumbnail(&asset_id, size)
            }
        })
        .await?
    };
    // Not cacheable: a type that has no thumbnail today may get one later.
    let thumb = thumb.ok_or_else(missing)?;

    // Made without the colour profile: shown, but never kept or revalidated,
    // because a better thumbnail may exist after a restart, under the same
    // address.
    if thumb.provisional {
        return Ok((
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            [(header::CONTENT_TYPE, "image/jpeg")],
            thumb.bytes,
        )
            .into_response());
    }

    let etag = format!("\"{}-{}\"", thumb.version, size.edge());
    // Only an address that names this very content may be kept forever.
    // What is in the trash may be purged, and the address then names nothing: revalidate
    // whatever `v` says.
    let cache = if trashed {
        "private, no-cache"
    } else if q.v.as_deref() == Some(&thumb.version) {
        IMMUTABLE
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
    Ok((common, [(header::CONTENT_TYPE, "image/jpeg")], thumb.bytes).into_response())
}

async fn jpeg_copy(State(app): State<Arc<App>>, Path(asset_id): Path<String>) -> Result<Response, Failure> {
    let missing = || Failure(StatusCode::NOT_FOUND, "no copy".into());
    let made = {
        let _permit = app.decoders.acquire().await.map_err(|_| missing())?;
        blocking(&app, move |v| v.jpeg_copy(&asset_id)).await?
    };
    let (bytes, name) = made.ok_or_else(missing)?;
    Ok((
        [
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg")),
            (header::CONTENT_DISPOSITION, attachment(&name)),
        ],
        bytes,
    )
        .into_response())
}

/// How much of an original is read, and held in memory, at a time.
const CHUNK: usize = 256 * 1024;

/// `Content-Disposition` for saving: the imported name, as plain ASCII for old
/// clients and percent-encoded UTF-8 (RFC 6266, RFC 5987) for the rest.
fn disposition(name: Option<&str>) -> HeaderValue {
    match name {
        Some(name) => named("inline", name),
        None => HeaderValue::from_static("inline"),
    }
}

/// `Content-Disposition` that saves the answer as a file called `name`.
pub(crate) fn attachment(name: &str) -> HeaderValue {
    named("attachment", name)
}

/// `<kind>; filename="…"; filename*=UTF-8''…`: an ASCII stand-in, and the name itself encoded.
fn named(kind: &str, name: &str) -> HeaderValue {
    let ascii: String = name
        .chars()
        .map(|c| {
            if (' '..='~').contains(&c) && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    HeaderValue::from_str(&format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}"))
        .expect("the value is printable ASCII")
}

#[derive(Deserialize)]
struct OriginalQuery {
    role: Option<String>,
}

async fn original(
    State(app): State<Arc<App>>,
    Path(asset_id): Path<String>,
    Query(q): Query<OriginalQuery>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    // No decoder permit: that bounds decoding, and a paused video would hold
    // one for minutes.
    let found = blocking(&app, move |v| {
        v.original_of(&asset_id, q.role.as_deref().unwrap_or("primary"))
    })
    .await?;
    let original = found.ok_or_else(|| Failure(StatusCode::NOT_FOUND, "no such asset".into()))?;
    let length = original.length;
    let etag = format!("\"{}\"", original.content_hash);
    let common = [
        (header::ETAG, HeaderValue::from_str(&etag).expect("an etag is ASCII")),
        (header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache")),
        (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
    ];

    let text = |name: HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
    if let Some(candidates) = text(header::IF_NONE_MATCH)
        && (candidates.trim() == "*" || candidates.split(',').any(|c| c.trim() == etag))
    {
        return Ok((StatusCode::NOT_MODIFIED, common).into_response());
    }

    let mut range = range::parse(text(header::RANGE), length);
    if text(header::IF_RANGE).is_some_and(|v| v.trim() != etag) {
        range = Range::Whole;
    }
    let (status, start, end) = match range {
        Range::Unsatisfiable => {
            return Ok((
                StatusCode::RANGE_NOT_SATISFIABLE,
                [
                    (
                        header::CONTENT_RANGE,
                        HeaderValue::from_str(&format!("bytes */{length}")).expect("ASCII"),
                    ),
                    (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
                ],
            )
                .into_response());
        }
        Range::Whole => (StatusCode::OK, 0, length.saturating_sub(1)),
        Range::Part { start, end } => (StatusCode::PARTIAL_CONTENT, start, end),
    };
    let size = if length == 0 { 0 } else { end - start + 1 };

    let body = if size == 0 {
        Body::empty()
    } else {
        let mut reader = original.reader;
        let abandoned = || Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into());
        let reader = tokio::task::spawn_blocking(move || reader.seek(SeekFrom::Start(start)).map(|_| reader))
            .await
            .map_err(|_| abandoned())?
            .map_err(|e| {
                eprintln!("error: {e}");
                Failure(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "the server could not read the library".into(),
                )
            })?;
        // The reader is `None` once something went wrong: the stream ends after
        // its error, which aborts the response.
        let stream = futures_util::stream::unfold((Some(reader), size), |(reader, remaining)| async move {
            let mut reader = reader?;
            if remaining == 0 {
                return None;
            }
            let n = remaining.min(CHUNK as u64) as usize;
            let read = tokio::task::spawn_blocking(move || {
                let mut buf = vec![0u8; n];
                reader.read_exact(&mut buf).map(|_| (reader, buf))
            })
            .await;
            match read {
                Ok(Ok((reader, buf))) => Some((
                    Ok::<_, std::io::Error>(Bytes::from(buf)),
                    (Some(reader), remaining - n as u64),
                )),
                Ok(Err(e)) => Some((Err(e), (None, 0))),
                Err(e) => Some((Err(std::io::Error::other(e)), (None, 0))),
            }
        });
        Body::from_stream(stream)
    };

    let mut response = (status, common, body).into_response();
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&original.mime).unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    if status == StatusCode::PARTIAL_CONTENT {
        h.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{length}")).expect("ASCII"),
        );
    }
    h.insert(header::CONTENT_DISPOSITION, disposition(original.name.as_deref()));
    Ok(response)
}

/// Read `{"op_id": ..., "op": ..., "args": {...}}`, saying what is wrong with
/// it if anything is. A purge is refused: it deletes originals, which only
/// the command line does.
/// A change says exactly what it means: a key this server does not know is a
/// mistake (a misspelt `from` would otherwise convert a whole library), not
/// something to skip.
pub(crate) fn only_keys(object: &serde_json::Map<String, serde_json::Value>, known: &[&str]) -> Result<(), String> {
    match object.keys().find(|k| !known.contains(&k.as_str())) {
        Some(key) => Err(format!("unknown key {key:?}")),
        None => Ok(()),
    }
}

fn parse_op(body: &[u8]) -> Result<(String, Op), String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["op_id", "op", "args"])?;
    let text = |name: &str| match object.get(name) {
        Some(serde_json::Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("\"{name}\" is not a string")),
        None => Err(format!("\"{name}\" is missing")),
    };
    let op_id = text("op_id")?;
    let name = text("op")?;
    let args = match object.get("args") {
        Some(args @ serde_json::Value::Object(_)) => args,
        Some(_) => return Err("\"args\" is not an object".into()),
        None => return Err("\"args\" is missing".into()),
    };
    match Op::parse(&name, args) {
        Ok(None) => Err(format!("unknown operation {name:?}")),
        Err(e) => Err(e.to_string()),
        Ok(Some(Op::AssetPurge { .. })) => Err("asset.purge is not accepted here; purge from the command line".into()),
        Ok(Some(Op::AlbumLeave { .. })) => Err("album.leave is not accepted here; leave through the album's own route".into()),
        Ok(Some(Op::AlbumCollect { .. } | Op::AlbumCollectRemove { .. } | Op::AssetGuest { .. } | Op::AssetRelease { .. })) => {
            Err(format!(
                "{name} is not accepted here; collect links and their waiting files have routes of their own"
            ))
        }
        Ok(Some(Op::FacesEnable { .. } | Op::FacesModel { .. })) => Err(format!(
            "{name} is not accepted here; an administrator turns faces on and chooses the model"
        )),
        Ok(Some(op)) => Ok((op_id, op)),
    }
}

/// An album can be shown to a group only while the group exists.
fn refuse_unknown_group(app: &App, op: &Op) -> Result<(), Failure> {
    if let Op::AlbumGrantGroup { group_id, .. } | Op::AlbumRevokeGroup { group_id, .. } = op
        && !app.auth.accounts().groups.iter().any(|g| g.group_id.as_str() == group_id)
    {
        return Err(Failure(StatusCode::BAD_REQUEST, "no such group".into()));
    }
    Ok(())
}

/// An album can be shown only to an account that exists and can be used (not disabled, ended or
/// removed). Replay keeps any grant; this is the live path's check of its argument, not of who
/// may send it.
fn refuse_unknown_account(app: &App, op: &Op) -> Result<(), Failure> {
    refuse_unknown_group(app, op)?;
    if let Op::AlbumGrant { account_id, .. } = op {
        let now = auth::now();
        let known = app
            .auth
            .accounts()
            .accounts
            .iter()
            .any(|a| a.account_id.as_str() == account_id && fotela_core::accounts::usable(a, now));
        if !known {
            return Err(Failure(StatusCode::BAD_REQUEST, "no such account".into()));
        }
    }
    Ok(())
}

/// A person in photos can be linked only to a member that exists, and a member who keeps their
/// name in photos their own is renamed only by themselves or an administrator. Replay keeps any
/// link; this is the live path's check of its arguments, not of who may send the route.
async fn refuse_member_arguments(app: &Arc<App>, identity: &Identity, slug: &str, op: &Op) -> Result<(), Failure> {
    match op {
        Op::PersonLink { member_id, .. } => {
            let known = fotela_protocol::MemberId::parse(member_id)
                .ok()
                .is_some_and(|id| app.family().member(&id).is_some());
            if !known {
                return Err(Failure(StatusCode::BAD_REQUEST, "no such member".into()));
            }
        }
        Op::PersonRename { person_id, .. } if !identity.is_administrator() => {
            let (slug, person_id) = (slug.to_owned(), person_id.clone());
            let linked = blocking(app, move |v| {
                Ok(v.people(&slug)?
                    .into_iter()
                    .find(|p| p.person_id == person_id)
                    .and_then(|p| p.member_id))
            })
            .await?;
            let doc = app.family();
            let member = linked
                .and_then(|id| fotela_protocol::MemberId::parse(&id).ok())
                .and_then(|id| doc.member(&id).cloned());
            if let Some(member) = member
                && member.rename.as_deref() == Some(fotela_protocol::family::RENAME_SELF)
            {
                let own = match identity {
                    Identity::Account(a) => member.account_id.as_ref() == Some(&a.account_id),
                    Identity::Open => true,
                };
                if !own {
                    return Err(Failure(
                        StatusCode::FORBIDDEN,
                        "this person is a member who keeps their name; only they or an administrator rename them".into(),
                    ));
                }
            }
        }
        _ => {}
    }
    Ok(())
}

async fn submit_op(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(slug): Path<String>,
    body: Bytes,
) -> Result<Response, Failure> {
    let (op_id, op) = parse_op(&body).map_err(|m| Failure(StatusCode::BAD_REQUEST, m.into()))?;
    refuse_unknown_account(&app, &op)?;
    refuse_member_arguments(&app, &identity, &slug, &op).await?;
    let writer = app.writer.clone();
    let actor = identity.actor();
    let result = tokio::task::spawn_blocking(move || writer.submit(&slug, op, Some(&op_id), &actor)).await;
    app.faces.changed();
    app.similar.changed();
    match result {
        Ok(Ok(submitted)) => Ok(([(header::CACHE_CONTROL, "no-store")], Json(submitted)).into_response()),
        Ok(Err(Error::Rejected(message))) => Err(Failure(StatusCode::BAD_REQUEST, message.into())),
        Ok(Err(e)) => Err(fail_stop(&app, &e)),
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
}

async fn submit_batch(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(slug): Path<String>,
    body: Bytes,
) -> Result<Response, Failure> {
    let (op_id, op) = parse_op(&body).map_err(|m| Failure(StatusCode::BAD_REQUEST, m.into()))?;
    refuse_unknown_account(&app, &op)?;
    refuse_member_arguments(&app, &identity, &slug, &op).await?;
    let writer = app.writer.clone();
    let actor = identity.actor();
    let result = tokio::task::spawn_blocking(move || writer.run(move |inst| inst.submit_batch(&slug, op, &op_id, &actor))).await;
    app.faces.changed();
    app.similar.changed();
    match result {
        Ok(Ok(batched)) => Ok(([(header::CACHE_CONTROL, "no-store")], Json(batched)).into_response()),
        Ok(Err(Error::Rejected(message))) => Err(Failure(StatusCode::BAD_REQUEST, message.into())),
        Ok(Err(e)) => Err(fail_stop(&app, &e)),
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
}

async fn time_zones() -> Response {
    (
        [(header::CACHE_CONTROL, "no-cache")],
        Json(serde_json::json!({ "zones": time_zone::zones() })),
    )
        .into_response()
}

async fn flagged_months(State(app): State<Arc<App>>, Path(slug): Path<String>) -> Result<Response, Failure> {
    let flagged = blocking(&app, move |v| time_zone::flagged(v, &slug)).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(flagged)).into_response())
}

/// Read `{"zone": ..., "from": ..., "to": ..., "apply": ...}`; `from`, `to` and
/// `apply` may be left out, and `from` and `to` may be null.
fn parse_conversion(body: &[u8]) -> Result<(String, Option<String>, Option<String>, bool), String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let object = value.as_object().ok_or("the body is not a JSON object")?;
    only_keys(object, &["zone", "from", "to", "apply"])?;
    let bound = |name: &str| match object.get(name) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("\"{name}\" is not a string")),
    };
    let zone = match object.get("zone") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(_) => return Err("\"zone\" is not a string".into()),
        None => return Err("\"zone\" is missing".into()),
    };
    let apply = match object.get("apply") {
        None => false,
        Some(serde_json::Value::Bool(b)) => *b,
        Some(_) => return Err("\"apply\" is not true or false".into()),
    };
    Ok((zone, bound("from")?, bound("to")?, apply))
}

async fn convert_time_zone(State(app): State<Arc<App>>, Path(slug): Path<String>, body: Bytes) -> Result<Response, Failure> {
    let (zone, from, to, apply) = parse_conversion(&body).map_err(|m| Failure(StatusCode::BAD_REQUEST, m.into()))?;
    let writer = app.writer.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| time_zone::run(inst, &slug, &zone, from.as_deref(), to.as_deref(), apply))
    })
    .await;
    match result {
        Ok(Ok(report)) => Ok(([(header::CACHE_CONTROL, "no-store")], Json(report)).into_response()),
        Ok(Err(Error::Rejected(message))) => Err(Failure(StatusCode::BAD_REQUEST, message.into())),
        Ok(Err(e)) => Err(fail_stop(&app, &e)),
        Err(_) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())),
    }
}

/// Once a second: what ends the server although nobody asked for it, which is a lost lease, or a
/// storage of the originals that another data directory has taken over. It answers no
/// further change, stops the writer, and exits 1; it neither takes the lease or the storage back
/// nor falls back to another lock mode.
fn watch_what_ends(ended: impl Fn() -> Option<String> + Send + 'static, writer: Writer, backup: Arc<crate::backup::BackupDesk>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            if let Some(why) = ended() {
                eprintln!("error: {why}");
                // Restic must not go on reading what is another process's by now.
                let desk = backup.clone();
                let _ = tokio::task::spawn_blocking(move || desk.halt(Duration::from_secs(3))).await;
                // The writer may be stuck in a `hard` mount: give it a few
                // seconds to stop, then go anyway.
                let _ = tokio::task::spawn_blocking(move || {
                    crate::signals::within(Duration::from_secs(5), move || writer.shutdown())
                })
                .await;
                std::process::exit(1);
            }
        }
    });
}

/// The answer to an error that is not the caller's fault: a server that is look only says so
/// ([`look_only`]). After any other nothing more can be
/// recorded once the writer has stopped: end the process once this answer has
/// had time to go out.
pub(crate) fn fail_stop(app: &App, e: &Error) -> Failure {
    if matches!(e, Error::LookOnly) {
        return look_only();
    }
    eprintln!("error: {e}");
    if app.writer.stopped() && !crate::signals::stopping() {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            std::process::exit(1)
        });
    }
    Failure(
        StatusCode::INTERNAL_SERVER_ERROR,
        "the server could not record the change and is stopping".into(),
    )
}

/// The value of the header `name` when it is there exactly once and is text:
/// with two, which one counts would depend on who reads them.
fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (Some(v), None) => v.to_str().ok(),
        _ => None,
    }
}

/// Why a request that would change something is refused as not from this
/// server's own page, if it is.
///
/// A change is taken only from this server's own page: another site's page
/// can send a form or a simple request to 127.0.0.1, but it cannot claim this
/// server's `Origin` nor, without a CORS preflight this server never grants,
/// add the custom header.
///
/// Each of these headers must be there exactly once.
fn refuse_foreign_page(reach: &Reach, headers: &HeaderMap) -> Option<Failure> {
    let origin = single(headers, "origin");
    let own_page = origin.is_some_and(|o| reach.origins.iter().any(|allowed| allowed.eq_ignore_ascii_case(o)))
        && single(headers, "x-fotela-request") == Some("1");
    if !own_page {
        return Some(Failure(
            StatusCode::FORBIDDEN,
            Message::coded(code::NOT_FROM_PAGE, "this server only takes changes from its own page"),
        ));
    }
    None
}

/// Why a request that would change something is refused as not JSON, if it is.
fn refuse_not_json(headers: &HeaderMap) -> Option<Failure> {
    let json = single(headers, "content-type").is_some_and(|t| {
        t.split(';')
            .next()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))
    });
    if !json {
        return Some(Failure(StatusCode::UNSUPPORTED_MEDIA_TYPE, "send application/json".into()));
    }
    None
}

/// Why a request that would change something is refused as not a form, if it is.
fn refuse_not_form(headers: &HeaderMap) -> Option<Failure> {
    let media = single(headers, "content-type").and_then(|t| t.split(';').next());
    let form = media.is_some_and(|m| m.trim().eq_ignore_ascii_case("application/x-www-form-urlencoded"));
    (!form).then(|| {
        Failure(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "send application/x-www-form-urlencoded".into(),
        )
    })
}

/// Why a request that would change something is refused for its body, if it
/// is: only a route that takes JSON looks at the `Content-Type`. A request
/// that matches no route is checked as JSON.
fn refuse_body(app: &App, request: &Request) -> Option<Failure> {
    match route_of(app, request).map_or(BodyKind::Json, |r| r.body) {
        BodyKind::Json => refuse_not_json(request.headers()),
        BodyKind::Form => refuse_not_form(request.headers()),
        BodyKind::File | BodyKind::Empty => None,
    }
}

/// The path parameter `name`, decoded as the handler's own `Path` decodes it.
async fn path_param(request: &mut Request, name: &str) -> Option<String> {
    let Path(mut params) = request.extract_parts::<Path<HashMap<String, String>>>().await.ok()?;
    params.remove(name)
}

/// The entry of the route table `request` is for: its matched path and its
/// method, a HEAD request counted as GET. `None` when no route matches or the
/// route does not have the method.
fn route_of<'a>(app: &'a App, request: &Request) -> Option<&'a Route> {
    if app.hidden(request) {
        return None;
    }
    let method = if request.method() == Method::HEAD {
        "GET"
    } else {
        request.method().as_str()
    };
    request
        .extensions()
        .get::<MatchedPath>()
        .and_then(|matched| app.routes.iter().find(|r| r.method == method && r.path == matched.as_str()))
}

/// May whoever sent `request` use the route it is for? Gives the request
/// back, with who it is from among its extensions, when they may. `device`:
/// the account of the device token the request carries, found by the guard;
/// without one, who asks is found from the session cookie.
///
/// A request no route matches, or with a method its route does not have, is
/// let through untouched: the router answers it as it always has.
async fn admit(app: &Arc<App>, mut request: Request, device: Option<Identity>, port: u16) -> Result<Request, Failure> {
    let Some(Route {
        method,
        needs,
        fixed_by,
        goes_on,
        ..
    }) = route_of(app, &request).copied()
    else {
        return Ok(request);
    };
    // On a guest route only the guest cookie counts: a session or a device token is not looked at.
    // Everywhere else the guest cookie is not looked at.
    let guest_route = matches!(needs, Needs::CollectLink | Needs::CollectUpload);
    let identity = match device {
        _ if guest_route => None,
        Some(device) => Some(device),
        None => app.auth.identify(request.headers(), port),
    };
    let guest = match auth::guest_cookie(request.headers()) {
        Some(cookie) if guest_route => {
            let link = cookie.0.clone();
            let row = blocking(app, move |v| v.collect_link(&link)).await?;
            auth::guest_check(Some(cookie), row.as_ref(), auth::now())
        }
        _ => GuestCheck::NoGuest,
    };

    // Which library the request names matters only for a member: no one is
    // refused anyway, and Open and administrators have every library.
    let mut library: Option<LibraryId> = None;
    let mut upload: Option<UploadOwner> = None;
    let mut shown = false;
    let mut waiting = false;
    let names_upload = match needs {
        Needs::Reader(Where::Upload) | Needs::Writer(Where::Upload) => identity.is_some(),
        Needs::CollectUpload => matches!(guest, GuestCheck::Guest(_)),
        _ => false,
    };
    if names_upload {
        // Only its creator may touch an upload, so whoever asks is checked.
        let id = path_param(&mut request, "id").await.and_then(|id| UploadId::parse(&id));
        if let Some(id) = id {
            let desk = app.uploads();
            let found = match tokio::task::spawn_blocking(move || desk.find(&id)).await {
                Ok(found) => found?,
                Err(_) => {
                    return Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()));
                }
            };
            if let Some((lib, state)) = found {
                library = Some(lib);
                upload = Some(UploadOwner(state.owner));
            }
        }
    } else if let (Needs::Reader(at) | Needs::Shown(at) | Needs::Writer(at) | Needs::Owner(at), Some(who)) = (needs, &identity)
        && !who.is_administrator()
    {
        library = match at {
            Where::Slug => path_param(&mut request, "slug")
                .await
                .and_then(|slug| app.auth.library(&slug).map(|l| l.library_id)),
            Where::Asset => match path_param(&mut request, "asset_id").await {
                Some(asset_id) => blocking(app, move |v| v.library_and_waiting_of(&asset_id))
                    .await?
                    .map(|(lib, waits)| {
                        waiting = waits;
                        lib
                    }),
                None => None,
            },
            Where::Album => match path_param(&mut request, "album_id").await {
                Some(album_id) => blocking(app, move |v| v.album_library(&album_id)).await?,
                None => None,
            },
            // Handled above.
            Where::Upload => None,
        };
        // Whether an album shows it to the account matters only on a `Shown` route, for a member
        // with no level on the library: no query for anyone else.
        if let (Needs::Shown(at), Identity::Account(account), Some(lib)) = (needs, who, &library)
            && who.level(lib).is_none()
        {
            let account_id = account.account_id.to_string();
            let groups = app.auth.groups_of(&account.account_id);
            let what = match at {
                Where::Album => path_param(&mut request, "album_id").await.map(|id| (true, id)),
                Where::Asset => path_param(&mut request, "asset_id").await.map(|id| (false, id)),
                Where::Slug | Where::Upload => None,
            };
            if let Some((album, id)) = what {
                shown = blocking(app, move |v| {
                    let what = if album { Shown::Album(&id) } else { Shown::Asset(&id) };
                    v.is_shown_to(&account_id, &groups, what)
                })
                .await?;
            }
        }
    }

    let decision = auth::decide_all(
        needs,
        identity.as_ref(),
        &guest,
        library.as_ref(),
        upload.as_ref(),
        shown,
        waiting,
    );
    match decision {
        decision @ (Decision::Allow | Decision::AllowShown) => {
            // Asked last: whoever may not use the route is told that, fixed or not.
            if let Some(setting) = fixed_by {
                app.refuse_fixed(setting)?;
            }
            if method != "GET" && !goes_on && app.look_only.is_on() {
                return Err(look_only());
            }
            let access = if decision == Decision::AllowShown {
                Access::Shown
            } else {
                Access::Library
            };
            request.extensions_mut().insert(access);
            if let Some(identity) = identity {
                request.extensions_mut().insert(identity);
            }
            if let GuestCheck::Guest(guest) = guest {
                request.extensions_mut().insert(guest);
            }
            Ok(request)
        }
        Decision::Unauthorized => Err(Failure(StatusCode::UNAUTHORIZED, "log in first".into())),
        Decision::NotFound => Err(Failure(StatusCode::NOT_FOUND, "not found".into())),
        Decision::Forbidden => Err(Failure(StatusCode::FORBIDDEN, "not allowed".into())),
        Decision::LinkOff => Err(Failure(
            StatusCode::FORBIDDEN,
            Message::coded(code::LINK_OFF, "this link is switched off"),
        )),
        Decision::LinkEnded => Err(Failure(
            StatusCode::FORBIDDEN,
            Message::coded(code::LINK_ENDED, "this link has ended"),
        )),
    }
}

/// Refuse requests that were not addressed to this machine by a name it was
/// given, and say on every answer that nothing here is for other sites.
///
/// Listening on 127.0.0.1 keeps other machines out but not other web pages:
/// a page that makes its own host name resolve to 127.0.0.1 could otherwise
/// read the library through the visitor's browser.
///
/// Then there are two ways in, never mixed. A request with a device token
/// (`Authorization: Bearer`) is that token's account or is refused with 401,
/// whatever the route, and is not held to the own-page check, which a device
/// cannot pass and a browser page cannot get around: it cannot add that header
/// to a request to another site without a CORS preflight this server never
/// grants. A token beside the session cookie, or two tokens, are refused.
/// Without a token a change must come from this server's own page, except on
/// a route for devices when the request has no `Origin` at all, and on the one
/// route that takes the sign-in service's form ([`auth::From::SignInService`]). Then the
/// route's needs are checked against who asks ([`admit`]).
async fn guard(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    // Faces and search work while no request is being answered. A file being
    // received lasts as long as the network takes, and holds nothing back.
    let receiving = route_of(&app, &request).is_some_and(|r| r.body == BodyKind::File);
    let _asked = (!receiving).then(|| app.requests.asked());
    let headers = request.headers();
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    // `OPTIONS` counts as a change: a browser's preflight from another site
    // is refused as any change from it is. The upload preflight is a route
    // for devices, so Apple's, which has no `Origin`, gets through.
    let changes = request.method() != Method::GET && request.method() != Method::HEAD;
    // The port the request came to, which names the session cookie: while a
    // listening change waits to be kept, the server listens on two.
    // Every connection has one; a request without it is not served.
    let port = request.extensions().get::<ConnectInfo<Peer>>().map(|c| c.0.local.port());
    // The share address answers to its own names and takes changes from its own origin alone.
    // Set by the router of the address it came to, never worked out from the request.
    let door = request.extensions().get::<Door>().copied().unwrap_or(Door::Main);
    let reach = app.reach_of(door);
    let admitted = match port {
        None => Err(Failure(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the connection is not known".into(),
        )),
        Some(_) if !host.is_some_and(|h| reach.hosts.iter().any(|allowed| allowed.eq_ignore_ascii_case(h))) => Err(Failure(
            StatusCode::FORBIDDEN,
            Message::coded(code::WRONG_HOST, reach.host_refusal),
        )),
        Some(port) => way_in(&app, &request, &reach, port, changes).map(|device| (device, port)),
    };
    let mut response = match admitted {
        Ok((device, port)) => match admit(&app, request, device, port).await {
            Ok(request) => next.run(request).await,
            Err(failure) => failure.into_response(),
        },
        Err(failure) => failure.into_response(),
    };
    let headers = response.headers_mut();
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-resource-policy", "same-origin"),
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; media-src 'self'; connect-src 'self'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
    ] {
        headers.insert(HeaderName::from_static(name), HeaderValue::from_static(value));
    }
    response
}

/// Past the `Host` check, the way a request that came to `port` is in: the
/// device its token is for, or none (a session, or no one); `Err` when it is
/// refused.
fn way_in(app: &Arc<App>, request: &Request, reach: &Reach, port: u16, changes: bool) -> Result<Option<Identity>, Failure> {
    let headers = request.headers();
    match app.auth.carried(headers) {
        auth::Carried::Several => Err(Failure(
            StatusCode::BAD_REQUEST,
            "one Authorization header, not several".into(),
        )),
        auth::Carried::Token(_) if Auth::token(headers, port).is_some() => Err(Failure(
            StatusCode::BAD_REQUEST,
            "send a session cookie or a device token, not both".into(),
        )),
        auth::Carried::Token(token) => match app.auth.device(token) {
            None => Err(Failure(StatusCode::UNAUTHORIZED, "log in first".into())),
            Some(device) => match changes
                .then(|| refuse_elsewhere(app, request).or_else(|| refuse_body(app, request)))
                .flatten()
            {
                Some(refusal) => Err(refusal),
                None => match refuse_page_message(app, request) {
                    Some(refusal) => Err(refusal),
                    None => Ok(Some(device)),
                },
            },
        },
        auth::Carried::NoToken if !changes => Ok(None),
        auth::Carried::NoToken => {
            let refusal = match route_of(app, request).map(|r| r.from) {
                Some(auth::From::PageOrDevice) if !headers.contains_key(header::ORIGIN) => refuse_body(app, request),
                // The one route another site's page sends a form to: see `outside.rs` for what it
                // is judged by instead.
                Some(auth::From::SignInService) => refuse_body(app, request),
                // The one route the service's own server sends a message to; the body is judged
                // first, as on every other route.
                Some(auth::From::SignInMessage) => refuse_body(app, request).or_else(|| refuse_page_message(app, request)),
                _ => refuse_foreign_page(reach, headers)
                    .or_else(|| refuse_elsewhere(app, request))
                    .or_else(|| refuse_body(app, request)),
            };
            refusal.map_or(Ok(None), Err)
        }
    }
}

/// Why a change with an `Origin` to the route the sign-in service sends its message to
/// ([`auth::From::SignInMessage`]) is refused: no page sends that message, whoever asks. A cookie or
/// a device token there is not refused and decides nothing: the signature does.
fn refuse_page_message(app: &Arc<App>, request: &Request) -> Option<Failure> {
    let message = route_of(app, request).is_some_and(|r| r.from == auth::From::SignInMessage);
    let from_a_page = request.headers().contains_key(header::ORIGIN);
    (message && from_a_page).then(|| {
        Failure(
            StatusCode::FORBIDDEN,
            Message::coded(
                code::NOT_FROM_PAGE,
                "no page sends this server a message of the sign-in service",
            ),
        )
    })
}

/// Why a change to a route for this computer ([`auth::From::ThisComputer`]) is refused, if it
/// is: it is not from the computer the server runs on ([`auth::on_this_computer`]). A token is
/// checked first and is then answered as its account's session would be.
fn refuse_elsewhere(app: &Arc<App>, request: &Request) -> Option<Failure> {
    let here_only = route_of(app, request).is_some_and(|r| r.from == auth::From::ThisComputer);
    let peer = request.extensions().get::<ConnectInfo<Peer>>().map(|c| c.0.addr.ip());
    let here = peer.is_some_and(|peer| auth::on_this_computer(peer, request.headers()));
    (here_only && !here).then(|| Failure(StatusCode::FORBIDDEN, "only the computer fotela runs on can do this".into()))
}

/// Every route, what it needs, and what answers it. The router is built from
/// this list and nothing else, so no route can be served without an entry.
fn table() -> Vec<(Route, MethodRouter<Arc<App>>)> {
    use Needs::{Administrator, CollectLink, CollectUpload, Nothing, Owner, Reader, Session, Shown, Writer};
    use Where::{Album, Asset, Slug, Upload};
    let entry = |method, path, needs, handler| {
        (
            Route {
                method,
                path,
                needs,
                from: auth::From::Page,
                body: if method == "GET" { BodyKind::Empty } else { BodyKind::Json },
                fixed_by: None,
                goes_on: false,
            },
            handler,
        )
    };
    // A route a program without a browser may call: a change is allowed without an `Origin`.
    let for_devices = |method, path, needs, handler| {
        let mut route = entry(method, path, needs, handler);
        route.0.from = auth::From::PageOrDevice;
        route
    };
    // A route only this computer may call.
    let here_only = |method, path, needs, handler| {
        let mut route = entry(method, path, needs, handler);
        route.0.from = auth::From::ThisComputer;
        route
    };
    // A route that changes what whoever runs the server can fix (`[fixed]` in `config.toml`).
    let fixed_by = |setting, mut route: (Route, MethodRouter<Arc<App>>)| {
        route.0.fixed_by = Some(setting);
        route
    };
    // A route that goes on while the server is look only (`[operator]` in `config.toml`): it changes
    // nothing in a library. A new route that is not marked is refused then.
    let goes_on = |mut route: (Route, MethodRouter<Arc<App>>)| {
        route.0.goes_on = true;
        route
    };
    let mut table: Vec<_> = PAGE_PATHS
        .into_iter()
        .map(|path| entry("GET", path, Nothing, get(document)))
        .collect();
    table.extend([
        entry("GET", "/assets/{file}", Nothing, get(page_asset)),
        // Browsers and other programs ask for one unprompted.
        entry("GET", "/favicon.ico", Nothing, get(favicon)),
        entry("GET", "/api/time-zones", Session, get(time_zones)),
        entry("GET", "/api/watch", Administrator, get(crate::watched::status)),
        entry("GET", "/t/{asset_id}/{edge}", Shown(Asset), get(thumbnail)),
        entry("GET", "/t/{asset_id}/face", Reader(Asset), get(crate::faces::crop)),
        entry("GET", "/o/{asset_id}", Shown(Asset), get(original)),
        entry("GET", "/api/v1/assets/{asset_id}/jpeg", Shown(Asset), get(jpeg_copy)),
        entry("GET", "/api/libraries/{slug}/time-zone", Reader(Slug), get(flagged_months)),
        entry(
            "POST",
            "/api/libraries/{slug}/time-zone",
            Writer(Slug),
            post(convert_time_zone),
        ),
        entry("GET", "/api/backup", Administrator, get(crate::backup::status)),
        goes_on(entry(
            "POST",
            "/api/backup/start",
            Administrator,
            post(crate::backup::start_route),
        )),
        fixed_by(
            Fixable::Backup,
            entry("POST", "/api/backup/folder", Administrator, post(crate::backup::folder_route)),
        ),
        entry("GET", "/api/backup/backups", Administrator, get(crate::restore::backups)),
        fixed_by(
            Fixable::Folders,
            goes_on(entry("POST", "/api/backup/copy", Administrator, post(crate::restore::copy))),
        ),
        entry("GET", "/api/backup/look", Administrator, get(crate::restore::found)),
        goes_on(entry("POST", "/api/backup/look", Administrator, post(crate::restore::look))),
        entry("POST", "/api/backup/put-back", Administrator, post(crate::restore::put_back)),
        entry("GET", "/api/admin/server", Administrator, get(crate::console::server)),
        entry("GET", "/api/admin/jobs", Administrator, get(crate::console::jobs)),
        entry("GET", "/api/admin/migrate", Administrator, get(crate::moving::status)),
        fixed_by(
            Fixable::Folders,
            entry("POST", "/api/admin/migrate", Administrator, post(crate::moving::start)),
        ),
        entry("POST", "/api/admin/migrate/stop", Administrator, post(crate::moving::stop)),
        fixed_by(
            Fixable::Folders,
            entry("POST", "/api/admin/watch", Administrator, post(crate::watched::add)),
        ),
        fixed_by(
            Fixable::Folders,
            entry("POST", "/api/admin/watch/change", Administrator, post(crate::watched::change)),
        ),
        fixed_by(
            Fixable::Folders,
            entry("POST", "/api/admin/watch/remove", Administrator, post(crate::watched::remove)),
        ),
        fixed_by(
            Fixable::Libraries,
            entry("POST", "/api/admin/libraries", Administrator, post(crate::libraries::create)),
        ),
        entry(
            "POST",
            "/api/admin/libraries/{slug}/scan",
            Administrator,
            post(crate::libraries::scan),
        ),
        entry(
            "POST",
            "/api/admin/libraries/{slug}/faces",
            Administrator,
            post(crate::faces::set),
        ),
        fixed_by(
            Fixable::Folders,
            entry("GET", "/api/admin/folders", Administrator, get(crate::folders::list)),
        ),
        fixed_by(
            Fixable::Folders,
            here_only(
                "POST",
                "/api/admin/folder-dialog",
                Administrator,
                post(crate::folder_dialog::choose),
            ),
        ),
        goes_on(entry(
            "POST",
            "/api/admin/verify",
            Administrator,
            post(crate::maintenance::verify),
        )),
        entry("GET", "/api/admin/search/model", Administrator, get(crate::search::model)),
        fixed_by(
            Fixable::Search,
            entry("POST", "/api/admin/search/model", Administrator, post(crate::search::choose)),
        ),
        fixed_by(
            Fixable::Search,
            entry(
                "POST",
                "/api/admin/search/packs/remove",
                Administrator,
                post(crate::search::remove_pack),
            ),
        ),
        fixed_by(
            Fixable::Search,
            entry(
                "POST",
                "/api/admin/search/download/cancel",
                Administrator,
                post(crate::search::cancel_download),
            ),
        ),
        fixed_by(
            Fixable::Search,
            entry("POST", "/api/admin/search/helper", Administrator, post(crate::search::pair)),
        ),
        entry(
            "POST",
            "/api/admin/search/indexing",
            Administrator,
            post(crate::search::indexing),
        ),
        entry("GET", "/api/admin/faces", Administrator, get(crate::face_models::state)),
        fixed_by(
            Fixable::Faces,
            entry(
                "POST",
                "/api/admin/faces/model",
                Administrator,
                post(crate::face_models::choose),
            ),
        ),
        fixed_by(
            Fixable::Faces,
            entry(
                "POST",
                "/api/admin/faces/download/cancel",
                Administrator,
                post(crate::face_models::cancel),
            ),
        ),
        fixed_by(
            Fixable::Faces,
            entry(
                "POST",
                "/api/admin/faces/models/remove",
                Administrator,
                post(crate::face_models::delete),
            ),
        ),
        entry(
            "GET",
            "/api/admin/similar",
            Administrator,
            get(crate::similar::settings::show),
        ),
        entry(
            "POST",
            "/api/admin/similar",
            Administrator,
            post(crate::similar::settings::change),
        ),
        entry("GET", "/api/admin/places", Administrator, get(crate::places::state)),
        fixed_by(
            Fixable::Places,
            entry("POST", "/api/admin/places/on", Administrator, post(crate::places::on)),
        ),
        fixed_by(
            Fixable::Places,
            entry("POST", "/api/admin/places/cancel", Administrator, post(crate::places::cancel)),
        ),
        fixed_by(
            Fixable::Places,
            entry("POST", "/api/admin/places/off", Administrator, post(crate::places::off)),
        ),
        fixed_by(
            Fixable::Places,
            entry(
                "POST",
                "/api/admin/places/landmarks/on",
                Administrator,
                post(crate::places::landmarks_on),
            ),
        ),
        fixed_by(
            Fixable::Places,
            entry(
                "POST",
                "/api/admin/places/landmarks/cancel",
                Administrator,
                post(crate::places::landmarks_cancel),
            ),
        ),
        fixed_by(
            Fixable::Places,
            entry(
                "POST",
                "/api/admin/places/landmarks/off",
                Administrator,
                post(crate::places::landmarks_off),
            ),
        ),
        fixed_by(
            Fixable::Listen,
            entry("POST", "/api/admin/listen", Administrator, post(crate::listening::change)),
        ),
        fixed_by(
            Fixable::Listen,
            entry(
                "POST",
                "/api/admin/listen/confirm",
                Administrator,
                post(crate::listening::keep),
            ),
        ),
        entry("GET", "/api/admin/trash", Administrator, get(crate::maintenance::trash_plan)),
        entry(
            "POST",
            "/api/admin/trash/empty",
            Administrator,
            post(crate::maintenance::trash_empty),
        ),
        entry("POST", "/api/setup", Nothing, post(login::setup)),
        goes_on(entry(
            "POST",
            "/api/v1/account/password",
            Session,
            post(login::change_password),
        )),
        entry("POST", "/api/v1/account/name", Session, post(admin::own_name)),
        entry("GET", "/api/v1/accounts", Administrator, get(admin::list)),
        entry("POST", "/api/v1/accounts", Administrator, post(admin::create)),
        goes_on(entry(
            "POST",
            "/api/v1/accounts/{account_id}",
            Administrator,
            post(admin::change),
        )),
        entry(
            "POST",
            "/api/v1/accounts/{account_id}/remove",
            Administrator,
            post(admin::remove),
        ),
        goes_on(entry(
            "POST",
            "/api/v1/accounts/{account_id}/reset",
            Administrator,
            post(invitations::reset_create),
        )),
        entry(
            "GET",
            "/api/v1/accounts/{account_id}/devices",
            Administrator,
            get(devices::list_of),
        ),
        goes_on(entry(
            "POST",
            "/api/v1/accounts/{account_id}/devices/{device_id}/remove",
            Administrator,
            post(devices::revoke_of),
        )),
        entry("GET", "/api/v1/invitations", Administrator, get(invitations::list)),
        entry("POST", "/api/v1/invitations", Administrator, post(invitations::create)),
        entry("GET", "/api/v1/invitations/{link_id}", Administrator, get(invitations::read)),
        entry(
            "POST",
            "/api/v1/invitations/{link_id}/remove",
            Administrator,
            post(invitations::withdraw),
        ),
        // The holder of a link has no session: the token in the body is the credential.
        goes_on(entry("POST", "/api/join/look", Nothing, post(invitations::join_look))),
        entry("POST", "/api/join", Nothing, post(invitations::join)),
        goes_on(entry("POST", "/api/reset/look", Nothing, post(invitations::reset_look))),
        goes_on(entry("POST", "/api/reset", Nothing, post(invitations::reset))),
        // Outside sign-in (`[sign_in]` in `config.toml`): there when a service is set.
        entry("GET", "/sign-in/start", Nothing, get(crate::outside::start)),
        {
            let handler = post(crate::outside::back).layer(DefaultBodyLimit::max(crate::outside::FORM_MAX));
            let mut route = goes_on(entry("POST", "/sign-in/back", Nothing, handler));
            route.0.from = auth::From::SignInService;
            route.0.body = BodyKind::Form;
            route
        },
        {
            let handler = post(crate::outside::ended).layer(DefaultBodyLimit::max(crate::outside::FORM_MAX));
            let mut route = goes_on(entry("POST", "/sign-in/ended", Nothing, handler));
            route.0.from = auth::From::SignInMessage;
            route.0.body = BodyKind::Form;
            route
        },
        goes_on(entry("POST", "/api/v1/sign-in", Nothing, post(sign_in::start))),
        goes_on(entry("POST", "/api/v1/sign-in/wait", Nothing, post(sign_in::wait))),
        goes_on(entry("POST", "/api/v1/sign-in/cancel", Nothing, post(sign_in::cancel))),
        goes_on(entry("POST", "/api/v1/sign-in/look", Session, post(sign_in::look))),
        goes_on(entry("POST", "/api/v1/sign-in/approve", Session, post(sign_in::approve))),
        entry("GET", "/api/v1", Nothing, get(supported)),
        entry("GET", "/api/v1/session", Nothing, get(interface::session)),
        entry("GET", "/api/v1/server", Administrator, get(crate::resources::server)),
        goes_on(entry("POST", "/api/v1/session", Nothing, post(login::log_in))),
        goes_on(entry("DELETE", "/api/v1/session", Session, delete(login::log_out))),
        goes_on(for_devices("POST", "/api/v1/devices", Nothing, post(devices::issue))),
        entry("GET", "/api/v1/devices", Session, get(interface::devices)),
        goes_on(entry("POST", "/api/v1/devices/code", Session, post(device_code::make))),
        goes_on(entry(
            "POST",
            "/api/v1/devices/code/cancel",
            Session,
            post(device_code::cancel),
        )),
        goes_on(entry(
            "DELETE",
            "/api/v1/devices/{device_id}",
            Session,
            delete(devices::revoke),
        )),
        entry("GET", "/api/v1/libraries", Session, get(interface::libraries)),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/timeline",
            Reader(Slug),
            get(interface::timeline),
        ),
        entry("GET", "/api/v1/libraries/{slug}/months", Reader(Slug), get(interface::months)),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/months/{month}",
            Reader(Slug),
            get(interface::month),
        ),
        entry("GET", "/api/v1/libraries/{slug}/trash", Reader(Slug), get(interface::trash)),
        entry("POST", "/api/v1/libraries/{slug}/ops", Writer(Slug), post(submit_op)),
        entry("POST", "/api/v1/libraries/{slug}/batch", Writer(Slug), post(submit_batch)),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/assets",
            Reader(Slug),
            get(interface::collection),
        ),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/assets/ids",
            Reader(Slug),
            get(interface::collection_ids),
        ),
        entry("GET", "/api/v1/libraries/{slug}/albums", Reader(Slug), get(interface::albums)),
        entry("GET", "/api/v1/libraries/{slug}/tags", Reader(Slug), get(interface::tags)),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/faces",
            Reader(Slug),
            get(crate::faces::faces),
        ),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/faces/queue",
            Reader(Slug),
            get(crate::faces::queue),
        ),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/people",
            Reader(Slug),
            get(crate::faces::people),
        ),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/search",
            Reader(Slug),
            get(crate::search::search),
        ),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/search/state",
            Reader(Slug),
            get(crate::search::state),
        ),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/similar",
            Writer(Slug),
            get(crate::similar::list::list),
        ),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/similar/state",
            Writer(Slug),
            get(crate::similar::state::state),
        ),
        entry(
            "POST",
            "/api/v1/libraries/{slug}/similar/keep",
            Writer(Slug),
            post(crate::similar::keep::keep),
        ),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/similar/kept",
            Writer(Slug),
            get(crate::similar::kept::kept),
        ),
        entry(
            "POST",
            "/api/v1/libraries/{slug}/similar/kept/clear",
            Writer(Slug),
            post(crate::similar::kept::clear),
        ),
        entry("GET", "/api/v1/assets/{asset_id}", Shown(Asset), get(interface::asset)),
        entry("GET", "/api/v1/shared", Session, get(interface::shared)),
        goes_on(entry("POST", "/api/v1/shared/seen", Session, post(sharing::seen))),
        entry("GET", "/api/v1/groups", Session, get(sharing::groups)),
        entry("POST", "/api/admin/groups", Administrator, post(sharing::group_create)),
        entry(
            "POST",
            "/api/admin/groups/{group_id}",
            Administrator,
            post(sharing::group_change),
        ),
        entry(
            "POST",
            "/api/admin/groups/{group_id}/remove",
            Administrator,
            post(sharing::group_remove),
        ),
        entry("GET", "/api/v1/libraries/{slug}/access", Owner(Slug), get(sharing::access)),
        entry("POST", "/api/v1/libraries/{slug}/access", Owner(Slug), post(sharing::share)),
        entry(
            "POST",
            "/api/v1/libraries/{slug}/leave",
            Reader(Slug),
            post(sharing::leave_library),
        ),
        entry(
            "POST",
            "/api/v1/albums/{album_id}/leave",
            Shown(Album),
            post(sharing::leave_album),
        ),
        entry(
            "POST",
            "/api/v1/albums/{album_id}/collect",
            Writer(Album),
            post(crate::collect::make),
        ),
        entry(
            "GET",
            "/api/v1/albums/{album_id}/collect",
            Writer(Album),
            get(crate::collect::read),
        ),
        entry(
            "POST",
            "/api/v1/albums/{album_id}/collect/{link_id}",
            Writer(Album),
            post(crate::collect::change),
        ),
        entry(
            "POST",
            "/api/v1/albums/{album_id}/collect/{link_id}/remove",
            Writer(Album),
            post(crate::collect::remove),
        ),
        entry(
            "GET",
            "/api/v1/albums/{album_id}/waiting",
            Writer(Album),
            get(crate::collect::waiting),
        ),
        entry(
            "POST",
            "/api/v1/albums/{album_id}/waiting/let-in",
            Writer(Album),
            post(crate::collect::let_in),
        ),
        entry(
            "POST",
            "/api/v1/albums/{album_id}/waiting/leave-out",
            Writer(Album),
            post(crate::collect::leave_out),
        ),
        entry("GET", "/api/v1/family", Session, get(family::read)),
        entry("POST", "/api/v1/family/members", Session, post(family::member_create)),
        entry(
            "POST",
            "/api/v1/family/members/{member_id}",
            Session,
            post(family::member_change),
        ),
        entry(
            "POST",
            "/api/v1/family/members/{member_id}/remove",
            Session,
            post(family::member_remove),
        ),
        entry("POST", "/api/v1/family/relations", Session, post(family::relation)),
        entry("POST", "/api/v1/family/me", Session, post(family::own)),
        entry(
            "GET",
            "/api/v1/members/{member_id}/picture",
            Session,
            get(crate::faces::picture),
        ),
        entry("GET", "/api/v1/people", Session, get(interface::people)),
        entry("GET", "/api/v1/albums/{album_id}", Shown(Album), get(interface::album)),
        entry(
            "GET",
            "/api/v1/albums/{album_id}/assets",
            Shown(Album),
            get(interface::album_assets),
        ),
        entry(
            "GET",
            "/api/v1/albums/{album_id}/archive",
            Shown(Album),
            get(crate::archive::album),
        ),
        entry(
            "GET",
            "/api/v1/libraries/{slug}/changes",
            Reader(Slug),
            get(interface::changes),
        ),
        {
            let mut route = goes_on(for_devices(
                "OPTIONS",
                "/api/v1/libraries/{slug}/uploads",
                Nothing,
                options(upload::preflight),
            ));
            route.0.body = BodyKind::Empty;
            route
        },
        {
            let mut route = entry("POST", "/api/v1/libraries/{slug}/uploads", Writer(Slug), post(upload::create));
            route.0.body = BodyKind::File;
            route
        },
        goes_on(entry("POST", "/api/v1/libraries/{slug}/has", Writer(Slug), post(upload::has))),
        {
            let mut route = entry("GET", "/api/v1/uploads/{id}", Writer(Upload), get(upload::offset));
            route.0.body = BodyKind::Empty;
            route
        },
        {
            let mut route = entry("PATCH", "/api/v1/uploads/{id}", Writer(Upload), patch(upload::append));
            route.0.body = BodyKind::File;
            route
        },
        {
            let mut route = entry("DELETE", "/api/v1/uploads/{id}", Writer(Upload), delete(upload::cancel));
            route.0.body = BodyKind::Empty;
            route
        },
        // A guest of a collect link: no session, no token; the cookie that `POST /c/guest` sets.
        entry("GET", "/c", Nothing, get(guest_document)),
        entry("GET", "/c/assets/{file}", Nothing, get(guest_asset)),
        goes_on(entry("POST", "/c/guest", Nothing, post(crate::guest::enter))),
        {
            let mut route = goes_on(entry("OPTIONS", "/c/uploads", CollectLink, options(upload::preflight)));
            route.0.body = BodyKind::Empty;
            route
        },
        {
            let mut route = entry("POST", "/c/uploads", CollectLink, post(upload::create_as_guest));
            route.0.body = BodyKind::File;
            route
        },
        {
            let mut route = entry("GET", "/c/uploads/{id}", CollectUpload, get(upload::offset));
            route.0.body = BodyKind::Empty;
            route
        },
        {
            let mut route = entry("PATCH", "/c/uploads/{id}", CollectUpload, patch(upload::append));
            route.0.body = BodyKind::File;
            route
        },
        {
            let mut route = entry("DELETE", "/c/uploads/{id}", CollectUpload, delete(upload::cancel));
            route.0.body = BodyKind::Empty;
            route
        },
        entry("GET", "/c/mine", CollectLink, get(crate::guest::mine)),
        entry("GET", "/c/album", CollectLink, get(crate::guest::album)),
        entry("GET", "/c/t/{asset_id}/{edge}", CollectLink, get(crate::guest::thumbnail)),
    ]);
    table
}

/// Every route the server has and what it needs.
pub fn routes() -> Vec<Route> {
    table().into_iter().map(|(route, _)| route).collect()
}

/// One listener being served. Stopped, or dropped, it takes no more
/// connections and closes those it accepted once the exchange each is in has
/// ended (axum's graceful shutdown): a connection kept alive would otherwise
/// go on being served there for as long as the client keeps it.
pub(crate) struct Serving {
    stop: tokio::sync::oneshot::Sender<()>,
}

impl Serving {
    /// Serve `listener`; to be called within the server's runtime.
    pub(crate) fn start(app: &Arc<App>, listener: tokio::net::TcpListener) -> Serving {
        Serving::start_at(app, listener, Door::Main)
    }

    /// Serve `listener` as the address of `door`.
    fn start_at(app: &Arc<App>, listener: tokio::net::TcpListener, door: Door) -> Serving {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        // Handlers that throttle by address read it from the connection, and
        // the upload handler sends its interim response through it.
        let served = router(app.clone(), door).into_make_service_with_connect_info::<Peer>();
        tokio::spawn(async move {
            let stopped = async {
                let _ = stopped.await;
            };
            let _ = axum::serve(InterimListener::new(listener), served)
                .with_graceful_shutdown(stopped)
                .await;
        });
        Serving { stop }
    }

    pub(crate) fn stop(self) {
        let _ = self.stop.send(());
    }
}

/// A request for a route this address does not have at present is answered as one no route has.
async fn hide(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    match app.hidden(&request) {
        true => no_route().await.into_response(),
        false => next.run(request).await,
    }
}

/// Serve the share address: the guest routes alone, until the listener is stopped.
pub(crate) fn serve_share(app: &Arc<App>, listener: tokio::net::TcpListener) -> Serving {
    Serving::start_at(app, listener, Door::Share)
}

/// The path of a guest route: the guests' door has these and no other. Every entry of the table
/// that needs a collect link or a guest's upload is under it, and nothing else is.
pub(crate) fn guest_path(path: &str) -> bool {
    path == "/c" || path.starts_with("/c/")
}

/// The router of `door`: the share address has the guest routes alone; the server's own address
/// has every route, those for guests answered only while there is no share address
/// ([`App::hidden`]), as it can come and go while the server runs.
fn router(app: Arc<App>, door: Door) -> Router {
    table()
        .into_iter()
        .filter(|(route, _)| door == Door::Main || guest_path(route.path))
        // Two entries for one path with different methods become one route.
        .fold(Router::new(), |router, (route, handler)| router.route(route.path, handler))
        // Before the guard, so that it sees these too; they answer as every other error does.
        .fallback(no_route)
        .method_not_allowed_fallback(no_method)
        // Inside the guard: what is hidden is judged as a path no route has, after the `Host` check.
        .layer(middleware::from_fn_with_state(app.clone(), hide))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        // Outside the guard, so that the guard and every handler know which address this is.
        .layer(Extension(door))
        .with_state(app)
}

/// How to serve.
pub struct Options {
    /// Where to listen, and who may reach the server: checked.
    pub listening: Listening,
    /// Where each part of it came from.
    pub from: Sources,
    /// The share address (`--share-listen`), checked, when there is one: the guest routes are
    /// served there alone and nowhere else.
    pub share: Option<(Listening, Sources)>,
    /// A request without a session is the administrator.
    pub no_login: bool,
    /// The account document as read at start.
    pub accounts: AccountsDoc,
    /// The invitations and reset links (`links.json`) as read at start.
    pub links: LinksDoc,
    /// The family (`family.json`) as read at start.
    pub family: FamilyDoc,
    /// Empty what has been in the trash long enough, every day.
    /// What restic is, for a person; `None` when this build came without one.
    pub backup_tool: Option<String>,
    /// Where restic is looked for, when not beside the executable.
    pub backup_tool_dir: Option<std::path::PathBuf>,
    pub empty_trash: bool,
}

/// Where the server is, said once it is listening.
pub struct Announcement {
    /// `http://127.0.0.1:<port>` when the address is loopback or unspecified (0.0.0.0, ::), else `http://<listen>`.
    pub url: String,
    /// The address actually bound, with its real port.
    pub listen: String,
    /// The named origins' texts.
    pub origins: Vec<String>,
    /// The share address actually bound and the origins it is reached by, when there is one.
    pub share: Option<(String, Vec<String>)>,
    /// The names of what `config.toml` fixes for administrators.
    pub fixed: Vec<&'static str>,
    /// The socket on which it answers whoever runs it, when `config.toml` names one.
    pub operator: Option<String>,
}

/// Serve `instance` (opened with `Instance::open`) on `options.listen` until
/// the process is stopped. `ready` is told where the server is once it is
/// listening.
pub fn serve(instance: Instance, options: Options, ready: impl FnOnce(&Announcement)) -> std::io::Result<()> {
    let Options {
        listening,
        from,
        share,
        no_login,
        accounts,
        links,
        family,
        empty_trash,
        backup_tool,
        backup_tool_dir,
    } = options;
    let libraries = Libraries::new(instance.libraries().to_vec());
    let session_idle_ms = instance.tuning().session_idle_ms;
    let listen_keep_ms = instance.tuning().listen_keep_ms;
    let sweep_every_ms = instance.tuning().upload_sweep_every_ms;
    let trash_timing = (
        instance.tuning().trash_empty_first_ms,
        instance.tuning().trash_empty_every_ms,
        instance.tuning().trash_retention_s,
    );
    let login = Login::new(instance.tuning()).map_err(std::io::Error::other)?;
    let sign_ins = crate::sign_in::SignIns::new(instance.tuning().sign_in_life_ms);
    let sign_in_wait_ms = instance.tuning().sign_in_wait_ms;
    let device_codes = device_code::DeviceCodes::new(instance.tuning().sign_in_life_ms);
    let outside = match instance.sign_in_settings().map_err(std::io::Error::other)? {
        Some(settings) => {
            let service = crate::outside::service::Service::new(settings);
            let service = service.map_err(|why| std::io::Error::other(format!("config.toml: [sign_in] {why}")))?;
            Some(crate::outside::Outside::new(service, instance.tuning()))
        }
        None => {
            if accounts.accounts.iter().any(fotela_protocol::Account::is_outside) {
                eprintln!(
                    "warning: an account is tied to an id at a sign-in service, and config.toml names none ([sign_in]): nobody can sign in to it. Stop the server and give it a password with `fotela account password <login>`"
                );
            }
            None
        }
    };
    let receiving = upload::Receiving::new(instance.tuning());
    let share_throttle = crate::throttle::Throttle::new(crate::throttle::Limits::from(instance.tuning()));
    let viewer = Viewer::beside(&instance).map_err(std::io::Error::other)?;
    let uploads = instance.upload_desk();
    let lease = instance.lease();
    let (data_dir, mode, lock) = (
        instance.data_dir().display().to_string(),
        instance.mode(),
        instance.lock_mode(),
    );
    let recovery = instance.recovery_notes().to_vec();
    let resources = crate::resources::Resources::new(instance.data_dir().to_path_buf());
    let jobs = Arc::new(crate::console::Jobs::default());
    let (backup, backup_target) =
        crate::backup::BackupDesk::new(&instance, libraries.clone(), jobs.clone(), backup_tool, backup_tool_dir);
    if let Some(target) = backup_target {
        crate::backup::look(backup.clone(), target);
    }
    // Before the instance goes to the writer: the sessions kept across a restart.
    let sessions = {
        let (read, replace) = (instance.sessions_file(), instance.sessions_file());
        let kept = crate::session::Kept::new(
            move || read.read().map_err(|e| e.to_string()),
            move |bytes| replace.replace(bytes).map_err(|e| e.to_string()),
        );
        Arc::new(crate::session::Sessions::load(
            session_idle_ms,
            kept,
            &accounts,
            crate::auth::now_ms(),
        ))
    };
    let moves = {
        let (read, replace) = (instance.moving_file(), instance.moving_file());
        Arc::new(crate::moving::Moves::load(crate::session::Kept::new(
            move || read.read().map_err(|e| e.to_string()),
            move |bytes| replace.replace(bytes).map_err(|e| e.to_string()),
        )))
    };
    let search_folder = instance.search_folder();
    let (places_folder, landmarks_folder) = (instance.places_folder(), instance.landmarks_folder());
    let face_models_folder = instance.face_models_folder();
    let search_helper = instance.search_helper_settings().map_err(std::io::Error::other)?;
    let workers = crate::workers::Workers::new(instance.worker_settings().map_err(std::io::Error::other)?, instance.tuning());
    let fixed = instance.fixed_settings().map_err(std::io::Error::other)?;
    let operator = instance.operator_settings().map_err(std::io::Error::other)?;
    if let Some(operator) = &operator {
        let rules = instance.copy_folder_rules().map_err(std::io::Error::other)?;
        let clear = rules.check_socket(&operator.socket);
        clear.map_err(|why| std::io::Error::other(format!("the operator's socket: {why}")))?;
    }
    instance.set_look_only(operator.as_ref().is_some_and(|o| o.look_only));
    let look_only = instance.look_only().clone();
    if look_only.is_on() {
        eprintln!("operator: the server is look only");
    }
    let writer = Writer::start(instance);
    if lease.is_some() {
        // A signal stops the writer, which releases the lease after its last write.
        let (w, desk, kept) = (writer.clone(), backup.clone(), sessions.clone());
        crate::signals::on_stop(move || {
            kept.flush();
            // Restic stops reading before the lease is released.
            desk.halt(Duration::from_secs(3));
            w.shutdown()
        });
    }
    let swept = writer
        .run(|inst| inst.sweep_uploads(upload::now_ms(), true))
        .map_err(std::io::Error::other)?;
    upload::say_sweep(&swept);
    let watch = fotela_core::watch::run::WatchHandle::start(writer.clone()).map_err(std::io::Error::other)?;
    let app_later = Arc::<std::sync::OnceLock<std::sync::Weak<App>>>::default();
    let asked = app_later.clone();
    let is_used_up = move |lib: &LibraryId, of: &ContentHash| {
        let app = asked.get().and_then(std::sync::Weak::upgrade);
        app.is_some_and(|app| crate::wanted::is_used_up(&app, lib, of))
    };
    let mover = fotela_core::mover::MoverHandle::start(&writer, Box::new(is_used_up)).map_err(std::io::Error::other)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_io()
        .enable_time()
        .build()?;
    let kept = sessions.clone();
    let served = runtime.block_on(async move {
        // Before anything is served: another program on the path keeps the server from starting.
        #[cfg(unix)]
        let channel = match &operator {
            Some(operator) => Some(
                crate::operator::open(&operator.socket)
                    .map_err(|e| std::io::Error::other(format!("the operator's socket {}: {e}", operator.socket.display())))?,
            ),
            None => None,
        };
        let listener = tokio::net::TcpListener::bind(listening.listen).await?;
        let bound = listener.local_addr()?;
        let reach = ReachCell::new(Reach::new(listening, bound, from));
        let share_bound = match share {
            Some((setting, from)) => {
                let listener = tokio::net::TcpListener::bind(setting.listen).await?;
                let at = listener.local_addr()?;
                Some((listener, Reach::new(setting, at, from)))
            }
            None => None,
        };
        let announcement = Announcement {
            url: crate::listening::local_url(bound),
            listen: bound.to_string(),
            origins: reach.now().setting.origin_texts(),
            fixed: fixed.names(),
            operator: operator.map(|o| o.socket.display().to_string()),
            share: share_bound
                .as_ref()
                .map(|(_, r)| (r.setting.listen.to_string(), r.setting.origin_texts())),
        };
        let (share_listener, share) = match share_bound {
            Some((listener, reach)) => (Some(listener), Some(Arc::new(reach))),
            None => (None, None),
        };
        let started = crate::console::Started {
            data_dir,
            mode,
            lock,
            empty_trash,
            recovery,
        };
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let app = Arc::new(App {
            viewer,
            writer,
            watch,
            wanted: Default::default(),
            mover,
            decoders: Semaphore::new(cores.min(8)),
            reach: reach.clone(),
            listeners: Listeners::new(Duration::from_millis(listen_keep_ms)),
            auth: Auth::with_sessions(accounts, libraries.clone(), no_login, sessions.clone()),
            login,
            sign_ins,
            device_codes,
            outside,
            sign_in_wait_ms,
            uploads: RwLock::new(uploads),
            fixed,
            look_only,
            libraries,
            backup,
            jobs,
            moves,
            started,
            receiving,
            share: RwLock::new(share),
            share_throttle,
            routes: routes(),
            feed_view: fotela_core::feed_view(),
            trash_retention_s: trash_timing.2,
            requests: crate::quiet::Requests::new(),
            faces: crate::faces::FaceDesk::new(face_models_folder.for_helper()),
            face_models: crate::face_models::ModelsDesk::new(face_models_folder),
            search: crate::search::SearchDesk::new(search_folder, search_helper).beside_workers(workers.are_set_up()),
            places: crate::places::PlacesDesk::new(fotela_core::Looked::Places, places_folder),
            landmarks: crate::places::PlacesDesk::new(fotela_core::Looked::Landmarks, landmarks_folder),
            similar: Default::default(),
            workers,
            folder_dialog: Default::default(),
            resources,
            links: RwLock::new(Arc::new(links)),
            family: RwLock::new(Arc::new(family)),
        });
        let _ = app_later.set(Arc::downgrade(&app));
        // Before anything is served: no answer says place names are off while they are on.
        app.places.open(&app.viewer);
        app.landmarks.open(&app.viewer);
        upload::sweep_every(app.writer.clone(), sweep_every_ms);
        invitations::tidy_every(app.clone(), sweep_every_ms);
        crate::resources::sample_every(app.clone());
        if empty_trash {
            crate::maintenance::empty_trash_every(app.clone(), trash_timing.0, trash_timing.1);
        }
        if lease.is_some() || app.mover.is_some() {
            let watched = app.clone();
            let ended = move || {
                let taken = watched.mover.as_ref().and_then(|mover| mover.taken_over());
                let lost = lease.as_ref().and_then(|lease| lease.lost());
                lost.or_else(|| taken.map(|why| format!("{why}, which took it over; this server stops")))
            };
            watch_what_ends(ended, app.writer.clone(), app.backup.clone());
        }
        app.listeners.begin(Serving::start(&app, listener)).await;
        if let Some(listener) = share_listener {
            app.listeners.begin_share(serve_share(&app, listener)).await;
        }
        #[cfg(unix)]
        if let Some(channel) = channel {
            crate::operator::serve(app.clone(), channel);
        }
        ready(&announcement);
        // After the server answers: the helper's check takes about a second.
        crate::faces::start(app.clone());
        crate::search::start(app.clone());
        crate::places::start(&app);
        crate::similar::start(app.clone());
        crate::workers::start(&app);
        crate::moving::go_on(app.clone());
        // Served until the process is stopped, on whichever listener it has then.
        std::future::pending::<std::io::Result<()>>().await
    });
    kept.flush();
    served
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use fotela_core::Env;
    use fotela_media::testkit::{JpegSpec, photo_jpeg};
    use fotela_protocol::{Account, AccountId, Device, DeviceId, Grant, Level, Role, Timestamp};
    use std::collections::{BTreeMap, BTreeSet};
    use std::io::Write as _;
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    use std::path::{Path as FsPath, PathBuf};

    /// The routes the app contract promises: `/api/v1`, and the pictures and originals.
    fn promised(path: &str) -> bool {
        path.starts_with("/api/v1") || path.starts_with("/t/") || path.starts_with("/o/")
    }

    /// Every `METHOD /path` written in backticks in the app contract, the path cut at `?` or `[`.
    /// `HEAD` is answered by a `GET` route, so it is read as `GET`.
    fn routes_in_the_contract() -> BTreeSet<(String, String)> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/reference/app-contract.md");
        let text = std::fs::read_to_string(path).unwrap();
        let methods = ["GET", "HEAD", "POST", "PATCH", "DELETE", "OPTIONS", "PUT"];
        let mut found = BTreeSet::new();
        for (n, piece) in text.split('`').enumerate() {
            if n % 2 == 0 {
                continue;
            }
            let Some((method, rest)) = piece.split_once(' ') else {
                continue;
            };
            if !methods.contains(&method) || !rest.starts_with('/') {
                continue;
            }
            let path = rest.split(['?', '[']).next().unwrap();
            let method = if method == "HEAD" { "GET" } else { method };
            found.insert((method.to_owned(), path.to_owned()));
        }
        found
    }

    #[test]
    fn a_file_being_received_does_not_hold_faces_back_and_a_change_being_read_does() {
        let lib = Library::new(vec![member(2, &[("family", Level::Writer)])]);
        let token = lib.session(2);
        // The head and half of the body sent: the server is reading the rest.
        let begin = |path: &str, kind: &str, body: &[u8]| {
            let mut tcp = TcpStream::connect(&lib.addr).unwrap();
            let head = format!(
                "POST {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nCookie: {}={token}\r\n\
                 Origin: http://{addr}\r\nX-Fotela-Request: 1\r\nContent-Type: {kind}\r\nFotela-Name: received.jpg\r\n\
                 Content-Length: {}\r\n\r\n",
                lib.cookie,
                body.len(),
                addr = lib.addr
            );
            tcp.write_all(head.as_bytes()).unwrap();
            tcp.write_all(&body[..body.len() / 2]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(200));
            tcp
        };
        // The rest sent; the final answer's status.
        let finish = |mut tcp: TcpStream, body: &[u8]| -> u16 {
            tcp.write_all(&body[body.len() / 2..]).unwrap();
            let mut answer = Vec::new();
            std::io::Read::read_to_end(&mut tcp, &mut answer).unwrap();
            let answer = String::from_utf8_lossy(&answer);
            let statuses = answer.split("HTTP/1.1 ").skip(1).filter_map(|a| a.get(..3)?.parse().ok());
            statuses.filter(|s| *s >= 200).last().unwrap()
        };
        let waited = || {
            let began = std::time::Instant::now();
            lib.app.requests.wait_quiet();
            began.elapsed()
        };

        let spec = JpegSpec {
            payload: b"received",
            ..Default::default()
        };
        let photo = photo_jpeg(&spec, 64, 32);
        let upload = begin("/api/v1/libraries/family/uploads", "image/jpeg", &photo);
        let took = waited();
        assert!(took < std::time::Duration::from_secs(1), "an upload being received: {took:?}");
        assert_eq!(finish(upload, &photo), 201);

        let op = format!(r#"{{"op": "{}"}}"#, "x".repeat(200));
        let change = begin("/api/v1/libraries/family/ops", "application/json", op.as_bytes());
        let took = waited();
        // Held back until it gives up, 2 s after.
        assert!(took > std::time::Duration::from_millis(1500), "a change being read: {took:?}");
        assert_eq!(finish(change, op.as_bytes()), 400);
    }

    #[test]
    fn the_app_contract_names_every_promised_route_and_no_other() {
        let table: BTreeSet<(String, String)> = routes()
            .into_iter()
            .filter(|r| promised(r.path))
            .map(|r| (r.method.to_owned(), r.path.to_owned()))
            .collect();
        let written: BTreeSet<_> = routes_in_the_contract().into_iter().filter(|(_, p)| promised(p)).collect();
        let missing: Vec<_> = table.difference(&written).collect();
        assert!(missing.is_empty(), "routes the contract does not name: {missing:?}");
        let unknown: Vec<_> = written.difference(&table).collect();
        assert!(
            unknown.is_empty(),
            "routes the contract names that the server does not have: {unknown:?}"
        );
    }

    #[test]
    fn every_error_code_is_one_lower_case_word_and_names_one_case() {
        let named = [
            code::WRONG_LOGIN,
            code::REFUSED,
            code::WRONG_NUMBER,
            code::NOT_FROM_PAGE,
            code::OUTSIDE_ACCOUNT,
            code::SIGN_IN_AGAIN,
            code::WRONG_HOST,
            code::NO_ACCOUNT,
            code::TOO_MANY_DEVICES,
            code::NO_ADDRESS,
            code::CURRENT_NEEDED,
            code::WRONG_CURRENT,
            code::UPLOAD_IN_USE,
            code::UPLOAD_COMPLETE,
            code::UPLOAD_OFFSET,
            code::TAKEN_OVER,
            code::HASH_MISMATCH,
            code::SKIPPED,
            code::NO_BACKUP_TOOL,
            code::LINK_OFF,
            code::LINK_ENDED,
            code::LINK_GONE,
        ];
        let statuses = [400, 401, 403, 404, 405, 409, 410, 411, 413, 415, 429, 500, 503, 507];
        let of_status = statuses.map(|s| code::of_status(StatusCode::from_u16(s).unwrap()));
        let all: Vec<&str> = named.iter().chain(of_status.iter()).copied().collect();
        for code in &all {
            let words = code
                .split('_')
                .all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()));
            assert!(words, "{code}");
        }
        let distinct: std::collections::BTreeSet<_> = all.iter().collect();
        assert_eq!(distinct.len(), all.len(), "a code names one case: {all:?}");
    }

    #[test]
    fn an_error_answer_is_its_sentence_and_its_code_and_a_named_code_wins() {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let body = |failure: Failure| {
            let response = failure.into_response();
            let bytes = runtime.block_on(axum::body::to_bytes(response.into_body(), 4096)).unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        };
        assert_eq!(
            body(Failure(StatusCode::CONFLICT, "taken".into())),
            serde_json::json!({ "error": "taken", "code": "conflict" })
        );
        assert_eq!(
            body(Failure(StatusCode::CONFLICT, Message::coded(code::TOO_MANY_DEVICES, "50"))),
            serde_json::json!({ "error": "50", "code": "too_many_devices" })
        );
        assert_eq!(
            body(Failure(StatusCode::GONE, "again".into())),
            serde_json::json!({ "error": "again", "code": "start_over", "start_over": true })
        );
    }

    #[test]
    fn a_library_named_in_the_query_never_changes_the_one_the_guard_checked() {
        let lib = Library::new(vec![member(2, &[("family", Level::Reader)])]);
        let token = lib.session(2);
        let (status, plain) = lib.send("GET", "/api/v1/libraries/family/timeline", &token, None);
        assert_eq!(status, 200);
        for query in ["library=trips", "slug=trips", "library=family&library=trips"] {
            let (status, body) = lib.send("GET", &format!("/api/v1/libraries/family/timeline?{query}"), &token, None);
            assert_eq!((status, body), (200, plain.clone()), "{query}");
            let (status, _) = lib.send(
                "GET",
                &format!("/api/v1/libraries/trips/timeline?{}", query.replace("trips", "family")),
                &token,
                None,
            );
            assert_eq!(status, 404, "{query}");
        }
    }

    // A member cannot log in through the real server yet (that is brief 08), so
    // these drive the router of a real `App` with a session made in place.

    /// Two libraries, `family` and `trips`, one picture in each, served on a
    /// free loopback port with the given accounts.
    pub(crate) struct Library {
        dir: tempfile::TempDir,
        pub(crate) app: Arc<App>,
        pub(crate) addr: String,
        /// The session cookie's name, for the port it listens on.
        cookie: String,
        /// The asset ids of the picture in `family` and in `trips`.
        family: String,
        trips: String,
        _runtime: tokio::runtime::Runtime,
    }

    fn quick_env() -> Env {
        let mut env = Env::default();
        env.tuning.durable = false;
        env.tuning.worker_again_ms = 200;
        env.tuning.worker_idle_ms = 500;
        env
    }

    /// How a [`Library`] searches.
    #[derive(Default)]
    pub(crate) struct Searching {
        /// The helper: a stand-in, whose packs are taken without their check.
        pub(crate) program: PathBuf,
        /// The shared helper `config.toml` names in its place.
        pub(crate) shared: Option<fotela_core::SearchHelperSettings>,
        /// The photo workers `config.toml` names.
        pub(crate) workers: Vec<fotela_core::WorkerSettings>,
        /// A folder whose `data` a server left, to go on with in place of a new one.
        pub(crate) left: Option<tempfile::TempDir>,
    }

    /// How a [`Library`] finds faces, and where its models come from.
    pub(crate) struct Facing {
        pub(crate) helper: fotela_core::faces::FaceHelper,
        pub(crate) known: fn(fotela_core::faces::FaceModel) -> Option<fotela_core::FaceModelFile>,
        pub(crate) fetch: crate::face_models::Fetch,
    }

    fn account(n: u128, role: Role, grants: Vec<Grant>) -> Account {
        Account {
            account_id: AccountId::from_u128(n),
            login: format!("person{n}"),
            name: format!("Person {n}"),
            role,
            password: "$argon2id$v=19$m=64,t=1,p=1$c2FsdHNhbHQ$aGFzaGhhc2g".into(),
            disabled: false,
            created: Timestamp::from_unix_seconds(0),
            grants,
            ends: None,
            invitation: None,
            left: Vec::new(),
            outside_id: None,
            removed: false,
            seen_shared: None,
            extra: BTreeMap::new(),
        }
    }

    /// A member with grants named by slug; turned into ids by [`Library::new`].
    /// An account to make: its number, its role and its grants by slug.
    pub(crate) type Person = (u128, Role, Vec<(&'static str, Level)>);

    fn member(n: u128, grants: &[(&'static str, Level)]) -> Person {
        (n, Role::Member, grants.to_vec())
    }

    impl Library {
        pub(crate) fn new(accounts: Vec<Person>) -> Self {
            Library::serving(accounts, false, None)
        }

        /// As [`Library::new`], with `no_login` as `serve --no-login` gives
        /// it, and restic looked for in `backup_tool`.
        pub(crate) fn serving(accounts: Vec<Person>, no_login: bool, backup_tool: Option<PathBuf>) -> Self {
            Library::built(accounts, no_login, backup_tool, None, None, None)
        }

        /// As [`Library::new`], with search running. Its stand-ins are scripts, so not on Windows.
        #[cfg(unix)]
        pub(crate) fn searching(accounts: Vec<Person>, search: Searching) -> Self {
            Library::built(accounts, false, None, Some(search), None, None)
        }

        /// As [`Library::new`], knowing the border file and the landmark file `known`, each with
        /// what downloads it. The workers of place names are not started.
        pub(crate) fn placing(accounts: Vec<Person>, known: [(fotela_core::PlacesFile, crate::places::Fetch); 2]) -> Self {
            Library::built(accounts, false, None, None, Some(known), None)
        }

        /// As [`Library::new`], with this face helper and download. The face worker is not started.
        /// The stand-in is a script, so not on Windows.
        #[cfg(unix)]
        pub(crate) fn facing(accounts: Vec<Person>, facing: Facing) -> Self {
            Library::built(accounts, false, None, None, None, Some(facing))
        }

        fn built(
            accounts: Vec<Person>,
            no_login: bool,
            backup_tool: Option<PathBuf>,
            mut search: Option<Searching>,
            places: Option<[(fotela_core::PlacesFile, crate::places::Fetch); 2]>,
            facing: Option<Facing>,
        ) -> Self {
            let left = search.as_mut().and_then(|s| s.left.take());
            let new = left.is_none();
            let dir = left.unwrap_or_else(|| tempfile::tempdir().unwrap());
            let data = dir.path().join("data");
            if new {
                Instance::init(&data, &quick_env()).unwrap();
                let mut inst = Instance::open(&data, quick_env()).unwrap();
                inst.create_library("family", None).unwrap();
                inst.create_library("trips", None).unwrap();
            }
            let inst = Instance::open(&data, quick_env()).unwrap();
            for slug in ["family", "trips"].into_iter().filter(|_| new) {
                let src = dir.path().join(format!("src-{slug}"));
                std::fs::create_dir_all(&src).unwrap();
                let spec = JpegSpec {
                    date_time_original: Some("2021:03:01 10:00:00"),
                    payload: slug.as_bytes(),
                    ..Default::default()
                };
                std::fs::write(src.join(format!("{slug}.jpg")), photo_jpeg(&spec, 64, 32)).unwrap();
                inst.import(slug, &src).unwrap();
            }
            let ids: BTreeMap<&str, LibraryId> = ["family", "trips"]
                .into_iter()
                .map(|slug| (slug, inst.library(slug).unwrap().library_id.clone()))
                .collect();
            drop(inst);
            let accounts = accounts
                .into_iter()
                .map(|(n, role, grants)| {
                    let grants = grants
                        .into_iter()
                        .map(|(slug, level)| Grant {
                            library_id: ids[slug].clone(),
                            level,
                            since: None,
                            extra: BTreeMap::new(),
                        })
                        .collect();
                    account(n, role, grants)
                })
                .collect();

            let inst = Instance::open(&data, quick_env()).unwrap();
            let libraries = Libraries::new(inst.libraries().to_vec());
            let viewer = Viewer::beside(&inst).unwrap();
            let first = |slug: &str| viewer.timeline(slug, false, None, 10).unwrap().items[0].id.clone();
            let (family, trips) = (first("family"), first("trips"));
            let uploads = inst.upload_desk();
            let jobs = Arc::new(crate::console::Jobs::default());
            let tool = fotela_core::backup::included(backup_tool.as_deref());
            let (backup, _) = crate::backup::BackupDesk::new(&inst, libraries.clone(), jobs.clone(), tool, backup_tool);
            let search_folder = inst.search_folder();
            let (places_folder, landmarks_folder) = (inst.places_folder(), inst.landmarks_folder());
            let face_models_folder = inst.face_models_folder();
            let more = face_models_folder.for_helper().to_owned();
            let (faces, face_models) = match facing {
                Some(f) => (
                    crate::faces::FaceDesk::with(Some(f.helper.with_more_models(&more))),
                    crate::face_models::ModelsDesk::with(face_models_folder, f.known, f.fetch),
                ),
                None => {
                    let none: crate::face_models::Fetch =
                        Box::new(|_, _, _| Err(fotela_core::InstallError::Failed("no download in this test".into())));
                    (
                        crate::faces::FaceDesk::new(&more),
                        crate::face_models::ModelsDesk::with(face_models_folder, |_| None, none),
                    )
                }
            };
            // Nothing is downloaded by a test that does not bring its own download.
            let [borders, landmarks] = places.unwrap_or_else(|| {
                [fotela_core::known_places(), fotela_core::known_landmarks()].map(|known| {
                    let none: crate::places::Fetch =
                        Box::new(|_, _, _| Err(fotela_core::InstallError::Failed("no download in this test".into())));
                    (known, none)
                })
            });
            let writer = Writer::start(inst);
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_io()
                .enable_time()
                .build()
                .unwrap();
            let listener = runtime
                .block_on(tokio::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))))
                .unwrap();
            let bound = listener.local_addr().unwrap();
            let port = bound.port();
            let reach = ReachCell::new(Reach::new(
                Listening::default_setting(),
                bound,
                Sources::flags("--port", false, false),
            ));
            let watch = fotela_core::watch::run::WatchHandle::start(writer.clone()).unwrap();
            let app = Arc::new(App {
                viewer,
                writer,
                watch,
                wanted: Default::default(),
                mover: None,
                decoders: Semaphore::new(2),
                reach: reach.clone(),
                listeners: Listeners::new(Duration::from_secs(120)),
                auth: Auth::new(
                    AccountsDoc {
                        accounts,
                        ..AccountsDoc::empty()
                    },
                    libraries.clone(),
                    no_login,
                    60_000,
                ),
                login: Login::new(&quick_env().tuning).unwrap(),
                sign_ins: crate::sign_in::SignIns::new(quick_env().tuning.sign_in_life_ms),
                outside: None,
                sign_in_wait_ms: quick_env().tuning.sign_in_wait_ms,
                device_codes: device_code::DeviceCodes::new(quick_env().tuning.sign_in_life_ms),
                uploads: RwLock::new(uploads),
                fixed: FixedSettings::default(),
                look_only: Default::default(),
                libraries,
                backup,
                jobs,
                moves: Default::default(),
                started: crate::console::Started {
                    data_dir: data.display().to_string(),
                    mode: fotela_protocol::Mode::Plain,
                    lock: "flock",
                    empty_trash: false,
                    recovery: Vec::new(),
                },
                receiving: upload::Receiving::new(&quick_env().tuning),
                share: RwLock::new(None),
                share_throttle: crate::throttle::Throttle::new(crate::throttle::Limits::from(&quick_env().tuning)),
                routes: routes(),
                feed_view: String::from("test"),
                trash_retention_s: 30 * 86_400,
                requests: crate::quiet::Requests::new(),
                faces,
                face_models,
                search: match &search {
                    None => crate::search::SearchDesk::new(search_folder, None),
                    Some(searching) => {
                        let models = search_folder.for_helper().to_path_buf();
                        let helper = fotela_core::search::SearchHelper::stand_in(&searching.program, &[], &models);
                        crate::search::SearchDesk::with(
                            search_folder,
                            Some(helper),
                            fotela_core::search::SearchHelper::unchecked_as,
                        )
                        .naming(searching.shared.clone())
                        .beside_workers(!searching.workers.is_empty())
                    }
                },
                places: crate::places::PlacesDesk::with(fotela_core::Looked::Places, places_folder, borders.0, borders.1),
                landmarks: crate::places::PlacesDesk::with(
                    fotela_core::Looked::Landmarks,
                    landmarks_folder,
                    landmarks.0,
                    landmarks.1,
                ),
                similar: Default::default(),
                workers: crate::workers::Workers::new(
                    search.as_ref().map(|s| s.workers.clone()).unwrap_or_default(),
                    &quick_env().tuning,
                ),
                folder_dialog: Default::default(),
                resources: crate::resources::Resources::new(data.to_path_buf()),
                links: RwLock::new(Arc::new(LinksDoc::empty())),
                family: RwLock::new(Arc::new(FamilyDoc::empty())),
            });
            runtime.block_on(async { app.listeners.begin(Serving::start(&app, listener)).await });
            if search.is_some() {
                crate::search::start(app.clone());
                crate::workers::start(&app);
                if app.workers.are_set_up() {
                    // The faces thread does not run here: a photo would wait half a minute for it.
                    for library in app.libraries.now().iter() {
                        let (faces, now) = (crate::workers::Desk::Faces, std::time::Instant::now());
                        app.workers.wants(&library.library_id, faces, now, None);
                    }
                }
            }
            Library {
                dir,
                app,
                addr: format!("127.0.0.1:{port}"),
                cookie: auth::cookie_name(port),
                family,
                trips,
                _runtime: runtime,
            }
        }

        /// The token of a new session of account `n`.
        pub(crate) fn session(&self, n: u128) -> String {
            let auth = &self.app.auth;
            let doc = auth.accounts();
            let account = doc
                .accounts
                .iter()
                .find(|a| a.account_id == AccountId::from_u128(n))
                .expect("the account has a session made for it");
            auth.sessions().create(account, auth.now_ms())
        }

        /// Status and body; a `body` is sent the way the page sends a change.
        pub(crate) fn send(&self, method: &str, path: &str, token: &str, body: Option<&str>) -> (u16, Vec<u8>) {
            let mut text = format!(
                "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nCookie: theme=dark; {}={token}\r\n",
                self.addr, self.cookie
            );
            if let Some(body) = body {
                text.push_str(&format!(
                    "Origin: http://{}\r\nX-Fotela-Request: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    self.addr,
                    body.len()
                ));
            } else {
                text.push_str("\r\n");
            }
            let (status, _, body) = self.exchange(&text);
            (status, body)
        }

        /// Status, head and body of a request with exactly the header `lines`
        /// besides `Host`, `Connection` and, with a `body`, `Content-Length`.
        fn send_lines(&self, method: &str, path: &str, lines: &[&str], body: Option<&str>) -> (u16, String, Vec<u8>) {
            let mut text = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n", self.addr);
            for line in lines {
                text.push_str(&format!("{line}\r\n"));
            }
            if let Some(body) = body {
                text.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
            } else {
                text.push_str("\r\n");
            }
            self.exchange(&text)
        }

        /// Status and JSON body of [`Library::send_lines`].
        fn json_lines(&self, method: &str, path: &str, lines: &[&str], body: Option<&str>) -> (u16, serde_json::Value) {
            let (status, _, reply) = self.send_lines(method, path, lines, body);
            (status, serde_json::from_slice(&reply).unwrap_or(serde_json::Value::Null))
        }

        fn exchange(&self, text: &str) -> (u16, String, Vec<u8>) {
            let mut stream = TcpStream::connect(&self.addr).unwrap();
            stream.write_all(text.as_bytes()).unwrap();
            let mut reply = Vec::new();
            stream.read_to_end(&mut reply).unwrap();
            let split = reply.windows(4).position(|w| w == b"\r\n\r\n").expect("a whole answer");
            let head = String::from_utf8_lossy(&reply[..split]).into_owned();
            let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).expect("a status line");
            (status, head, reply[split + 4..].to_vec())
        }

        /// Put device `n` of account `account` in the document; its token.
        fn device(&self, n: u128, account: u128) -> String {
            let token = format!("fd1_{n:064x}");
            let mut doc = (*self.app.auth.accounts()).clone();
            doc.devices.push(Device {
                device_id: DeviceId::from_u128(n),
                account_id: AccountId::from_u128(account),
                name: format!("Phone {n}"),
                token: fotela_core::accounts::device_token_hash(&token),
                created: Timestamp::from_unix_seconds(0),
                by: None,
                extra: BTreeMap::new(),
            });
            self.app.auth.replace(doc);
            token
        }

        /// The cookie line of a session of account `n`.
        fn cookie(&self, n: u128) -> String {
            format!("Cookie: {}={}", self.cookie, self.session(n))
        }

        /// Every journal file of both libraries and its bytes.
        fn journal(&self) -> Vec<(PathBuf, Vec<u8>)> {
            let mut files = Vec::new();
            for slug in ["family", "trips"] {
                let root = self.dir.path().join(format!("data/meta/{slug}/journal"));
                for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
                    let bytes = std::fs::read(entry.path()).unwrap();
                    files.push((entry.path(), bytes));
                }
            }
            files.sort();
            files
        }

        /// A path the route `pattern` answers, about `family`'s picture.
        fn concrete(&self, pattern: &str) -> String {
            pattern
                .replace("{asset_id}", &self.family)
                .replace("{edge}", "256")
                .replace("{slug}", "family")
                .replace("{account_id}", AccountId::from_u128(2).as_str())
                .replace("{member_id}", "01JDXK3M8Q4T7W2N5R9B6C0FHZ")
                .replace("{device_id}", "x")
                .replace("{id}", &"0".repeat(32))
                .replace("{section}", "account")
                .replace("{month}", "2024-03")
                .replace("{file}", "no-such-file.js")
        }

        pub(crate) fn get(&self, path: &str, token: &str) -> (u16, serde_json::Value) {
            let (status, body) = self.send("GET", path, token, None);
            (status, serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null))
        }

        fn favorite(&self, slug: &str, asset: &str, token: &str, op_id: &str) -> (u16, serde_json::Value) {
            let body = format!(r#"{{"op_id":"{op_id}","op":"favorite.set","args":{{"assets":["{asset}"],"value":true}}}}"#);
            let (status, reply) = self.send("POST", &format!("/api/v1/libraries/{slug}/ops"), token, Some(&body));
            (status, serde_json::from_slice(&reply).unwrap_or(serde_json::Value::Null))
        }

        /// Every file under `data/derived`.
        fn derived(&self) -> Vec<PathBuf> {
            fn walk(dir: &FsPath, out: &mut Vec<PathBuf>) {
                for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        walk(&path, out);
                    } else {
                        out.push(path);
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.dir.path().join("data/derived"), &mut out);
            out
        }

        /// The last record of `slug`'s journal.
        fn last_record(&self, slug: &str) -> String {
            let root = self.dir.path().join(format!("data/meta/{slug}/journal"));
            let mut segments: Vec<PathBuf> = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().path()).collect();
            segments.sort();
            let text = std::fs::read_to_string(segments.last().expect("a segment")).unwrap();
            text.lines().rfind(|l| !l.trim().is_empty()).unwrap().to_owned()
        }
    }

    const UNKNOWN: &str = "01JDXK3M8Q4T7W2N5R9B6C0FHZ";

    fn not_found() -> serde_json::Value {
        serde_json::json!({ "error": "not found", "code": "not_found" })
    }

    #[test]
    fn a_library_created_while_serving_is_read_listed_guarded_and_backed_up_once_added() {
        let lib = Library::new(vec![
            (1, Role::Administrator, vec![]),
            member(2, &[("family", Level::Reader)]),
        ]);
        let pets_src = lib.dir.path().join("src-pets");
        std::fs::create_dir_all(&pets_src).unwrap();
        let spec = JpegSpec {
            date_time_original: Some("2023:01:01 10:00:00"),
            payload: b"pets",
            ..Default::default()
        };
        std::fs::write(pets_src.join("cat.jpg"), photo_jpeg(&spec, 64, 32)).unwrap();
        let shoebox = lib.dir.path().join("shoebox");
        std::fs::create_dir_all(&shoebox).unwrap();
        let (pets, external, uploads) = lib
            .app
            .writer
            .run_mut(move |inst| {
                let pets = inst.create_library("pets", None)?;
                inst.import("pets", &pets_src)?;
                let external = inst.create_external_library(
                    "shoebox",
                    None,
                    &fotela_core::ExternalFolder::check(&shoebox)?,
                    &fotela_core::Resolved::default(),
                )?;
                Ok((pets, external, inst.upload_desk()))
            })
            .unwrap();
        // The member is given the new library: the grant alone does not make it known.
        let mut doc = (*lib.app.auth.accounts()).clone();
        let account = doc
            .accounts
            .iter_mut()
            .find(|a| a.account_id == AccountId::from_u128(2))
            .unwrap();
        account.grants.push(Grant {
            library_id: pets.library_id.clone(),
            level: Level::Writer,
            since: None,
            extra: BTreeMap::new(),
        });
        lib.app.auth.replace(doc);
        let (admin, member) = (lib.session(1), lib.session(2));
        let slugs = |token: &str| -> Vec<String> {
            let (status, list) = lib.get("/api/v1/libraries", token);
            assert_eq!(status, 200);
            let listed = list["libraries"].as_array().unwrap().iter();
            listed.map(|l| l["slug"].as_str().unwrap().to_owned()).collect()
        };

        assert_eq!(lib.get("/api/v1/libraries/pets/timeline", &member), (404, not_found()));
        assert_eq!(slugs(&member), ["family"]);
        assert_eq!(lib.get("/api/backup", &admin).1["external_libraries"], serde_json::json!([]));

        lib.app.add_library(pets, uploads.clone());
        lib.app.add_library(external, uploads);

        assert_eq!(slugs(&member), ["family", "pets"]);
        assert_eq!(slugs(&admin), ["family", "pets", "shoebox", "trips"]);
        let (status, page) = lib.get("/api/v1/libraries/pets/timeline", &member);
        assert_eq!(status, 200, "{page}");
        let id = page["items"][0]["id"].as_str().unwrap().to_owned();
        let (status, thumb) = lib.send("GET", &format!("/t/{id}/256"), &member, None);
        assert_eq!((status, &thumb[..2]), (200, &[0xFF, 0xD8][..]), "a JPEG thumbnail");
        let (status, head, _) = lib.send_lines("GET", &format!("/o/{id}"), &[&lib.cookie(2)], None);
        assert_eq!(status, 200);
        let hash = head
            .lines()
            .find_map(|l| l.strip_prefix("etag: "))
            .expect("an ETag")
            .trim_matches('"')
            .to_owned();
        let body = serde_json::json!({ "hashes": [hash] }).to_string();
        let (status, has) = lib.send("POST", "/api/v1/libraries/pets/has", &member, Some(&body));
        let has: serde_json::Value = serde_json::from_slice(&has).unwrap();
        assert_eq!((status, &has["missing"]), (200, &serde_json::json!([])), "{has}");
        let (_, listed) = lib.get("/api/v1/libraries", &member);
        let shown = listed["libraries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["slug"] == "pets")
            .unwrap();
        assert_eq!(shown["uploads"], true, "the upload desk knows it: {shown}");
        assert_eq!(
            lib.get("/api/backup", &admin).1["external_libraries"],
            serde_json::json!(["shoebox"])
        );
    }

    #[test]
    fn a_member_sees_only_its_libraries_and_the_others_as_if_they_did_not_exist() {
        let lib = Library::new(vec![member(2, &[("family", Level::Reader)])]);
        let token = lib.session(2);
        let (status, list) = lib.get("/api/v1/libraries", &token);
        assert_eq!(status, 200);
        let slugs: Vec<&str> = list["libraries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["slug"].as_str().unwrap())
            .collect();
        assert_eq!(slugs, ["family"]);
        assert_eq!(lib.get("/api/time-zones", &token).0, 200);
        assert_eq!(
            lib.get("/api/watch", &token),
            (403, serde_json::json!({ "error": "not allowed", "code": "not_allowed" }))
        );

        assert_eq!(lib.get("/api/v1/libraries/family/timeline", &token).0, 200);
        assert_eq!(lib.get("/api/v1/libraries/fam%69ly/timeline", &token).0, 200);
        for path in [
            "/api/v1/libraries/trips/timeline".to_owned(),
            "/api/v1/libraries/tr%69ps/timeline".to_owned(),
            "/api/v1/libraries/nowhere/timeline".to_owned(),
            "/api/v1/libraries//timeline".to_owned(),
            "/api/v1/libraries/%20/timeline".to_owned(),
            "/api/libraries/trips/time-zone".to_owned(),
            "/api/libraries/nowhere/time-zone".to_owned(),
            format!("/t/{}/256", lib.trips),
            format!("/t/{UNKNOWN}/256"),
            format!("/o/{}", lib.trips),
            format!("/o/{}?role=live_video", lib.trips),
            format!("/o/{UNKNOWN}"),
        ] {
            assert_eq!(lib.get(&path, &token), (404, not_found()), "{path}");
        }
        assert_eq!(lib.send("HEAD", &format!("/o/{}", lib.trips), &token, None).0, 404);
        assert_eq!(lib.get("/api/libraries/family/time-zone", &token).0, 200);
        assert!(lib.derived().is_empty(), "{:?}", lib.derived());

        // The control: a picture it may see is thumbnailed and kept.
        assert_eq!(lib.send("GET", &format!("/t/{}/256", lib.family), &token, None).0, 200);
        assert_eq!(lib.send("GET", &format!("/o/{}", lib.family), &token, None).0, 200);
        assert_eq!(lib.derived().len(), 1, "{:?}", lib.derived());

        // A reader may not change, and a library it has no grant on does not exist.
        let op = "01JDXM00000000000000000001";
        let refused = (403, serde_json::json!({ "error": "not allowed", "code": "not_allowed" }));
        assert_eq!(lib.favorite("family", &lib.family, &token, op), refused);
        assert_eq!(lib.favorite("trips", &lib.trips, &token, op), (404, not_found()));
        assert_eq!(lib.favorite("nowhere", &lib.trips, &token, op), (404, not_found()));
    }

    #[test]
    fn a_writer_changes_only_its_library_and_the_record_names_its_account() {
        let lib = Library::new(vec![
            member(2, &[("family", Level::Writer), ("trips", Level::Reader)]),
            (1, Role::Administrator, vec![]),
        ]);
        let token = lib.session(2);
        let (status, reply) = lib.favorite("family", &lib.family, &token, "01JDXM00000000000000000001");
        assert_eq!(status, 200, "{reply}");
        let record = lib.last_record("family");
        assert!(
            record.contains(&format!("\"actor\":\"user:{}\"", AccountId::from_u128(2))),
            "{record}"
        );
        // Through the library it may write, at an asset of one it may only read.
        let (status, reply) = lib.favorite("family", &lib.trips, &token, "01JDXM00000000000000000002");
        assert_eq!(status, 400, "{reply}");
        assert_eq!(lib.favorite("trips", &lib.trips, &token, "01JDXM00000000000000000003").0, 403);

        let admin = lib.session(1);
        let (status, list) = lib.get("/api/v1/libraries", &admin);
        assert_eq!((status, list["libraries"].as_array().map(Vec::len)), (200, Some(2)));
        assert_eq!(lib.get("/api/watch", &admin).0, 200);
        assert_eq!(lib.get("/api/v1/libraries/trips/timeline", &admin).0, 200);
        // An administrator is told about a library that does not exist as before accounts.
        let (status, reply) = lib.get("/api/v1/libraries/nowhere/timeline", &admin);
        assert_eq!(status, 400, "{reply}");
        let (status, reply) = lib.favorite("trips", &lib.trips, &admin, "01JDXM00000000000000000004");
        assert_eq!(status, 200, "{reply}");
        let record = lib.last_record("trips");
        assert!(
            record.contains(&format!("\"actor\":\"user:{}\"", AccountId::from_u128(1))),
            "{record}"
        );
    }

    #[test]
    fn a_session_of_a_disabled_or_removed_account_is_no_session() {
        let lib = Library::new(vec![(1, Role::Administrator, vec![]), member(2, &[("family", Level::Owner)])]);
        let token = lib.session(2);
        assert_eq!(lib.get("/api/v1/libraries/family/timeline", &token).0, 200);
        let mut doc = (*lib.app.auth.accounts()).clone();
        doc.accounts[1].disabled = true;
        lib.app.auth.replace(doc.clone());
        let refused = (401, serde_json::json!({ "error": "log in first", "code": "log_in" }));
        assert_eq!(lib.get("/api/v1/libraries/family/timeline", &token), refused);
        doc.accounts.truncate(1);
        lib.app.auth.replace(doc);
        assert_eq!(lib.get("/api/v1/libraries/family/timeline", &token), refused);
        assert_eq!(lib.get(&format!("/t/{}/256", lib.family), &token), refused);
        assert!(lib.derived().is_empty());
    }

    fn bearer(token: &str) -> String {
        format!("Authorization: Bearer {token}")
    }

    const JSON: &str = "Content-Type: application/json";

    fn log_in_first() -> (u16, serde_json::Value) {
        (401, serde_json::json!({ "error": "log in first", "code": "log_in" }))
    }

    #[test]
    fn a_token_reads_what_its_account_may_and_gets_the_same_404_for_the_rest() {
        let lib = Library::new(vec![member(2, &[("family", Level::Reader)])]);
        let token = lib.device(20, 2);
        let cookie = lib.session(2);
        let by_token = |path: &str| lib.json_lines("GET", path, &[&bearer(&token)], None);
        for path in [
            "/api/v1/libraries".to_owned(),
            "/api/time-zones".to_owned(),
            "/api/watch".to_owned(),
            "/api/v1/libraries/family/timeline".to_owned(),
            "/api/libraries/family/time-zone".to_owned(),
            "/api/v1/libraries/trips/timeline".to_owned(),
            "/api/v1/libraries/nowhere/timeline".to_owned(),
            "/api/libraries/trips/time-zone".to_owned(),
            format!("/t/{}/256", lib.trips),
            format!("/t/{UNKNOWN}/256"),
            format!("/o/{}", lib.trips),
            format!("/o/{UNKNOWN}"),
        ] {
            assert_eq!(by_token(&path), lib.get(&path, &cookie), "{path}");
        }
        assert_eq!(by_token("/api/v1/libraries/family/timeline").0, 200);
        assert_eq!(by_token(&format!("/o/{}", lib.trips)), (404, not_found()));
        assert_eq!(by_token("/api/watch").0, 403);
        let (status, list) = by_token("/api/v1/libraries");
        assert_eq!(status, 200);
        let slugs: Vec<&str> = list["libraries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["slug"].as_str().unwrap())
            .collect();
        assert_eq!(slugs, ["family"]);
        assert!(lib.derived().is_empty(), "{:?}", lib.derived());
        assert_eq!(
            lib.send_lines("GET", &format!("/t/{}/256", lib.family), &[&bearer(&token)], None)
                .0,
            200
        );
        assert_eq!(
            lib.send_lines("GET", &format!("/o/{}", lib.family), &[&bearer(&token)], None)
                .0,
            200
        );
        assert_eq!(lib.derived().len(), 1);
    }

    #[test]
    fn a_token_writes_without_origin_or_the_custom_header_and_the_record_names_the_account() {
        let lib = Library::new(vec![member(2, &[("family", Level::Writer), ("trips", Level::Reader)])]);
        let token = lib.device(20, 2);
        let favorite = |slug: &str, asset: &str, op_id: &str, extra: &[&str]| {
            let body = format!(r#"{{"op_id":"{op_id}","op":"favorite.set","args":{{"assets":["{asset}"],"value":true}}}}"#);
            let mut lines = vec![bearer(&token), JSON.to_owned()];
            lines.extend(extra.iter().map(|l| l.to_string()));
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            lib.json_lines("POST", &format!("/api/v1/libraries/{slug}/ops"), &lines, Some(&body))
        };
        let (status, reply) = favorite("family", &lib.family, "01JDXM00000000000000000001", &[]);
        assert_eq!(status, 200, "{reply}");
        let record = lib.last_record("family");
        assert!(
            record.contains(&format!("\"actor\":\"user:{}\"", AccountId::from_u128(2))),
            "{record}"
        );
        // Another site's `Origin` does not matter to a token: no page can send one.
        let (status, reply) = favorite(
            "family",
            &lib.family,
            "01JDXM00000000000000000002",
            &["Origin: http://elsewhere.example", "X-Fotela-Request: 1"],
        );
        assert_eq!(status, 200, "{reply}");
        // What the account may not do, it may not do with a token either.
        let refused = (403, serde_json::json!({ "error": "not allowed", "code": "not_allowed" }));
        assert_eq!(favorite("trips", &lib.trips, "01JDXM00000000000000000003", &[]), refused);
        assert_eq!(
            favorite("nowhere", &lib.trips, "01JDXM00000000000000000004", &[]),
            (404, not_found())
        );
    }

    #[test]
    fn a_token_and_a_cookie_together_are_refused_before_anything_is_done() {
        let lib = Library::new(vec![(1, Role::Administrator, vec![])]);
        let token = lib.device(10, 1);
        let before = lib.journal();
        let both = (
            400,
            serde_json::json!({ "error": "send a session cookie or a device token, not both", "code": "bad_request" }),
        );
        let name = lib.cookie.clone();
        let body = format!(
            r#"{{"op_id":"01JDXM00000000000000000001","op":"favorite.set","args":{{"assets":["{}"],"value":true}}}}"#,
            lib.family
        );
        let origin = format!("Origin: http://{}", lib.addr);
        let mut cases = 0;
        for cookie in [
            lib.cookie(1),
            format!("Cookie: {name}={}", "a".repeat(64)),
            format!("Cookie: {name}="),
            format!("Cookie: theme=dark; {name}="),
        ] {
            for token in [token.as_str(), "fd1_not_a_token"] {
                let auth = bearer(token);
                for path in [
                    "/api/v1/libraries/family/timeline".to_owned(),
                    format!("/t/{}/256", lib.family),
                ] {
                    assert_eq!(lib.json_lines("GET", &path, &[&auth, &cookie], None), both, "{cookie} {path}");
                    cases += 1;
                }
                let lines = [auth.as_str(), cookie.as_str(), JSON, &origin, "X-Fotela-Request: 1"];
                assert_eq!(
                    lib.json_lines("POST", "/api/v1/libraries/family/ops", &lines, Some(&body)),
                    both,
                    "{cookie}"
                );
                cases += 1;
            }
        }
        assert_eq!(cases, 4 * 2 * 3);
        // Two tokens are refused as well, with a cookie or without, the same token twice too.
        let several = (
            400,
            serde_json::json!({ "error": "one Authorization header, not several", "code": "bad_request" }),
        );
        let (first, second) = (bearer(&token), format!("authorization: bearer fd1_{}", "1".repeat(64)));
        let cookie = lib.cookie(1);
        for pair in [[first.as_str(), second.as_str()], [first.as_str(), first.as_str()]] {
            for with_cookie in [false, true] {
                let mut lines = pair.to_vec();
                if with_cookie {
                    lines.push(&cookie);
                }
                let get = lib.json_lines("GET", "/api/v1/libraries/family/timeline", &lines, None);
                assert_eq!(get, several, "{lines:?}");
                lines.extend([JSON, &origin, "X-Fotela-Request: 1"]);
                let post = lib.json_lines("POST", "/api/v1/libraries/family/ops", &lines, Some(&body));
                assert_eq!(post, several, "{lines:?}");
            }
        }
        assert_eq!(lib.journal(), before, "nothing was recorded");
        assert!(lib.derived().is_empty(), "{:?}", lib.derived());
        assert_eq!(lib.app.auth.last_used(&DeviceId::from_u128(10)), None);
        // The control: each alone gets in.
        let path = "/api/v1/libraries/family/timeline";
        assert_eq!(lib.send_lines("GET", path, &[&bearer(&token)], None).0, 200);
        assert_eq!(lib.send_lines("GET", path, &[&lib.cookie(1)], None).0, 200);
    }

    #[test]
    fn a_cookie_without_a_token_is_still_held_to_the_own_page_check() {
        let lib = Library::new(vec![(1, Role::Administrator, vec![])]);
        let cookie = lib.cookie(1);
        let before = lib.journal();
        let body = format!(
            r#"{{"op_id":"01JDXM00000000000000000001","op":"favorite.set","args":{{"assets":["{}"],"value":true}}}}"#,
            lib.family
        );
        let foreign = (
            403,
            serde_json::json!({ "error": "this server only takes changes from its own page", "code": "not_from_page" }),
        );
        let path = "/api/v1/libraries/family/ops";
        for lines in [
            vec![cookie.as_str(), JSON],
            vec![cookie.as_str(), JSON, "X-Fotela-Request: 1"],
            vec![
                cookie.as_str(),
                JSON,
                "Origin: http://elsewhere.example",
                "X-Fotela-Request: 1",
            ],
            vec![
                cookie.as_str(),
                JSON,
                "Authorization: Basic YW5uYTpzZWNyZXQ=",
                "X-Fotela-Request: 1",
            ],
        ] {
            assert_eq!(lib.json_lines("POST", path, &lines, Some(&body)), foreign, "{lines:?}");
        }
        assert_eq!(lib.journal(), before);
        let origin = format!("Origin: http://{}", lib.addr);
        let own = [cookie.as_str(), JSON, &origin, "X-Fotela-Request: 1"];
        assert_eq!(lib.json_lines("POST", path, &own, Some(&body)).0, 200, "the control");
    }

    #[test]
    fn a_cookie_with_a_basic_header_is_answered_as_the_session() {
        let lib = Library::new(vec![member(2, &[("family", Level::Writer)])]);
        let cookie = lib.cookie(2);
        let basic = "Authorization: Basic YW5uYTpzZWNyZXQ=";
        let (status, page) = lib.json_lines("GET", "/api/v1/libraries/family/timeline", &[&cookie, basic], None);
        assert_eq!(status, 200, "{page}");
        assert_eq!(
            lib.json_lines("GET", "/api/v1/libraries/trips/timeline", &[&cookie, basic], None),
            (404, not_found())
        );
        let body = format!(
            r#"{{"op_id":"01JDXM00000000000000000001","op":"favorite.set","args":{{"assets":["{}"],"value":true}}}}"#,
            lib.family
        );
        let origin = format!("Origin: http://{}", lib.addr);
        let lines = [cookie.as_str(), basic, JSON, &origin, "X-Fotela-Request: 1"];
        let (status, reply) = lib.json_lines("POST", "/api/v1/libraries/family/ops", &lines, Some(&body));
        assert_eq!(status, 200, "{reply}");
        let record = lib.last_record("family");
        assert!(
            record.contains(&format!("\"actor\":\"user:{}\"", AccountId::from_u128(2))),
            "{record}"
        );
        // Without the cookie a proxy's password is no one.
        assert_eq!(
            lib.json_lines("GET", "/api/v1/libraries/family/timeline", &[basic], None),
            log_in_first()
        );
    }

    #[test]
    fn a_bad_token_is_401_on_every_route_also_one_that_needs_nothing() {
        // With accounts: an unknown token, one that does not look like a token,
        // a device of a disabled account and one of an account not in the document.
        let with = Library::new(vec![(1, Role::Administrator, vec![]), member(2, &[("family", Level::Owner)])]);
        let disabled = with.device(20, 2);
        let missing = with.device(30, 3);
        let mut doc = (*with.app.auth.accounts()).clone();
        doc.accounts[1].disabled = true;
        with.app.auth.replace(doc);
        // Without accounts everything is open, but not to a token.
        let without = Library::new(vec![]);
        let orphan = without.device(40, 4);
        let unknown = format!("fd1_{}", "0".repeat(64));
        let short = "fd1_short".to_owned();
        let mut cases = 0;
        for (lib, tokens) in [
            (&with, vec![unknown.clone(), short.clone(), disabled, missing]),
            (&without, vec![unknown.clone(), short.clone(), orphan]),
        ] {
            let before = lib.journal();
            for route in &lib.app.routes {
                let path = lib.concrete(route.path);
                for token in &tokens {
                    let auth = bearer(token);
                    let reply = if route.method == "GET" {
                        lib.json_lines(route.method, &path, &[&auth], None)
                    } else {
                        lib.json_lines(route.method, &path, &[&auth, JSON], Some("{}"))
                    };
                    assert_eq!(reply, log_in_first(), "{} {path} with {token:?}", route.method);
                    cases += 1;
                }
            }
            assert_eq!(lib.journal(), before);
            assert!(lib.derived().is_empty(), "{:?}", lib.derived());
        }
        assert_eq!(cases, 195 * 4 + 195 * 3);
        assert!(with.app.routes.iter().any(|r| r.needs == Needs::Nothing && r.method == "GET"));
        // The control: without a token the server without accounts is open.
        assert_eq!(without.send_lines("GET", "/api/v1/libraries", &[], None).0, 200);
    }

    #[test]
    fn a_token_still_has_to_send_json() {
        let lib = Library::new(vec![(1, Role::Administrator, vec![])]);
        let token = bearer(&lib.device(10, 1));
        let before = lib.journal();
        let body = format!(
            r#"{{"op_id":"01JDXM00000000000000000001","op":"favorite.set","args":{{"assets":["{}"],"value":true}}}}"#,
            lib.family
        );
        let not_json = (
            415,
            serde_json::json!({ "error": "send application/json", "code": "not_json" }),
        );
        let path = "/api/v1/libraries/family/ops";
        for lines in [
            vec![token.as_str()],
            vec![token.as_str(), "Content-Type: text/plain"],
            vec![token.as_str(), "Content-Type: application/x-www-form-urlencoded"],
            vec![token.as_str(), JSON, JSON],
        ] {
            assert_eq!(lib.json_lines("POST", path, &lines, Some(&body)), not_json, "{lines:?}");
        }
        assert_eq!(lib.journal(), before);
        assert_eq!(
            lib.json_lines("POST", path, &[&token, JSON], Some(&body)).0,
            200,
            "the control"
        );
    }

    #[test]
    fn a_route_that_is_for_the_page_only_refuses_a_change_without_origin_and_without_token() {
        let lib = Library::new(vec![(1, Role::Administrator, vec![])]);
        let cookie = lib.cookie(1);
        let before = lib.journal();
        let foreign = (
            403,
            serde_json::json!({ "error": "this server only takes changes from its own page", "code": "not_from_page" }),
        );
        // The routes for devices have no need of an Origin: the empty body reaches the handler,
        // and the upload preflight answers 200 with nothing in its body.
        let reached = (
            400,
            serde_json::json!({ "error": "\"login\" is missing", "code": "bad_request" }),
        );
        let preflight = (200, serde_json::Value::Null);
        let mut changes = 0;
        let mut for_devices = 0;
        for route in &lib.app.routes {
            let device_route = route.from == auth::From::PageOrDevice;
            if !device_route && route.from != auth::From::Page {
                let others = [
                    (auth::From::ThisComputer, "/api/admin/folder-dialog"),
                    (auth::From::SignInService, "/sign-in/back"),
                    (auth::From::SignInMessage, "/sign-in/ended"),
                ];
                assert!(others.contains(&(route.from, route.path)), "{route:?}");
            }
            if route.method == "GET" {
                continue;
            }
            if matches!(route.from, auth::From::SignInService | auth::From::SignInMessage) {
                // The two that take a form; no other route does, JSON included.
                let reply = lib.json_lines(route.method, route.path, &[JSON], Some("{}"));
                assert_eq!(reply.0, 415, "{}", reply.1);
                if route.from == auth::From::SignInMessage {
                    // The service's own server sends it and no page does, so an `Origin` is
                    // refused; without one the handler answers (404 here: no service is set).
                    let form = "Content-Type: application/x-www-form-urlencoded";
                    let page = [form, "Origin: https://id.example"];
                    assert_eq!(
                        lib.json_lines(route.method, route.path, &page, Some("")),
                        (
                            403,
                            serde_json::json!({
                                "error": "no page sends this server a message of the sign-in service",
                                "code": "not_from_page"
                            })
                        )
                    );
                    assert_eq!(lib.json_lines(route.method, route.path, &[form], Some("")).0, 404);
                }
                continue;
            }
            let path = lib.concrete(route.path);
            for lines in [vec![cookie.as_str(), JSON], vec![JSON], vec![JSON, "X-Fotela-Request: 1"]] {
                let expected = match (device_route, route.method) {
                    (true, "OPTIONS") => &preflight,
                    (true, _) => &reached,
                    (false, _) => &foreign,
                };
                assert_eq!(
                    &lib.json_lines(route.method, &path, &lines, Some("{}")),
                    expected,
                    "{} {path} {lines:?}",
                    route.method
                );
            }
            if device_route {
                assert!(
                    [("POST", "/api/v1/devices"), ("OPTIONS", "/api/v1/libraries/{slug}/uploads"),]
                        .contains(&(route.method, route.path))
                );
                for_devices += 1;
            } else {
                changes += 1;
            }
        }
        assert_eq!((changes, for_devices), (88, 2));
        assert_eq!(lib.journal(), before);
    }

    #[test]
    fn every_answer_of_the_device_path_carries_the_security_headers() {
        let lib = Library::new(vec![member(2, &[("family", Level::Writer)])]);
        let token = bearer(&lib.device(20, 2));
        let other = bearer(&format!("fd1_{}", "1".repeat(64)));
        let cookie = lib.cookie(2);
        let body = format!(
            r#"{{"op_id":"01JDXM00000000000000000001","op":"favorite.set","args":{{"assets":["{}"],"value":true}}}}"#,
            lib.family
        );
        let ops = "/api/v1/libraries/family/ops";
        let timeline = "/api/v1/libraries/family/timeline";
        let answers = [
            (400, lib.send_lines("GET", timeline, &[&token, &other], None)),
            (400, lib.send_lines("GET", timeline, &[&token, &cookie], None)),
            (401, lib.send_lines("GET", "/", &[&other], None)),
            (401, lib.send_lines("POST", ops, &[&other, JSON], Some(&body))),
            (
                404,
                lib.send_lines("GET", "/api/v1/libraries/trips/timeline", &[&token], None),
            ),
            (415, lib.send_lines("POST", ops, &[&token], Some(&body))),
            (200, lib.send_lines("GET", timeline, &[&token], None)),
            (200, lib.send_lines("POST", ops, &[&token, JSON], Some(&body))),
        ];
        for (expected, (status, head, _)) in &answers {
            assert_eq!(status, expected, "{head}");
            let head = head.to_ascii_lowercase();
            for line in [
                "x-content-type-options: nosniff",
                "referrer-policy: no-referrer",
                "cross-origin-resource-policy: same-origin",
                "content-security-policy: default-src 'none';",
            ] {
                assert!(head.contains(line), "{line} missing from {head}");
            }
        }
        assert_eq!(answers.len(), 8);
    }

    #[test]
    fn with_no_login_a_token_is_its_account_and_a_bad_one_is_401_not_the_administrator() {
        let lib = Library::serving(
            vec![(1, Role::Administrator, vec![]), member(2, &[("family", Level::Writer)])],
            true,
            None,
        );
        let token = bearer(&lib.device(20, 2));
        // The control: without a token, --no-login makes anyone the administrator.
        assert_eq!(lib.send_lines("GET", "/api/watch", &[], None).0, 200);

        let by_token = |path: &str| lib.json_lines("GET", path, &[&token], None);
        assert_eq!(
            by_token("/api/watch"),
            (403, serde_json::json!({ "error": "not allowed", "code": "not_allowed" }))
        );
        assert_eq!(by_token("/api/v1/libraries/trips/timeline"), (404, not_found()));
        assert_eq!(by_token("/api/v1/libraries/family/timeline").0, 200);
        let body = format!(
            r#"{{"op_id":"01JDXM00000000000000000001","op":"favorite.set","args":{{"assets":["{}"],"value":true}}}}"#,
            lib.family
        );
        let (status, reply) = lib.json_lines("POST", "/api/v1/libraries/family/ops", &[&token, JSON], Some(&body));
        assert_eq!(status, 200, "{reply}");
        let record = lib.last_record("family");
        assert!(
            record.contains(&format!("\"actor\":\"user:{}\"", AccountId::from_u128(2))),
            "{record}"
        );

        let before = lib.journal();
        let unknown = bearer(&format!("fd1_{}", "0".repeat(64)));
        let mut cases = 0;
        for bad in [unknown.as_str(), "Authorization: Bearer fd1_short", "Authorization: Bearer "] {
            for path in ["/", "/api/v1/libraries", "/api/watch"] {
                assert_eq!(lib.json_lines("GET", path, &[bad], None), log_in_first(), "{path}");
                cases += 1;
            }
            assert_eq!(
                lib.json_lines("POST", "/api/v1/libraries/family/ops", &[bad, JSON], Some(&body)),
                log_in_first()
            );
            cases += 1;
        }
        assert_eq!(cases, 3 * 4);
        assert_eq!(lib.journal(), before);
    }

    #[test]
    fn bearer_with_nothing_after_it_is_a_bad_token_and_not_no_token() {
        // No account: without a token everything is open.
        let lib = Library::new(vec![]);
        assert_eq!(lib.send_lines("GET", "/api/v1/libraries", &[], None).0, 200, "the control");
        let made_up = format!("Cookie: {}=", lib.cookie);
        let both = (
            400,
            serde_json::json!({ "error": "send a session cookie or a device token, not both", "code": "bad_request" }),
        );
        let mut cases = 0;
        // The HTTP parser drops the trailing blanks: each arrives as the scheme alone.
        for bare in [
            "Authorization: Bearer ",
            "Authorization: Bearer",
            "Authorization: bearer    ",
            "Authorization: BEARER \t",
        ] {
            for path in ["/", "/api/v1/libraries"] {
                assert_eq!(lib.json_lines("GET", path, &[bare], None), log_in_first(), "{bare:?} {path}");
                assert_eq!(lib.json_lines("GET", path, &[bare, &made_up], None), both, "{bare:?} {path}");
                cases += 1;
            }
        }
        assert_eq!(cases, 4 * 2);
    }

    #[test]
    fn every_route_of_the_table_is_listed_once_with_its_needs() {
        let listed = routes();
        for (i, a) in listed.iter().enumerate() {
            assert!(
                !listed[i + 1..].iter().any(|b| a.method == b.method && a.path == b.path),
                "{a:?} twice"
            );
        }
        assert_eq!(listed.len(), 195);
    }

    #[test]
    fn the_guest_doors_list_is_the_tables_guest_routes_and_nothing_else() {
        let guest_needs = |r: &Route| matches!(r.needs, Needs::CollectLink | Needs::CollectUpload);
        let door: BTreeSet<(&str, &str)> = routes()
            .iter()
            .filter(|r| guest_path(r.path))
            .map(|r| (r.method, r.path))
            .collect();
        let guests: BTreeSet<(&str, &str)> = routes()
            .iter()
            .filter(|r| {
                guest_needs(r)
                    || (r.method == "POST" && r.path == "/c/guest")
                    // The guests' page and its files.
                    || (r.method == "GET" && (r.path == "/c" || r.path == "/c/assets/{file}"))
            })
            .map(|r| (r.method, r.path))
            .collect();
        assert!(!door.is_empty());
        assert_eq!(door, guests, "a route is at the guests' door only if it is a guest route");
        // No route that needs an account, a session or a device is under /c.
        for route in routes().iter().filter(|r| guest_path(r.path)) {
            assert!(
                guest_needs(route) || matches!(route.needs, Needs::Nothing),
                "{} {} needs {:?}",
                route.method,
                route.path,
                route.needs
            );
        }
        assert!(!guest_path("/cx") && !guest_path("/api/v1/c/guest") && guest_path("/c") && guest_path("/c/guest"));
    }
}
