use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use tokio::sync::{Mutex, RwLock, Semaphore};

use crate::config::db::Database;
use crate::config::repo::RuntimeConfig;
use crate::crypto::SecretBox;
use crate::error::AppError;
use crate::net::build_safe_http_client;
use crate::rag::embeddings::ActiveEmbedder;
use crate::rag::scheduler::RefreshCoordinator;
use crate::rate_limit::DynamicRateLimiter;

/// Cached live embedder entry: `(vector_fingerprint, runtime_cache_key, embedder)`.
pub type CachedEmbedder = (String, String, ActiveEmbedder);

/// Shared server state passed to all axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub secrets: SecretBox,
    pub config: Arc<ArcSwap<RuntimeConfig>>,
    http_public: reqwest::Client,
    http_private: reqwest::Client,
    ghost_public: reqwest::Client,
    ghost_private: reqwest::Client,
    embed_public: reqwest::Client,
    embed_private: reqwest::Client,
    pub data_dir: PathBuf,
    pub embedder: Arc<RwLock<Option<CachedEmbedder>>>,
    /// Shared single-flight lock for both background cold loads and rebuilds.
    pub embedder_load_lock: Arc<Mutex<()>>,
    pub embedder_loading: Arc<AtomicBool>,
    pub embedder_last_failure: Arc<Mutex<Option<Instant>>>,
    /// Bumped whenever embedding settings change so slow stale loads/rebuilds are discarded.
    pub embedder_generation: Arc<AtomicU64>,
    pub refresh: RefreshCoordinator,
    pub chat_limiter: DynamicRateLimiter,
    pub login_limiter: DynamicRateLimiter,
    pub auth_semaphore: Arc<Semaphore>,
    pub cookie_secure: bool,
}

impl AppState {
    pub fn new(db: Database, secrets: SecretBox, data_dir: PathBuf) -> Result<Self, AppError> {
        let initial = RuntimeConfig::load(&db)?;
        let http_public = build_safe_http_client(false, false, Duration::from_secs(30))?;
        let http_private = build_safe_http_client(true, false, Duration::from_secs(30))?;
        let ghost_public = build_safe_http_client(false, true, Duration::from_secs(30))?;
        let ghost_private = build_safe_http_client(true, true, Duration::from_secs(30))?;
        let embed_public = build_safe_http_client(false, false, Duration::from_secs(120))?;
        let embed_private = build_safe_http_client(true, false, Duration::from_secs(120))?;
        let cookie_secure = !matches!(
            std::env::var("ECTOVOX_COOKIE_SECURE")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "false" | "no"
        );

        Ok(Self {
            db,
            secrets,
            config: Arc::new(ArcSwap::from_pointee(initial)),
            http_public,
            http_private,
            ghost_public,
            ghost_private,
            embed_public,
            embed_private,
            data_dir,
            embedder: Arc::new(RwLock::new(None)),
            embedder_load_lock: Arc::new(Mutex::new(())),
            embedder_loading: Arc::new(AtomicBool::new(false)),
            embedder_last_failure: Arc::new(Mutex::new(None)),
            embedder_generation: Arc::new(AtomicU64::new(0)),
            refresh: RefreshCoordinator::default(),
            chat_limiter: DynamicRateLimiter::default(),
            login_limiter: DynamicRateLimiter::default(),
            auth_semaphore: Arc::new(Semaphore::new(4)),
            cookie_secure,
        })
    }

    pub fn http_client_for(&self, allow_private: bool) -> reqwest::Client {
        if allow_private {
            self.http_private.clone()
        } else {
            self.http_public.clone()
        }
    }

    /// Ghost requests enforce same-origin redirects so `?key=...` never leaves the Ghost host.
    pub fn ghost_client_for(&self, allow_private: bool) -> reqwest::Client {
        if allow_private {
            self.ghost_private.clone()
        } else {
            self.ghost_public.clone()
        }
    }

    /// Embedding requests use a longer timeout (120s) for CPU-hosted Ollama/vLLM batches.
    pub fn embed_client_for(&self, allow_private: bool) -> reqwest::Client {
        if allow_private {
            self.embed_private.clone()
        } else {
            self.embed_public.clone()
        }
    }

    pub fn reload_config(&self) -> Result<(), AppError> {
        let next = RuntimeConfig::load(&self.db)?;
        self.config.store(Arc::new(next));
        Ok(())
    }

    pub fn current_config(&self) -> Arc<RuntimeConfig> {
        self.config.load_full()
    }

    pub fn bump_embedder_generation(&self) -> u64 {
        self.embedder_generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn current_embedder_generation(&self) -> u64 {
        self.embedder_generation.load(Ordering::SeqCst)
    }

    pub async fn get_embedder(&self) -> Option<CachedEmbedder> {
        self.embedder.read().await.clone()
    }

    pub async fn set_embedder(&self, next: Option<CachedEmbedder>) {
        *self.embedder.write().await = next;
    }
}
