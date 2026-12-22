use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::config::repo::SourceWithSecret;
use crate::error::AppError;
use crate::sources::{SourceDocument, filter};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuartzEntry {
    #[serde(default)]
    slug: String,
    #[serde(default)]
    file_path: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    content: String,
    #[serde(default)]
    date: Option<String>,
}

/// Load documents from a Quartz static site's `static/contentIndex.json`
/// (either over HTTP or from a mounted local directory).
///
/// Encrypted notes (`encryptedContentIndex.json`) are intentionally never fetched
/// when `ignore_encrypted` is enabled.
pub async fn fetch_quartz(
    client: &reqwest::Client,
    source: &SourceWithSecret,
) -> Result<(Vec<SourceDocument>, usize), AppError> {
    let raw = if source.meta.fetch_mode == "local" {
        read_local_index(Path::new(&source.meta.location))?
    } else {
        fetch_http_index(client, &source.meta.location).await?
    };

    let base_url = if source.meta.fetch_mode == "local" {
        String::new()
    } else {
        source
            .meta
            .location
            .trim()
            .trim_end_matches('/')
            .to_string()
    };

    parse_quartz_index(&raw, &base_url, source)
}

fn read_local_index(dir: &Path) -> Result<String, AppError> {
    let nested = dir.join("static").join("contentIndex.json");
    let direct = dir.join("contentIndex.json");
    let path = if nested.exists() {
        nested
    } else if direct.exists() {
        direct
    } else {
        return Err(AppError::BadRequest(format!(
            "No contentIndex.json found under {}",
            dir.display()
        )));
    };
    std::fs::read_to_string(&path)
        .map_err(|e| AppError::BadRequest(format!("Failed to read {}: {e}", path.display())))
}

async fn fetch_http_index(client: &reqwest::Client, location: &str) -> Result<String, AppError> {
    let trimmed = location.trim().trim_end_matches('/');
    let url = if trimmed.ends_with(".json") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/static/contentIndex.json")
    };

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| AppError::BadRequest(format!("Quartz request error for {url}: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::BadRequest(format!(
            "Quartz returned HTTP {} for {url}",
            resp.status()
        )));
    }

    resp.text()
        .await
        .map_err(|e| AppError::BadRequest(format!("Failed to read Quartz response: {e}")))
}

/// Parse Quartz `contentIndex.json` and apply skip/tag filtering rules.
pub fn parse_quartz_index(
    raw_json: &str,
    base_url: &str,
    source: &SourceWithSecret,
) -> Result<(Vec<SourceDocument>, usize), AppError> {
    let entries: BTreeMap<String, QuartzEntry> = serde_json::from_str(raw_json)
        .map_err(|e| AppError::BadRequest(format!("Invalid Quartz contentIndex.json: {e}")))?;

    let mut docs = Vec::new();
    let mut excluded = 0usize;

    for (key, entry) in entries {
        let slug = if entry.slug.is_empty() {
            key.clone()
        } else {
            entry.slug
        };

        if source.meta.skip_index_pages && (slug == "tags/index" || slug.starts_with("tags/")) {
            excluded += 1;
            continue;
        }

        if !filter::should_index(source.meta.tag_mode, &source.meta.tags, &entry.tags) {
            excluded += 1;
            continue;
        }

        let url = if base_url.is_empty() {
            format!("/{slug}")
        } else if slug == "index" {
            format!("{base_url}/")
        } else {
            format!("{base_url}/{slug}")
        };

        let external_id = if entry.file_path.is_empty() {
            slug
        } else {
            entry.file_path
        };

        docs.push(SourceDocument {
            source_id: source.meta.id.clone(),
            external_id,
            title: entry.title,
            url,
            text: entry.content,
            tags: entry.tags,
            authors: Vec::new(),
            published_at: entry.date,
        });
    }

    Ok((docs, excluded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::models::{SourceKind, TagFilterMode};
    use crate::config::repo::SourceRecord;

    fn dummy_source(tag_mode: TagFilterMode, tags: Vec<String>) -> SourceWithSecret {
        SourceWithSecret {
            meta: SourceRecord {
                id: "q1".into(),
                name: "Notebase".into(),
                kind: SourceKind::Quartz,
                enabled: true,
                location: "https://notes.example.com".into(),
                fetch_mode: "http".into(),
                has_api_key: false,
                tag_mode,
                tags,
                skip_index_pages: true,
                ignore_encrypted: true,
                last_sync_at: None,
                last_indexed_count: 0,
                last_excluded_count: 0,
                last_error: None,
            },
            api_key: String::new(),
        }
    }

    #[test]
    fn parses_quartz_schema_and_filters_tags() {
        let sample = r#"{
            "index": {
                "slug": "index",
                "filePath": "index.md",
                "title": "Home",
                "links": [],
                "tags": ["public", "ai-index"],
                "content": "Welcome to my digital notebook.",
                "date": "2026-12-14T08:33:51.294Z"
            },
            "private-note": {
                "slug": "private-note",
                "filePath": "private-note.md",
                "title": "Private",
                "links": [],
                "tags": ["notes"],
                "content": "Should be excluded in include mode."
            },
            "tags/index": {
                "slug": "tags/index",
                "filePath": "tags/index.md",
                "title": "Tag Index",
                "links": [],
                "tags": ["ai-index"],
                "content": "Tag list."
            }
        }"#;

        let src = dummy_source(TagFilterMode::Include, vec!["#ai-index".into()]);
        let (docs, excluded) =
            parse_quartz_index(sample, "https://notes.example.com", &src).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(excluded, 2);
        assert_eq!(docs[0].title, "Home");
        assert_eq!(docs[0].url, "https://notes.example.com/");
    }
}
