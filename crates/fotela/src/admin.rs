//! The administrator's account routes, and an account's own name.
//!
//! The guard has already refused anyone who is not an administrator (anyone
//! not logged in, for the name). These handlers check one thing of their own:
//! before a password is set or an administrator made, the administrator's own
//! password is asked again (`current`, [`current_again`]).
//! The document is written only on the writer thread, and the copy the guard
//! reads is replaced in the same closure.

use crate::auth::Identity;
use crate::interim::Peer;
use crate::login::{asked_account, current_again, hash, refusal, unproved};
use crate::serve::{App, Failure, Path, fail_stop, only_keys};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::Error;
use fotela_core::accounts::{self, AccountChange, AccountView, NewAccount, check_login, check_name, check_password};
use fotela_protocol::{AccountId, AccountsDoc, Level, Role, Timestamp};
use std::sync::Arc;

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

fn bad_request(message: String) -> Response {
    Failure(StatusCode::BAD_REQUEST, message.into()).into_response()
}

fn answer(status: StatusCode, body: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn view_of(app: &App, id: &AccountId) -> Option<AccountView> {
    let id = id.to_string();
    accounts::views(&app.auth.accounts(), &app.auth.libraries())
        .into_iter()
        .find(|v| v.account_id == id)
}

/// A JSON object whose keys are all among `known`.
pub(crate) fn parse_object(body: &[u8], known: &[&str]) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let serde_json::Value::Object(object) = value else {
        return Err("the body is not a JSON object".into());
    };
    only_keys(&object, known)?;
    Ok(object)
}

pub(crate) fn string_of(value: &serde_json::Value, name: &str) -> Result<String, String> {
    match value {
        serde_json::Value::String(s) => Ok(s.clone()),
        _ => Err(format!("\"{name}\" is not a string")),
    }
}

pub(crate) fn role_of(value: &serde_json::Value) -> Result<Role, String> {
    match value.as_str() {
        Some("administrator") => Ok(Role::Administrator),
        Some("member") => Ok(Role::Member),
        _ => Err("\"role\" is not \"administrator\" or \"member\"".into()),
    }
}

/// `null`, or a time as the document writes it (`2027-01-31T00:00:00Z`).
fn ends_of(value: &serde_json::Value) -> Result<Option<Timestamp>, String> {
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) => Timestamp::parse(s)
            .map(Some)
            .ok_or_else(|| "\"ends\" is not a time such as 2027-01-31T00:00:00Z".into()),
        _ => Err("\"ends\" is not a time or null".into()),
    }
}

/// `"new_owners"`: library slugs and the account that becomes each one's owner.
fn new_owners_of(value: &serde_json::Value) -> Result<Vec<(String, AccountId)>, String> {
    let list = value.as_array().ok_or("\"new_owners\" is not a list")?;
    let mut owners = Vec::with_capacity(list.len());
    for item in list {
        let object = item.as_object().ok_or("a new owner is not a JSON object")?;
        only_keys(object, &["library", "account_id"])?;
        let library = string_of(object.get("library").ok_or("a new owner has no \"library\"")?, "library")?;
        let id = string_of(
            object.get("account_id").ok_or("a new owner has no \"account_id\"")?,
            "account_id",
        )?;
        let id = AccountId::parse(&id).map_err(|_| "a new owner's \"account_id\" is not an account id".to_owned())?;
        owners.push((library, id));
    }
    Ok(owners)
}

pub(crate) fn grants_of(value: &serde_json::Value) -> Result<Vec<(String, Level)>, String> {
    let list = value.as_array().ok_or("\"grants\" is not a list")?;
    let mut grants = Vec::with_capacity(list.len());
    for item in list {
        let object = item.as_object().ok_or("a grant is not a JSON object")?;
        only_keys(object, &["library", "level"])?;
        let library = string_of(object.get("library").ok_or("a grant has no \"library\"")?, "library")?;
        let level = match object.get("level").and_then(|v| v.as_str()) {
            Some("reader") => Level::Reader,
            Some("writer") => Level::Writer,
            Some("owner") => Level::Owner,
            Some(_) => return Err("a grant's \"level\" is not \"reader\", \"writer\" or \"owner\"".into()),
            None => return Err("a grant has no \"level\" that is a string".into()),
        };
        grants.push((library, level));
    }
    Ok(grants)
}

/// `GET /api/v1/accounts`: every account, never a hash.
pub(crate) async fn list(State(app): State<Arc<App>>) -> Response {
    let views = accounts::views(&app.auth.accounts(), &app.auth.libraries());
    answer(StatusCode::OK, serde_json::json!({ "accounts": views }))
}

/// `"current"`, the administrator's own password, when the body has it.
pub(crate) fn current_of(object: &serde_json::Map<String, serde_json::Value>) -> Result<Option<String>, String> {
    object.get("current").map(|v| string_of(v, "current")).transpose()
}

/// Whether `role` makes the account `id` an administrator that is not one in `doc`.
fn makes_administrator(doc: &AccountsDoc, id: &AccountId, role: Option<Role>) -> bool {
    let is_one = (doc.accounts.iter()).any(|a| &a.account_id == id && a.role == Role::Administrator);
    role == Some(Role::Administrator) && !is_one
}

/// `POST /api/v1/accounts` `{"login", "name", "role", "password", "current"?}`: a new account.
/// An administrator needs `current`, the asking administrator's own password.
pub(crate) async fn create(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let object = match parse_object(&body, &["login", "name", "role", "password", "current"]) {
        Ok(object) => object,
        Err(message) => return bad_request(message),
    };
    let fields = (|| {
        let get = |name: &str| object.get(name).ok_or(format!("\"{name}\" is missing"));
        Ok::<_, String>((
            string_of(get("login")?, "login")?,
            string_of(get("name")?, "name")?,
            role_of(get("role")?)?,
            string_of(get("password")?, "password")?,
            current_of(&object)?,
        ))
    })();
    let (login, name, role, password, current) = match fields {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
    if role == Role::Administrator
        && let Some(refusal) = current_again(&app, &identity, &peer, &headers, current).await
    {
        return refusal;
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
        Err(failure) => return failure.into_response(),
    };
    let new = NewAccount {
        login,
        name,
        role,
        password_hash,
    };
    let writer = app.writer.clone();
    let shared = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.account_create(new)?.map(|(doc, id)| {
                shared.auth.replace(doc);
                id
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(id))) => match view_of(&app, &id) {
            Some(view) => answer(StatusCode::CREATED, serde_json::json!({ "account": view })),
            None => abandoned().into_response(),
        },
        Ok(Ok(Err(r))) => refusal(&r).into_response(),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned().into_response(),
    }
}

/// `POST /api/v1/accounts/{account_id}`: change what the body names; an empty object changes
/// nothing. `"ends"` is a time (`…Z`) or `null`, which takes the end away. Setting a password and
/// making an administrator need `"current"`, the asking administrator's own password.
pub(crate) async fn change(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    Path(account_id): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(id) = AccountId::parse(&account_id) else {
        return Failure(StatusCode::NOT_FOUND, "no such account".into()).into_response();
    };
    let known = ["name", "role", "disabled", "password", "grants", "ends", "current"];
    let object = match parse_object(&body, &known) {
        Ok(object) => object,
        Err(message) => return bad_request(message),
    };
    let mut change = AccountChange::default();
    let mut password = None;
    let mut current = None;
    let parsed = (|| {
        if let Some(v) = object.get("name") {
            change.name = Some(string_of(v, "name")?);
        }
        if let Some(v) = object.get("role") {
            change.role = Some(role_of(v)?);
        }
        if let Some(v) = object.get("disabled") {
            change.disabled = Some(v.as_bool().ok_or("\"disabled\" is not true or false")?);
        }
        if let Some(v) = object.get("password") {
            password = Some(string_of(v, "password")?);
        }
        if let Some(v) = object.get("grants") {
            change.grants = Some(grants_of(v)?);
        }
        if let Some(v) = object.get("ends") {
            change.ends = Some(ends_of(v)?);
        }
        current = current_of(&object)?;
        Ok::<_, String>(())
    })();
    if let Err(message) = parsed {
        return bad_request(message);
    }
    // While the server is look only an account can be turned off or on, and no more. Said before the
    // password is asked for, and once more on the writer thread.
    let more_than_off = object.keys().any(|key| key != "disabled");
    if more_than_off && app.look_only.is_on() {
        return Failure::from(Error::LookOnly).into_response();
    }
    let needed = password.is_some() || makes_administrator(&app.auth.accounts(), &id, change.role);
    if needed && let Some(refusal) = current_again(&app, &identity, &peer, &headers, current).await {
        return refusal;
    }
    // What this request would have been refused with, had it needed to say who asks.
    let unasked = asked_account(&app, &identity)
        .filter(|_| !needed)
        .and_then(|account| unproved(&app, account, &peer, &headers));
    if let Some(password) = password {
        if let Err(r) = check_password(&password) {
            return refusal(&r).into_response();
        }
        change.password_hash = match hash(&app, password).await {
            Ok(phc) => Some(phc),
            Err(failure) => return failure.into_response(),
        };
    }
    let writer = app.writer.clone();
    let shared = app.clone();
    let target = id.clone();
    // As in `login::change_password`: the new document and the end of the
    // sessions take effect on the writer thread, in order, whether or not the
    // client waits.
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            if more_than_off && inst.look_only().is_on() {
                return Err(Error::LookOnly);
            }
            // Read on the writer thread, before the change, so that no other change comes
            // between: an administrator when the request came may be a member by now.
            if let Some(refusal) = unasked
                && makes_administrator(&shared.auth.accounts(), &target, change.role)
            {
                return Ok(Err(refusal));
            }
            // An account whose end has passed keeps nothing from before it: a new end, or
            // none, lets it log in again, but its old sessions stay ended.
            let now = crate::auth::now();
            let ended = shared
                .auth
                .accounts()
                .accounts
                .iter()
                .any(|a| a.account_id == target && a.ends.is_some_and(|end| end <= now));
            let ends_sessions = change.disabled == Some(true)
                || change.password_hash.is_some()
                || matches!(change.ends, Some(Some(end)) if end <= now)
                || (ended && change.ends.is_some());
            let changed = inst.account_change(&target, change)?.map(|doc| {
                shared.auth.replace(doc);
                if ends_sessions {
                    shared.auth.sessions().end_account(&target, None);
                    // A code the account made before does not come back with it either.
                    shared.device_codes.cancel(&target);
                }
            });
            Ok(changed.map_err(|r| refusal(&r)))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => match view_of(&app, &id) {
            Some(view) => answer(StatusCode::OK, serde_json::json!({ "account": view })),
            None => abandoned().into_response(),
        },
        Ok(Ok(Err(failure))) => failure.into_response(),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned().into_response(),
    }
}

/// `POST /api/v1/accounts/{account_id}/remove` `{"new_owners"?: [{"library", "account_id"}]}`:
/// remove an account; it stays listed with its id and name, and its login is free again.
pub(crate) async fn remove(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(account_id): Path<String>,
    body: Bytes,
) -> Response {
    let Ok(id) = AccountId::parse(&account_id) else {
        return Failure(StatusCode::NOT_FOUND, "no such account".into()).into_response();
    };
    let object = match parse_object(&body, &["new_owners"]) {
        Ok(object) => object,
        Err(message) => return bad_request(message),
    };
    let new_owners = match object.get("new_owners").map(new_owners_of) {
        None => Vec::new(),
        Some(Ok(owners)) => owners,
        Some(Err(message)) => return bad_request(message),
    };
    let by = match identity {
        Identity::Account(account) => Some(account.account_id.clone()),
        Identity::Open => None,
    };
    let writer = app.writer.clone();
    let shared = app.clone();
    let target = id.clone();
    // As in `change`: the new document and the end of the sessions take effect
    // on the writer thread, in order, whether or not the client waits.
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.account_remove(&target, by.as_ref(), new_owners)?.map(|doc| {
                shared.auth.replace(doc);
                shared.auth.sessions().end_account(&target, None);
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => match view_of(&app, &id) {
            Some(view) => answer(StatusCode::OK, serde_json::json!({ "account": view })),
            None => abandoned().into_response(),
        },
        Ok(Ok(Err(r))) => refusal(&r).into_response(),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned().into_response(),
    }
}

/// `POST /api/v1/account/name` `{"name"}`: change one's own name, and nothing else.
pub(crate) async fn own_name(State(app): State<Arc<App>>, Extension(identity): Extension<Identity>, body: Bytes) -> Response {
    let object = match parse_object(&body, &["name"]) {
        Ok(object) => object,
        Err(message) => return bad_request(message),
    };
    let name = match object
        .get("name")
        .ok_or("\"name\" is missing".to_owned())
        .and_then(|v| string_of(v, "name"))
    {
        Ok(name) => name,
        Err(message) => return bad_request(message),
    };
    let Identity::Account(account) = identity else {
        return bad_request("log in to change a name".into());
    };
    let id = account.account_id.clone();
    let change = AccountChange {
        name: Some(name),
        ..Default::default()
    };
    let writer = app.writer.clone();
    let shared = app.clone();
    let target = id.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| Ok(inst.account_change(&target, change)?.map(|doc| shared.auth.replace(doc))))
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => match view_of(&app, &id) {
            Some(view) => answer(StatusCode::OK, serde_json::json!({ "account": view })),
            None => abandoned().into_response(),
        },
        Ok(Ok(Err(r))) => refusal(&r).into_response(),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned().into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::tests::Library;
    use fotela_core::accounts::{PasswordCost, hash_password};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn an_administrator_made_a_member_while_the_request_waited_is_not_made_one_again_without_the_password() {
        let lib = Library::new(vec![]);
        let cost = PasswordCost {
            memory_kib: 64,
            passes: 1,
        };
        let password_hash = hash_password("a long password", cost).unwrap();
        let administrator = |login: &str| NewAccount {
            login: login.into(),
            name: login.into(),
            role: Role::Administrator,
            password_hash: password_hash.clone(),
        };
        let (anna, bea, app) = (administrator("anna"), administrator("bea"), lib.app.clone());
        let (doc, bea) = (lib.app.writer)
            .run(move |inst| {
                inst.account_setup(anna)?.unwrap();
                Ok(inst.account_create(bea)?.unwrap())
            })
            .unwrap();
        let session = app.auth.sessions().create(&doc.accounts[0], app.auth.now_ms());
        app.auth.replace(doc);

        // The writer is busy: bea is an administrator when the request comes, so it needs no
        // password, and a member by the time the writer gets to it.
        let (busy, is_busy) = mpsc::channel();
        let (go, may_go) = mpsc::channel::<()>();
        let (shared, target) = (app.clone(), bea.clone());
        let demoting = std::thread::spawn(move || {
            shared.clone().writer.run(move |inst| {
                busy.send(()).unwrap();
                may_go.recv().unwrap();
                let member = AccountChange {
                    role: Some(Role::Member),
                    ..Default::default()
                };
                shared.auth.replace(inst.account_change(&target, member)?.unwrap());
                Ok(())
            })
        });
        is_busy.recv().unwrap();
        let path = format!("/api/v1/accounts/{bea}");
        let (status, body) = std::thread::scope(|scope| {
            let asked = scope.spawn(|| lib.send("POST", &path, &session, Some(r#"{"role":"administrator"}"#)));
            // Long enough for the request to be waiting for the writer.
            std::thread::sleep(Duration::from_millis(500));
            assert!(!asked.is_finished());
            go.send(()).unwrap();
            asked.join().unwrap()
        });
        demoting.join().unwrap().unwrap();

        let said: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((status, said["code"].as_str()), (400, Some("current_needed")), "{said}");
        let role = |doc: &AccountsDoc| doc.accounts.iter().find(|a| a.account_id == bea).unwrap().role;
        assert_eq!(role(&app.auth.accounts()), Role::Member);
        assert_eq!(role(&app.writer.run(|inst| inst.accounts()).unwrap()), Role::Member);
        assert!(!app.writer.stopped());
    }
}
