use serde::Deserialize;

use crate::config::repo::SourceWithSecret;
use crate::error::AppError;
use crate::net::{
    MAX_SOURCE_BODY_BYTES, read_bounded_text, sanitize_reqwest_error, validate_outbound_url,
};
use crate::sources::{SourceDocument, filter};

const ACCEPT_VERSION: &str = "v5.0";
const PAGE_LIMIT: usize = 100;
const MAX_PAGES: usize = 500;

#[derive(Debug, Deserialize)]
struct GhostTag {
    #[serde(default)]
    name: String,
    #[serde(default)]
    slug: String,
}

#[derive(Debug, Deserialize)]
struct GhostAuthor {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct GhostItem {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    plaintext: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    tags: Vec<GhostTag>,
    #[serde(default)]
    authors: Vec<GhostAuthor>,
}

#[derive(Debug, Deserialize)]
struct GhostPagination {
    next: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct GhostMeta {
    pagination: Option<GhostPagination>,
}

#[derive(Debug, Deserialize)]
struct GhostCollectionResponse {
    #[serde(default)]
    posts: Vec<GhostItem>,
    #[serde(default)]
    pages: Vec<GhostItem>,
    meta: Option<GhostMeta>,
}

/// Fetch all published posts and pages from Ghost with pagination (`limit=100` loop).
/// Returns `(included_documents, excluded_count)`.
pub async fn fetch_ghost(
    client: &reqwest::Client,
    source: &SourceWithSecret,
    allow_private: bool,
) -> Result<(Vec<SourceDocument>, usize), AppError> {
    let base = source.meta.location.trim().trim_end_matches('/');
    if base.is_empty() || source.api_key.trim().is_empty() {
        return Err(AppError::BadRequest(
            "Ghost source requires both URL and Content API key".into(),
        ));
    }
    validate_outbound_url(base, allow_private)?;

    let mut docs = Vec::new();
    let mut excluded = 0usize;

    for collection in ["posts", "pages"] {
        let items = fetch_collection(client, base, &source.api_key, collection).await?;
        for item in items {
            let mut tags = Vec::with_capacity(item.tags.len() * 2);
            for t in &item.tags {
                if !t.name.is_empty() {
                    tags.push(t.name.clone());
                }
                if !t.slug.is_empty() && t.slug != t.name {
                    tags.push(t.slug.clone());
                }
            }

            if !filter::should_index(source.meta.tag_mode, &source.meta.tags, &tags) {
                excluded += 1;
                continue;
            }

            // Display only non-internal tag names in stored metadata.
            let public_tags: Vec<String> = item
                .tags
                .into_iter()
                .map(|t| t.name)
                .filter(|n| !n.is_empty() && !n.starts_with('#'))
                .collect();

            docs.push(SourceDocument {
                source_id: source.meta.id.clone(),
                external_id: format!("{collection}:{}", item.id),
                title: item.title,
                url: item.url,
                text: item.plaintext.unwrap_or_default(),
                tags: public_tags,
                authors: item
                    .authors
                    .into_iter()
                    .map(|a| a.name)
                    .filter(|n| !n.is_empty())
                    .collect(),
                published_at: item.published_at,
            });
        }
    }

    Ok((docs, excluded))
}

async fn fetch_collection(
    client: &reqwest::Client,
    base: &str,
    api_key: &str,
    collection: &str,
) -> Result<Vec<GhostItem>, AppError> {
    let mut out = Vec::new();

    for page in 1..=MAX_PAGES {
        let url = format!("{base}/ghost/api/content/{collection}/");
        let resp = client
            .get(&url)
            .header("Accept-Version", ACCEPT_VERSION)
            .query(&[
                ("key", api_key),
                ("include", "tags,authors"),
                ("formats", "plaintext"),
                ("limit", &PAGE_LIMIT.to_string()),
                ("page", &page.to_string()),
                ("order", "published_at desc"),
            ])
            .send()
            .await
            .map_err(|e| {
                AppError::BadRequest(format!(
                    "Ghost {collection} request error: {}",
                    sanitize_reqwest_error(e)
                ))
            })?;

        if !resp.status().is_success() {
            return Err(AppError::BadRequest(format!(
                "Ghost {collection} returned HTTP {}",
                resp.status()
            )));
        }

        let body = read_bounded_text(resp, MAX_SOURCE_BODY_BYTES).await?;
        let payload: GhostCollectionResponse = serde_json::from_str(&body)
            .map_err(|e| AppError::BadRequest(format!("Invalid Ghost {collection} JSON: {e}")))?;

        let batch = if collection == "posts" {
            payload.posts
        } else {
            payload.pages
        };
        out.extend(batch);

        let has_next = payload
            .meta
            .and_then(|m| m.pagination)
            .and_then(|p| p.next)
            .is_some();

        if !has_next {
            break;
        }
    }

    Ok(out)
}
