//! What was kept together, and clearing it.

use super::not_yet;
use crate::serve::Failure;
use axum::response::Response;

pub(crate) async fn kept() -> Result<Response, Failure> {
    Err(not_yet())
}

pub(crate) async fn clear() -> Result<Response, Failure> {
    Err(not_yet())
}
