use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::config::db::Database;
use crate::config::models::{
    AccessSettings, AssistantSettings, EmbeddingSettings, IndexSettings, LlmProvider, SourceKind,
    TagFilterMode,
};
use crate::crypto::SecretBox;
use crate::error::AppError;

pub const KEY_ASSISTANT: &str = "assistant";
pub const KEY_INDEX: &str = "index";
pub const KEY_EMBEDDING: &str = "embedding";
pub const KEY_ACCESS: &str = "access";
pub const KEY_INDEX_META: &str = "index_meta";
pub const KEY_INDEX_ERROR: &str = "index_last_error";
pub const KEY_CLASSIFIER_ERROR: &str = "classifier_last_error";

pub const SECRET_EMBEDDING_HF_TOKEN: &str = "embedding_hf_token";
pub const SECRET_EMBEDDING_API_KEY: &str = "embedding_api_key";
pub const SECRET_WEBHOOK_REFRESH: &str = "webhook_refresh_secret";

/// Persisted metadata about the currently committed vector index.
/// Written strictly inside the index-swap SQLite transaction so it never drifts from `chunks_vec`.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct IndexMeta {
    pub embedding_fingerprint: String,
    pub dim: usize,
    pub last_rebuild_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceRecord {
    pub id: String,
    pub name: String,
    pub kind: SourceKind,
    pub enabled: bool,
    pub location: String,
    pub public_base_url: String,
    pub fetch_mode: String,
    pub has_api_key: bool,
    pub tag_mode: TagFilterMode,
    pub tags: Vec<String>,
    pub skip_index_pages: bool,
    pub ignore_encrypted: bool,
    pub last_sync_at: Option<String>,
    pub last_indexed_count: usize,
    pub last_excluded_count: usize,
    pub last_error: Option<String>,
}

/// Internal source record carrying decrypted API key (never serialized to HTTP).
#[derive(Debug, Clone)]
pub struct SourceWithSecret {
    pub meta: SourceRecord,
    pub api_key: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelRecord {
    pub id: String,
    pub display_name: String,
    pub model_id: String,
    pub provider: LlmProvider,
    pub base_url: String,
    pub has_api_key: bool,
    pub context_limit: usize,
    pub reasoning_effort: String,
    pub supports_reasoning_effort: bool,
    pub enabled: bool,
    pub is_default: bool,
    pub sort_order: i32,
}

/// Internal model record carrying decrypted API key (never serialized to HTTP).
#[derive(Debug, Clone)]
pub struct ModelWithSecret {
    pub meta: ModelRecord,
    pub api_key: String,
}

pub fn load_setting<T: DeserializeOwned + Default>(
    db: &Database,
    key: &str,
) -> Result<T, AppError> {
    let raw: Option<String> = db.with_read_conn(|conn| {
        conn.query_row(
            "SELECT value_json FROM settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })?;

    match raw {
        Some(json) => serde_json::from_str(&json)
            .map_err(|e| AppError::Internal(format!("invalid setting json for {key}: {e}"))),
        None => Ok(T::default()),
    }
}

pub fn save_setting<T: Serialize>(db: &Database, key: &str, value: &T) -> Result<(), AppError> {
    let json = serde_json::to_string(value)
        .map_err(|e| AppError::Internal(format!("failed to serialize setting {key}: {e}")))?;
    let now = Utc::now().to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, json, now],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })
}

pub fn save_secret(
    db: &Database,
    secrets: &SecretBox,
    key: &str,
    plaintext: &str,
) -> Result<(), AppError> {
    let enc = secrets.encrypt(plaintext)?;
    let now = Utc::now().to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO secrets (key, value_enc, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_enc = excluded.value_enc, updated_at = excluded.updated_at",
            params![key, enc, now],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })
}

pub fn load_secret(db: &Database, secrets: &SecretBox, key: &str) -> Result<String, AppError> {
    let enc: Option<String> = db.with_read_conn(|conn| {
        conn.query_row(
            "SELECT value_enc FROM secrets WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })?;
    match enc {
        Some(v) => secrets.decrypt(&v),
        None => Ok(String::new()),
    }
}

pub fn has_stored_secret(db: &Database, key: &str) -> Result<bool, AppError> {
    let enc: Option<String> = db.with_read_conn(|conn| {
        conn.query_row(
            "SELECT value_enc FROM secrets WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })?;
    Ok(enc.is_some_and(|v| !v.is_empty()))
}

pub fn list_sources(db: &Database) -> Result<Vec<SourceRecord>, AppError> {
    db.with_read_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, name, kind, enabled, location, fetch_mode, api_key_enc,
                        tag_mode, tags_json, skip_index_pages, ignore_encrypted,
                        last_sync_at, last_indexed_count, last_excluded_count, last_error,
                        public_base_url
                 FROM sources ORDER BY name ASC",
            )
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                let tags_json: String = r.get(8)?;
                let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
                let api_key_enc: String = r.get(6)?;
                Ok(SourceRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind: SourceKind::from_db(&r.get::<_, String>(2)?),
                    enabled: r.get::<_, i64>(3)? != 0,
                    location: r.get(4)?,
                    public_base_url: r.get(15)?,
                    fetch_mode: r.get(5)?,
                    has_api_key: !api_key_enc.is_empty(),
                    tag_mode: TagFilterMode::from_db(&r.get::<_, String>(7)?),
                    tags,
                    skip_index_pages: r.get::<_, i64>(9)? != 0,
                    ignore_encrypted: r.get::<_, i64>(10)? != 0,
                    last_sync_at: r.get(11)?,
                    last_indexed_count: r.get::<_, i64>(12)? as usize,
                    last_excluded_count: r.get::<_, i64>(13)? as usize,
                    last_error: r.get(14)?,
                })
            })
            .map_err(|e| AppError::Internal(e.to_string()))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| AppError::Internal(e.to_string()))
    })
}

pub fn get_source_with_secret(
    db: &Database,
    secrets: &SecretBox,
    id: &str,
) -> Result<Option<SourceWithSecret>, AppError> {
    let row = db.with_read_conn(|conn| {
        conn.query_row(
            "SELECT id, name, kind, enabled, location, fetch_mode, api_key_enc,
                    tag_mode, tags_json, skip_index_pages, ignore_encrypted,
                    last_sync_at, last_indexed_count, last_excluded_count, last_error,
                    public_base_url
             FROM sources WHERE id = ?1",
            params![id],
            |r| {
                let tags_json: String = r.get(8)?;
                let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
                let api_key_enc: String = r.get(6)?;
                Ok((
                    SourceRecord {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        kind: SourceKind::from_db(&r.get::<_, String>(2)?),
                        enabled: r.get::<_, i64>(3)? != 0,
                        location: r.get(4)?,
                        public_base_url: r.get(15)?,
                        fetch_mode: r.get(5)?,
                        has_api_key: !api_key_enc.is_empty(),
                        tag_mode: TagFilterMode::from_db(&r.get::<_, String>(7)?),
                        tags,
                        skip_index_pages: r.get::<_, i64>(9)? != 0,
                        ignore_encrypted: r.get::<_, i64>(10)? != 0,
                        last_sync_at: r.get(11)?,
                        last_indexed_count: r.get::<_, i64>(12)? as usize,
                        last_excluded_count: r.get::<_, i64>(13)? as usize,
                        last_error: r.get(14)?,
                    },
                    api_key_enc,
                ))
            },
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })?;

    match row {
        Some((meta, enc)) => Ok(Some(SourceWithSecret {
            meta,
            api_key: secrets.decrypt(&enc)?,
        })),
        None => Ok(None),
    }
}

pub type EnabledSourcesResult = (Vec<SourceWithSecret>, Vec<(String, String)>);

pub fn list_enabled_sources_with_secrets(
    db: &Database,
    secrets: &SecretBox,
) -> Result<EnabledSourcesResult, AppError> {
    let all = list_sources(db)?;
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for s in all.into_iter().filter(|s| s.enabled) {
        match get_source_with_secret(db, secrets, &s.id) {
            Ok(Some(full)) => out.push(full),
            Ok(None) => {}
            Err(err) => {
                tracing::error!(source = %s.name, error = %err, "failed to decrypt source secret");
                errors.push((s.id, err.to_string()));
            }
        }
    }
    Ok((out, errors))
}

#[derive(Debug, Clone)]
pub struct UpsertSourceInput {
    pub id: String,
    pub name: String,
    pub kind: SourceKind,
    pub enabled: bool,
    pub location: String,
    pub public_base_url: String,
    pub fetch_mode: String,
    /// `None` preserves the existing encrypted key; `Some("")` clears it.
    pub api_key: Option<String>,
    pub tag_mode: TagFilterMode,
    pub tags: Vec<String>,
    pub skip_index_pages: bool,
    pub ignore_encrypted: bool,
}

pub fn upsert_source(
    db: &Database,
    secrets: &SecretBox,
    input: UpsertSourceInput,
) -> Result<SourceRecord, AppError> {
    let tags_json =
        serde_json::to_string(&input.tags).map_err(|e| AppError::Internal(e.to_string()))?;

    let existing_enc: Option<String> = db.with_conn(|conn| {
        conn.query_row(
            "SELECT api_key_enc FROM sources WHERE id = ?1",
            params![input.id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })?;

    let api_key_enc = match input.api_key {
        Some(raw) => secrets.encrypt(&raw)?,
        None => existing_enc.unwrap_or_default(),
    };

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sources (
                id, name, kind, enabled, location, public_base_url, fetch_mode, api_key_enc,
                tag_mode, tags_json, skip_index_pages, ignore_encrypted
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                kind = excluded.kind,
                enabled = excluded.enabled,
                location = excluded.location,
                public_base_url = excluded.public_base_url,
                fetch_mode = excluded.fetch_mode,
                api_key_enc = excluded.api_key_enc,
                tag_mode = excluded.tag_mode,
                tags_json = excluded.tags_json,
                skip_index_pages = excluded.skip_index_pages,
                ignore_encrypted = excluded.ignore_encrypted",
            params![
                input.id,
                input.name,
                input.kind.as_str(),
                i64::from(input.enabled),
                input.location,
                input.public_base_url,
                input.fetch_mode,
                api_key_enc,
                input.tag_mode.as_str(),
                tags_json,
                i64::from(input.skip_index_pages),
                i64::from(input.ignore_encrypted),
            ],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })?;

    get_source_with_secret(db, secrets, &input.id)?
        .map(|s| s.meta)
        .ok_or_else(|| AppError::Internal("source vanished after upsert".into()))
}

pub fn list_models(db: &Database) -> Result<Vec<ModelRecord>, AppError> {
    db.with_read_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, display_name, model_id, provider, base_url, api_key_enc,
                        context_limit, reasoning_effort, enabled, is_default, sort_order,
                        supports_reasoning_effort
                 FROM models ORDER BY sort_order ASC, display_name ASC",
            )
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                let api_key_enc: String = r.get(5)?;
                Ok(ModelRecord {
                    id: r.get(0)?,
                    display_name: r.get(1)?,
                    model_id: r.get(2)?,
                    provider: LlmProvider::from_db(&r.get::<_, String>(3)?),
                    base_url: r.get(4)?,
                    has_api_key: !api_key_enc.is_empty(),
                    context_limit: r.get::<_, i64>(6)? as usize,
                    reasoning_effort: r.get(7)?,
                    supports_reasoning_effort: r.get::<_, i64>(11)? != 0,
                    enabled: r.get::<_, i64>(8)? != 0,
                    is_default: r.get::<_, i64>(9)? != 0,
                    sort_order: r.get(10)?,
                })
            })
            .map_err(|e| AppError::Internal(e.to_string()))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| AppError::Internal(e.to_string()))
    })
}

pub fn get_model_with_secret(
    db: &Database,
    secrets: &SecretBox,
    id: &str,
) -> Result<Option<ModelWithSecret>, AppError> {
    let row = db.with_read_conn(|conn| {
        conn.query_row(
            "SELECT id, display_name, model_id, provider, base_url, api_key_enc,
                    context_limit, reasoning_effort, enabled, is_default, sort_order,
                    supports_reasoning_effort
             FROM models WHERE id = ?1",
            params![id],
            |r| {
                let api_key_enc: String = r.get(5)?;
                Ok((
                    ModelRecord {
                        id: r.get(0)?,
                        display_name: r.get(1)?,
                        model_id: r.get(2)?,
                        provider: LlmProvider::from_db(&r.get::<_, String>(3)?),
                        base_url: r.get(4)?,
                        has_api_key: !api_key_enc.is_empty(),
                        context_limit: r.get::<_, i64>(6)? as usize,
                        reasoning_effort: r.get(7)?,
                        supports_reasoning_effort: r.get::<_, i64>(11)? != 0,
                        enabled: r.get::<_, i64>(8)? != 0,
                        is_default: r.get::<_, i64>(9)? != 0,
                        sort_order: r.get(10)?,
                    },
                    api_key_enc,
                ))
            },
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })?;

    match row {
        Some((meta, enc)) => Ok(Some(ModelWithSecret {
            meta,
            api_key: secrets.decrypt(&enc)?,
        })),
        None => Ok(None),
    }
}

#[derive(Debug, Clone)]
pub struct UpsertModelInput {
    pub id: String,
    pub display_name: String,
    pub model_id: String,
    pub provider: LlmProvider,
    pub base_url: String,
    /// `None` preserves existing encrypted key; `Some("")` clears it.
    pub api_key: Option<String>,
    pub context_limit: usize,
    pub reasoning_effort: String,
    pub supports_reasoning_effort: bool,
    pub enabled: bool,
    pub is_default: bool,
    pub sort_order: i32,
}

pub fn upsert_model(
    db: &Database,
    secrets: &SecretBox,
    input: UpsertModelInput,
) -> Result<ModelRecord, AppError> {
    let existing_enc: Option<String> = db.with_conn(|conn| {
        conn.query_row(
            "SELECT api_key_enc FROM models WHERE id = ?1",
            params![input.id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })?;

    let api_key_enc = match input.api_key {
        Some(raw) => secrets.encrypt(&raw)?,
        None => existing_enc.unwrap_or_default(),
    };

    db.with_conn_mut(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        if input.is_default {
            tx.execute("UPDATE models SET is_default = 0", [])
                .map_err(|e| AppError::Internal(e.to_string()))?;
        }
        tx.execute(
            "INSERT INTO models (
                id, display_name, model_id, provider, base_url, api_key_enc,
                context_limit, reasoning_effort, supports_reasoning_effort, enabled, is_default, sort_order
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET
                display_name = excluded.display_name,
                model_id = excluded.model_id,
                provider = excluded.provider,
                base_url = excluded.base_url,
                api_key_enc = excluded.api_key_enc,
                context_limit = excluded.context_limit,
                reasoning_effort = excluded.reasoning_effort,
                supports_reasoning_effort = excluded.supports_reasoning_effort,
                enabled = excluded.enabled,
                is_default = excluded.is_default,
                sort_order = excluded.sort_order",
            params![
                input.id,
                input.display_name,
                input.model_id,
                input.provider.as_str(),
                input.base_url,
                api_key_enc,
                input.context_limit as i64,
                input.reasoning_effort,
                i64::from(input.supports_reasoning_effort),
                i64::from(input.enabled),
                i64::from(input.is_default),
                input.sort_order,
            ],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
        tx.commit().map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })?;

    get_model_with_secret(db, secrets, &input.id)?
        .map(|m| m.meta)
        .ok_or_else(|| AppError::Internal("model vanished after upsert".into()))
}

/// Fetch source metadata without decrypting its API key (allows replacing keys after key rotation).
pub fn get_source_meta(db: &Database, id: &str) -> Result<Option<SourceRecord>, AppError> {
    db.with_read_conn(|conn| {
        conn.query_row(
            "SELECT id, name, kind, enabled, location, fetch_mode, api_key_enc,
                    tag_mode, tags_json, skip_index_pages, ignore_encrypted,
                    last_sync_at, last_indexed_count, last_excluded_count, last_error,
                    public_base_url
             FROM sources WHERE id = ?1",
            params![id],
            |r| {
                let tags_json: String = r.get(8)?;
                let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
                let api_key_enc: String = r.get(6)?;
                Ok(SourceRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind: SourceKind::from_db(&r.get::<_, String>(2)?),
                    enabled: r.get::<_, i64>(3)? != 0,
                    location: r.get(4)?,
                    public_base_url: r.get(15)?,
                    fetch_mode: r.get(5)?,
                    has_api_key: !api_key_enc.is_empty(),
                    tag_mode: TagFilterMode::from_db(&r.get::<_, String>(7)?),
                    tags,
                    skip_index_pages: r.get::<_, i64>(9)? != 0,
                    ignore_encrypted: r.get::<_, i64>(10)? != 0,
                    last_sync_at: r.get(11)?,
                    last_indexed_count: r.get::<_, i64>(12)? as usize,
                    last_excluded_count: r.get::<_, i64>(13)? as usize,
                    last_error: r.get(14)?,
                })
            },
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })
}

/// Fetch model metadata without decrypting its API key (allows replacing keys after key rotation).
pub fn get_model_meta(db: &Database, id: &str) -> Result<Option<ModelRecord>, AppError> {
    db.with_read_conn(|conn| {
        conn.query_row(
            "SELECT id, display_name, model_id, provider, base_url, api_key_enc,
                    context_limit, reasoning_effort, enabled, is_default, sort_order,
                    supports_reasoning_effort
             FROM models WHERE id = ?1",
            params![id],
            |r| {
                let api_key_enc: String = r.get(5)?;
                Ok(ModelRecord {
                    id: r.get(0)?,
                    display_name: r.get(1)?,
                    model_id: r.get(2)?,
                    provider: LlmProvider::from_db(&r.get::<_, String>(3)?),
                    base_url: r.get(4)?,
                    has_api_key: !api_key_enc.is_empty(),
                    context_limit: r.get::<_, i64>(6)? as usize,
                    reasoning_effort: r.get(7)?,
                    supports_reasoning_effort: r.get::<_, i64>(11)? != 0,
                    enabled: r.get::<_, i64>(8)? != 0,
                    is_default: r.get::<_, i64>(9)? != 0,
                    sort_order: r.get(10)?,
                })
            },
        )
        .optional()
        .map_err(|e| AppError::Internal(e.to_string()))
    })
}

/// Returns `true` if two base URLs point to different origins/hosts (used to prevent saved API keys
/// from leaking to a newly redirected endpoint).
pub fn endpoint_changed(old_url: &str, new_url: &str) -> bool {
    let norm = |s: &str| {
        let t = s.trim().trim_end_matches('/');
        match reqwest::Url::parse(t) {
            Ok(u) => format!(
                "{}://{}:{}",
                u.scheme(),
                u.host_str().unwrap_or("").to_ascii_lowercase(),
                u.port_or_known_default().unwrap_or(0)
            ),
            Err(_) => t.to_ascii_lowercase(),
        }
    };
    norm(old_url) != norm(new_url)
}

pub fn delete_model(db: &Database, id: &str) -> Result<bool, AppError> {
    db.with_conn(|conn| {
        let changed = conn
            .execute("DELETE FROM models WHERE id = ?1", params![id])
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(changed > 0)
    })
}

/// Snapshot of non-secret runtime settings reloaded atomically via `ArcSwap`.
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub assistant: AssistantSettings,
    pub index: IndexSettings,
    pub embedding: EmbeddingSettings,
    pub access: AccessSettings,
}

impl RuntimeConfig {
    pub fn load(db: &Database) -> Result<Self, AppError> {
        Ok(Self {
            assistant: load_setting(db, KEY_ASSISTANT)?,
            index: load_setting(db, KEY_INDEX)?,
            embedding: load_setting(db, KEY_EMBEDDING)?,
            access: load_setting(db, KEY_ACCESS)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_and_encrypted_secrets_round_trip() {
        let db = Database::open_in_memory().unwrap();
        let sb = SecretBox::from_bytes(&[7u8; 32]);

        let cfg = AssistantSettings {
            site_name: "My Blog".into(),
            ..Default::default()
        };
        save_setting(&db, KEY_ASSISTANT, &cfg).unwrap();
        let loaded: AssistantSettings = load_setting(&db, KEY_ASSISTANT).unwrap();
        assert_eq!(loaded.site_name, "My Blog");

        save_secret(&db, &sb, SECRET_EMBEDDING_API_KEY, "sk-12345").unwrap();
        assert!(has_stored_secret(&db, SECRET_EMBEDDING_API_KEY).unwrap());
        assert_eq!(
            load_secret(&db, &sb, SECRET_EMBEDDING_API_KEY).unwrap(),
            "sk-12345"
        );
    }

    #[test]
    fn source_and_model_upsert_preserves_existing_secret() {
        let db = Database::open_in_memory().unwrap();
        let sb = SecretBox::from_bytes(&[3u8; 32]);

        upsert_source(
            &db,
            &sb,
            UpsertSourceInput {
                id: "s1".into(),
                name: "Solorium".into(),
                kind: SourceKind::Ghost,
                enabled: true,
                location: "https://quangmn.com".into(),
                public_base_url: String::new(),
                fetch_mode: "http".into(),
                api_key: Some("ghost-secret".into()),
                tag_mode: TagFilterMode::Exclude,
                tags: vec!["#no-ai".into()],
                skip_index_pages: true,
                ignore_encrypted: true,
            },
        )
        .unwrap();

        // Update without api_key -> preserves encrypted value.
        let updated = upsert_source(
            &db,
            &sb,
            UpsertSourceInput {
                id: "s1".into(),
                name: "Solorium Renamed".into(),
                kind: SourceKind::Ghost,
                enabled: true,
                location: "https://quangmn.com".into(),
                public_base_url: String::new(),
                fetch_mode: "http".into(),
                api_key: None,
                tag_mode: TagFilterMode::Include,
                tags: vec!["#ai-index".into()],
                skip_index_pages: true,
                ignore_encrypted: true,
            },
        )
        .unwrap();
        assert!(updated.has_api_key);
        let full = get_source_with_secret(&db, &sb, "s1").unwrap().unwrap();
        assert_eq!(full.api_key, "ghost-secret");
        assert_eq!(full.meta.tag_mode, TagFilterMode::Include);

        upsert_model(
            &db,
            &sb,
            UpsertModelInput {
                id: "m1".into(),
                display_name: "Llama 3.3".into(),
                model_id: "llama-3.3-70b-versatile".into(),
                provider: LlmProvider::Openai,
                base_url: "https://api.groq.com/openai/v1".into(),
                api_key: Some("groq-key".into()),
                context_limit: 131072,
                reasoning_effort: String::new(),
                supports_reasoning_effort: false,
                enabled: true,
                is_default: true,
                sort_order: 0,
            },
        )
        .unwrap();
        let m = get_model_with_secret(&db, &sb, "m1").unwrap().unwrap();
        assert_eq!(m.api_key, "groq-key");
        assert!(m.meta.is_default);
    }
}
