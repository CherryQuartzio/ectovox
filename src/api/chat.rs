use std::convert::Infallible;

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{
        IntoResponse,
        sse::{Event, Sse},
    },
    routing::post,
};
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::repo::{ModelWithSecret, get_model_with_secret, list_models};
use crate::error::AppError;
use crate::llm::{
    LlmError,
    budget::{add_tokens_today, budget_exceeded, estimate_tokens},
    build_completion_request,
    guardrails::is_message_allowed,
    stream_text_deltas,
};
use crate::rag::{scheduler::ensure_embedder, store::search_hybrid};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Deserialize)]
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    pub model: Option<String>,
}

#[derive(Debug, Serialize)]
struct SourceCitation {
    title: String,
    url: String,
}

pub fn router() -> Router<AppState> {
    Router::new().route("/chat", post(chat))
}

fn sse_event(payload: serde_json::Value) -> Event {
    Event::default().data(payload.to_string())
}

fn single_text_sse(text: String) -> impl IntoResponse {
    let items = vec![
        Ok::<Event, Infallible>(sse_event(json!({ "type": "delta", "text": text }))),
        Ok::<Event, Infallible>(sse_event(json!({ "type": "done" }))),
    ];
    sse_response(stream::iter(items))
}

fn sse_response<S>(stream: S) -> impl IntoResponse
where
    S: futures_util::Stream<Item = Result<Event, Infallible>> + Send + 'static,
{
    let mut headers = HeaderMap::new();
    headers.insert("X-Accel-Buffering", HeaderValue::from_static("no"));
    (StatusCode::OK, headers, Sse::new(stream)).into_response()
}

fn resolve_model(
    state: &AppState,
    requested: Option<&str>,
) -> Result<Option<ModelWithSecret>, AppError> {
    let all = list_models(&state.db)?;
    let enabled: Vec<_> = all.into_iter().filter(|m| m.enabled).collect();
    if enabled.is_empty() {
        return Ok(None);
    }

    let chosen = requested
        .and_then(|req| enabled.iter().find(|m| m.id == req || m.model_id == req))
        .or_else(|| enabled.iter().find(|m| m.is_default))
        .or_else(|| enabled.first());

    match chosen {
        Some(m) => get_model_with_secret(&state.db, &state.secrets, &m.id),
        None => Ok(None),
    }
}

fn render_system_prompt(template: &str, site: &str, author: &str, context: &str) -> String {
    let base = template
        .replace("{{site_name}}", site)
        .replace("{{author_name}}", author);
    if context.trim().is_empty() {
        base
    } else {
        format!("{base}\n\n## Retrieved Site Content\n{context}")
    }
}

async fn chat(
    State(state): State<AppState>,
    Json(body): Json<ChatRequest>,
) -> axum::response::Response {
    let cfg = state.current_config();

    if body.messages.is_empty() {
        return single_text_sse("Please enter a message.".into()).into_response();
    }
    if body.messages.len() > cfg.access.max_messages {
        return single_text_sse("Conversation is too long. Please start a new chat.".into())
            .into_response();
    }
    if body.messages.last().is_some_and(|m| m.role != "user") {
        return single_text_sse("The last message must be from the user.".into()).into_response();
    }
    for m in &body.messages {
        if m.role != "user" && m.role != "assistant" {
            return single_text_sse("Unsupported message role.".into()).into_response();
        }
        if m.content.trim().is_empty() || m.content.chars().count() > cfg.access.max_message_chars {
            return single_text_sse("That message is invalid or too long.".into()).into_response();
        }
    }

    if budget_exceeded(&state.db, cfg.access.daily_token_budget).unwrap_or(false) {
        return single_text_sse(
            "The assistant has reached today's usage limit. Please try again later.".into(),
        )
        .into_response();
    }

    let model = match resolve_model(&state, body.model.as_deref()) {
        Ok(Some(m)) => m,
        Ok(None) => {
            return single_text_sse(
                "No inference model is configured. Please configure one in Ectovox Settings."
                    .into(),
            )
            .into_response();
        }
        Err(err) => {
            tracing::error!(error = %err, "failed to resolve model");
            return single_text_sse("Something went wrong. Please try again.".into())
                .into_response();
        }
    };

    let latest = body
        .messages
        .last()
        .map(|m| m.content.clone())
        .unwrap_or_default();
    if !is_message_allowed(&state, &latest).await {
        return single_text_sse(cfg.assistant.refusal_message.clone()).into_response();
    }

    // Retrieve context gracefully: if embedder/index fails, still answer rather than 500-ing.
    let hits = match ensure_embedder(&state).await {
        Ok(embedder) => match embedder.embed_query(&latest).await {
            Ok(qvec) => search_hybrid(
                &state.db,
                &latest,
                &qvec,
                cfg.index.top_k,
                cfg.index.hybrid_search,
            )
            .unwrap_or_default(),
            Err(err) => {
                tracing::warn!(error = %err, "query embedding failed; answering without context");
                Vec::new()
            }
        },
        Err(err) => {
            tracing::warn!(error = %err, "embedder unavailable; answering without context");
            Vec::new()
        }
    };

    let mut citations = Vec::new();
    let mut context_parts = Vec::new();
    for (idx, hit) in hits.iter().enumerate() {
        context_parts.push(format!(
            "[{}] {} ({})\n{}",
            idx + 1,
            hit.title,
            hit.url,
            hit.text
        ));
        if !hit.url.is_empty() && !citations.iter().any(|c: &SourceCitation| c.url == hit.url) {
            citations.push(SourceCitation {
                title: hit.title.clone(),
                url: hit.url.clone(),
            });
        }
    }
    let context = context_parts.join("\n\n---\n\n");
    let sys_prompt = render_system_prompt(
        &cfg.assistant.system_prompt,
        &cfg.assistant.site_name,
        &cfg.assistant.author_name,
        &context,
    );

    let history: Vec<(String, String)> = body
        .messages
        .into_iter()
        .map(|m| (m.role, m.content))
        .collect();
    let req = build_completion_request(
        &sys_prompt,
        &history,
        Some(0.3),
        Some(1024),
        &model.meta.reasoning_effort,
        cfg.assistant.enable_reasoning,
    );

    let ctx_limit = model.meta.context_limit;
    let prompt_tokens =
        estimate_tokens(&sys_prompt) + history.iter().map(|(_, c)| estimate_tokens(c)).sum::<u64>();
    let input_tokens = estimate_tokens(&context) + estimate_tokens(&latest);
    let model_label = model.meta.id.clone();
    let db = state.db.clone();

    let sse_stream = async_stream::stream! {
        let mut produced = String::new();
        match stream_text_deltas(&model, req).await {
            Ok(mut delta_stream) => {
                while let Some(item) = delta_stream.next().await {
                    match item {
                        Ok(text) => {
                            produced.push_str(&text);
                            yield Ok::<Event, Infallible>(sse_event(json!({
                                "type": "delta",
                                "text": text,
                            })));
                        }
                        Err(LlmError::RateLimited(err)) => {
                            tracing::warn!(model = %model_label, error = %err, "provider rate limit hit");
                            yield Ok::<Event, Infallible>(sse_event(json!({
                                "type": "rate_limit",
                                "model": model_label,
                            })));
                            break;
                        }
                        Err(LlmError::Other(err)) => {
                            tracing::error!(model = %model_label, error = %err, "stream error");
                            yield Ok::<Event, Infallible>(sse_event(json!({
                                "type": "error",
                                "text": "Something went wrong. Please try again.",
                            })));
                            break;
                        }
                    }
                }
            }
            Err(LlmError::RateLimited(err)) => {
                tracing::warn!(model = %model_label, error = %err, "provider rate limit hit");
                yield Ok::<Event, Infallible>(sse_event(json!({
                    "type": "rate_limit",
                    "model": model_label,
                })));
            }
            Err(LlmError::Other(err)) => {
                tracing::error!(model = %model_label, error = %err, "completion start error");
                yield Ok::<Event, Infallible>(sse_event(json!({
                    "type": "error",
                    "text": "Something went wrong. Please try again.",
                })));
            }
        }

        let produced_tokens = estimate_tokens(&produced);
        let total_tokens = input_tokens + produced_tokens;
        let _ = add_tokens_today(&db, total_tokens);

        yield Ok::<Event, Infallible>(sse_event(json!({
            "type": "done",
            "sources": citations,
            "usage": {
                "total_tokens": total_tokens,
                "context_used": prompt_tokens + produced_tokens,
                "context_limit": ctx_limit,
            }
        })));
    };

    sse_response(sse_stream).into_response()
}
