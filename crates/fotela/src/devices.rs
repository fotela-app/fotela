//! The device routes: an app logs in once with the password and gets a token,
//! a person lists their devices and revokes one.
//!
//! The token is in the answer to `issue` and nowhere else: only its hash is
//! stored, and nothing here prints it. The password is checked by
//! [`attempt`], on a blocking thread and under the same throttle as the
//! page's login; the document is written and replaced on the writer thread.

use crate::auth::Identity;
use crate::interim::Peer;
use crate::login::{
    Attempt, attempt, bad_request, busy, client_addr, no_content, parse_strings, refusal, shown, too_many, wrong_login,
};
use crate::serve::{App, Failure, Message, Path, code, fail_stop};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use fotela_core::Error;
use fotela_core::accounts::{NewDevice, Refusal, check_device_name, device_token_hash, new_device_token};
use fotela_protocol::{AccountId, DeviceId};
use serde_json::Value;
use std::sync::Arc;

fn abandoned() -> Failure {
    Failure(StatusCode::INTERNAL_SERVER_ERROR, "the request was abandoned".into())
}

fn answer(status: StatusCode, body: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn no_such_device() -> Response {
    Failure(StatusCode::NOT_FOUND, "there is no such device".into()).into_response()
}

/// `POST /api/v1/devices` `{"login", "password", "name"}`: log a device in; the answer holds its token.
pub(crate) async fn issue(
    State(app): State<Arc<App>>,
    ConnectInfo(Peer { addr: peer, .. }): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let [login, password, name] = match parse_strings(&body, ["login", "password", "name"]) {
        Ok(fields) => fields,
        Err(message) => return bad_request(message),
    };
    if app.auth.accounts().accounts.is_empty() {
        return Failure(
            StatusCode::CONFLICT,
            Message::coded(code::NO_ACCOUNT, "there is no account to log in to"),
        )
        .into_response();
    }
    // Before the password is looked at: a bad name is not a wrong password.
    let name = match check_device_name(&name) {
        Ok(name) => name,
        Err(r) => return refusal(&r).into_response(),
    };
    let addr = client_addr(&app, peer, &headers);
    let account = match attempt(&app, addr, login.clone(), password, None).await {
        Ok(Attempt::Right(account)) => account,
        Ok(Attempt::Wrong) => return wrong_login(),
        Ok(Attempt::Wait { ms }) => return too_many(ms),
        Ok(Attempt::Busy) => return busy(),
        Err(failure) => return failure.into_response(),
    };
    let token = match new_device_token() {
        Ok(token) => token,
        Err(e) => return Failure::from(e).into_response(),
    };
    let new = NewDevice {
        account_id: account.account_id.clone(),
        name,
        token_hash: device_token_hash(&token),
        verified: account.password.clone(),
        by: None,
    };
    let writer = app.writer.clone();
    let shared = app.clone();
    // The document the guard reads is replaced inside the closure that wrote it.
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.device_add(new)?.map(|(doc, id)| {
                shared.auth.replace(doc);
                id
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(id))) => {
            app.login.throttle.succeeded(addr, &login);
            answer(
                StatusCode::CREATED,
                serde_json::json!({ "token": token, "device_id": id.to_string(), "account": shown(&account) }),
            )
        }
        // The password changed or the account was disabled while this request was being checked.
        Ok(Ok(Err(Refusal::NotVerified))) => wrong_login(),
        Ok(Ok(Err(r))) => refusal(&r).into_response(),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned().into_response(),
    }
}

/// `DELETE /api/v1/devices/{device_id}`: end one of one's own devices.
pub(crate) async fn revoke(
    State(app): State<Arc<App>>,
    Extension(identity): Extension<Identity>,
    Path(device_id): Path<String>,
) -> Response {
    // Not an id, no account, no such device and someone else's device: one answer.
    let (Ok(id), Identity::Account(account)) = (DeviceId::parse(&device_id), identity) else {
        return no_such_device();
    };
    let owner = account.account_id.clone();
    let writer = app.writer.clone();
    let shared = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.device_remove(&id, Some(&owner))?.map(|doc| {
                shared.auth.replace(doc);
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => no_content(None),
        Ok(Ok(Err(Refusal::NoSuchDevice))) => no_such_device(),
        Ok(Ok(Err(r))) => refusal(&r).into_response(),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned().into_response(),
    }
}

/// The devices of one account as the page and the apps are shown them, never their hashes.
pub(crate) fn device_views(app: &App, account_id: &AccountId) -> Vec<Value> {
    let mut devices = Vec::new();
    for d in &app.auth.accounts().devices {
        if &d.account_id != account_id {
            continue;
        }
        let mut device = serde_json::json!({
            "device_id": d.device_id.to_string(),
            "name": d.name,
            "created": d.created.to_string(),
        });
        if let Some(at) = app.auth.last_used(&d.device_id) {
            device["last_used"] = at.to_string().into();
        }
        devices.push(device);
    }
    devices
}

fn no_such_account() -> Response {
    Failure(StatusCode::NOT_FOUND, "no such account".into()).into_response()
}

/// `GET /api/v1/accounts/{account_id}/devices`: one account's devices, for an administrator.
pub(crate) async fn list_of(State(app): State<Arc<App>>, Path(account_id): Path<String>) -> Response {
    let Ok(id) = AccountId::parse(&account_id) else {
        return no_such_account();
    };
    if !app.auth.accounts().accounts.iter().any(|a| a.account_id == id) {
        return no_such_account();
    }
    answer(StatusCode::OK, serde_json::json!({ "devices": device_views(&app, &id) }))
}

/// `POST /api/v1/accounts/{account_id}/devices/{device_id}/remove` `{}`: end one device of an account, for an administrator.
pub(crate) async fn revoke_of(State(app): State<Arc<App>>, Path((account_id, device_id)): Path<(String, String)>) -> Response {
    // Not an id, no such account and a device that is not that account's: one answer.
    let (Ok(owner), Ok(id)) = (AccountId::parse(&account_id), DeviceId::parse(&device_id)) else {
        return no_such_device();
    };
    let writer = app.writer.clone();
    let shared = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        writer.run(move |inst| {
            Ok(inst.device_remove(&id, Some(&owner))?.map(|doc| {
                shared.auth.replace(doc);
            }))
        })
    })
    .await;
    match result {
        Ok(Ok(Ok(()))) => no_content(None),
        Ok(Ok(Err(Refusal::NoSuchDevice))) => no_such_device(),
        Ok(Ok(Err(r))) => refusal(&r).into_response(),
        Ok(Err(Error::Rejected(message))) => bad_request(message),
        Ok(Err(e)) => fail_stop(&app, &e).into_response(),
        Err(_) => abandoned().into_response(),
    }
}
