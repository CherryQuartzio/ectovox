pub mod budget;
pub mod guardrails;

use futures_util::{StreamExt, stream::BoxStream};
use rig_core::{
    completion::{CompletionRequest, Message},
    driver::DynModel,
    operation::Completion,
    providers::{anthropic::AnthropicConfig, openai::OpenAIConfig},
    streaming::{Item, StreamEvent},
};

use crate::config::models::LlmProvider;
use crate::config::repo::ModelWithSecret;

/// Error classification for streaming LLM calls (surfaces HTTP 429/503 as `rate_limit` SSE events).
#[derive(Debug)]
pub enum LlmError {
    RateLimited(String),
    Other(String),
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmError::RateLimited(m) | LlmError::Other(m) => f.write_str(m),
        }
    }
}

/// Build a `rig-core` dynamic completion model from a decrypted database registry row.
/// Supports any OpenAI-compatible `base_url` as well as Anthropic Messages API.
pub fn build_model(model: &ModelWithSecret) -> DynModel<Completion> {
    let base_url = model.meta.base_url.trim();
    match model.meta.provider {
        LlmProvider::Openai => {
            let mut cfg = OpenAIConfig::new(model.api_key.clone());
            if !base_url.is_empty() {
                cfg = cfg.with_base_url(base_url);
            }
            cfg.client().chat(model.meta.model_id.clone()).into()
        }
        LlmProvider::Anthropic => {
            let mut cfg = AnthropicConfig::new(model.api_key.clone());
            if !base_url.is_empty() {
                cfg = cfg.with_base_url(base_url);
            }
            cfg.client().completion(model.meta.model_id.clone()).into()
        }
    }
}

fn classify_error(err_str: String) -> LlmError {
    let lower = err_str.to_ascii_lowercase();
    if lower.contains("status 429")
        || lower.contains("http 429")
        || lower.contains("429 too many")
        || lower.contains("status 503")
        || lower.contains("http 503")
        || lower.contains("503 service")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("too many requests")
        || lower.contains("overloaded")
    {
        LlmError::RateLimited(err_str)
    } else {
        LlmError::Other(err_str)
    }
}

/// Build a `CompletionRequest` from system prompt + prior turns + latest user turn.
/// Only attaches `reasoning_effort` for models explicitly flagged as supporting it,
/// avoiding HTTP 400 errors on Anthropic and standard OpenAI-compatible endpoints.
pub fn build_completion_request(
    system_prompt: &str,
    history: &[(String, String)],
    temperature: Option<f64>,
    max_tokens: Option<u64>,
    reasoning_effort: &str,
    supports_reasoning_effort: bool,
    enable_reasoning: bool,
) -> CompletionRequest {
    let latest = history
        .last()
        .map(|(_, content)| content.clone())
        .unwrap_or_default();

    let mut req = CompletionRequest::new(Message::user(latest)).preamble(system_prompt);

    if history.len() > 1 {
        let prior: Vec<Message> = history[..history.len() - 1]
            .iter()
            .map(|(role, content)| {
                if role == "assistant" {
                    Message::assistant(content.clone())
                } else {
                    Message::user(content.clone())
                }
            })
            .collect();
        req = req.messages(prior);
    }

    let is_reasoning_active =
        supports_reasoning_effort && enable_reasoning && !reasoning_effort.trim().is_empty();
    // Omit `temperature` whenever a model is flagged as a reasoning model so models that reason
    // by default never reject the request with HTTP 400 (even when reasoning_effort is blank/off).
    if !supports_reasoning_effort && let Some(t) = temperature {
        req.temperature = Some(t);
    }
    if let Some(m) = max_tokens {
        req.max_tokens = Some(m);
    }

    if is_reasoning_active {
        req.additional_params = Some(serde_json::json!({
            "reasoning_effort": reasoning_effort.trim()
        }));
    }

    req
}

/// Stream text deltas from either OpenAI-compatible or Anthropic models via `rig-core`.
pub async fn stream_text_deltas(
    model: &ModelWithSecret,
    request: CompletionRequest,
) -> Result<BoxStream<'static, Result<String, LlmError>>, LlmError> {
    let client = build_model(model);
    let mut stream = client
        .stream(request)
        .map_err(|e| classify_error(e.to_string()))?;
    let mapped = async_stream::stream! {
        while let Some(item) = stream.next().await {
            match item {
                Ok(Item::Event(StreamEvent::Text { text, .. })) => {
                    if !text.is_empty() {
                        yield Ok(text);
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    yield Err(classify_error(e.to_string()));
                    break;
                }
            }
        }
    };
    Ok(Box::pin(mapped))
}

/// Run a non-streaming single completion (used by the optional guardrail classifier).
pub async fn complete_text(
    model: &ModelWithSecret,
    request: CompletionRequest,
) -> Result<String, LlmError> {
    let mut stream = stream_text_deltas(model, request).await?;
    let mut out = String::new();
    while let Some(chunk) = stream.next().await {
        out.push_str(&chunk?);
    }
    Ok(out)
}
