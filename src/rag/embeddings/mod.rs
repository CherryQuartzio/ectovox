pub mod remote;

use crate::error::AppError;

/// Unified embedding interface covering `fastembed`, custom `hf-hub`/`ort` ONNX,
/// and OpenAI-compatible remote `/v1/embeddings` endpoints.
pub trait Embedder: Send + Sync {
    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, AppError>;
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, AppError>;
    #[allow(dead_code)]
    fn dim(&self) -> usize;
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
