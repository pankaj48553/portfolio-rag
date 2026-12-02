//! In-memory knowledge store with optional JSON snapshot persistence.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{OnceLock, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::{
    EmbeddingRecord, IndexBatch, IndexInfo, IngestionRunSummary, KnowledgeStore, ScoredChunk,
    StoreError, StoreStatus, StoredDocumentMeta,
};
use crate::knowledge::{KnowledgeDocument, chunker::Chunk, hash::markdown_plain_text};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct MemorySnapshot {
    version: i64,
    documents: HashMap<String, KnowledgeDocument>,
    chunks: Vec<Chunk>,
    embeddings: HashMap<String, Vec<f32>>,
    model: String,
    dimensions: usize,
    updated_at_unix_seconds: u64,
}

/// Development/test store. Search is brute-force, which is appropriate for a
/// personal knowledge base and keeps the pipeline testable without PostgreSQL.
pub struct MemoryStore {
    path: Option<PathBuf>,
    inner: RwLock<MemorySnapshot>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self {
            path: None,
            inner: RwLock::new(MemorySnapshot::default()),
        }
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref().to_path_buf();
        let snapshot = if path.exists() {
            let bytes = std::fs::read(&path)?;
            serde_json::from_slice(&bytes)
                .map_err(|error| StoreError::Snapshot(format!("{}: {error}", path.display())))?
        } else {
            MemorySnapshot::default()
        };

        Ok(Self {
            path: Some(path),
            inner: RwLock::new(snapshot),
        })
    }

    pub fn snapshot_path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn save(&self, snapshot: &MemorySnapshot) -> Result<(), StoreError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(snapshot)
            .map_err(|error| StoreError::Snapshot(error.to_string()))?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    }
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl KnowledgeStore for MemoryStore {
    fn backend(&self) -> &'static str {
        "memory"
    }

    async fn status(&self) -> Result<StoreStatus, StoreError> {
        let snapshot = self.inner.read().expect("memory store lock");
        let public_documents = snapshot
            .documents
            .values()
            .filter(|document| document.is_public())
            .count();
        let last_indexed_at = (snapshot.updated_at_unix_seconds > 0)
            .then(|| {
                chrono::DateTime::<chrono::Utc>::from_timestamp(
                    snapshot.updated_at_unix_seconds as i64,
                    0,
                )
                .map(|time| time.to_rfc3339())
            })
            .flatten();

        Ok(StoreStatus {
            backend: self.backend().to_owned(),
            documents: snapshot.documents.len(),
            public_documents,
            chunks: snapshot.chunks.len(),
            embeddings: snapshot.embeddings.len(),
            index_version: (snapshot.version > 0).then_some(snapshot.version),
            embedding_model: (!snapshot.model.is_empty()).then(|| snapshot.model.clone()),
            embedding_dimensions: (snapshot.dimensions > 0).then_some(snapshot.dimensions),
            last_indexed_at,
        })
    }

    async fn existing_documents(&self) -> Result<HashMap<String, StoredDocumentMeta>, StoreError> {
        let snapshot = self.inner.read().expect("memory store lock");
        Ok(snapshot
            .documents
            .values()
            .map(|document| {
                (
                    document.id.clone(),
                    StoredDocumentMeta {
                        id: document.id.clone(),
                        relative_path: document.relative_path.clone(),
                        content_hash: document.content_hash.clone(),
                    },
                )
            })
            .collect())
    }

    async fn existing_embeddings(
        &self,
        hashes: &[String],
        model: &str,
        dimensions: usize,
    ) -> Result<HashMap<String, Vec<f32>>, StoreError> {
        let snapshot = self.inner.read().expect("memory store lock");
        let mut found = HashMap::new();
        for hash in hashes {
            if let Some(embedding) = snapshot
                .embeddings
                .get(&embedding_key(model, dimensions, hash))
            {
                found.insert(hash.clone(), embedding.clone());
            }
        }
        Ok(found)
    }

    async fn apply(&self, batch: IndexBatch) -> Result<IndexInfo, StoreError> {
        let mut snapshot = self.inner.write().expect("memory store lock");

        for id in &batch.removed_document_ids {
            snapshot.documents.remove(id);
            snapshot.chunks.retain(|chunk| &chunk.document_id != id);
        }

        snapshot.model = batch.model.clone();
        snapshot.dimensions = batch.dimensions;

        for indexed in batch.documents {
            let document_id = indexed.document.id.clone();
            snapshot
                .documents
                .insert(document_id.clone(), indexed.document);
            snapshot
                .chunks
                .retain(|chunk| chunk.document_id != document_id);
            snapshot.chunks.extend(indexed.chunks);
        }

        for EmbeddingRecord {
            content_hash,
            embedding,
        } in batch.embeddings
        {
            let key = if batch.model.is_empty() {
                content_hash
            } else {
                embedding_key(&batch.model, batch.dimensions, &content_hash)
            };
            snapshot.embeddings.insert(key, embedding);
        }

        snapshot.version += 1;
        snapshot.updated_at_unix_seconds = now_unix_seconds();
        snapshot.chunks.sort_by(|left, right| {
            left.document_id
                .cmp(&right.document_id)
                .then(left.chunk_index.cmp(&right.chunk_index))
        });
        self.save(&snapshot)?;

        Ok(IndexInfo {
            version: snapshot.version,
            documents: snapshot.documents.len(),
            public_documents: snapshot
                .documents
                .values()
                .filter(|document| document.is_public())
                .count(),
            chunks: snapshot.chunks.len(),
            embeddings: snapshot.embeddings.len(),
            model: snapshot.model.clone(),
            dimensions: snapshot.dimensions,
            updated_at_unix_seconds: snapshot.updated_at_unix_seconds,
        })
    }

    async fn vector_search(
        &self,
        query: &[f32],
        model: &str,
        dimensions: usize,
        limit: usize,
    ) -> Result<Vec<ScoredChunk>, StoreError> {
        let snapshot = self.inner.read().expect("memory store lock");
        let mut results = Vec::new();

        for chunk in &snapshot.chunks {
            let Some(document) = snapshot.documents.get(&chunk.document_id) else {
                continue;
            };
            if !document.is_public() {
                continue;
            }
            let Some(embedding) =
                snapshot
                    .embeddings
                    .get(&embedding_key(model, dimensions, &chunk.content_hash))
            else {
                continue;
            };
            let similarity = cosine_similarity(query, embedding);
            if similarity.is_finite() {
                results.push(scored_chunk(chunk, document, similarity));
            }
        }

        results.sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        results.truncate(limit);
        Ok(results)
    }

    async fn keyword_search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<ScoredChunk>, StoreError> {
        let snapshot = self.inner.read().expect("memory store lock");
        let query_terms = tokenize(query);
        if query_terms.is_empty() {
            return Ok(Vec::new());
        }

        let candidates = snapshot
            .chunks
            .iter()
            .filter_map(|chunk| {
                let document = snapshot.documents.get(&chunk.document_id)?;
                document.is_public().then_some((chunk, document))
            })
            .collect::<Vec<_>>();

        let mut document_frequency: HashMap<&str, usize> = HashMap::new();
        let tokenized = candidates
            .iter()
            .map(|(chunk, document)| {
                let text = format!(
                    "{} {} {}",
                    document.title,
                    chunk.heading_path,
                    markdown_plain_text(&chunk.content)
                );
                (tokenize(&text), *chunk, *document)
            })
            .collect::<Vec<_>>();

        for (terms, _, _) in &tokenized {
            let unique = terms.iter().collect::<std::collections::HashSet<_>>();
            for term in unique {
                if query_terms.contains(term) {
                    *document_frequency.entry(term.as_str()).or_default() += 1;
                }
            }
        }

        let total_documents = tokenized.len().max(1) as f32;
        let mut results = Vec::new();

        for (terms, chunk, document) in &tokenized {
            let mut score = 0.0f32;
            let mut matches = 0usize;
            for query_term in &query_terms {
                let frequency = terms.iter().filter(|term| *term == query_term).count();
                if frequency == 0 {
                    continue;
                }
                matches += 1;
                let df = *document_frequency.get(query_term.as_str()).unwrap_or(&0) as f32;
                let idf = ((total_documents + 1.0) / (df + 1.0)).ln() + 1.0;
                score += (1.0 + frequency as f32).ln() * idf;
            }
            if matches == 0 {
                continue;
            }
            let length_penalty = (terms.len().max(1) as f32).sqrt();
            results.push(scored_chunk(chunk, document, score / length_penalty));
        }

        results.sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        results.truncate(limit);
        Ok(results)
    }

    async fn record_ingestion(&self, _summary: &IngestionRunSummary) -> Result<(), StoreError> {
        Ok(())
    }
}

fn scored_chunk(chunk: &Chunk, document: &KnowledgeDocument, score: f32) -> ScoredChunk {
    ScoredChunk {
        chunk_id: format!("{}:{}", chunk.document_id, chunk.chunk_index),
        document_id: chunk.document_id.clone(),
        title: document.title.clone(),
        relative_path: document.relative_path.clone(),
        heading_path: chunk.heading_path.clone(),
        content: chunk.content.clone(),
        token_count: chunk.token_count,
        priority: document.priority.as_str().to_owned(),
        url: document.url.clone(),
        score,
    }
}

fn embedding_key(model: &str, dimensions: usize, hash: &str) -> String {
    format!("{model}\u{1f}{dimensions}\u{1f}{hash}")
}

fn cosine_similarity(left: &[f32], right: &[f32]) -> f32 {
    if left.len() != right.len() || left.is_empty() {
        return -1.0;
    }
    let mut dot = 0.0f32;
    let mut left_norm = 0.0f32;
    let mut right_norm = 0.0f32;
    for (left, right) in left.iter().zip(right) {
        dot += left * right;
        left_norm += left * left;
        right_norm += right * right;
    }
    if left_norm == 0.0 || right_norm == 0.0 {
        return -1.0;
    }
    dot / (left_norm.sqrt() * right_norm.sqrt())
}

fn tokenize(text: &str) -> Vec<String> {
    static TOKEN: OnceLock<Regex> = OnceLock::new();
    let regex =
        TOKEN.get_or_init(|| Regex::new(r"[a-z0-9][a-z0-9+#._\-]*").expect("valid token regex"));

    regex
        .find_iter(&text.to_lowercase())
        .map(|capture| capture.as_str().to_owned())
        .filter(|token| token.len() > 1 && !is_stopword(token))
        .collect()
}

fn is_stopword(token: &str) -> bool {
    matches!(
        token,
        "the"
            | "a"
            | "an"
            | "and"
            | "or"
            | "of"
            | "to"
            | "in"
            | "on"
            | "for"
            | "with"
            | "is"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "has"
            | "have"
            | "had"
            | "do"
            | "does"
            | "did"
            | "what"
            | "which"
            | "who"
            | "how"
            | "where"
            | "when"
            | "why"
            | "can"
            | "could"
            | "would"
            | "should"
            | "i"
            | "you"
            | "he"
            | "she"
            | "it"
            | "we"
            | "they"
            | "his"
            | "her"
            | "their"
            | "this"
            | "that"
            | "these"
            | "those"
            | "at"
            | "by"
            | "as"
            | "from"
            | "about"
    )
}

fn now_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{MemoryStore, embedding_key};
    use crate::{
        knowledge::{
            KnowledgeDocument,
            chunker::Chunk,
            frontmatter::{Category, Frontmatter, Priority, ProjectStatus, Visibility},
        },
        store::{
            EmbeddingRecord, IndexBatch, IndexedDocument, IngestionRunSummary, KnowledgeStore,
        },
    };

    fn document(id: &str, visibility: Visibility, body: &str) -> KnowledgeDocument {
        KnowledgeDocument {
            id: id.to_owned(),
            title: format!("Title {id}"),
            category: Category::Projects,
            doc_type: "project".to_owned(),
            visibility,
            priority: Priority::High,
            tags: vec!["test".to_owned()],
            draft: false,
            updated_at: "2026-12-02".to_owned(),
            project_status: Some(ProjectStatus::CompletedProfessional),
            needs_confirmation: false,
            url: None,
            aliases: Vec::new(),
            relative_path: format!("projects/{id}.md"),
            content: body.to_owned(),
            content_hash: format!("hash-{id}"),
            frontmatter: Frontmatter {
                id: id.to_owned(),
                title: format!("Title {id}"),
                category: Category::Projects,
                doc_type: "project".to_owned(),
                visibility,
                priority: Priority::High,
                tags: vec!["test".to_owned()],
                draft: false,
                updated_at: "2026-12-02".to_owned(),
                project_status: Some(ProjectStatus::CompletedProfessional),
                needs_confirmation: false,
                url: None,
                aliases: Vec::new(),
            },
            bytes: body.len() as u64,
        }
    }

    fn chunk(id: &str, content: &str) -> Chunk {
        Chunk {
            document_id: id.to_owned(),
            chunk_index: 0,
            heading_path: "Heading".to_owned(),
            content: content.to_owned(),
            content_hash: format!("chunk-{id}"),
            token_count: 10,
        }
    }

    async fn seeded_store() -> MemoryStore {
        let store = MemoryStore::new();
        store
            .apply(IndexBatch {
                documents: vec![
                    IndexedDocument {
                        document: document(
                            "public",
                            Visibility::Public,
                            "# Public\n\nRealab Estate frontend work.",
                        ),
                        chunks: vec![chunk("public", "# Public\n\nRealab Estate frontend work.")],
                    },
                    IndexedDocument {
                        document: document(
                            "restricted",
                            Visibility::Restricted,
                            "# Restricted\n\nRealab Estate secret pricing.",
                        ),
                        chunks: vec![chunk(
                            "restricted",
                            "# Restricted\n\nRealab Estate secret pricing.",
                        )],
                    },
                ],
                removed_document_ids: Vec::new(),
                embeddings: vec![
                    EmbeddingRecord {
                        content_hash: "chunk-public".to_owned(),
                        embedding: vec![1.0, 0.0],
                    },
                    EmbeddingRecord {
                        content_hash: "chunk-restricted".to_owned(),
                        embedding: vec![0.0, 1.0],
                    },
                ],
                model: "model".to_owned(),
                dimensions: 2,
            })
            .await
            .expect("apply");
        store
    }

    #[tokio::test]
    async fn vector_search_filters_restricted_documents() {
        let store = seeded_store().await;
        let results = store
            .vector_search(&[1.0, 0.0], "model", 2, 10)
            .await
            .expect("search");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].document_id, "public");
    }

    #[tokio::test]
    async fn keyword_search_finds_exact_names() {
        let store = seeded_store().await;
        let results = store.keyword_search("Realab", 10).await.expect("search");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].document_id, "public");
    }

    #[tokio::test]
    async fn status_reports_index_metadata() {
        let store = seeded_store().await;
        let status = store.status().await.expect("status");

        assert_eq!(status.backend, "memory");
        assert_eq!(status.documents, 2);
        assert_eq!(status.public_documents, 1);
        assert_eq!(status.index_version, Some(1));
    }

    #[tokio::test]
    async fn snapshot_persists_across_loads() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path = directory.path().join("index.json");
        let store = MemoryStore::load(&path).expect("store");
        store
            .apply(IndexBatch {
                documents: vec![IndexedDocument {
                    document: document("public", Visibility::Public, "# Public\n\nText"),
                    chunks: vec![chunk("public", "# Public\n\nText")],
                }],
                removed_document_ids: Vec::new(),
                embeddings: Vec::new(),
                model: "test-model".to_owned(),
                dimensions: 2,
            })
            .await
            .expect("apply");

        let reloaded = MemoryStore::load(&path).expect("reload");
        let status = reloaded.status().await.expect("status");
        assert_eq!(status.documents, 1);
        assert_eq!(status.index_version, Some(1));
        assert!(path.exists());
    }

    #[tokio::test]
    async fn record_ingestion_is_a_no_op() {
        let store = MemoryStore::new();
        store
            .record_ingestion(&IngestionRunSummary {
                started_at_unix_seconds: 0,
                finished_at_unix_seconds: 1,
                documents_seen: 1,
                documents_indexed: 1,
                documents_unchanged: 0,
                documents_skipped_draft: 0,
                documents_removed: 0,
                documents_failed: 0,
                chunks_written: 1,
                embeddings_generated: 1,
                embeddings_reused: 0,
                status: "ok".to_owned(),
                error: None,
            })
            .await
            .expect("record");
    }

    #[test]
    fn embedding_key_is_namespaced() {
        let key = embedding_key("gemini-embedding-2", 768, "abc");
        assert!(key.contains("gemini-embedding-2"));
        assert!(key.ends_with("abc"));
    }
}
