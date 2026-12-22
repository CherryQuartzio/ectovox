use serde::{Deserialize, Serialize};
use text_splitter::{ChunkConfig, TextSplitter};

use crate::sources::SourceDocument;

/// A single indexed text chunk derived from a `SourceDocument`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentChunk {
    pub chunk_id: String,
    pub document_id: String,
    pub source_id: String,
    pub chunk_index: usize,
    pub title: String,
    pub url: String,
    pub text: String,
    /// Title-prefixed text passed to the embedding model for richer topic context.
    pub embed_text: String,
    pub tags: Vec<String>,
    pub authors: Vec<String>,
}

/// Split normalized source documents into overlapping chunks using `text-splitter`.
///
/// `chunk_size` and `chunk_overlap` are expressed in approximate tokens (~4 chars/token).
pub fn chunk_documents(
    docs: &[SourceDocument],
    chunk_size_tokens: usize,
    overlap_tokens: usize,
) -> Vec<DocumentChunk> {
    let char_capacity = chunk_size_tokens.max(64).saturating_mul(4);
    let char_overlap = overlap_tokens
        .min(chunk_size_tokens.saturating_sub(1))
        .saturating_mul(4);

    let config = ChunkConfig::new(char_capacity)
        .with_overlap(char_overlap)
        .expect("overlap is strictly smaller than chunk capacity");
    let splitter = TextSplitter::new(config);

    let mut out = Vec::new();
    for doc in docs {
        let trimmed = doc.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let doc_id = format!("{}:{}", doc.source_id, doc.external_id);
        for (idx, piece) in splitter.chunks(trimmed).enumerate() {
            let body = piece.trim();
            if body.is_empty() {
                continue;
            }
            let embed_text = if doc.title.trim().is_empty() {
                body.to_string()
            } else {
                format!("{}\n\n{body}", doc.title.trim())
            };
            out.push(DocumentChunk {
                chunk_id: format!("{doc_id}#{idx}"),
                document_id: doc_id.clone(),
                source_id: doc.source_id.clone(),
                chunk_index: idx,
                title: doc.title.clone(),
                url: doc.url.clone(),
                text: body.to_string(),
                embed_text,
                tags: doc.tags.clone(),
                authors: doc.authors.clone(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_long_document_with_title_prefix() {
        let doc = SourceDocument {
            source_id: "s1".into(),
            external_id: "posts:1".into(),
            title: "Rust RAG".into(),
            url: "https://example.com/rust-rag".into(),
            text: "Paragraph one about Ectovox and Ghost CMS. ".repeat(60),
            tags: vec!["rust".into()],
            authors: vec!["Quang".into()],
            published_at: None,
        };
        let chunks = chunk_documents(&[doc], 120, 20);
        assert!(chunks.len() >= 2);
        assert_eq!(chunks[0].chunk_index, 0);
        assert!(chunks[0].embed_text.starts_with("Rust RAG\n\n"));
        assert!(!chunks[0].text.starts_with("Rust RAG\n\n"));
    }
}
