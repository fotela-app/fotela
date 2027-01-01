//! Whether similar photos are looked for, how fast, and whether in external libraries.

use super::not_yet;
use crate::serve::Failure;
use axum::response::Response;

pub(crate) async fn show() -> Result<Response, Failure> {
    Err(not_yet())
}

pub(crate) async fn change() -> Result<Response, Failure> {
    Err(not_yet())
}
