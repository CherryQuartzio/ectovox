use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngExt;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::auth::routes::RequireAdmin;
use crate::config::models::{
    AccessSettings, AssistantSettings, EmbeddingSettings, IndexSettings, LlmProvider, SourceKind,
    TagFilterMode,
};
use crate::config::repo::{
    KEY_ACCESS, KEY_ASSISTANT, KEY_CLASSIFIER_ERROR, KEY_EMBEDDING, KEY_INDEX, KEY_INDEX_ERROR,
    ModelRecord, SECRET_EMBEDDING_API_KEY, SECRET_EMBEDDING_HF_TOKEN, SECRET_WEBHOOK_REFRESH,
    SourceRecord, UpsertModelInput, UpsertSourceInput, delete_model, endpoint_changed,
    get_model_meta, get_source_meta, get_source_with_secret, has_stored_secret, list_models,
    list_sources, load_secret, load_setting, save_secret, save_setting, upsert_model,
    upsert_source,
};
use crate::error::AppError;
use crate::net::{allowed_quartz_root, validate_outbound_url};
use crate::rag::store::{delete_source_atomic, get_index_stats, purge_source_index};
use crate::rate_limit::parse_ip_or_cidr;
use crate::sources;
use crate::state::AppState;

/// Public routes mounted with dynamic CORS (compatible with `solorium` theme).
pub fn public_router() -> Router<AppState> {
    Router::new().route("/chat/models", get(public_models))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/refresh", post(webhook_refresh))
        .route("/admin/api/index/stats", get(index_stats))
        .route("/admin/api/index/documents", get(index_documents))
        .route("/admin/api/index/rebuild", post(index_rebuild))
        .route(
            "/admin/api/settings/assistant",
            get(get_assistant).put(put_assistant),
        )
        .route("/admin/api/settings/index", get(get_index).put(put_index))
        .route(
            "/admin/api/settings/embedding",
            get(get_embedding).put(put_embedding),
        )
        .route(
            "/admin/api/settings/access",
            get(get_access).put(put_access),
        )
        .route(
            "/admin/api/access/webhook/rotate",
            post(rotate_webhook_secret),
        )
        .route("/admin/api/sources", get(get_sources).post(create_source))
        .route(
            "/admin/api/sources/{id}",
            put(update_source).delete(remove_source),
        )
        .route("/admin/api/sources/{id}/test", post(test_source))
        .route("/admin/api/models", get(get_models).post(create_model))
        .route(
            "/admin/api/models/{id}",
            put(update_model).delete(remove_model),
        )
}

#[derive(Debug, Serialize)]
pub struct PublicModelItem {
    pub id: String,
    pub display_name: String,
    pub context_limit: usize,
}

/// `models` stays an array of string IDs for full compatibility with existing `solorium` theme;
/// `model_details` carries display names and context limits for updated frontends.
#[derive(Debug, Serialize)]
pub struct PublicModelsResponse {
    pub default: Option<String>,
    pub models: Vec<String>,
    pub model_details: Vec<PublicModelItem>,
}

async fn public_models(
    State(state): State<AppState>,
) -> Result<Json<PublicModelsResponse>, AppError> {
    let all = list_models(&state.db)?;
    let enabled: Vec<ModelRecord> = all.into_iter().filter(|m| m.enabled).collect();
    let default = enabled
        .iter()
        .find(|m| m.is_default)
        .or_else(|| enabled.first())
        .map(|m| m.id.clone());

    let models: Vec<String> = enabled.iter().map(|m| m.id.clone()).collect();
    let model_details = enabled
        .into_iter()
        .map(|m| PublicModelItem {
            id: m.id,
            display_name: m.display_name,
            context_limit: m.context_limit,
        })
        .collect();

    Ok(Json(PublicModelsResponse {
        default,
        models,
        model_details,
    }))
}

async fn get_assistant(
    _admin: RequireAdmin,
    State(state): State<AppState>,
) -> Result<Json<AssistantSettings>, AppError> {
    Ok(Json(load_setting(&state.db, KEY_ASSISTANT)?))
}

async fn put_assistant(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Json(body): Json<AssistantSettings>,
) -> Result<Json<AssistantSettings>, AppError> {
    save_setting(&state.db, KEY_ASSISTANT, &body)?;
    state.reload_config()?;
    Ok(Json(body))
}

async fn get_index(
    _admin: RequireAdmin,
    State(state): State<AppState>,
) -> Result<Json<IndexSettings>, AppError> {
    Ok(Json(load_setting(&state.db, KEY_INDEX)?))
}

async fn put_index(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Json(mut body): Json<IndexSettings>,
) -> Result<Json<IndexSettings>, AppError> {
    if body.chunk_size == 0 || body.chunk_overlap >= body.chunk_size {
        return Err(AppError::BadRequest(
            "chunk_overlap must be smaller than a non-zero chunk_size".into(),
        ));
    }
    body.top_k = body.top_k.clamp(1, 256);
    body.refresh_minutes = body.refresh_minutes.max(1);
    save_setting(&state.db, KEY_INDEX, &body)?;
    state.reload_config()?;
    Ok(Json(body))
}

#[derive(Debug, Serialize)]
pub struct EmbeddingSettingsResponse {
    #[serde(flatten)]
    pub settings: EmbeddingSettings,
    pub has_hf_token: bool,
    pub has_api_key: bool,
}

#[derive(Debug, Deserialize)]
pub struct EmbeddingSettingsUpdate {
    #[serde(flatten)]
    pub settings: EmbeddingSettings,
    /// `None` keeps existing secret; `Some("")` clears it.
    pub hf_token: Option<String>,
    pub api_key: Option<String>,
}

async fn get_embedding(
    _admin: RequireAdmin,
    State(state): State<AppState>,
) -> Result<Json<EmbeddingSettingsResponse>, AppError> {
    Ok(Json(EmbeddingSettingsResponse {
        settings: load_setting(&state.db, KEY_EMBEDDING)?,
        has_hf_token: has_stored_secret(&state.db, SECRET_EMBEDDING_HF_TOKEN)?,
        has_api_key: has_stored_secret(&state.db, SECRET_EMBEDDING_API_KEY)?,
    }))
}

async fn put_embedding(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Json(body): Json<EmbeddingSettingsUpdate>,
) -> Result<Json<EmbeddingSettingsResponse>, AppError> {
    let prev: EmbeddingSettings = load_setting(&state.db, KEY_EMBEDDING)?;
    if body.api_key.is_none()
        && has_stored_secret(&state.db, SECRET_EMBEDDING_API_KEY)?
        && endpoint_changed(&prev.remote_base_url, &body.settings.remote_base_url)
    {
        return Err(AppError::BadRequest(
            "Embedding remote base URL changed; please re-enter or clear the API key.".into(),
        ));
    }
    if body.settings.backend == "remote" && !body.settings.remote_base_url.trim().is_empty() {
        let allow_private = state.current_config().access.allow_private_urls;
        validate_outbound_url(&body.settings.remote_base_url, allow_private)?;
    }

    save_setting(&state.db, KEY_EMBEDDING, &body.settings)?;
    if let Some(tok) = body.hf_token {
        save_secret(&state.db, &state.secrets, SECRET_EMBEDDING_HF_TOKEN, &tok)?;
    }
    if let Some(key) = body.api_key {
        save_secret(&state.db, &state.secrets, SECRET_EMBEDDING_API_KEY, &key)?;
    }
    state.reload_config()?;
    // Bump generation so any in-flight cold load won't overwrite the new config;
    // keep the old live embedder serving until the rebuild commits the new vector table.
    state.bump_embedder_generation();
    state.refresh.spawn_refresh(state.clone());
    get_embedding(_admin, State(state)).await
}

#[derive(Debug, Serialize)]
pub struct AccessSettingsResponse {
    #[serde(flatten)]
    pub settings: AccessSettings,
    pub has_webhook_secret: bool,
}

async fn get_access(
    _admin: RequireAdmin,
    State(state): State<AppState>,
) -> Result<Json<AccessSettingsResponse>, AppError> {
    Ok(Json(AccessSettingsResponse {
        settings: load_setting(&state.db, KEY_ACCESS)?,
        has_webhook_secret: has_stored_secret(&state.db, SECRET_WEBHOOK_REFRESH)?,
    }))
}

async fn put_access(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Json(mut body): Json<AccessSettings>,
) -> Result<Json<AccessSettingsResponse>, AppError> {
    for entry in &body.trusted_proxies {
        if !entry.trim().is_empty() && parse_ip_or_cidr(entry).is_none() {
            return Err(AppError::BadRequest(format!(
                "Invalid trusted proxy IP/CIDR entry: '{entry}'"
            )));
        }
    }
    body.trusted_proxies = body
        .trusted_proxies
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    body.session_ttl_days = body.session_ttl_days.clamp(1, 365);
    body.rate_limit_per_min = body.rate_limit_per_min.max(1);
    save_setting(&state.db, KEY_ACCESS, &body)?;
    state.reload_config()?;
    Ok(Json(AccessSettingsResponse {
        settings: body,
        has_webhook_secret: has_stored_secret(&state.db, SECRET_WEBHOOK_REFRESH)?,
    }))
}

#[derive(Debug, Serialize)]
pub struct WebhookSecretResponse {
    pub secret: String,
}

async fn rotate_webhook_secret(
    _admin: RequireAdmin,
    State(state): State<AppState>,
) -> Result<Json<WebhookSecretResponse>, AppError> {
    let bytes: [u8; 24] = rand::rng().random();
    let secret = URL_SAFE_NO_PAD.encode(bytes);
    save_secret(&state.db, &state.secrets, SECRET_WEBHOOK_REFRESH, &secret)?;
    Ok(Json(WebhookSecretResponse { secret }))
}

#[derive(Debug, Deserialize)]
pub struct SourcePayload {
    pub name: String,
    pub kind: SourceKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub location: String,
    #[serde(default)]
    pub public_base_url: String,
    #[serde(default = "default_fetch_mode")]
    pub fetch_mode: String,
    pub api_key: Option<String>,
    #[serde(default = "default_tag_mode")]
    pub tag_mode: TagFilterMode,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "default_true")]
    pub skip_index_pages: bool,
    #[serde(default = "default_true")]
    pub ignore_encrypted: bool,
}

fn default_true() -> bool {
    true
}
fn default_fetch_mode() -> String {
    "http".to_string()
}
fn default_tag_mode() -> TagFilterMode {
    TagFilterMode::Exclude
}

async fn get_sources(
    _admin: RequireAdmin,
    State(state): State<AppState>,
) -> Result<Json<Vec<SourceRecord>>, AppError> {
    Ok(Json(list_sources(&state.db)?))
}

async fn create_source(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Json(body): Json<SourcePayload>,
) -> Result<(StatusCode, Json<SourceRecord>), AppError> {
    if body.name.trim().is_empty() || body.location.trim().is_empty() {
        return Err(AppError::BadRequest(
            "name and location are required".into(),
        ));
    }
    let rec = upsert_source(
        &state.db,
        &state.secrets,
        UpsertSourceInput {
            id: Uuid::new_v4().to_string(),
            name: body.name.trim().to_string(),
            kind: body.kind,
            enabled: body.enabled,
            location: body.location.trim().to_string(),
            public_base_url: body.public_base_url.trim().to_string(),
            fetch_mode: body.fetch_mode,
            api_key: body.api_key,
            tag_mode: body.tag_mode,
            tags: body.tags,
            skip_index_pages: body.skip_index_pages,
            ignore_encrypted: body.ignore_encrypted,
        },
    )?;
    if rec.enabled {
        state.refresh.spawn_refresh(state.clone());
    }
    Ok((StatusCode::CREATED, Json(rec)))
}

async fn update_source(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SourcePayload>,
) -> Result<Json<SourceRecord>, AppError> {
    if body.name.trim().is_empty() || body.location.trim().is_empty() {
        return Err(AppError::BadRequest(
            "name and location are required".into(),
        ));
    }
    let existing = get_source_meta(&state.db, &id)?
        .ok_or_else(|| AppError::NotFound(format!("source {id}")))?;

    if existing.has_api_key
        && body.api_key.is_none()
        && (existing.kind != body.kind || endpoint_changed(&existing.location, &body.location))
    {
        return Err(AppError::BadRequest(
            "Source URL or type changed; please re-enter or clear the API key.".into(),
        ));
    }

    let rec = upsert_source(
        &state.db,
        &state.secrets,
        UpsertSourceInput {
            id: id.clone(),
            name: body.name.trim().to_string(),
            kind: body.kind,
            enabled: body.enabled,
            location: body.location.trim().to_string(),
            public_base_url: body.public_base_url.trim().to_string(),
            fetch_mode: body.fetch_mode,
            api_key: body.api_key,
            tag_mode: body.tag_mode,
            tags: body.tags,
            skip_index_pages: body.skip_index_pages,
            ignore_encrypted: body.ignore_encrypted,
        },
    )?;

    if !rec.enabled {
        purge_source_index(&state.db, &id)?;
    } else {
        state.refresh.spawn_refresh(state.clone());
    }
    Ok(Json(rec))
}

async fn remove_source(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    if delete_source_atomic(&state.db, &id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::NotFound(format!("source {id}")))
    }
}

#[derive(Debug, Serialize)]
pub struct SourceTestResponse {
    pub ok: bool,
    pub indexed: usize,
    pub excluded: usize,
}

async fn test_source(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SourceTestResponse>, AppError> {
    let source = get_source_with_secret(&state.db, &state.secrets, &id)?
        .ok_or_else(|| AppError::NotFound(format!("source {id}")))?;
    let allow_private = state.current_config().access.allow_private_urls;
    let quartz_root = allowed_quartz_root(&state.data_dir);
    let (docs, excluded) = match source.meta.kind {
        SourceKind::Ghost => {
            let http = state.ghost_client_for(allow_private);
            sources::ghost::fetch_ghost(&http, &source, allow_private).await?
        }
        SourceKind::Quartz => {
            let http = state.http_client_for(allow_private);
            sources::quartz::fetch_quartz(&http, &source, &quartz_root, allow_private).await?
        }
    };
    Ok(Json(SourceTestResponse {
        ok: true,
        indexed: docs.len(),
        excluded,
    }))
}

#[derive(Debug, Deserialize)]
pub struct ModelPayload {
    pub id: Option<String>,
    pub display_name: String,
    pub model_id: String,
    pub provider: LlmProvider,
    #[serde(default)]
    pub base_url: String,
    pub api_key: Option<String>,
    #[serde(default = "default_ctx_limit")]
    pub context_limit: usize,
    #[serde(default)]
    pub reasoning_effort: String,
    #[serde(default)]
    pub supports_reasoning_effort: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub sort_order: i32,
}

fn default_ctx_limit() -> usize {
    8_192
}

fn slugify(input: &str) -> String {
    let mut out = String::new();
    for ch in input.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let trimmed = out.trim_end_matches('-').to_string();
    if trimmed.is_empty() {
        Uuid::new_v4().to_string()
    } else {
        trimmed
    }
}

async fn get_models(
    _admin: RequireAdmin,
    State(state): State<AppState>,
) -> Result<Json<Vec<ModelRecord>>, AppError> {
    Ok(Json(list_models(&state.db)?))
}

async fn create_model(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Json(body): Json<ModelPayload>,
) -> Result<(StatusCode, Json<ModelRecord>), AppError> {
    if body.display_name.trim().is_empty() || body.model_id.trim().is_empty() {
        return Err(AppError::BadRequest(
            "display_name and model_id are required".into(),
        ));
    }
    if body.provider == LlmProvider::Anthropic && body.supports_reasoning_effort {
        return Err(AppError::BadRequest(
            "reasoning_effort is only supported for OpenAI-compatible reasoning models".into(),
        ));
    }
    if !body.base_url.trim().is_empty() {
        let allow_private = state.current_config().access.allow_private_urls;
        validate_outbound_url(&body.base_url, allow_private)?;
    }
    let id = body
        .id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| slugify(&body.display_name));

    if get_model_meta(&state.db, &id)?.is_some() {
        return Err(AppError::Conflict(format!(
            "A model with id '{id}' already exists. Choose a different display name or edit the existing entry."
        )));
    }

    let rec = upsert_model(
        &state.db,
        &state.secrets,
        UpsertModelInput {
            id,
            display_name: body.display_name.trim().to_string(),
            model_id: body.model_id.trim().to_string(),
            provider: body.provider,
            base_url: body.base_url.trim().to_string(),
            api_key: body.api_key,
            context_limit: body.context_limit.max(512),
            reasoning_effort: body.reasoning_effort.trim().to_string(),
            supports_reasoning_effort: body.supports_reasoning_effort,
            enabled: body.enabled,
            is_default: body.is_default,
            sort_order: body.sort_order,
        },
    )?;
    Ok((StatusCode::CREATED, Json(rec)))
}

async fn update_model(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ModelPayload>,
) -> Result<Json<ModelRecord>, AppError> {
    if body.display_name.trim().is_empty() || body.model_id.trim().is_empty() {
        return Err(AppError::BadRequest(
            "display_name and model_id are required".into(),
        ));
    }
    if body.provider == LlmProvider::Anthropic && body.supports_reasoning_effort {
        return Err(AppError::BadRequest(
            "reasoning_effort is only supported for OpenAI-compatible reasoning models".into(),
        ));
    }
    if !body.base_url.trim().is_empty() {
        let allow_private = state.current_config().access.allow_private_urls;
        validate_outbound_url(&body.base_url, allow_private)?;
    }
    let existing =
        get_model_meta(&state.db, &id)?.ok_or_else(|| AppError::NotFound(format!("model {id}")))?;

    if existing.has_api_key
        && body.api_key.is_none()
        && (existing.provider != body.provider
            || endpoint_changed(&existing.base_url, &body.base_url))
    {
        return Err(AppError::BadRequest(
            "Model provider or base URL changed; please re-enter or clear the API key.".into(),
        ));
    }

    let rec = upsert_model(
        &state.db,
        &state.secrets,
        UpsertModelInput {
            id,
            display_name: body.display_name.trim().to_string(),
            model_id: body.model_id.trim().to_string(),
            provider: body.provider,
            base_url: body.base_url.trim().to_string(),
            api_key: body.api_key,
            context_limit: body.context_limit.max(512),
            reasoning_effort: body.reasoning_effort.trim().to_string(),
            supports_reasoning_effort: body.supports_reasoning_effort,
            enabled: body.enabled,
            is_default: body.is_default,
            sort_order: body.sort_order,
        },
    )?;
    Ok(Json(rec))
}

async fn remove_model(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    if delete_model(&state.db, &id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(AppError::NotFound(format!("model {id}")))
    }
}

#[derive(Debug, Deserialize)]
struct WebhookQuery {
    secret: Option<String>,
}

async fn webhook_refresh(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WebhookQuery>,
) -> Result<StatusCode, AppError> {
    let expected = load_secret(&state.db, &state.secrets, SECRET_WEBHOOK_REFRESH)?;
    if expected.is_empty() {
        return Err(AppError::Unauthorized);
    }

    let provided = headers
        .get("X-Refresh-Secret")
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .or(query.secret)
        .unwrap_or_default();

    if provided.as_bytes().ct_eq(expected.as_bytes()).unwrap_u8() != 1 {
        return Err(AppError::Unauthorized);
    }

    state.refresh.spawn_refresh(state.clone());
    Ok(StatusCode::ACCEPTED)
}

#[derive(Debug, Serialize)]
struct IndexStatsApiResponse {
    ready: bool,
    running: bool,
    documents: usize,
    chunks: usize,
    excluded: usize,
    db_size_bytes: u64,
    last_sync_at: Option<String>,
    tokens_today: u64,
    last_rebuild_error: Option<String>,
    last_classifier_error: Option<String>,
}

async fn index_stats(
    _admin: RequireAdmin,
    State(state): State<AppState>,
) -> Result<Json<IndexStatsApiResponse>, AppError> {
    let stats = get_index_stats(&state.db)?;
    let running = state.refresh.is_running().await;
    let db_size_bytes = std::fs::metadata(state.data_dir.join("ectovox.db"))
        .map(|m| m.len())
        .unwrap_or(0);
    let last_sync_at: Option<String> = state.db.with_read_conn(|conn| {
        conn.query_row("SELECT max(last_sync_at) FROM sources", [], |r| r.get(0))
            .map_err(|e| AppError::Internal(e.to_string()))
    })?;
    let tokens_today = crate::llm::budget::tokens_used_today(&state.db).unwrap_or(0);
    let last_rebuild_error = load_setting::<String>(&state.db, KEY_INDEX_ERROR)
        .ok()
        .filter(|s| !s.is_empty());
    let last_classifier_error = load_setting::<String>(&state.db, KEY_CLASSIFIER_ERROR)
        .ok()
        .filter(|s| !s.is_empty());

    Ok(Json(IndexStatsApiResponse {
        ready: stats.ready,
        running,
        documents: stats.documents,
        chunks: stats.chunks,
        excluded: stats.excluded,
        db_size_bytes,
        last_sync_at,
        tokens_today,
        last_rebuild_error,
        last_classifier_error,
    }))
}

#[derive(Debug, Serialize)]
struct IndexedDocumentItem {
    id: String,
    source_id: String,
    title: String,
    url: String,
    tags: Vec<String>,
    status: String,
    chunk_count: usize,
    updated_at: String,
}

#[derive(Debug, Deserialize)]
struct DocumentQuery {
    q: Option<String>,
}

async fn index_documents(
    _admin: RequireAdmin,
    State(state): State<AppState>,
    Query(query): Query<DocumentQuery>,
) -> Result<Json<Vec<IndexedDocumentItem>>, AppError> {
    let raw_filter = query.q.unwrap_or_default().trim().to_lowercase();
    let rows = state.db.with_read_conn(|conn| {
        if raw_filter.is_empty() {
            let mut stmt = conn
                .prepare(
                    "SELECT id, source_id, title, url, tags_json, status, chunk_count, updated_at
                     FROM documents ORDER BY updated_at DESC LIMIT 500",
                )
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let iter = stmt
                .query_map(params![], map_doc_row)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            iter.collect::<Result<Vec<_>, _>>()
                .map_err(|e| AppError::Internal(e.to_string()))
        } else {
            let like = format!("%{raw_filter}%");
            let mut stmt = conn
                .prepare(
                    "SELECT id, source_id, title, url, tags_json, status, chunk_count, updated_at
                     FROM documents
                     WHERE lower(title) LIKE ?1 OR lower(tags_json) LIKE ?1
                     ORDER BY updated_at DESC LIMIT 500",
                )
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let iter = stmt
                .query_map(params![like], map_doc_row)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            iter.collect::<Result<Vec<_>, _>>()
                .map_err(|e| AppError::Internal(e.to_string()))
        }
    })?;

    Ok(Json(rows))
}

fn map_doc_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<IndexedDocumentItem> {
    let tags_json: String = r.get(4)?;
    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    Ok(IndexedDocumentItem {
        id: r.get(0)?,
        source_id: r.get(1)?,
        title: r.get(2)?,
        url: r.get(3)?,
        tags,
        status: r.get(5)?,
        chunk_count: r.get::<_, i64>(6)? as usize,
        updated_at: r.get(7)?,
    })
}

async fn index_rebuild(
    _admin: RequireAdmin,
    State(state): State<AppState>,
) -> Result<StatusCode, AppError> {
    state.refresh.spawn_refresh(state.clone());
    Ok(StatusCode::ACCEPTED)
}
