//! Settling groups: what is kept and what goes to the trash.

use super::not_yet;
use crate::serve::Failure;
use axum::response::Response;

pub(crate) async fn keep() -> Result<Response, Failure> {
    Err(not_yet())
}
