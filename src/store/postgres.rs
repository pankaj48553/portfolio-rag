//! PostgreSQL + pgvector store.
//!
//! All SQL is parameterized. The schema stores embeddings independently of
//! chunks, keyed by `(content_hash, model, dimensions)`, so unchanged chunks
//! are never re-embedded. Deletions and upserts happen in one transaction.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use uuid::Uuid;

use super::{
    EmbeddingRecord, IndexBatch, IndexInfo, IngestionRunSummary, KnowledgeStore, ScoredChunk,
    StoreError, StoreStatus, StoredDocumentMeta, vector_from_sql, vector_to_sql,
};

pub const VECTOR_DIMENSIONS: usize = 768;

pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    pub async fn connect(
        database_url: &str,
        max_connections: u32,
        auto_migrate: bool,
    ) -> Result<Self, StoreError> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections.max(1))
            .connect(database_url)
            .await?;

        if auto_migrate {
            sqlx::migrate!("./migrations").run(&pool).await?;
        }

        Ok(Self { pool })
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

#[derive(Debug, sqlx::FromRow)]
struct ChunkRow {
    chunk_id: String,
    document_id: String,
    title: String,
    relative_path: String,
    heading_path: String,
    content: String,
    token_count: i32,
    priority: String,
    url: Option<String>,
    score: f64,
}

impl ChunkRow {
    fn into_scored(self) -> ScoredChunk {
        ScoredChunk {
            chunk_id: self.chunk_id,
            document_id: self.document_id,
            title: self.title,
            relative_path: self.relative_path,
            heading_path: self.heading_path,
            content: self.content,
            token_count: self.token_count.max(0) as usize,
            priority: self.priority,
            url: self.url,
            score: self.score as f32,
        }
    }
}

#[async_trait]
impl KnowledgeStore for PgStore {
    fn backend(&self) -> &'static str {
        "postgres"
    }

    async fn status(&self) -> Result<StoreStatus, StoreError> {
        let documents = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM documents")
            .fetch_one(&self.pool)
            .await?;
        let public_documents = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM documents WHERE visibility = 'public' AND draft = false",
        )
        .fetch_one(&self.pool)
        .await?;
        let chunks = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM document_chunks")
            .fetch_one(&self.pool)
            .await?;
        let embeddings = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM embeddings")
            .fetch_one(&self.pool)
            .await?;
        let index_version =
            sqlx::query_scalar::<_, Option<i64>>("SELECT max(version) FROM index_versions")
                .fetch_one(&self.pool)
                .await?;
        let last_indexed_at = sqlx::query_scalar::<_, Option<DateTime<Utc>>>(
            "SELECT max(created_at) FROM index_versions",
        )
        .fetch_one(&self.pool)
        .await?;
        let embedding_model = sqlx::query_scalar::<_, Option<String>>(
            "SELECT model FROM embeddings ORDER BY created_at DESC LIMIT 1",
        )
        .fetch_one(&self.pool)
        .await?;
        let embedding_dimensions = sqlx::query_scalar::<_, Option<i32>>(
            "SELECT dimensions FROM embeddings ORDER BY created_at DESC LIMIT 1",
        )
        .fetch_one(&self.pool)
        .await?;

        Ok(StoreStatus {
            backend: self.backend().to_owned(),
            documents: documents.max(0) as usize,
            public_documents: public_documents.max(0) as usize,
            chunks: chunks.max(0) as usize,
            embeddings: embeddings.max(0) as usize,
            index_version,
            embedding_model,
            embedding_dimensions: embedding_dimensions.map(|value| value.max(0) as usize),
            last_indexed_at: last_indexed_at.map(|value| value.to_rfc3339()),
        })
    }

    async fn existing_documents(&self) -> Result<HashMap<String, StoredDocumentMeta>, StoreError> {
        let rows = sqlx::query("SELECT id, relative_path, content_hash FROM documents")
            .fetch_all(&self.pool)
            .await?;

        let mut documents = HashMap::with_capacity(rows.len());
        for row in rows {
            let id: String = row.try_get("id")?;
            documents.insert(
                id.clone(),
                StoredDocumentMeta {
                    id,
                    relative_path: row.try_get("relative_path")?,
                    content_hash: row.try_get("content_hash")?,
                },
            );
        }
        Ok(documents)
    }

    async fn existing_embeddings(
        &self,
        hashes: &[String],
        model: &str,
        dimensions: usize,
    ) -> Result<HashMap<String, Vec<f32>>, StoreError> {
        if hashes.is_empty() {
            return Ok(HashMap::new());
        }
        ensure_dimensions(dimensions)?;

        let rows = sqlx::query(
            "SELECT content_hash, embedding::text AS embedding
             FROM embeddings
             WHERE model = $1 AND dimensions = $2 AND content_hash = ANY($3)",
        )
        .bind(model)
        .bind(dimensions as i32)
        .bind(hashes)
        .fetch_all(&self.pool)
        .await?;

        let mut embeddings = HashMap::with_capacity(rows.len());
        for row in rows {
            let hash: String = row.try_get("content_hash")?;
            let encoded: String = row.try_get("embedding")?;
            embeddings.insert(hash, vector_from_sql(&encoded)?);
        }
        Ok(embeddings)
    }

    async fn apply(&self, batch: IndexBatch) -> Result<IndexInfo, StoreError> {
        ensure_dimensions(batch.dimensions)?;
        let model = batch.model.clone();
        let dimensions = batch.dimensions;
        let document_count = batch.documents.len() as i32;

        let mut tx = self.pool.begin().await?;

        let version: i64 = sqlx::query_scalar(
            "INSERT INTO index_versions (document_count) VALUES ($1) RETURNING version",
        )
        .bind(document_count)
        .fetch_one(&mut *tx)
        .await?;

        if !batch.removed_document_ids.is_empty() {
            sqlx::query("DELETE FROM documents WHERE id = ANY($1)")
                .bind(&batch.removed_document_ids)
                .execute(&mut *tx)
                .await?;
        }

        for indexed in batch.documents {
            let document = indexed.document;
            let frontmatter = serde_json::to_value(&document.frontmatter)
                .map_err(|error| StoreError::Snapshot(error.to_string()))?;

            sqlx::query(
                "INSERT INTO documents (
                    id, relative_path, title, category, doc_type, visibility, priority,
                    draft, content_hash, content, frontmatter, url, updated_at, indexed_at,
                    index_version
                 ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,now(),$14)
                 ON CONFLICT (id) DO UPDATE SET
                    relative_path = EXCLUDED.relative_path,
                    title = EXCLUDED.title,
                    category = EXCLUDED.category,
                    doc_type = EXCLUDED.doc_type,
                    visibility = EXCLUDED.visibility,
                    priority = EXCLUDED.priority,
                    draft = EXCLUDED.draft,
                    content_hash = EXCLUDED.content_hash,
                    content = EXCLUDED.content,
                    frontmatter = EXCLUDED.frontmatter,
                    url = EXCLUDED.url,
                    updated_at = EXCLUDED.updated_at,
                    indexed_at = now(),
                    index_version = EXCLUDED.index_version",
            )
            .bind(&document.id)
            .bind(&document.relative_path)
            .bind(&document.title)
            .bind(document.category.as_str())
            .bind(&document.doc_type)
            .bind(document.visibility.as_str())
            .bind(document.priority.as_str())
            .bind(document.draft)
            .bind(&document.content_hash)
            .bind(&document.content)
            .bind(frontmatter)
            .bind(&document.url)
            .bind(&document.updated_at)
            .bind(version)
            .execute(&mut *tx)
            .await?;

            sqlx::query("DELETE FROM document_chunks WHERE document_id = $1")
                .bind(&document.id)
                .execute(&mut *tx)
                .await?;

            for chunk in indexed.chunks {
                let chunk_id = Uuid::new_v5(
                    &Uuid::NAMESPACE_URL,
                    format!(
                        "portfolio://{}/{}/{}",
                        chunk.document_id, chunk.chunk_index, chunk.content_hash
                    )
                    .as_bytes(),
                );
                sqlx::query(
                    "INSERT INTO document_chunks (
                        id, document_id, chunk_index, heading_path, content, content_hash, token_count
                     ) VALUES ($1,$2,$3,$4,$5,$6,$7)",
                )
                .bind(chunk_id)
                .bind(&chunk.document_id)
                .bind(chunk.chunk_index as i32)
                .bind(&chunk.heading_path)
                .bind(&chunk.content)
                .bind(&chunk.content_hash)
                .bind(chunk.token_count as i32)
                .execute(&mut *tx)
                .await?;
            }
        }

        for EmbeddingRecord {
            content_hash,
            embedding,
        } in batch.embeddings
        {
            if embedding.len() != dimensions {
                return Err(StoreError::InvalidEmbedding(format!(
                    "expected {dimensions} values, received {}",
                    embedding.len()
                )));
            }
            sqlx::query(
                "INSERT INTO embeddings (content_hash, model, dimensions, embedding)
                 VALUES ($1,$2,$3,$4::vector)
                 ON CONFLICT (content_hash, model, dimensions)
                 DO UPDATE SET embedding = EXCLUDED.embedding, created_at = now()",
            )
            .bind(&content_hash)
            .bind(&model)
            .bind(dimensions as i32)
            .bind(vector_to_sql(&embedding))
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;

        let status = self.status().await?;
        Ok(IndexInfo {
            version,
            documents: status.documents,
            public_documents: status.public_documents,
            chunks: status.chunks,
            embeddings: status.embeddings,
            model,
            dimensions,
            updated_at_unix_seconds: Utc::now().timestamp().max(0) as u64,
        })
    }

    async fn vector_search(
        &self,
        query: &[f32],
        model: &str,
        dimensions: usize,
        limit: usize,
    ) -> Result<Vec<ScoredChunk>, StoreError> {
        ensure_dimensions(dimensions)?;
        if query.len() != dimensions {
            return Err(StoreError::InvalidEmbedding(format!(
                "query has {} values, expected {dimensions}",
                query.len()
            )));
        }

        let rows = sqlx::query_as::<_, ChunkRow>(
            "SELECT
                c.id::text AS chunk_id,
                c.document_id,
                d.title,
                d.relative_path,
                c.heading_path,
                c.content,
                c.token_count,
                d.priority,
                d.url,
                (1 - (e.embedding <=> $1::vector))::float8 AS score
             FROM document_chunks c
             JOIN documents d ON d.id = c.document_id
             JOIN embeddings e
               ON e.content_hash = c.content_hash
              AND e.model = $2
              AND e.dimensions = $3
             WHERE d.visibility = 'public' AND d.draft = false
             ORDER BY e.embedding <=> $1::vector
             LIMIT $4",
        )
        .bind(vector_to_sql(query))
        .bind(model)
        .bind(dimensions as i32)
        .bind(limit.max(1) as i64)
        .fetch_all(&self.pool)
        .await?;

        Ok(rows.into_iter().map(ChunkRow::into_scored).collect())
    }

    async fn keyword_search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<ScoredChunk>, StoreError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }

        let rows = sqlx::query_as::<_, ChunkRow>(
            "WITH search AS (SELECT plainto_tsquery('english', $1) AS query)
             SELECT
                c.id::text AS chunk_id,
                c.document_id,
                d.title,
                d.relative_path,
                c.heading_path,
                c.content,
                c.token_count,
                d.priority,
                d.url,
                ts_rank_cd(c.search_tsv, search.query)::float8 AS score
             FROM document_chunks c
             JOIN documents d ON d.id = c.document_id
             CROSS JOIN search
             WHERE c.search_tsv @@ search.query
               AND d.visibility = 'public'
               AND d.draft = false
             ORDER BY score DESC
             LIMIT $2",
        )
        .bind(query)
        .bind(limit.max(1) as i64)
        .fetch_all(&self.pool)
        .await?;

        Ok(rows.into_iter().map(ChunkRow::into_scored).collect())
    }

    async fn record_ingestion(&self, summary: &IngestionRunSummary) -> Result<(), StoreError> {
        let started = DateTime::<Utc>::from_timestamp(summary.started_at_unix_seconds, 0)
            .unwrap_or_else(Utc::now);
        let finished = DateTime::<Utc>::from_timestamp(summary.finished_at_unix_seconds, 0)
            .unwrap_or_else(Utc::now);

        sqlx::query(
            "INSERT INTO ingestion_runs (
                started_at, finished_at, documents_seen, documents_indexed,
                documents_unchanged, documents_skipped_draft, documents_removed,
                documents_failed, chunks_written, embeddings_generated,
                embeddings_reused, status, error
             ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
        )
        .bind(started)
        .bind(finished)
        .bind(summary.documents_seen as i32)
        .bind(summary.documents_indexed as i32)
        .bind(summary.documents_unchanged as i32)
        .bind(summary.documents_skipped_draft as i32)
        .bind(summary.documents_removed as i32)
        .bind(summary.documents_failed as i32)
        .bind(summary.chunks_written as i32)
        .bind(summary.embeddings_generated as i32)
        .bind(summary.embeddings_reused as i32)
        .bind(&summary.status)
        .bind(&summary.error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn ensure_dimensions(dimensions: usize) -> Result<(), StoreError> {
    if dimensions != VECTOR_DIMENSIONS {
        return Err(StoreError::InvalidEmbedding(format!(
            "PostgreSQL schema is fixed at {VECTOR_DIMENSIONS} dimensions, got {dimensions}"
        )));
    }
    Ok(())
}
