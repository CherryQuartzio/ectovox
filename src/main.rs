mod api;
mod app;
mod auth;
mod config;
mod crypto;
mod error;
mod llm;
mod net;
mod rag;
mod rate_limit;
mod sources;
mod state;
mod ui;

use std::net::SocketAddr;
use std::path::PathBuf;

use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

use crate::{config::db::Database, crypto::SecretBox, state::AppState};

#[tokio::main]
async fn main() {
    dotenvy::dotenv().ok();

    tracing_subscriber::registry()
        .with(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("ectovox=info,tower_http=info")),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let data_dir =
        PathBuf::from(std::env::var("ECTOVOX_DATA_DIR").unwrap_or_else(|_| "./data".to_string()));
    let db_path = data_dir.join("ectovox.db");
    let db = Database::open(&db_path).expect("failed to initialize SQLite database");
    let secrets =
        SecretBox::load_or_create(&data_dir).expect("failed to load or generate master key");

    let initial_pw = std::env::var("ECTOVOX_ADMIN_PASSWORD").unwrap_or_default();
    if let Err(err) = auth::bootstrap_admin_password(&db, &initial_pw) {
        tracing::warn!(error = %err, "no admin password configured yet; set ECTOVOX_ADMIN_PASSWORD on first boot");
    }

    let state = AppState::new(db, secrets, data_dir).expect("failed to initialize app state");
    rag::scheduler::spawn_embedder_warmup(state.clone());
    rag::scheduler::spawn_periodic_loop(state.clone());

    let bind_addr: SocketAddr = std::env::var("ECTOVOX_BIND")
        .unwrap_or_else(|_| "0.0.0.0:8000".to_string())
        .parse()
        .expect("ECTOVOX_BIND must be a valid socket address (e.g. 0.0.0.0:8000)");

    let app = app::build_router(state);
    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .expect("failed to bind TCP listener");

    tracing::info!(%bind_addr, db = %db_path.display(), "ectovox listening");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .expect("server exited with error");
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received");
}
