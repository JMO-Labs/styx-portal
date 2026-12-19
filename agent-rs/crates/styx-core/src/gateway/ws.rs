//! Stream WebSocket proxy (Task 8).
use super::server::{Shared, empty};
use axum::response::Response;
use std::sync::Arc;

pub async fn handle(_sh: Arc<Shared>, _req: axum::extract::Request) -> Response {
    empty(501)
}
