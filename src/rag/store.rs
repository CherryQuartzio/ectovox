use std::collections::{HashMap, HashSet};

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::config::db::{Database, recreate_vec_table};
use crate::config::repo::{IndexMeta, KEY_INDEX_META};
use crate::error::AppError;
use crate::rag::chunker::DocumentChunk;
use crate::rag::embeddings::vec_to_le_bytes;
use crate::sources::SourceDocument;

/// Search hit returned by hybrid (`sqlite-vec` + `FTS5` RRF) retrieval.
#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub chunk_id: String,
    pub title: String,
    pub url: String,
    pub text: String,
    pub tags: Vec<String>,
    pub authors: Vec<String>,
    pub score: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct IndexStats {
    pub ready: bool,
    pub documents: usize,
    pub chunks: usize,
    pub excluded: usize,
}

/// Remove all persisted index rows (documents, chunks, FTS5, `sqlite-vec`) inside an active tx.
pub fn delete_source_rows(conn: &Connection, source_id: &str) -> Result<(), AppError> {
    let has_vec: bool = conn
        .query_row(
            "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'chunks_vec'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);

    if has_vec {
        conn.execute(
            "DELETE FROM chunks_vec WHERE rowid IN (SELECT rowid FROM chunks WHERE source_id = ?1)",
            params![source_id],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;
    }

    conn.execute(
        "DELETE FROM chunks_fts WHERE chunk_id IN (SELECT chunk_id FROM chunks WHERE source_id = ?1)",
        params![source_id],
    )
    .map_err(|e| AppError::Internal(e.to_string()))?;
    conn.execute(
        "DELETE FROM chunks WHERE source_id = ?1",
        params![source_id],
    )
    .map_err(|e| AppError::Internal(e.to_string()))?;
    conn.execute(
        "DELETE FROM documents WHERE source_id = ?1",
        params![source_id],
    )
    .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(())
}

/// Delete a source and all of its index rows (`chunks_vec`, `chunks_fts`, `chunks`, `documents`)
/// in a single atomic SQLite transaction.
pub fn delete_source_atomic(db: &Database, source_id: &str) -> Result<bool, AppError> {
    db.with_conn_mut(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        delete_source_rows(&tx, source_id)?;
        let changed = tx
            .execute("DELETE FROM sources WHERE id = ?1", params![source_id])
            .map_err(|e| AppError::Internal(e.to_string()))?;
        tx.commit().map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(changed > 0)
    })
}

/// Purge all index rows for a disabled source inside a single transaction.
pub fn purge_source_index(db: &Database, source_id: &str) -> Result<(), AppError> {
    db.with_conn_mut(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        delete_source_rows(&tx, source_id)?;
        tx.commit().map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })
}

/// Atomically swap index rows and `index_meta` inside a single SQLite transaction.
///
/// - Filters `sources` on `enabled = 1` so concurrent disables/deletes cannot be resurrected.
/// - Deduplicates documents by `(source_id, external_id)` so Ghost pagination shifts cannot abort.
/// - Writes `KEY_INDEX_META` inside the same transaction so fingerprint and `chunks_vec` never drift.
pub fn replace_index_partial(
    db: &Database,
    replace_source_ids: &[String],
    docs: &[SourceDocument],
    chunks: &[DocumentChunk],
    vectors: &[Vec<f32>],
    full_vec_reset: bool,
    embedding_fingerprint: &str,
) -> Result<IndexStats, AppError> {
    if chunks.len() != vectors.len() {
        return Err(AppError::Internal(format!(
            "chunk/vector count mismatch: {} vs {}",
            chunks.len(),
            vectors.len()
        )));
    }

    let dim = vectors.first().map(|v| v.len()).unwrap_or(0);
    let now = Utc::now().to_rfc3339();

    let mut chunk_counts: HashMap<String, usize> = HashMap::new();
    for c in chunks {
        *chunk_counts.entry(c.document_id.clone()).or_insert(0) += 1;
    }

    db.with_conn_mut(|conn| {
        let tx = conn
            .transaction()
            .map_err(|e| AppError::Internal(e.to_string()))?;

        // Check only *enabled* sources so a disabled/deleted source mid-rebuild stays purged.
        let mut live_sources = HashSet::new();
        {
            let mut stmt = tx
                .prepare("SELECT id FROM sources WHERE enabled = 1")
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let iter = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| AppError::Internal(e.to_string()))?;
            for id in iter.flatten() {
                live_sources.insert(id);
            }
        }

        if full_vec_reset {
            tx.execute("DELETE FROM chunks_fts", [])
                .map_err(|e| AppError::Internal(e.to_string()))?;
            tx.execute("DELETE FROM chunks", [])
                .map_err(|e| AppError::Internal(e.to_string()))?;
            tx.execute("DELETE FROM documents", [])
                .map_err(|e| AppError::Internal(e.to_string()))?;
            if dim > 0 {
                recreate_vec_table(&tx, dim)?;
            } else {
                tx.execute_batch("DROP TABLE IF EXISTS chunks_vec;")
                    .map_err(|e| AppError::Internal(e.to_string()))?;
            }
        } else {
            for sid in replace_source_ids {
                delete_source_rows(&tx, sid)?;
            }
            if dim > 0 {
                let has_vec: bool = tx
                    .query_row(
                        "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'chunks_vec'",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or(false);
                if !has_vec {
                    recreate_vec_table(&tx, dim)?;
                }
            }
        }

        let has_vec: bool = tx
            .query_row(
                "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'chunks_vec'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);

        let mut inserted_docs = HashSet::new();
        for doc in docs {
            if !live_sources.contains(&doc.source_id) {
                continue;
            }
            let doc_id = format!("{}:{}", doc.source_id, doc.external_id);
            if !inserted_docs.insert(doc_id.clone()) {
                // Skip duplicate external IDs (e.g. Ghost pagination shift).
                continue;
            }
            let count = chunk_counts.get(&doc_id).copied().unwrap_or(0);
            let tags_json = serde_json::to_string(&doc.tags).unwrap_or_else(|_| "[]".into());
            tx.execute(
                "INSERT INTO documents (id, source_id, external_id, title, url, tags_json, status, chunk_count, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'indexed', ?7, ?8)",
                params![
                    doc_id,
                    doc.source_id,
                    doc.external_id,
                    doc.title,
                    doc.url,
                    tags_json,
                    count as i64,
                    now,
                ],
            )
            .map_err(|e| AppError::Internal(e.to_string()))?;
        }

        let mut inserted_chunks = HashSet::new();
        for (chunk, vec) in chunks.iter().zip(vectors.iter()) {
            if !inserted_docs.contains(&chunk.document_id) {
                continue;
            }
            if !inserted_chunks.insert(chunk.chunk_id.clone()) {
                continue;
            }
            let meta_json = serde_json::json!({
                "title": chunk.title,
                "url": chunk.url,
                "tags": chunk.tags,
                "authors": chunk.authors,
            })
            .to_string();

            tx.execute(
                "INSERT INTO chunks (chunk_id, document_id, source_id, chunk_index, text, metadata_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    chunk.chunk_id,
                    chunk.document_id,
                    chunk.source_id,
                    chunk.chunk_index as i64,
                    chunk.text,
                    meta_json,
                ],
            )
            .map_err(|e| AppError::Internal(e.to_string()))?;
            let rowid = tx.last_insert_rowid();

            tx.execute(
                "INSERT INTO chunks_fts (chunk_id, title, text) VALUES (?1, ?2, ?3)",
                params![chunk.chunk_id, chunk.title, chunk.text],
            )
            .map_err(|e| AppError::Internal(e.to_string()))?;

            if has_vec && dim > 0 {
                let bytes = vec_to_le_bytes(vec);
                tx.execute(
                    "INSERT INTO chunks_vec (rowid, embedding) VALUES (?1, ?2)",
                    params![rowid, bytes],
                )
                .map_err(|e| AppError::Internal(e.to_string()))?;
            }
        }

        // Persist `index_meta` inside the exact same transaction as the table swap.
        let prev_meta: IndexMeta = tx
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                params![KEY_INDEX_META],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let meta = IndexMeta {
            embedding_fingerprint: if !embedding_fingerprint.is_empty() {
                embedding_fingerprint.to_string()
            } else {
                prev_meta.embedding_fingerprint
            },
            dim: if dim > 0 { dim } else { prev_meta.dim },
            last_rebuild_at: Some(now.clone()),
        };
        let meta_json =
            serde_json::to_string(&meta).map_err(|e| AppError::Internal(e.to_string()))?;
        tx.execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![KEY_INDEX_META, meta_json, now],
        )
        .map_err(|e| AppError::Internal(e.to_string()))?;

        tx.commit()
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(())
    })?;

    get_index_stats(db)
}

#[cfg(test)]
pub fn replace_index(
    db: &Database,
    docs: &[SourceDocument],
    chunks: &[DocumentChunk],
    vectors: &[Vec<f32>],
) -> Result<IndexStats, AppError> {
    replace_index_partial(db, &[], docs, chunks, vectors, true, "test")
}

pub fn get_index_stats(db: &Database) -> Result<IndexStats, AppError> {
    db.with_read_conn(|conn| {
        let docs: i64 = conn
            .query_row("SELECT count(*) FROM documents", [], |r| r.get(0))
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let chunks: i64 = conn
            .query_row("SELECT count(*) FROM chunks", [], |r| r.get(0))
            .map_err(|e| AppError::Internal(e.to_string()))?;
        let excluded: i64 = conn
            .query_row(
                "SELECT coalesce(sum(last_excluded_count), 0) FROM sources",
                [],
                |r| r.get(0),
            )
            .map_err(|e| AppError::Internal(e.to_string()))?;

        Ok(IndexStats {
            ready: chunks > 0,
            documents: docs as usize,
            chunks: chunks as usize,
            excluded: excluded as usize,
        })
    })
}

/// Hybrid vector (`sqlite-vec`) + keyword (`FTS5`) search fused with Reciprocal Rank Fusion (RRF).
/// Verifies `expected_fingerprint` inside the **same** read snapshot as the vector query so a
/// concurrent rebuild swapping models can never mix vector spaces.
pub fn search_hybrid_checked(
    db: &Database,
    query_text: &str,
    query_vec: &[f32],
    expected_fingerprint: Option<&str>,
    top_k: usize,
    use_fts: bool,
) -> Result<Vec<SearchHit>, AppError> {
    let k = top_k.clamp(1, 256);
    let candidate_k = k.saturating_mul(4).clamp(16, 1024);
    const RRF_K: f64 = 60.0;

    db.with_read_conn(|conn| {
        // Hold a single WAL read snapshot across fingerprint check, vector query, and FTS5.
        let tx = conn
            .unchecked_transaction()
            .map_err(|e| AppError::Internal(e.to_string()))?;

        let has_vec: bool = tx
            .query_row(
                "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'chunks_vec'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);

        let fp_matches = match expected_fingerprint {
            None => true,
            Some(fp) => {
                let stored: Option<String> = tx
                    .query_row(
                        "SELECT value_json FROM settings WHERE key = ?1",
                        params![KEY_INDEX_META],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .and_then(|s| serde_json::from_str::<IndexMeta>(&s).ok())
                    .map(|m| m.embedding_fingerprint);
                stored.is_some_and(|s| s.is_empty() || s == fp)
            }
        };

        let mut scores: HashMap<String, f64> = HashMap::new();
        let mut used_vec = false;

        if has_vec && fp_matches && !query_vec.is_empty() {
            let qbytes = vec_to_le_bytes(query_vec);
            if let Ok(mut stmt) = tx.prepare(
                "SELECT c.chunk_id
                 FROM chunks_vec v
                 JOIN chunks c ON c.rowid = v.rowid
                 WHERE v.embedding MATCH ?1 AND k = ?2
                 ORDER BY v.distance",
            ) && let Ok(ids) = stmt.query_map(params![qbytes, candidate_k as i64], |r| {
                r.get::<_, String>(0)
            }) {
                let mut ok_any = false;
                let mut had_err = false;
                for (rank, id_res) in ids.enumerate() {
                    match id_res {
                        Ok(cid) => {
                            ok_any = true;
                            *scores.entry(cid).or_insert(0.0) += 1.0 / (RRF_K + rank as f64 + 1.0);
                        }
                        Err(err) => {
                            had_err = true;
                            tracing::warn!(error = %err, "vector search row error");
                            break;
                        }
                    }
                }
                if ok_any && !had_err {
                    used_vec = true;
                }
            }
        }

        if (use_fts || !used_vec) && !query_text.trim().is_empty() {
            let safe_query: String = query_text
                .split_whitespace()
                .map(|w| w.replace('"', ""))
                .filter(|w| !w.is_empty())
                .map(|w| format!("\"{w}\""))
                .collect::<Vec<_>>()
                .join(" OR ");

            if !safe_query.is_empty()
                && let Ok(mut stmt) = tx.prepare(
                    "SELECT chunk_id FROM chunks_fts WHERE chunks_fts MATCH ?1 ORDER BY bm25(chunks_fts) LIMIT ?2",
                )
                && let Ok(ids) = stmt.query_map(params![safe_query, candidate_k as i64], |r| {
                    r.get::<_, String>(0)
                })
            {
                for (rank, id_res) in ids.enumerate() {
                    if let Ok(cid) = id_res {
                        *scores.entry(cid).or_insert(0.0) += 1.0 / (RRF_K + rank as f64 + 1.0);
                    }
                }
            }
        }

        let mut ranked: Vec<(String, f64)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        ranked.truncate(k);

        let mut hits = Vec::with_capacity(ranked.len());
        for (cid, score) in ranked {
            let row = tx.query_row(
                "SELECT text, metadata_json FROM chunks WHERE chunk_id = ?1",
                params![cid],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            );
            if let Ok((text, meta_json)) = row {
                let meta: serde_json::Value =
                    serde_json::from_str(&meta_json).unwrap_or_default();
                let str_vec = |key: &str| -> Vec<String> {
                    meta.get(key)
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                hits.push(SearchHit {
                    chunk_id: cid,
                    title: meta
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    url: meta
                        .get("url")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    text,
                    tags: str_vec("tags"),
                    authors: str_vec("authors"),
                    score,
                });
            }
        }
        Ok(hits)
    })
}

#[cfg(test)]
pub fn search_hybrid(
    db: &Database,
    query_text: &str,
    query_vec: &[f32],
    top_k: usize,
    use_fts: bool,
) -> Result<Vec<SearchHit>, AppError> {
    search_hybrid_checked(db, query_text, query_vec, None, top_k, use_fts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::models::{SourceKind, TagFilterMode};
    use crate::config::repo::{UpsertSourceInput, upsert_source};
    use crate::crypto::SecretBox;
    use crate::rag::chunker::chunk_documents;

    #[test]
    fn hybrid_search_combines_vector_and_fts5() {
        let db = Database::open_in_memory().unwrap();
        let sb = SecretBox::from_bytes(&[1u8; 32]);
        upsert_source(
            &db,
            &sb,
            UpsertSourceInput {
                id: "s1".into(),
                name: "Blog".into(),
                kind: SourceKind::Ghost,
                enabled: true,
                location: "https://example.com".into(),
                public_base_url: String::new(),
                fetch_mode: "http".into(),
                api_key: None,
                tag_mode: TagFilterMode::Exclude,
                tags: vec![],
                skip_index_pages: true,
                ignore_encrypted: true,
            },
        )
        .unwrap();

        let docs = vec![
            SourceDocument {
                source_id: "s1".into(),
                external_id: "p1".into(),
                title: "Proxmox Homelab".into(),
                url: "https://example.com/proxmox".into(),
                text: "Deploying Ectovox in a lightweight LXC container.".into(),
                tags: vec!["homelab".into()],
                authors: vec!["Quang".into()],
                published_at: None,
            },
            SourceDocument {
                source_id: "s1".into(),
                external_id: "p2".into(),
                title: "Coffee Notes".into(),
                url: "https://example.com/coffee".into(),
                text: "Pour-over brewing ratios and grind sizes.".into(),
                tags: vec!["life".into()],
                authors: vec!["Quang".into()],
                published_at: None,
            },
        ];

        let chunks = chunk_documents(&docs, 200, 20);
        assert_eq!(chunks.len(), 2);
        let vectors = vec![vec![1.0_f32, 0.0, 0.0, 0.0], vec![0.0_f32, 1.0, 0.0, 0.0]];

        let stats = replace_index(&db, &docs, &chunks, &vectors).unwrap();
        assert!(stats.ready);
        assert_eq!(stats.documents, 2);
        assert_eq!(stats.chunks, 2);

        let hits = search_hybrid(&db, "Ectovox LXC", &[0.95, 0.05, 0.0, 0.0], 2, true).unwrap();
        assert_eq!(hits[0].title, "Proxmox Homelab");
    }

    #[test]
    fn partial_replace_preserves_other_source_and_purge_cleans_all_tables() {
        let db = Database::open_in_memory().unwrap();
        let sb = SecretBox::from_bytes(&[2u8; 32]);
        for id in ["s1", "s2"] {
            upsert_source(
                &db,
                &sb,
                UpsertSourceInput {
                    id: id.into(),
                    name: id.into(),
                    kind: SourceKind::Ghost,
                    enabled: true,
                    location: "https://example.com".into(),
                    public_base_url: String::new(),
                    fetch_mode: "http".into(),
                    api_key: None,
                    tag_mode: TagFilterMode::Exclude,
                    tags: vec![],
                    skip_index_pages: true,
                    ignore_encrypted: true,
                },
            )
            .unwrap();
        }

        let docs = vec![
            SourceDocument {
                source_id: "s1".into(),
                external_id: "a".into(),
                title: "Source One".into(),
                url: "https://example.com/a".into(),
                text: "Alpha content stays when s2 updates.".into(),
                tags: vec![],
                authors: vec![],
                published_at: None,
            },
            SourceDocument {
                source_id: "s2".into(),
                external_id: "b".into(),
                title: "Source Two".into(),
                url: "https://example.com/b".into(),
                text: "Beta content old.".into(),
                tags: vec![],
                authors: vec![],
                published_at: None,
            },
        ];
        let chunks = chunk_documents(&docs, 200, 20);
        let vecs = vec![vec![1.0_f32, 0.0], vec![0.0_f32, 1.0]];
        replace_index_partial(&db, &[], &docs, &chunks, &vecs, true, "fp1").unwrap();

        let new_s2 = vec![SourceDocument {
            source_id: "s2".into(),
            external_id: "b".into(),
            title: "Source Two Updated".into(),
            url: "https://example.com/b".into(),
            text: "Beta content new.".into(),
            tags: vec![],
            authors: vec![],
            published_at: None,
        }];
        let new_chunks = chunk_documents(&new_s2, 200, 20);
        let stats = replace_index_partial(
            &db,
            &["s2".into()],
            &new_s2,
            &new_chunks,
            &[vec![0.0_f32, 1.0]],
            false,
            "fp1",
        )
        .unwrap();
        assert_eq!(stats.documents, 2);

        purge_source_index(&db, "s1").unwrap();
        let after = get_index_stats(&db).unwrap();
        assert_eq!(after.documents, 1);
        assert_eq!(after.chunks, 1);
    }
}
