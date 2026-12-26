//! Invitations, joining with one, and reset links (OpenSpec change `family-and-friends`).
//!
//! An administrator makes, lists, reads again and takes back invitations, and makes reset links;
//! the guard has already refused anyone else. These handlers check one thing of their own: a
//! reset link and an invitation for an administrator need the administrator's own password again
//! (`current`, [`current_again`]).
//! Whoever holds a link joins or sets a password without a session: the token in the body is the
//! credential, checked here as a login checks a password, and wrong ones are slowed as wrong
//! passwords are, under one throttle key per address for every link. A token is never in a path
//! or a query and never printed; it is answered only when an invitation is made, or a member's
//! read again while it is live, and when a reset link is made. `links.json` is written only on the
//! writer thread, and the copy [`App::links`] reads is replaced in the same job.

use crate::admin::{current_of, grants_of, parse_object, role_of, string_of};
use crate::auth::{Identity, now};
use crate::interim::Peer;
use crate::login::{
    bad_request, client_addr, current_again, from_https, hash, no_content, parse_strings, refusal, session_opened, too_many,
};
use crate::serve::{App, Failure, Path, fail_stop, only_keys};
use crate::throttle::Verdict;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::header::{self, HeaderValue};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::Instance;
use fotela_core::accounts::{check_login, check_name, check_password, usable};
#[cfg(unix)]
use fotela_core::links::NoFirstLink;
use fotela_core::links::{
    Join, LinkRefusal, NewInvitation, invitation_token, invitation_views, link_token_hash, live_invitation, live_reset,
    new_link_token,
};
use fotela_core::{Error, Fixable};
use fotela_protocol::family::KINDS;
use fotela_protocol::{AccountId, GroupId, Level, LinkId, MemberId, Role, Timestamp};
use std::net::IpAddr;
use std::sync::Arc;

/// What an invitation's token starts with.
const INVITATION_PREFIX: &str = "fi1_";
/// What a reset link's token starts with.
const RESET_PREFIX: &str = "fr1_";
/// The throttle's login part for every link: no login name can be it.
const LINK_KEY: &str = "\u{0}link";
/// The one answer for a link that was used, has ended, was taken back or never existed.
const DEAD_LINK: &str = "this link does not work";

fn abandoned() -> Response {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into()).into_response()
}

fn answer(status: StatusCode, body: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// A failure as an answer; the 503 of a full hashing queue says when to come back, as a login's does.
fn failed(failure: Failure) -> Response {
    let busy = failure.0 == StatusCode::SERVICE_UNAVAILABLE;
    let mut response = failure.into_response();
    if busy {
        response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(1u64));
    }
    response
}

/// The status a link refusal is answered with; a dead link always with the one text.
fn link_refusal(r: &LinkRefusal) -> Response {
    let status = match r {
        LinkRefusal::BadName
        | LinkRefusal::NoSuchLibrary(_)
        | LinkRefusal::NoSuchGroup
        | LinkRefusal::NoSuchMember
        | LinkRefusal::BadKind
        | LinkRefusal::BadEnd => StatusCode::BAD_REQUEST,
        LinkRefusal::NoSuchLink | LinkRefusal::NoSuchAccount | LinkRefusal::DeadLink => StatusCode::NOT_FOUND,
        LinkRefusal::AccountNotUsable | LinkRefusal::NoSlug => StatusCode::CONFLICT,
        LinkRefusal::Account(r) => return refusal(r).into_response(),
    };
    let text = match r {
        LinkRefusal::DeadLink => DEAD_LINK.to_owned(),
        other => other.to_string(),
    };
    Failure(status, text.into()).into_response()
}

/// A dead link: counted against the address, then answered 404.
fn dead_link(app: &App, addr: IpAddr) -> Response {
    app.login.throttle.failed(addr, LINK_KEY, app.auth.now_ms());
    link_refusal(&LinkRefusal::DeadLink)
}

/// The answer that makes the address wait, when it must.
fn throttled(app: &App, addr: IpAddr) -> Option<Response> {
    match app.login.throttle.check(addr, LINK_KEY, app.auth.now_ms()) {
        Verdict::Wait { ms } => Some(too_many(ms)),
        Verdict::Go => None,
    }
}

/// Whether `token` is `prefix` and 64 lower-case hexadecimal characters: anything else is dead
/// without being looked up.
fn shaped(token: &str, prefix: &str) -> bool {
    token.len() == prefix.len() + 64
        && token.starts_with(prefix)
        && token[prefix.len()..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The reset link with this token that works now: live, and for an account that can still be
/// used (`Instance::reset_use` refuses the others as dead, so looking says the same).
fn working_reset(app: &App, token: &str) -> bool {
    let now = now();
    let accounts = app.auth.accounts();
    live_reset(&app.links(), token, now).is_some_and(|link| {
        accounts
            .accounts
            .iter()
            .any(|a| Some(&a.account_id) == link.account_id.as_ref() && usable(a, now))
    })
}

/// On the writer thread: make every library the instance has and the server does not yet know
/// known to it, as [`App::add_library`] does for one just made.
fn known_libraries(app: &App, inst: &Instance) {
    let known = app.libraries.now();
    for doc in inst.libraries() {
        if !known.iter().any(|l| l.library_id == doc.library_id) {
            app.add_library(doc.clone(), inst.upload_desk());
        }
    }
}

/// On the writer thread, after a refusal or a failure that may have written `links.json` all the
/// same: the copy [`App::links`] reads is read again. A document that cannot be read now leaves
/// the copy as it was; the next write reads the file itself.
fn links_again(app: &App, inst: &Instance) {
    match inst.links() {
        Ok(doc) => app.replace_links(doc),
        Err(e) => eprintln!("error: {e}"),
    }
}

/// `null` (none), or a time as the documents write it (`2027-01-31T00:00:00Z`).
fn time_of(value: &serde_json::Value, name: &str) -> Result<Option<Timestamp>, String> {
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => Timestamp::parse(s)
            .map(Some)
            .ok_or_else(|| format!("\"{name}\" is not a time such as 2027-01-31T00:00:00Z")),
        _ => Err(format!("\"{name}\" is not a time or null")),
    }
}

fn by_of(identity: &Identity) -> Option<AccountId> {
    match identity {
        Identity::Account(account) => Some(account.account_id.clone()),
        Identity::Open => None,
    }
}

/// The invitation `id` as shown now, never with its token.
fn view_of(app: &App, id: &LinkId) -> Option<fotela_core::links::InvitationView> {
    let id = id.to_string();
    invitation_views(&app.links(), &app.auth.accounts(), &app.auth.libraries(), now())
        .into_iter()
        .find(|v| v.link_id == id)
}

/// What `POST /api/v1/invitations` asks, the token aside.
struct Asked {
    name: String,
    role: Role,
    grants: Vec<(String, Level)>,
    groups: Vec<GroupId>,
    own_library: bool,
    ends: Option<Timestamp>,
    account_ends: Option<Timestamp>,
    relation: Option<(String, MemberId)>,
    current: Option<String>,
}

fn parse_invitation(body: &[u8]) -> Result<Asked, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let serde_json::Value::Object(object) = value else {
        return Err("the body is not a JSON object".into());
    };
    only_keys(
        &object,
        &[
            "name",
            "role",
            "grants",
            "groups",
            "own_library",
            "ends",
            "account_ends",
            "relation",
            "current",
        ],
    )?;
    let get = |name: &str| object.get(name).ok_or(format!("\"{name}\" is missing"));
    let own_library = match object.get("own_library") {
        None => true,
        Some(v) => v.as_bool().ok_or("\"own_library\" is not true or false")?,
    };
    let relation = object.get("relation").map(relation_of).transpose()?;
    Ok(Asked {
        name: string_of(get("name")?, "name")?,
        role: role_of(get("role")?)?,
        grants: object.get("grants").map(grants_of).transpose()?.unwrap_or_default(),
        groups: object.get("groups").map(groups_of).transpose()?.unwrap_or_default(),
        own_library,
        ends: object.get("ends").map(|v| time_of(v, "ends")).transpose()?.flatten(),
        account_ends: object
            .get("account_ends")
            .map(|v| time_of(v, "account_ends"))
            .transpose()?
            .flatten(),
        relation,
        current: current_of(&object)?,
    })
}

/// `{"kind", "of"}`: one of the five kinds, and a member id.
fn relation_of(value: &serde_json::Value) -> Result<(String, MemberId), String> {
    const BAD: &str = "\"relation\" is not {\"kind\": a kind of relation, \"of\": a member id}";
    let serde_json::Value::Object(object) = value else {
        return Err(BAD.into());
    };
    only_keys(object, &["kind", "of"])?;
    let kind = object.get("kind").and_then(|v| v.as_str()).ok_or(BAD)?;
    if !KINDS.contains(&kind) {
        return Err(BAD.into());
    }
    let of = object
        .get("of")
        .and_then(|v| v.as_str())
        .and_then(|s| MemberId::parse(s).ok())
        .ok_or(BAD)?;
    Ok((kind.to_owned(), of))
}

/// `["<group id>", ...]`.
fn groups_of(value: &serde_json::Value) -> Result<Vec<GroupId>, String> {
    let list = value.as_array().ok_or("\"groups\" is not a list of group ids")?;
    list.iter()
        .map(|v| {
            v.as_str()
                .and_then(|s| GroupId::parse(s).ok())
                .ok_or_else(|| "\"groups\" is not a list of group ids".to_owned())
        })
        .collect()
}

/// `GET /api/v1/invitations`: every invitation, newest first, never a token.
pub(crate) async fn list(State(app): State<Arc<App>>) -> Response {
    let views = invitation_views(&app.links(), &app.auth.accounts(), &app.auth.libraries(), now());
    answer(StatusCode::OK, serde_json::json!({ "invitations": views }))
}

/// `POST /api/v1/invitations` `{"name", "role", "grants"?, "groups"?, "own_library"?, "ends"?, "account_ends"?, "relation"?, "current"?}`:
/// a new invitation, and its token, which the page makes a link of. One for an administrator needs
/// `current`, the asking administrator's own password.
pub(crate) async fn create(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let asked = match parse_invitation(&body) {
        Ok(asked) => asked,
        Err(message) => return bad_request(message),
    };
    if asked.own_library
        && let Err(fixed) = app.refuse_fixed(Fixable::Libraries)
    {
        return fixed.into_response();
    }
    if asked.role == Role::Administrator
        && let Some(refusal) = current_again(&app, &identity, &peer, &headers, asked.current).await
    {
        return refusal;
    }
    let token = match new_link_token(INVITATION_PREFIX) {
        Ok(token) => token,
        Err(e) => return Failure::from(e).into_response(),
    };
    let new = NewInvitation {
        by: by_of(&identity),
        token: token.clone(),
        name: asked.name,
        role: asked.role,
        grants: asked.grants,
        groups: asked.groups,
        own_library: asked.own_library,
        ends: asked.ends,
        account_ends: asked.account_ends,
        relation: asked.relation,
    };
    let writer = app.writer.clone();
    let shared = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.invitation_create(new)?.map(|(doc, id)| {
                shared.replace_links(doc);
                id
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(id))) => match view_of(&app, &id) {
            Some(view) => answer(StatusCode::CREATED, serde_json::json!({ "invitation": view, "token": token })),
            None => abandoned(),
        },
        Ok(Ok(Err(r))) => link_refusal(&r),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned(),
    }
}

/// `GET /api/v1/invitations/{link_id}`: one invitation, and its token while it is live. An
/// administrator's is answered only when it is made: read again here, it would give an
/// administrator away without the password that making it asks for.
pub(crate) async fn read(State(app): State<Arc<App>>, Path(link_id): Path<String>) -> Response {
    let Ok(id) = LinkId::parse(&link_id) else {
        return link_refusal(&LinkRefusal::NoSuchLink);
    };
    let Some(view) = view_of(&app, &id) else {
        return link_refusal(&LinkRefusal::NoSuchLink);
    };
    let shown_again = view.role != Role::Administrator;
    let mut body = serde_json::json!({ "invitation": view });
    if shown_again && let Some(token) = invitation_token(&app.links(), &app.auth.accounts(), &id, now()) {
        body["token"] = token.into();
    }
    answer(StatusCode::OK, body)
}

/// `POST /api/v1/invitations/{link_id}/remove` `{}`: take an invitation back; its token is forgotten.
pub(crate) async fn withdraw(State(app): State<Arc<App>>, Path(link_id): Path<String>, body: Bytes) -> Response {
    let Ok(id) = LinkId::parse(&link_id) else {
        return link_refusal(&LinkRefusal::NoSuchLink);
    };
    if let Err(message) = parse_object(&body, &[]) {
        return bad_request(message);
    }
    let writer = app.writer.clone();
    let shared = app.clone();
    let target = id.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| Ok(inst.invitation_withdraw(&target)?.map(|doc| shared.replace_links(doc))))
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => match view_of(&app, &id) {
            Some(view) => answer(StatusCode::OK, serde_json::json!({ "invitation": view })),
            None => abandoned(),
        },
        Ok(Ok(Err(r))) => link_refusal(&r),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned(),
    }
}

/// `POST /api/v1/accounts/{account_id}/reset` `{"current"?}`: a reset link for an account that can
/// be used, with `current`, the asking administrator's own password. Its token is answered this
/// once; only its hash is kept.
pub(crate) async fn reset_create(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(id) = AccountId::parse(&account_id) else {
        return link_refusal(&LinkRefusal::NoSuchAccount);
    };
    let current = match parse_object(&body, &["current"]).and_then(|object| current_of(&object)) {
        Ok(current) => current,
        Err(message) => return bad_request(message),
    };
    if let Some(refusal) = current_again(&app, &identity, &peer, &headers, current).await {
        return refusal;
    }
    let token = match new_link_token(RESET_PREFIX) {
        Ok(token) => token,
        Err(e) => return Failure::from(e).into_response(),
    };
    let token_hash = link_token_hash(&token);
    let by = by_of(&identity);
    let writer = app.writer.clone();
    let shared = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.reset_create(&id, by, token_hash)?.map(|(doc, link_id)| {
                let ends = doc.links.iter().find(|l| l.link_id == link_id).and_then(|l| l.ends);
                shared.replace_links(doc);
                ends
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(Some(ends)))) => answer(StatusCode::CREATED, serde_json::json!({ "token": token, "ends": ends })),
        Ok(Ok(Ok(None))) => abandoned(),
        Ok(Ok(Err(r))) => link_refusal(&r),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned(),
    }
}

/// The reset link with which the first administrator sets their first password, for whoever runs the
/// server (`operator.rs`): its token, answered this once, and when it ends. `Ok(Err)`: none was made.
#[cfg(unix)]
pub(crate) async fn first_link(app: &Arc<App>) -> Result<Result<(String, Timestamp), NoFirstLink>, Failure> {
    let token = new_link_token(RESET_PREFIX)?;
    let token_hash = link_token_hash(&token);
    let shared = app.clone();
    let made = tokio::task::spawn_blocking(move || {
        let writer = shared.writer.clone();
        writer.run(move |inst| {
            Ok(inst.first_link(token_hash)?.map(|(doc, ends)| {
                shared.replace_links(doc);
                ends
            }))
        })
    })
    .await;
    match made {
        Ok(Ok(made)) => Ok(made.map(|ends| (token, ends))),
        Ok(Err(e)) => Err(fail_stop(app, &e)),
        Err(e) => Err(Failure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string().into())),
    }
}

/// `POST /api/join/look` `{"token"}`: the name a live invitation carries, and nothing else.
pub(crate) async fn join_look(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let [token] = match parse_strings(&body, ["token"]) {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
    let addr = client_addr(&app, peer, &headers);
    if let Some(wait) = throttled(&app, addr) {
        return wait;
    }
    if !shaped(&token, INVITATION_PREFIX) {
        return dead_link(&app, addr);
    }
    let name = live_invitation(&app.links(), &app.auth.accounts(), &token, now()).map(|l| l.name.clone().unwrap_or_default());
    match name {
        Some(name) => answer(StatusCode::OK, serde_json::json!({ "name": name })),
        None => dead_link(&app, addr),
    }
}

/// `POST /api/join` `{"token", "login", "name", "password"}`: make the account a live invitation
/// is for, and its library of its own when the invitation says so; answered as a login is, 201.
pub(crate) async fn join(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { addr: peer, local, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let [token, login, name, password] = match parse_strings(&body, ["token", "login", "name", "password"]) {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
    let addr = client_addr(&app, peer, &headers);
    if let Some(wait) = throttled(&app, addr) {
        return wait;
    }
    if !shaped(&token, INVITATION_PREFIX) || live_invitation(&app.links(), &app.auth.accounts(), &token, now()).is_none() {
        return dead_link(&app, addr);
    }
    let checked = check_login(&login).and_then(|login| {
        check_name(&name)?;
        check_password(&password)?;
        Ok(login)
    });
    let login = match checked {
        Ok(login) => login,
        Err(r) => return refusal(&r).into_response(),
    };
    let password_hash = match hash(&app, password).await {
        Ok(phc) => phc,
        Err(failure) => return failed(failure),
    };
    // Joining may make a library, which only a holder of the job desk may.
    let Ok(hold) = app.jobs.hold() else {
        let mut response = Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "the server is busy with another job; try again in a moment".into(),
        )
        .into_response();
        response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(5u64));
        return response;
    };
    let join = Join {
        token,
        login,
        name,
        password_hash,
    };
    // A blocking thread of its own: a client that goes away leaves no account or library the
    // writer made and the server does not know.
    let shared = app.clone();
    let made = tokio::task::spawn_blocking(move || {
        let _hold = hold;
        let app = shared.clone();
        shared.writer.run_mut(move |inst| {
            // Answered whatever happens, so that the writer goes on: what went wrong is this
            // request's.
            let joined = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Ok::<_, Error>(inst.join(join)?.map(|joined| {
                    if let Some(doc) = joined.library {
                        app.add_library(doc, inst.upload_desk());
                    }
                    let account = joined
                        .accounts
                        .accounts
                        .iter()
                        .find(|a| a.account_id == joined.account_id)
                        .cloned();
                    app.auth.replace(joined.accounts);
                    app.replace_links(joined.links);
                    if let Some(family) = joined.family {
                        app.replace_family(family);
                    }
                    // Made here, in the writer's order: a disabling or a removal written after
                    // this ends it as it ends every other session of the account.
                    account.map(|account| {
                        let session = app.auth.sessions().create(&account, app.auth.now_ms());
                        (account, session)
                    })
                }))
            }))
            .unwrap_or_else(|_| Err(Error::Environment("the account could not be made".into())));
            // A try that failed or was refused may have made the library of one's own, or
            // recorded it on the invitation, before it stopped; a later try reuses that library
            // and does not answer it as made. The server knows both whatever comes next.
            let done = matches!(joined, Ok(Ok(Some(_))));
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                known_libraries(&app, inst);
                // The member may have been written before a later step failed.
                match inst.family() {
                    Ok(doc) => app.replace_family(doc),
                    Err(e) => eprintln!("error: {e}"),
                }
                if !done {
                    links_again(&app, inst);
                    // The account may have been written before marking the invitation used failed.
                    match inst.accounts() {
                        Ok(doc) => app.auth.replace(doc),
                        Err(e) => eprintln!("error: {e}"),
                    }
                }
            }));
            Ok(joined)
        })
    })
    .await;
    match made {
        Ok(Ok(Ok(Ok(Some((account, session)))))) => {
            let mut response = session_opened(&app, &account, &session, from_https(&headers), local.port());
            *response.status_mut() = StatusCode::CREATED;
            response
        }
        Ok(Ok(Ok(Ok(None)))) => abandoned(),
        Ok(Ok(Ok(Err(LinkRefusal::DeadLink)))) => dead_link(&app, addr),
        Ok(Ok(Ok(Err(r)))) => link_refusal(&r),
        Ok(Ok(Err(Error::Rejected(message)))) => bad_request(message),
        Ok(Ok(Err(e @ Error::LookOnly))) => Failure::from(e).into_response(),
        Ok(Ok(Err(e))) => {
            // Said to whoever runs the server; the person joining has no session and is told
            // nothing about it.
            eprintln!("error: joining with an invitation: {e}");
            Failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "the account could not be made; try again in a moment".into(),
            )
            .into_response()
        }
        // Only a writer that had stopped before.
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned(),
    }
}

/// `POST /api/reset/look` `{"token"}`: 204 while the reset link works.
pub(crate) async fn reset_look(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let [token] = match parse_strings(&body, ["token"]) {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
    let addr = client_addr(&app, peer, &headers);
    if let Some(wait) = throttled(&app, addr) {
        return wait;
    }
    if !shaped(&token, RESET_PREFIX) || !working_reset(&app, &token) {
        return dead_link(&app, addr);
    }
    no_content(None)
}

/// `POST /api/reset` `{"token", "password"}`: set the password of the account a live reset link
/// is for, once; every session and device of the account ends.
pub(crate) async fn reset(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let [token, password] = match parse_strings(&body, ["token", "password"]) {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
    let addr = client_addr(&app, peer, &headers);
    if let Some(wait) = throttled(&app, addr) {
        return wait;
    }
    if !shaped(&token, RESET_PREFIX) || !working_reset(&app, &token) {
        return dead_link(&app, addr);
    }
    if let Err(r) = check_password(&password) {
        return refusal(&r).into_response();
    }
    let password_hash = match hash(&app, password).await {
        Ok(phc) => phc,
        Err(failure) => return failed(failure),
    };
    let writer = app.writer.clone();
    let shared = app.clone();
    // As in `admin::change`: the new documents and the end of the sessions take effect on the
    // writer thread, in order, whether or not the client waits. The device tokens went with the
    // password, in the document.
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| match inst.reset_use(&token, password_hash)? {
            Ok((accounts, links, id)) => {
                shared.auth.replace(accounts);
                shared.replace_links(links);
                shared.auth.sessions().end_account(&id, None);
                Ok(Ok(()))
            }
            // The link may have been marked used before the password was refused.
            Err(r) => {
                links_again(&shared, inst);
                Ok(Err(r))
            }
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => no_content(None),
        Ok(Ok(Err(LinkRefusal::DeadLink))) => dead_link(&app, addr),
        Ok(Ok(Err(r))) => link_refusal(&r),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned(),
    }
}

/// Every `every_ms`, from the start: erase the tokens of invitations that have ended and drop
/// the links that ended long ago (`Instance::links_tidy`), replacing [`App::links`] when it wrote.
/// A failure is printed and the next round comes all the same; it never stops the writer.
pub(crate) fn tidy_every(app: Arc<App>, every_ms: u64) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(every_ms.max(1)));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let shared = app.clone();
            let writer = app.writer.clone();
            let done = tokio::task::spawn_blocking(move || {
                writer.run(move |inst| {
                    Ok(match inst.links_tidy() {
                        Ok(Some(doc)) => {
                            shared.replace_links(doc);
                            Ok(())
                        }
                        Ok(None) => Ok(()),
                        Err(e) => Err(e.to_string()),
                    })
                })
            })
            .await;
            match done {
                Ok(Ok(Ok(()))) | Err(_) => {}
                Ok(Ok(Err(message))) => eprintln!("error: tidying the invitations and reset links: {message}"),
                Ok(Err(e)) => eprintln!("error: tidying the invitations and reset links: {e}"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::tests::Library;

    #[test]
    fn a_library_the_writer_made_without_telling_the_server_becomes_known_to_it_after_a_join() {
        let lib = Library::new(vec![]);
        let app = lib.app.clone();
        let shared = app.clone();
        // As a join that made the library of one's own and then failed leaves it.
        app.writer
            .run_mut(move |inst| {
                inst.create_library("ben", None)?;
                assert!(shared.libraries.find("ben").is_none());
                known_libraries(&shared, inst);
                Ok(())
            })
            .unwrap();
        let found = app.libraries.find("ben").expect("the server knows the library");
        assert!(app.uploads().library(found.slug.as_str()).unwrap().is_some());
        let before = app.libraries.now().len();
        let shared = app.clone();
        app.writer
            .run(move |inst| {
                known_libraries(&shared, inst);
                Ok(())
            })
            .unwrap();
        assert_eq!(app.libraries.now().len(), before, "each library is known once");
    }
}
