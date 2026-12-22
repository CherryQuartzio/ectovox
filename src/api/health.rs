use axum::{Json, Router, extract::State, routing::get};
use serde::Serialize;

use crate::rag::store::get_index_stats;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub service: &'static str,
    pub version: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ReadyResponse {
    pub ready: bool,
    pub documents: usize,
    pub chunks: usize,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: "ectovox",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn ready(State(state): State<AppState>) -> Json<ReadyResponse> {
    let stats = get_index_stats(&state.db).ok();
    Json(ReadyResponse {
        ready: stats.as_ref().is_some_and(|s| s.ready),
        documents: stats.as_ref().map(|s| s.documents).unwrap_or(0),
        chunks: stats.as_ref().map(|s| s.chunks).unwrap_or(0),
    })
}
