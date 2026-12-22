use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use tokio::sync::RwLock;

use crate::config::db::Database;
use crate::config::repo::RuntimeConfig;
use crate::crypto::SecretBox;
use crate::error::AppError;
use crate::rag::embeddings::ActiveEmbedder;
use crate::rag::scheduler::RefreshCoordinator;

/// Shared server state passed to all axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub secrets: SecretBox,
    pub config: Arc<ArcSwap<RuntimeConfig>>,
    pub http: reqwest::Client,
    pub data_dir: PathBuf,
    pub embedder: Arc<RwLock<Option<ActiveEmbedder>>>,
    pub refresh: RefreshCoordinator,
}

impl AppState {
    pub fn new(db: Database, secrets: SecretBox, data_dir: PathBuf) -> Result<Self, AppError> {
        let initial = RuntimeConfig::load(&db)?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("ectovox/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| AppError::Internal(format!("failed to build http client: {e}")))?;

        Ok(Self {
            db,
            secrets,
            config: Arc::new(ArcSwap::from_pointee(initial)),
            http,
            data_dir,
            embedder: Arc::new(RwLock::new(None)),
            refresh: RefreshCoordinator::default(),
        })
    }

    pub fn reload_config(&self) -> Result<(), AppError> {
        let next = RuntimeConfig::load(&self.db)?;
        self.config.store(Arc::new(next));
        Ok(())
    }

    pub fn current_config(&self) -> Arc<RuntimeConfig> {
        self.config.load_full()
    }

    pub async fn get_embedder(&self) -> Option<ActiveEmbedder> {
        self.embedder.read().await.clone()
    }

    pub async fn set_embedder(&self, next: Option<ActiveEmbedder>) {
        *self.embedder.write().await = next;
    }
}
