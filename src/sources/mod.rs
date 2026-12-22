pub mod filter;
pub mod ghost;
pub mod quartz;

use serde::{Deserialize, Serialize};

/// Normalized content document produced by Ghost or Quartz loaders.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceDocument {
    pub source_id: String,
    pub external_id: String,
    pub title: String,
    pub url: String,
    pub text: String,
    pub tags: Vec<String>,
    pub authors: Vec<String>,
    pub published_at: Option<String>,
}
