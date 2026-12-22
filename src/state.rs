use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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

/// Shared server state passed to all axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub secrets: SecretBox,
    pub config: Arc<ArcSwap<RuntimeConfig>>,
    http_public: reqwest::Client,
    http_private: reqwest::Client,
    pub data_dir: PathBuf,
    /// Currently active embedder paired with its config fingerprint.
    pub embedder: Arc<RwLock<Option<(String, ActiveEmbedder)>>>,
    /// Serializes cold embedder loads so concurrent requests don't load duplicate copies.
    pub embedder_load_lock: Arc<Mutex<()>>,
    /// Bumped whenever embedding settings change so slow stale loads never overwrite newer configs.
    pub embedder_generation: Arc<AtomicU64>,
    pub refresh: RefreshCoordinator,
    pub chat_limiter: DynamicRateLimiter,
    pub login_limiter: DynamicRateLimiter,
    /// Caps concurrent Argon2id password checks so login floods cannot saturate workers.
    pub auth_semaphore: Arc<Semaphore>,
    pub cookie_secure: bool,
}

impl AppState {
    pub fn new(db: Database, secrets: SecretBox, data_dir: PathBuf) -> Result<Self, AppError> {
        let initial = RuntimeConfig::load(&db)?;
        let http_public = build_safe_http_client(false)?;
        let http_private = build_safe_http_client(true)?;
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
            data_dir,
            embedder: Arc::new(RwLock::new(None)),
            embedder_load_lock: Arc::new(Mutex::new(())),
            embedder_generation: Arc::new(AtomicU64::new(0)),
            refresh: RefreshCoordinator::default(),
            chat_limiter: DynamicRateLimiter::default(),
            login_limiter: DynamicRateLimiter::default(),
            auth_semaphore: Arc::new(Semaphore::new(4)),
            cookie_secure,
        })
    }

    /// Return the SSRF-guarded HTTP client matching the current `allow_private_urls` setting.
    pub fn http_client(&self) -> reqwest::Client {
        if self.current_config().access.allow_private_urls {
            self.http_private.clone()
        } else {
            self.http_public.clone()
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

    pub async fn get_embedder(&self) -> Option<(String, ActiveEmbedder)> {
        self.embedder.read().await.clone()
    }

    pub async fn set_embedder(&self, next: Option<(String, ActiveEmbedder)>) {
        *self.embedder.write().await = next;
    }
}
