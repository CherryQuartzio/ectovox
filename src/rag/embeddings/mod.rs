pub mod local;
pub mod remote;

use std::path::Path;
use std::sync::Arc;

use crate::config::models::EmbeddingSettings;
use crate::error::AppError;

/// Unified embedding interface covering `fastembed`, custom `hf-hub`/`ort` ONNX,
/// and OpenAI-compatible remote `/v1/embeddings` endpoints.
pub trait Embedder: Send + Sync {
    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, AppError>;
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, AppError>;
    #[allow(dead_code)]
    fn dim(&self) -> usize;
}

/// Async-friendly embedding wrapper delegating to either a local CPU model
/// (executed inside `tokio::task::spawn_blocking`) or a remote `/v1/embeddings` API.
#[derive(Clone)]
pub enum ActiveEmbedder {
    Local(Arc<dyn Embedder>),
    Remote {
        client: reqwest::Client,
        base_url: String,
        api_key: String,
        model: String,
        query_prompt: String,
        document_prompt: String,
        truncate_dim: usize,
        allow_private: bool,
    },
}

impl ActiveEmbedder {
    pub fn build(
        settings: &EmbeddingSettings,
        hf_token: &str,
        api_key: &str,
        cache_dir: &Path,
        http: reqwest::Client,
        allow_private: bool,
    ) -> Result<Self, AppError> {
        if settings.backend == "remote" {
            return Ok(Self::Remote {
                client: http,
                base_url: settings.remote_base_url.clone(),
                api_key: api_key.to_string(),
                model: settings.model_id.clone(),
                query_prompt: settings.query_prompt.clone(),
                document_prompt: settings.document_prompt.clone(),
                truncate_dim: settings.truncate_dim,
                allow_private,
            });
        }
        let local_model = local::LocalEmbedder::load(settings, hf_token, cache_dir)?;
        Ok(Self::Local(Arc::new(local_model)))
    }

    pub async fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, AppError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        match self {
            Self::Local(model) => {
                let model = Arc::clone(model);
                let owned = texts.to_vec();
                tokio::task::spawn_blocking(move || model.embed_documents(&owned))
                    .await
                    .map_err(|e| AppError::Internal(format!("embedding task panicked: {e}")))?
            }
            Self::Remote {
                client,
                base_url,
                api_key,
                model,
                document_prompt,
                truncate_dim,
                allow_private,
                ..
            } => {
                let prefixed: Vec<String> = texts
                    .iter()
                    .map(|t| format!("{document_prompt}{t}"))
                    .collect();
                remote::fetch_remote_embeddings(
                    client,
                    base_url,
                    api_key,
                    model,
                    &prefixed,
                    *truncate_dim,
                    *allow_private,
                )
                .await
            }
        }
    }

    pub async fn embed_query(&self, text: &str) -> Result<Vec<f32>, AppError> {
        match self {
            Self::Local(model) => {
                let model = Arc::clone(model);
                let owned = text.to_string();
                tokio::task::spawn_blocking(move || model.embed_query(&owned))
                    .await
                    .map_err(|e| AppError::Internal(format!("embedding task panicked: {e}")))?
            }
            Self::Remote {
                client,
                base_url,
                api_key,
                model,
                query_prompt,
                truncate_dim,
                allow_private,
                ..
            } => {
                let prefixed = vec![format!("{query_prompt}{text}")];
                let mut res = remote::fetch_remote_embeddings(
                    client,
                    base_url,
                    api_key,
                    model,
                    &prefixed,
                    *truncate_dim,
                    *allow_private,
                )
                .await?;
                res.pop().ok_or_else(|| {
                    AppError::Internal("remote embedder returned empty output".into())
                })
            }
        }
    }
}

/// Stable fingerprint for vector-space compatibility (triggers re-index only when vectors change).
pub fn embedding_fingerprint(settings: &EmbeddingSettings) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}",
        settings.backend.trim(),
        settings.model_id.trim(),
        settings.onnx_file.trim(),
        settings.pooling.trim(),
        settings.remote_base_url.trim().trim_end_matches('/'),
        settings.truncate_dim,
        settings.query_prompt,
        settings.document_prompt,
    )
}

/// Runtime cache key covering credentials, network policy, and CPU threads so updating them
/// invalidates the cached embedder immediately without forcing a full index wipe.
pub fn embedder_runtime_key(
    settings: &EmbeddingSettings,
    api_key: &str,
    hf_token: &str,
    allow_private: bool,
) -> String {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(api_key.as_bytes());
    hasher.update(b"\0");
    hasher.update(hf_token.as_bytes());
    let cred_hash = URL_SAFE_NO_PAD.encode(hasher.finalize());
    format!(
        "{}|{}|{}|{cred_hash}",
        embedding_fingerprint(settings),
        allow_private,
        settings.cpu_threads
    )
}

/// Optional Matryoshka truncation followed by L2 normalization for cosine similarity.
pub fn truncate_and_normalize(mut vec: Vec<f32>, truncate_dim: usize) -> Vec<f32> {
    if truncate_dim > 0 && vec.len() > truncate_dim {
        vec.truncate(truncate_dim);
    }
    let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    vec
}

/// Convert an `f32` embedding slice to little-endian raw bytes for `sqlite-vec`.
pub fn vec_to_le_bytes(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for v in vec {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_and_l2_normalizes() {
        let out = truncate_and_normalize(vec![3.0, 4.0, 100.0], 2);
        assert_eq!(out.len(), 2);
        assert!((out[0] - 0.6).abs() < 1e-5);
        assert!((out[1] - 0.8).abs() < 1e-5);
    }
}
