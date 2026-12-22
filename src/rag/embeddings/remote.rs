use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::net::{
    MAX_EMBED_BODY_BYTES, read_bounded_text, sanitize_reqwest_error, validate_outbound_url,
};
use crate::rag::embeddings::truncate_and_normalize;

#[derive(Debug, Serialize)]
struct EmbeddingRequest<'a> {
    model: &'a str,
    input: &'a [String],
}

#[derive(Debug, Deserialize)]
struct EmbeddingDatum {
    embedding: Vec<f32>,
    #[serde(default)]
    index: usize,
}

#[derive(Debug, Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingDatum>,
}

/// OpenAI-compatible `/v1/embeddings` HTTP client (works with Ollama, OpenAI, vLLM, TEI).
pub async fn fetch_remote_embeddings(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    model: &str,
    inputs: &[String],
    truncate_dim: usize,
    allow_private: bool,
) -> Result<Vec<Vec<f32>>, AppError> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() || model.trim().is_empty() {
        return Err(AppError::BadRequest(
            "Remote embedding backend requires base URL and model ID".into(),
        ));
    }
    let url = format!("{trimmed}/embeddings");
    validate_outbound_url(&url, allow_private)?;
    let mut req = client.post(&url).json(&EmbeddingRequest {
        model,
        input: inputs,
    });
    if !api_key.trim().is_empty() {
        req = req.bearer_auth(api_key.trim());
    }

    let resp = req.send().await.map_err(|e| {
        AppError::BadRequest(format!(
            "Embedding API error: {}",
            sanitize_reqwest_error(e)
        ))
    })?;
    if !resp.status().is_success() {
        return Err(AppError::BadRequest(format!(
            "Embedding API returned HTTP {}",
            resp.status()
        )));
    }

    let raw = read_bounded_text(resp, MAX_EMBED_BODY_BYTES).await?;
    let mut body: EmbeddingResponse = serde_json::from_str(&raw)
        .map_err(|e| AppError::BadRequest(format!("Invalid embedding API JSON: {e}")))?;
    body.data.sort_by_key(|d| d.index);
    Ok(body
        .data
        .into_iter()
        .map(|d| truncate_and_normalize(d.embedding, truncate_dim))
        .collect())
}
