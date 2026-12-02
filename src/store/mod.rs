//! Knowledge persistence.
//!
//! The ingestion and retrieval layers depend on [`KnowledgeStore`], not on a
//! database driver. PostgreSQL + pgvector is the production implementation; an
//! in-memory JSON snapshot keeps local development and tests free of external
//! services.

pub mod memory;
pub mod postgres;

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{
    config::{Settings, StoreBackend},
    knowledge::{KnowledgeDocument, chunker::Chunk},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredDocumentMeta {
    pub id: String,
    pub relative_path: String,
    pub content_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoredChunk {
    pub chunk_id: String,
    pub document_id: String,
    pub title: String,
    pub relative_path: String,
    pub heading_path: String,
    pub content: String,
    pub token_count: usize,
    pub priority: String,
    pub url: Option<String>,
    pub score: f32,
}

#[derive(Debug, Clone)]
pub struct IndexedDocument {
    pub document: KnowledgeDocument,
    pub chunks: Vec<Chunk>,
}

#[derive(Debug, Clone)]
pub struct EmbeddingRecord {
    pub content_hash: String,
    pub embedding: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct IndexBatch {
    pub documents: Vec<IndexedDocument>,
    pub removed_document_ids: Vec<String>,
    pub embeddings: Vec<EmbeddingRecord>,
    pub model: String,
    pub dimensions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexInfo {
    pub version: i64,
    pub documents: usize,
    pub public_documents: usize,
    pub chunks: usize,
    pub embeddings: usize,
    pub model: String,
    pub dimensions: usize,
    pub updated_at_unix_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreStatus {
    pub backend: String,
    pub documents: usize,
    pub public_documents: usize,
    pub chunks: usize,
    pub embeddings: usize,
    pub index_version: Option<i64>,
    pub embedding_model: Option<String>,
    pub embedding_dimensions: Option<usize>,
    pub last_indexed_at: Option<String>,
}

impl StoreStatus {
    pub fn is_ready(&self) -> bool {
        self.public_documents > 0 && self.chunks > 0 && self.index_version.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestionRunSummary {
    pub started_at_unix_seconds: i64,
    pub finished_at_unix_seconds: i64,
    pub documents_seen: usize,
    pub documents_indexed: usize,
    pub documents_unchanged: usize,
    pub documents_skipped_draft: usize,
    pub documents_removed: usize,
    pub documents_failed: usize,
    pub chunks_written: usize,
    pub embeddings_generated: usize,
    pub embeddings_reused: usize,
    pub status: String,
    pub error: Option<String>,
}

#[async_trait]
pub trait KnowledgeStore: Send + Sync {
    fn backend(&self) -> &'static str;

    async fn status(&self) -> Result<StoreStatus, StoreError>;

    async fn existing_documents(&self) -> Result<HashMap<String, StoredDocumentMeta>, StoreError>;

    async fn existing_embeddings(
        &self,
        hashes: &[String],
        model: &str,
        dimensions: usize,
    ) -> Result<HashMap<String, Vec<f32>>, StoreError>;

    async fn apply(&self, batch: IndexBatch) -> Result<IndexInfo, StoreError>;

    async fn vector_search(
        &self,
        query: &[f32],
        model: &str,
        dimensions: usize,
        limit: usize,
    ) -> Result<Vec<ScoredChunk>, StoreError>;

    async fn keyword_search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<ScoredChunk>, StoreError>;

    async fn record_ingestion(&self, summary: &IngestionRunSummary) -> Result<(), StoreError>;
}

/// Builds the configured store. In-memory snapshots are loaded from
/// `INDEX_SNAPSHOT_PATH`; PostgreSQL runs migrations when enabled.
pub async fn load_store(settings: &Settings) -> Result<Arc<dyn KnowledgeStore>, StoreError> {
    match settings.effective_store_backend() {
        StoreBackend::Postgres => {
            let url = settings
                .database_url
                .as_ref()
                .map(|secret| secret.expose().to_owned())
                .ok_or_else(|| StoreError::Configuration("DATABASE_URL is required".to_owned()))?;
            let store = postgres::PgStore::connect(
                &url,
                settings.database_max_connections,
                settings.database_auto_migrate,
            )
            .await?;
            Ok(Arc::new(store))
        }
        StoreBackend::Memory => {
            let store = memory::MemoryStore::load(&settings.index_snapshot_path)?;
            Ok(Arc::new(store))
        }
        StoreBackend::Auto => unreachable!("effective_store_backend resolves Auto"),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("configuration error: {0}")]
    Configuration(String),
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error("snapshot error: {0}")]
    Snapshot(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid embedding: {0}")]
    InvalidEmbedding(String),
}

pub fn vector_to_sql(values: &[f32]) -> String {
    let mut output = String::with_capacity(values.len() * 10 + 2);
    output.push('[');
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str(&value.to_string());
    }
    output.push(']');
    output
}

pub fn vector_from_sql(value: &str) -> Result<Vec<f32>, StoreError> {
    let trimmed = value.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    trimmed
        .split(',')
        .map(|part| {
            part.trim()
                .parse::<f32>()
                .map_err(|error| StoreError::InvalidEmbedding(error.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{vector_from_sql, vector_to_sql};

    #[test]
    fn vector_sql_round_trips() {
        let values = vec![0.1_f32, -0.25, 1.5];
        let encoded = vector_to_sql(&values);
        assert_eq!(encoded, "[0.1,-0.25,1.5]");
        assert_eq!(vector_from_sql(&encoded).expect("parse"), values);
    }
}
