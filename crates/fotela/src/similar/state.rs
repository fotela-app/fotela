//! How far the work is in a library, and what it waits for.

use super::not_yet;
use crate::serve::{App, Failure};
use axum::response::Response;
use fotela_protocol::LibraryId;

/// A library's state, as its own route and the administrator's answer with it.
pub(crate) fn state_json(_app: &App, _lib: &LibraryId) -> serde_json::Value {
    serde_json::json!({ "state": "off" })
}

pub(crate) async fn state() -> Result<Response, Failure> {
    Err(not_yet())
}
