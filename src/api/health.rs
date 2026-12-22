use axum::{Json, Router, routing::get};
use serde::Serialize;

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

pub fn router() -> Router {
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

async fn ready() -> Json<ReadyResponse> {
    Json(ReadyResponse {
        ready: false,
        documents: 0,
        chunks: 0,
    })
}
