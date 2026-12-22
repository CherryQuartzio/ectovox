use serde::{Deserialize, Serialize};

/// Per-source tag filtering strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagFilterMode {
    Exclude,
    Include,
}

impl TagFilterMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            TagFilterMode::Exclude => "exclude",
            TagFilterMode::Include => "include",
        }
    }

    pub fn from_db(raw: &str) -> Self {
        match raw {
            "include" => TagFilterMode::Include,
            _ => TagFilterMode::Exclude,
        }
    }
}

/// Supported content source types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Ghost,
    Quartz,
}

impl SourceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            SourceKind::Ghost => "ghost",
            SourceKind::Quartz => "quartz",
        }
    }

    pub fn from_db(raw: &str) -> Self {
        match raw {
            "quartz" => SourceKind::Quartz,
            _ => SourceKind::Ghost,
        }
    }
}

/// LLM API provider flavor handled via `rig-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LlmProvider {
    Openai,
    Anthropic,
}

impl LlmProvider {
    pub fn as_str(&self) -> &'static str {
        match self {
            LlmProvider::Openai => "openai",
            LlmProvider::Anthropic => "anthropic",
        }
    }

    pub fn from_db(raw: &str) -> Self {
        match raw {
            "anthropic" => LlmProvider::Anthropic,
            _ => LlmProvider::Openai,
        }
    }
}

/// Assistant identity, prompts, and hybrid guardrail settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantSettings {
    pub site_name: String,
    pub author_name: String,
    pub system_prompt: String,
    pub refusal_message: String,
    pub guardrails_enabled: bool,
    pub guardrail_model_id: String,
    pub enable_reasoning: bool,
}

impl Default for AssistantSettings {
    fn default() -> Self {
        Self {
            site_name: "Solorium".to_string(),
            author_name: "Quang Nguyen".to_string(),
            system_prompt: "You are a helpful, concise assistant for {{site_name}} by {{author_name}}. Answer only using the retrieved site content and cite sources cleanly.".to_string(),
            refusal_message: "I can only answer questions about this site and its published content.".to_string(),
            guardrails_enabled: true,
            guardrail_model_id: String::new(),
            enable_reasoning: true,
        }
    }
}

/// Chunking, retrieval, and refresh settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexSettings {
    pub chunk_size: usize,
    pub chunk_overlap: usize,
    pub top_k: usize,
    pub hybrid_search: bool,
    pub refresh_minutes: u64,
}

impl Default for IndexSettings {
    fn default() -> Self {
        Self {
            chunk_size: 500,
            chunk_overlap: 80,
            top_k: 6,
            hybrid_search: true,
            refresh_minutes: 60,
        }
    }
}

/// Public embedding configuration (never includes raw HF token / API key).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EmbeddingSettings {
    /// "preset" (fastembed) | "hf_onnx" (hf-hub + ort) | "remote" (OpenAI-compat API)
    pub backend: String,
    pub model_id: String,
    pub onnx_file: String,
    pub pooling: String,
    pub remote_base_url: String,
    pub truncate_dim: usize,
    pub query_prompt: String,
    pub document_prompt: String,
    pub cpu_threads: usize,
}

impl Default for EmbeddingSettings {
    fn default() -> Self {
        Self {
            backend: "preset".to_string(),
            model_id: "google/embeddinggemma-300m".to_string(),
            onnx_file: "onnx/model_quantized.onnx".to_string(),
            pooling: "mean".to_string(),
            remote_base_url: String::new(),
            truncate_dim: 0,
            query_prompt: "task: search result | query: ".to_string(),
            document_prompt: "title: none | text: ".to_string(),
            cpu_threads: 4,
        }
    }
}

/// Abuse controls, CORS, and session lifetime settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AccessSettings {
    pub rate_limit_per_min: u32,
    pub rate_limit_per_day: u32,
    pub daily_token_budget: u64,
    pub max_messages: usize,
    pub max_message_chars: usize,
    pub allowed_origins: Vec<String>,
    pub session_ttl_days: u32,
    /// Explicit opt-in for connecting sources/remote embeddings to private/loopback IPs (e.g. Ollama on LAN).
    pub allow_private_urls: bool,
    /// Reverse proxy IPs permitted to supply `X-Forwarded-For` / `X-Real-IP`.
    pub trusted_proxies: Vec<String>,
}

impl Default for AccessSettings {
    fn default() -> Self {
        Self {
            rate_limit_per_min: 10,
            rate_limit_per_day: 100,
            daily_token_budget: 500_000,
            max_messages: 20,
            max_message_chars: 4_000,
            allowed_origins: Vec::new(),
            session_ttl_days: 7,
            allow_private_urls: false,
            trusted_proxies: Vec::new(),
        }
    }
}
