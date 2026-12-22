use std::sync::Arc;

use chrono::Utc;
use rusqlite::params;
use tokio::sync::Mutex;

use crate::config::models::SourceKind;
use crate::config::repo::{
    IndexMeta, KEY_INDEX_META, SECRET_EMBEDDING_API_KEY, SECRET_EMBEDDING_HF_TOKEN,
    list_enabled_sources_with_secrets, load_secret, load_setting, save_setting,
};
use crate::error::AppError;
use crate::net::allowed_quartz_root;
use crate::rag::{
    chunker::chunk_documents,
    embeddings::{ActiveEmbedder, embedding_fingerprint},
    store::{IndexStats, replace_index_partial},
};
use crate::sources;
use crate::state::AppState;

const EMBED_BATCH_SIZE: usize = 16;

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

/// Ensures `running` resets even if a rebuild task panics.
struct RunningGuard(Arc<Mutex<RefreshState>>);

impl Drop for RunningGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.try_lock() {
            guard.running = false;
            guard.pending = false;
        } else {
            let state = Arc::clone(&self.0);
            tokio::spawn(async move {
                let mut guard = state.lock().await;
                guard.running = false;
                guard.pending = false;
            });
        }
    }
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
            let _panic_guard = RunningGuard(Arc::clone(&coord.state));

            loop {
                if let Err(err) = rebuild_index(&app_state).await {
                    tracing::error!(error = %err, "index rebuild failed");
                    record_rebuild_error(&app_state, Some(err.to_string()));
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

fn record_rebuild_error(state: &AppState, err: Option<String>) {
    let mut meta: IndexMeta = load_setting(&state.db, KEY_INDEX_META).unwrap_or_default();
    meta.last_rebuild_error = err;
    let _ = save_setting(&state.db, KEY_INDEX_META, &meta);
}

/// Perform a fault-tolerant rebuild across all enabled sources and swap the SQLite index
/// atomically. Sources that fail to fetch keep their previously indexed documents.
pub async fn rebuild_index(state: &AppState) -> Result<IndexStats, AppError> {
    let cfg = state.current_config();
    let target_fp = embedding_fingerprint(&cfg.embedding);
    let stored_meta: IndexMeta = load_setting(&state.db, KEY_INDEX_META).unwrap_or_default();
    let full_vec_reset = stored_meta.embedding_fingerprint != target_fp;

    let (enabled_sources, decrypt_errors) =
        list_enabled_sources_with_secrets(&state.db, &state.secrets)?;
    let now = Utc::now().to_rfc3339();
    for (sid, err) in decrypt_errors {
        let _ = update_source_error_only(&state.db, &sid, &now, &err);
    }

    let http = state.http_client();
    let allow_private = cfg.access.allow_private_urls;
    let quartz_root = allowed_quartz_root(&state.data_dir);

    let mut fetched_docs = Vec::new();
    let mut succeeded_ids = Vec::new();
    let mut succeeded_counts: Vec<(String, usize, usize)> = Vec::new();

    for source in &enabled_sources {
        let result = match source.meta.kind {
            SourceKind::Ghost => sources::ghost::fetch_ghost(&http, source, allow_private).await,
            SourceKind::Quartz => {
                sources::quartz::fetch_quartz(&http, source, &quartz_root, allow_private).await
            }
        };
        match result {
            Ok((docs, excluded)) => {
                succeeded_ids.push(source.meta.id.clone());
                succeeded_counts.push((source.meta.id.clone(), docs.len(), excluded));
                fetched_docs.extend(docs);
            }
            Err(err) => {
                let _ =
                    update_source_error_only(&state.db, &source.meta.id, &now, &err.to_string());
                tracing::warn!(source = %source.meta.name, error = %err, "source sync failed; keeping previous rows");
            }
        }
    }

    // If every source failed and this isn't a model switch, leave the existing index untouched.
    if succeeded_ids.is_empty() && !enabled_sources.is_empty() && !full_vec_reset {
        let msg = "all enabled sources failed to sync; preserved existing index".to_string();
        record_rebuild_error(state, Some(msg.clone()));
        return Err(AppError::BadRequest(msg));
    }

    let chunk_size = cfg.index.chunk_size;
    let chunk_overlap = cfg.index.chunk_overlap;
    let docs_for_chunk = fetched_docs.clone();
    let chunks = tokio::task::spawn_blocking(move || {
        chunk_documents(&docs_for_chunk, chunk_size, chunk_overlap)
    })
    .await
    .map_err(|e| AppError::Internal(format!("chunking task panicked: {e}")))?;

    let (embedder, loaded_fp) = load_target_embedder(state).await?;
    let vectors = if chunks.is_empty() {
        Vec::new()
    } else {
        let mut all_vecs = Vec::with_capacity(chunks.len());
        for batch in chunks.chunks(EMBED_BATCH_SIZE) {
            let texts: Vec<String> = batch.iter().map(|c| c.embed_text.clone()).collect();
            let vecs = embedder.embed_documents(&texts).await?;
            all_vecs.extend(vecs);
        }
        all_vecs
    };

    // Only reset vector table if the model fingerprint changed or vectors differ in dimension.
    let new_dim = vectors.first().map(|v| v.len()).unwrap_or(0);
    let dim_changed = new_dim > 0 && stored_meta.dim > 0 && new_dim != stored_meta.dim;
    let do_full_reset = full_vec_reset || dim_changed;

    let db = state.db.clone();
    let docs_for_write = fetched_docs;
    let chunks_for_write = chunks;
    let fp_for_write = loaded_fp.clone();
    let stats = tokio::task::spawn_blocking(move || {
        replace_index_partial(
            &db,
            &succeeded_ids,
            &docs_for_write,
            &chunks_for_write,
            &vectors,
            do_full_reset,
            &fp_for_write,
        )
    })
    .await
    .map_err(|e| AppError::Internal(format!("index write panicked: {e}")))??;

    // Swap the live query embedder only AFTER the matching index has committed.
    state.set_embedder(Some((loaded_fp, embedder))).await;

    for (sid, count, excluded) in succeeded_counts {
        let _ = update_source_sync_ok(&state.db, &sid, &now, count, excluded);
    }

    tracing::info!(
        documents = stats.documents,
        chunks = stats.chunks,
        full_reset = do_full_reset,
        "index rebuild complete"
    );
    Ok(stats)
}

/// Build an embedder for the current config without swapping the live query embedder yet.
async fn load_target_embedder(state: &AppState) -> Result<(ActiveEmbedder, String), AppError> {
    let cfg = state.current_config();
    let fp = embedding_fingerprint(&cfg.embedding);
    if let Some((cached_fp, cached)) = state.get_embedder().await
        && cached_fp == fp
    {
        return Ok((cached, cached_fp));
    }

    let emb_cfg = cfg.embedding.clone();
    let hf_token = load_secret(&state.db, &state.secrets, SECRET_EMBEDDING_HF_TOKEN)?;
    let api_key = load_secret(&state.db, &state.secrets, SECRET_EMBEDDING_API_KEY)?;
    let cache_dir = state.data_dir.join("models");
    let http = state.http_client();
    let allow_private = cfg.access.allow_private_urls;

    let embedder = tokio::task::spawn_blocking(move || {
        ActiveEmbedder::build(
            &emb_cfg,
            &hf_token,
            &api_key,
            &cache_dir,
            http,
            allow_private,
        )
    })
    .await
    .map_err(|e| AppError::Internal(format!("embedder load panicked: {e}")))??;

    Ok((embedder, fp))
}

/// Ensure a live query embedder is loaded (single-flight, generation-guarded).
/// Returns `(embedder, matches_committed_index)` so callers skip vector search if an index
/// rebuild for a newly selected model has not committed yet.
pub async fn ensure_embedder(state: &AppState) -> Result<(ActiveEmbedder, bool), AppError> {
    let stored_fp = load_setting::<IndexMeta>(&state.db, KEY_INDEX_META)
        .unwrap_or_default()
        .embedding_fingerprint;

    if let Some((fp, existing)) = state.get_embedder().await {
        let matches = stored_fp.is_empty() || stored_fp == fp;
        return Ok((existing, matches));
    }

    let _load_guard = state.embedder_load_lock.lock().await;
    if let Some((fp, existing)) = state.get_embedder().await {
        let matches = stored_fp.is_empty() || stored_fp == fp;
        return Ok((existing, matches));
    }

    let generation = state.current_embedder_generation();
    let (embedder, fp) = load_target_embedder(state).await?;
    // Do not overwrite cache if settings changed while this model was downloading/loading.
    if state.current_embedder_generation() == generation {
        state
            .set_embedder(Some((fp.clone(), embedder.clone())))
            .await;
    }
    let matches = stored_fp.is_empty() || stored_fp == fp;
    Ok((embedder, matches))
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

fn update_source_sync_ok(
    db: &crate::config::db::Database,
    source_id: &str,
    sync_at: &str,
    indexed: usize,
    excluded: usize,
) -> Result<(), AppError> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sources
             SET last_sync_at = ?1,
                 last_indexed_count = ?2,
                 last_excluded_count = ?3,
                 last_error = NULL
             WHERE id = ?4",
            params![sync_at, indexed as i64, excluded as i64, source_id],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })
}

fn update_source_error_only(
    db: &crate::config::db::Database,
    source_id: &str,
    _sync_at: &str,
    error: &str,
) -> Result<(), AppError> {
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sources SET last_error = ?1 WHERE id = ?2",
            params![error, source_id],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })
}
