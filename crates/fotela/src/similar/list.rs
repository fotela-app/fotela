//! The groups of a library, a page at a time.

use super::not_yet;
use crate::serve::Failure;
use axum::response::Response;

pub(crate) async fn list() -> Result<Response, Failure> {
    Err(not_yet())
}
