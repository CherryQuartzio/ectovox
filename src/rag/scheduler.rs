use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chrono::Utc;
use rusqlite::params;
use tokio::sync::Mutex;

use crate::config::models::SourceKind;
use crate::config::repo::{
    IndexMeta, KEY_INDEX_ERROR, KEY_INDEX_META, RuntimeConfig, SECRET_EMBEDDING_API_KEY,
    SECRET_EMBEDDING_HF_TOKEN, list_enabled_sources_with_secrets, load_secret, load_setting,
    save_setting,
};
use crate::error::AppError;
use crate::net::allowed_quartz_root;
use crate::rag::{
    chunker::chunk_documents,
    embeddings::{ActiveEmbedder, embedder_runtime_key, embedding_fingerprint},
    store::{IndexStats, get_index_stats, replace_index_partial},
};
use crate::sources;
use crate::state::AppState;

const EMBED_BATCH_SIZE: usize = 16;
const EMBED_FAILURE_BACKOFF: Duration = Duration::from_secs(30);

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

/// Ensures `running` resets on panic without clobbering a later run after normal exit.
struct RunningGuard {
    state: Arc<Mutex<RefreshState>>,
    disarmed: bool,
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        if let Ok(mut guard) = self.state.try_lock() {
            guard.running = false;
            guard.pending = false;
        } else {
            let state = Arc::clone(&self.state);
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
            let mut panic_guard = RunningGuard {
                state: Arc::clone(&coord.state),
                disarmed: false,
            };

            loop {
                match rebuild_index(&app_state).await {
                    Ok(_) => record_rebuild_error(&app_state, None),
                    Err(err) => {
                        tracing::error!(error = %err, "index rebuild failed");
                        record_rebuild_error(&app_state, Some(err.to_string()));
                    }
                }
                let mut guard = coord.state.lock().await;
                if guard.pending {
                    guard.pending = false;
                } else {
                    guard.running = false;
                    // Disarm BEFORE releasing the mutex so a new run can never be reset by this guard.
                    panic_guard.disarmed = true;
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
    let val = err.unwrap_or_default();
    let _ = save_setting(&state.db, KEY_INDEX_ERROR, &val);
}

/// Perform a fault-tolerant rebuild using a single config snapshot throughout.
///
/// - On normal (non-reset) rebuilds, temporarily failing sources keep their previous index rows.
/// - On full vector resets (model/prompt/dim change), if **any** enabled source fails to fetch or
///   decrypt, the reset is aborted so no existing data is wiped during an outage.
/// - If embedding settings changed mid-rebuild (generation bumped), the stale result is discarded.
pub async fn rebuild_index(state: &AppState) -> Result<IndexStats, AppError> {
    // Read generation BEFORE config so a concurrent save cannot pair old URL with new key undetected.
    let generation = state.current_embedder_generation();
    let cfg = state.current_config();
    let target_fp = embedding_fingerprint(&cfg.embedding);
    let stored_meta: IndexMeta = load_setting(&state.db, KEY_INDEX_META).unwrap_or_default();
    let existing_chunks = get_index_stats(&state.db).map(|s| s.chunks).unwrap_or(0);
    let full_vec_reset = stored_meta.embedding_fingerprint != target_fp;

    let (enabled_sources, decrypt_errors) =
        list_enabled_sources_with_secrets(&state.db, &state.secrets)?;
    let now = Utc::now().to_rfc3339();
    for (sid, err) in &decrypt_errors {
        let _ = update_source_error_only(&state.db, sid, err);
    }

    let allow_private = cfg.access.allow_private_urls;
    let http_public = state.http_client_for(allow_private);
    let http_ghost = state.ghost_client_for(allow_private);
    let quartz_root = allowed_quartz_root(&state.data_dir);

    let mut fetched_docs = Vec::new();
    let mut succeeded_ids = Vec::new();
    let mut succeeded_counts: Vec<(String, usize, usize)> = Vec::new();
    let mut failed_count = decrypt_errors.len();

    for source in &enabled_sources {
        let result = match source.meta.kind {
            SourceKind::Ghost => {
                sources::ghost::fetch_ghost(&http_ghost, source, allow_private).await
            }
            SourceKind::Quartz => {
                sources::quartz::fetch_quartz(&http_public, source, &quartz_root, allow_private)
                    .await
            }
        };
        match result {
            Ok((docs, excluded)) => {
                succeeded_ids.push(source.meta.id.clone());
                succeeded_counts.push((source.meta.id.clone(), docs.len(), excluded));
                fetched_docs.extend(docs);
            }
            Err(err) => {
                failed_count += 1;
                let _ = update_source_error_only(&state.db, &source.meta.id, &err.to_string());
                tracing::warn!(source = %source.meta.name, error = %err, "source sync failed; keeping previous rows");
            }
        }
    }

    // Never wipe *existing* data when a full reset is requested during a partial or total outage.
    // On an empty fresh index, proceed with the healthy sources so first boot still works.
    if full_vec_reset && failed_count > 0 && existing_chunks > 0 {
        let msg = format!(
            "aborted embedding index reset because {failed_count} enabled source(s) failed to sync; preserved previous index"
        );
        return Err(AppError::BadRequest(msg));
    }
    if succeeded_ids.is_empty() && failed_count > 0 {
        return Err(AppError::BadRequest(
            "all enabled sources failed to sync; preserved existing index".into(),
        ));
    }

    let chunk_size = cfg.index.chunk_size;
    let chunk_overlap = cfg.index.chunk_overlap;
    let docs_for_chunk = fetched_docs.clone();
    let chunks = tokio::task::spawn_blocking(move || {
        chunk_documents(&docs_for_chunk, chunk_size, chunk_overlap)
    })
    .await
    .map_err(|e| AppError::Internal(format!("chunking task panicked: {e}")))?;

    let (embedder, loaded_fp, runtime_key) =
        load_target_embedder_locked(state, &cfg, generation).await?;
    let vectors = if chunks.is_empty() {
        Vec::new()
    } else {
        let mut all_vecs = Vec::with_capacity(chunks.len());
        for batch in chunks.chunks(EMBED_BATCH_SIZE) {
            if state.current_embedder_generation() != generation {
                return Err(AppError::BadRequest(
                    "rebuild discarded because embedding settings changed mid-run".into(),
                ));
            }
            let texts: Vec<String> = batch.iter().map(|c| c.embed_text.clone()).collect();
            let vecs = embedder.embed_documents(&texts).await?;
            all_vecs.extend(vecs);
        }
        all_vecs
    };

    // Guard against dimension changes triggering a silent wipe when some sources failed.
    let new_dim = vectors.first().map(|v| v.len()).unwrap_or(0);
    let dim_changed = new_dim > 0 && stored_meta.dim > 0 && new_dim != stored_meta.dim;
    if dim_changed && failed_count > 0 && existing_chunks > 0 {
        return Err(AppError::BadRequest(format!(
            "embedding dimension changed ({} -> {new_dim}) but {failed_count} source(s) failed to sync; aborted to preserve existing index",
            stored_meta.dim
        )));
    }
    let do_full_reset = full_vec_reset || dim_changed;

    // Final generation check before committing to SQLite.
    if state.current_embedder_generation() != generation {
        return Err(AppError::BadRequest(
            "rebuild discarded because embedding settings changed before commit".into(),
        ));
    }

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

    // Swap the live query embedder only AFTER the matching index committed.
    state
        .set_embedder(Some((loaded_fp, runtime_key, embedder)))
        .await;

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

/// Build an embedder for a specific `RuntimeConfig` snapshot under the shared single-flight lock,
/// caching it before releasing the lock so concurrent chat queries never load a duplicate copy.
async fn load_target_embedder_locked(
    state: &AppState,
    cfg: &RuntimeConfig,
    generation: u64,
) -> Result<(ActiveEmbedder, String, String), AppError> {
    let fp = embedding_fingerprint(&cfg.embedding);
    let hf_token = load_secret(&state.db, &state.secrets, SECRET_EMBEDDING_HF_TOKEN)?;
    let api_key = load_secret(&state.db, &state.secrets, SECRET_EMBEDDING_API_KEY)?;
    let allow_private = cfg.access.allow_private_urls;
    let runtime_key = embedder_runtime_key(&cfg.embedding, &api_key, &hf_token, allow_private);

    let _load_guard = state.embedder_load_lock.lock().await;
    if let Some((cached_fp, cached_key, cached)) = state.get_embedder().await
        && cached_key == runtime_key
    {
        return Ok((cached, cached_fp, cached_key));
    }

    let emb_cfg = cfg.embedding.clone();
    let cache_dir = state.data_dir.join("models");
    let http = state.embed_client_for(allow_private);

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

    // Safe to publish before commit because `search_hybrid_checked` enforces fingerprint match
    // inside a single WAL read snapshot.
    if state.current_embedder_generation() == generation {
        state
            .set_embedder(Some((fp.clone(), runtime_key.clone(), embedder.clone())))
            .await;
    }

    Ok((embedder, fp, runtime_key))
}

/// Non-blocking embedder lookup for live chat requests.
///
/// Never stalls chat waiting for a cold Hugging Face model download/load: if no matching embedder
/// is cached yet, spawns a single-flight background warm-up (with 30s failure backoff) and returns
/// `None` so chat degrades gracefully to FTS5 keyword search until ready.
pub async fn try_get_ready_embedder(state: &AppState) -> Option<(ActiveEmbedder, String)> {
    let cfg = state.current_config();
    let hf_token = load_secret(&state.db, &state.secrets, SECRET_EMBEDDING_HF_TOKEN).ok()?;
    let api_key = load_secret(&state.db, &state.secrets, SECRET_EMBEDDING_API_KEY).ok()?;
    let runtime_key = embedder_runtime_key(
        &cfg.embedding,
        &api_key,
        &hf_token,
        cfg.access.allow_private_urls,
    );

    if let Some((fp, cached_key, existing)) = state.get_embedder().await
        && cached_key == runtime_key
    {
        return Some((existing, fp));
    }

    // Back off after a recent failed load so chat doesn't hammer Hugging Face on every request.
    if let Some(last_fail) = *state.embedder_last_failure.lock().await
        && last_fail.elapsed() < EMBED_FAILURE_BACKOFF
    {
        return None;
    }

    // Spawn at most one background warm-up load at a time.
    if state
        .embedder_loading
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let st = state.clone();
        tokio::spawn(async move {
            let generation = st.current_embedder_generation();
            let snap = st.current_config();
            match load_target_embedder_locked(&st, &snap, generation).await {
                Ok(_) => {
                    *st.embedder_last_failure.lock().await = None;
                }
                Err(err) => {
                    tracing::warn!(error = %err, "background embedder warm-up failed");
                    *st.embedder_last_failure.lock().await = Some(Instant::now());
                }
            }
            st.embedder_loading.store(false, Ordering::SeqCst);
        });
    }

    None
}

/// Warm up the configured embedder at startup without blocking HTTP bind.
pub fn spawn_embedder_warmup(state: AppState) {
    tokio::spawn(async move {
        let _ = try_get_ready_embedder(&state).await;
    });
}

/// Spawn the periodic background refresh loop driven by `RuntimeConfig.index.refresh_minutes`.
pub fn spawn_periodic_loop(state: AppState) {
    tokio::spawn(async move {
        loop {
            let minutes = state.current_config().index.refresh_minutes.max(1);
            tokio::time::sleep(Duration::from_secs(minutes * 60)).await;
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
