//! The administrator's account routes.
//!
//! The guard has already refused anyone who is not an administrator; these
//! handlers check nothing of their own. The document is written only on the
//! writer thread, and the copy the guard reads is replaced in the same closure.

use crate::login::{hash, refusal};
use crate::serve::{App, Failure, Path, fail_stop, only_keys};
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use fotela_core::Error;
use fotela_core::accounts::{self, AccountChange, AccountView, NewAccount, check_login, check_name, check_password};
use fotela_protocol::{AccountId, Level, Role};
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
fn parse_object(body: &[u8], known: &[&str]) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("the body is not JSON: {e}"))?;
    let serde_json::Value::Object(object) = value else {
        return Err("the body is not a JSON object".into());
    };
    only_keys(&object, known)?;
    Ok(object)
}

fn string_of(value: &serde_json::Value, name: &str) -> Result<String, String> {
    match value {
        serde_json::Value::String(s) => Ok(s.clone()),
        _ => Err(format!("\"{name}\" is not a string")),
    }
}

fn role_of(value: &serde_json::Value) -> Result<Role, String> {
    match value.as_str() {
        Some("administrator") => Ok(Role::Administrator),
        Some("member") => Ok(Role::Member),
        _ => Err("\"role\" is not \"administrator\" or \"member\"".into()),
    }
}

fn grants_of(value: &serde_json::Value) -> Result<Vec<(String, Level)>, String> {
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

/// `GET /api/accounts`: every account, never a hash.
pub(crate) async fn list(State(app): State<Arc<App>>) -> Response {
    let views = accounts::views(&app.auth.accounts(), &app.auth.libraries());
    answer(StatusCode::OK, serde_json::json!({ "accounts": views }))
}

/// `POST /api/accounts` `{"login", "name", "role", "password"}`: a new account.
pub(crate) async fn create(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let object = match parse_object(&body, &["login", "name", "role", "password"]) {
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
        ))
    })();
    let (login, name, role, password) = match fields {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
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

/// `POST /api/accounts/{account_id}`: change what the body names; an empty object changes nothing.
pub(crate) async fn change(State(app): State<Arc<App>>, Path(account_id): Path<String>, body: Bytes) -> Response {
    let Ok(id) = AccountId::parse(&account_id) else {
        return Failure(StatusCode::NOT_FOUND, "no such account".into()).into_response();
    };
    let object = match parse_object(&body, &["name", "role", "disabled", "password", "grants"]) {
        Ok(object) => object,
        Err(message) => return bad_request(message),
    };
    let mut change = AccountChange::default();
    let mut password = None;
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
        Ok::<_, String>(())
    })();
    if let Err(message) = parsed {
        return bad_request(message);
    }
    if let Some(password) = password {
        if let Err(r) = check_password(&password) {
            return refusal(&r).into_response();
        }
        change.password_hash = match hash(&app, password).await {
            Ok(phc) => Some(phc),
            Err(failure) => return failure.into_response(),
        };
    }
    let ends_sessions = change.disabled == Some(true) || change.password_hash.is_some();
    let writer = app.writer.clone();
    let shared = app.clone();
    let target = id.clone();
    // As in `login::change_password`: the new document and the end of the
    // sessions take effect on the writer thread, in order, whether or not the
    // client waits.
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.account_change(&target, change)?.map(|doc| {
                shared.auth.replace(doc);
                if ends_sessions {
                    shared.auth.sessions().end_account(&target, None);
                }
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
