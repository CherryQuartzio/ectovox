use std::sync::Arc;

use chrono::Utc;
use rusqlite::params;
use tokio::sync::Mutex;

use crate::config::models::SourceKind;
use crate::config::repo::{
    SECRET_EMBEDDING_API_KEY, SECRET_EMBEDDING_HF_TOKEN, list_enabled_sources_with_secrets,
    load_secret,
};
use crate::error::AppError;
use crate::rag::{
    chunker::chunk_documents,
    embeddings::ActiveEmbedder,
    store::{IndexStats, replace_index},
};
use crate::sources;
use crate::state::AppState;

const EMBED_BATCH_SIZE: usize = 64;

/// Coalesces concurrent refresh triggers (webhook bursts, manual clicks, scheduler)
/// into at most one active rebuild plus one queued follow-up.
#[derive(Clone, Default)]
pub struct RefreshCoordinator {
    state: Arc<Mutex<RefreshState>>,
}

#[derive(Default)]
struct RefreshState {
    running: bool,
    pending: bool,
}

impl RefreshCoordinator {
    /// Trigger a background rebuild and return immediately.
    pub fn spawn_refresh(&self, app_state: AppState) {
        let coord = self.clone();
        tokio::spawn(async move {
            {
                let mut guard = coord.state.lock().await;
                if guard.running {
                    guard.pending = true;
                    return;
                }
                guard.running = true;
            }

            loop {
                if let Err(err) = rebuild_index(&app_state).await {
                    tracing::error!(error = %err, "index rebuild failed");
                }
                let mut guard = coord.state.lock().await;
                if guard.pending {
                    guard.pending = false;
                } else {
                    guard.running = false;
                    break;
                }
            }
        });
    }

    pub async fn is_running(&self) -> bool {
        self.state.lock().await.running
    }
}

/// Perform a full rebuild across all enabled sources and swap the SQLite index atomically.
pub async fn rebuild_index(state: &AppState) -> Result<IndexStats, AppError> {
    let cfg = state.current_config();
    let enabled_sources = list_enabled_sources_with_secrets(&state.db, &state.secrets)?;

    let mut all_docs = Vec::new();
    let now = Utc::now().to_rfc3339();

    for source in &enabled_sources {
        let result = match source.meta.kind {
            SourceKind::Ghost => sources::ghost::fetch_ghost(&state.http, source).await,
            SourceKind::Quartz => sources::quartz::fetch_quartz(&state.http, source).await,
        };
        match result {
            Ok((docs, excluded)) => {
                let count = docs.len();
                update_source_sync_status(&state.db, &source.meta.id, &now, count, excluded, None)?;
                all_docs.extend(docs);
            }
            Err(err) => {
                update_source_sync_status(
                    &state.db,
                    &source.meta.id,
                    &now,
                    source.meta.last_indexed_count,
                    source.meta.last_excluded_count,
                    Some(&err.to_string()),
                )?;
                tracing::warn!(source = %source.meta.name, error = %err, "source sync failed");
            }
        }
    }

    let chunks = chunk_documents(&all_docs, cfg.index.chunk_size, cfg.index.chunk_overlap);
    let vectors = if chunks.is_empty() {
        Vec::new()
    } else {
        let embedder = ensure_embedder(state).await?;
        let mut all_vecs = Vec::with_capacity(chunks.len());
        for batch in chunks.chunks(EMBED_BATCH_SIZE) {
            let texts: Vec<String> = batch.iter().map(|c| c.embed_text.clone()).collect();
            let vecs = embedder.embed_documents(&texts).await?;
            all_vecs.extend(vecs);
        }
        all_vecs
    };

    let stats = replace_index(&state.db, &all_docs, &chunks, &vectors)?;
    tracing::info!(
        documents = stats.documents,
        chunks = stats.chunks,
        "index rebuild complete"
    );
    Ok(stats)
}

/// Ensure an `ActiveEmbedder` matching the current `RuntimeConfig` is loaded.
pub async fn ensure_embedder(state: &AppState) -> Result<ActiveEmbedder, AppError> {
    if let Some(existing) = state.get_embedder().await {
        return Ok(existing);
    }

    let cfg = state.current_config();
    let emb_cfg = cfg.embedding.clone();
    let hf_token = load_secret(&state.db, &state.secrets, SECRET_EMBEDDING_HF_TOKEN)?;
    let api_key = load_secret(&state.db, &state.secrets, SECRET_EMBEDDING_API_KEY)?;
    let cache_dir = state.data_dir.join("models");
    let http = state.http.clone();

    let embedder = tokio::task::spawn_blocking(move || {
        ActiveEmbedder::build(&emb_cfg, &hf_token, &api_key, &cache_dir, http)
    })
    .await
    .map_err(|e| AppError::Internal(format!("embedder load panicked: {e}")))??;

    state.set_embedder(Some(embedder.clone())).await;
    Ok(embedder)
}

/// Spawn the periodic background refresh loop driven by `RuntimeConfig.index.refresh_minutes`.
pub fn spawn_periodic_loop(state: AppState) {
    tokio::spawn(async move {
        loop {
            let minutes = state.current_config().index.refresh_minutes.max(1);
            tokio::time::sleep(std::time::Duration::from_secs(minutes * 60)).await;
            state.refresh.spawn_refresh(state.clone());
        }
    });
}

fn update_source_sync_status(
    db: &crate::config::db::Database,
    source_id: &str,
    sync_at: &str,
    indexed: usize,
    excluded: usize,
    error: Option<&str>,
) -> Result<(), AppError> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sources
             SET last_sync_at = ?1,
                 last_indexed_count = ?2,
                 last_excluded_count = ?3,
                 last_error = ?4
             WHERE id = ?5",
            params![sync_at, indexed as i64, excluded as i64, error, source_id],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })
}
