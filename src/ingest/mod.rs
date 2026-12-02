//! Incremental ingestion pipeline.
//!
//! ```text
//! discover -> validate -> normalize -> chunk -> detect changes
//!          -> reuse embeddings by content hash -> embed missing
//!          -> apply one transaction -> record report
//! ```
//!
//! Document hashes include normalized frontmatter and body. Chunk hashes are
//! keyed independently, so editing one section only re-embeds that section.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

use crate::{
    config::Settings,
    knowledge::{
        KnowledgeDocument, KnowledgeRegistry, ValidationIssue,
        chunker::{ChunkingConfig, chunk_document, embedding_text},
    },
    providers::{EmbeddingInput, EmbeddingProvider, ProviderError},
    store::{
        EmbeddingRecord, IndexBatch, IndexedDocument, IngestionRunSummary, KnowledgeStore,
        StoreError,
    },
};

#[derive(Debug, Clone, Copy, Default)]
pub struct IngestOptions {
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct IngestionReport {
    pub status: String,
    pub dry_run: bool,
    pub started_at_unix_seconds: i64,
    pub duration_ms: u64,
    pub documents_seen: usize,
    pub documents_indexed: usize,
    pub documents_unchanged: usize,
    pub documents_skipped_draft: usize,
    pub documents_removed: usize,
    pub documents_failed: usize,
    pub chunks_written: usize,
    pub embeddings_generated: usize,
    pub embeddings_reused: usize,
    pub index_version: Option<i64>,
    pub validation_errors: Vec<ValidationIssue>,
    pub warnings: Vec<ValidationIssue>,
    pub error: Option<String>,
}

pub async fn run(
    settings: &Settings,
    registry: &KnowledgeRegistry,
    store: &dyn KnowledgeStore,
    embedder: Option<&dyn EmbeddingProvider>,
    options: IngestOptions,
) -> Result<IngestionReport, IngestError> {
    let started = Instant::now();
    let started_at = now_unix_seconds();

    if !registry.errors().is_empty() {
        return Err(IngestError::Validation(registry.errors().to_vec()));
    }

    let chunking = ChunkingConfig {
        target_tokens: settings.ingestion_target_tokens,
        max_tokens: settings.ingestion_max_tokens,
        overlap_tokens: settings.ingestion_overlap_tokens,
    };
    let model = embedder
        .map(|embedder| embedder.model().to_owned())
        .unwrap_or_else(|| settings.gemini_embedding_model.clone());
    let dimensions = embedder
        .map(|embedder| embedder.dimensions())
        .unwrap_or(settings.gemini_embedding_dimensions as usize);

    let existing = store.existing_documents().await?;
    let drafts = registry
        .documents()
        .iter()
        .filter(|document| document.draft)
        .count();

    let mut candidates: Vec<(KnowledgeDocument, Vec<crate::knowledge::chunker::Chunk>)> =
        Vec::new();
    for document in registry
        .documents()
        .iter()
        .filter(|document| !document.draft)
    {
        let chunks = chunk_document(document, &chunking);
        candidates.push((document.clone(), chunks));
    }

    let current_ids = candidates
        .iter()
        .map(|(document, _)| document.id.clone())
        .collect::<HashSet<_>>();
    let removed_document_ids = existing
        .keys()
        .filter(|id| !current_ids.contains(*id))
        .cloned()
        .collect::<Vec<_>>();

    let mut all_hashes = Vec::new();
    let mut seen_hashes = HashSet::new();
    for (_, chunks) in &candidates {
        for chunk in chunks {
            if seen_hashes.insert(chunk.content_hash.clone()) {
                all_hashes.push(chunk.content_hash.clone());
            }
        }
    }

    let known_embeddings = store
        .existing_embeddings(&all_hashes, &model, dimensions)
        .await?;

    let mut changed_documents = Vec::new();
    let mut unchanged = 0usize;
    for (document, chunks) in candidates {
        let missing = chunks
            .iter()
            .filter(|chunk| !known_embeddings.contains_key(&chunk.content_hash))
            .count();
        let unchanged_hash = existing
            .get(&document.id)
            .is_some_and(|meta| meta.content_hash == document.content_hash);

        if unchanged_hash && missing == 0 {
            unchanged += 1;
        } else {
            changed_documents.push(IndexedDocument { document, chunks });
        }
    }

    let changed_hashes = changed_documents
        .iter()
        .flat_map(|indexed| indexed.chunks.iter())
        .map(|chunk| chunk.content_hash.clone())
        .collect::<HashSet<_>>();
    let missing_hashes = changed_hashes
        .iter()
        .filter(|hash| !known_embeddings.contains_key(*hash))
        .cloned()
        .collect::<Vec<_>>();
    let reused = changed_hashes.len().saturating_sub(missing_hashes.len());

    let mut embedding_texts: HashMap<String, String> = HashMap::new();
    for indexed in &changed_documents {
        for chunk in &indexed.chunks {
            if missing_hashes.contains(&chunk.content_hash) {
                embedding_texts
                    .entry(chunk.content_hash.clone())
                    .or_insert_with(|| embedding_text(&indexed.document, chunk));
            }
        }
    }

    let chunks_written = changed_documents
        .iter()
        .map(|indexed| indexed.chunks.len())
        .sum::<usize>();

    if options.dry_run {
        let report = IngestionReport {
            status: "dry_run".to_owned(),
            dry_run: true,
            started_at_unix_seconds: started_at,
            duration_ms: started.elapsed().as_millis() as u64,
            documents_seen: registry.document_count(),
            documents_indexed: changed_documents.len(),
            documents_unchanged: unchanged,
            documents_skipped_draft: drafts,
            documents_removed: removed_document_ids.len(),
            documents_failed: 0,
            chunks_written,
            embeddings_generated: missing_hashes.len(),
            embeddings_reused: reused,
            index_version: store.status().await?.index_version,
            validation_errors: registry.errors().to_vec(),
            warnings: registry.warnings().to_vec(),
            error: None,
        };
        write_report(settings, &report);
        return Ok(report);
    }

    if !missing_hashes.is_empty() && embedder.is_none() {
        return Err(IngestError::EmbeddingUnavailable);
    }

    let mut new_embeddings = Vec::with_capacity(missing_hashes.len());
    if let Some(embedder) = embedder {
        if !missing_hashes.is_empty() {
            // Preserve a deterministic order so reports and test fixtures are
            // stable; the provider may complete requests concurrently.
            let mut ordered = missing_hashes.clone();
            ordered.sort();
            let inputs = ordered
                .iter()
                .map(|hash| EmbeddingInput {
                    text: embedding_texts
                        .get(hash)
                        .cloned()
                        .unwrap_or_else(|| hash.clone()),
                })
                .collect::<Vec<_>>();
            let vectors = embedder.embed_documents(&inputs).await?;
            if vectors.len() != ordered.len() {
                return Err(IngestError::InvalidProviderResponse(format!(
                    "embedding provider returned {} vectors for {} inputs",
                    vectors.len(),
                    ordered.len()
                )));
            }
            for (hash, vector) in ordered.into_iter().zip(vectors) {
                if vector.len() != dimensions {
                    return Err(IngestError::InvalidProviderResponse(format!(
                        "embedding has {} values, expected {dimensions}",
                        vector.len()
                    )));
                }
                new_embeddings.push(EmbeddingRecord {
                    content_hash: hash,
                    embedding: vector,
                });
            }
        }
    }

    let applied = if changed_documents.is_empty() && removed_document_ids.is_empty() {
        None
    } else {
        Some(
            store
                .apply(IndexBatch {
                    documents: changed_documents,
                    removed_document_ids: removed_document_ids.clone(),
                    embeddings: new_embeddings,
                    model: model.clone(),
                    dimensions,
                })
                .await?,
        )
    };

    let index_version = match &applied {
        Some(info) => Some(info.version),
        None => store.status().await?.index_version,
    };
    let finished_at = now_unix_seconds();
    let summary = IngestionRunSummary {
        started_at_unix_seconds: started_at,
        finished_at_unix_seconds: finished_at,
        documents_seen: registry.document_count(),
        documents_indexed: report_indexed(&applied, unchanged, drafts, registry.document_count()),
        documents_unchanged: unchanged,
        documents_skipped_draft: drafts,
        documents_removed: removed_document_ids.len(),
        documents_failed: 0,
        chunks_written,
        embeddings_generated: missing_hashes.len(),
        embeddings_reused: reused,
        status: "ok".to_owned(),
        error: None,
    };
    store.record_ingestion(&summary).await?;

    let report = IngestionReport {
        status: if applied.is_some() {
            "indexed".to_owned()
        } else {
            "unchanged".to_owned()
        },
        dry_run: false,
        started_at_unix_seconds: started_at,
        duration_ms: started.elapsed().as_millis() as u64,
        documents_seen: registry.document_count(),
        documents_indexed: summary.documents_indexed,
        documents_unchanged: unchanged,
        documents_skipped_draft: drafts,
        documents_removed: removed_document_ids.len(),
        documents_failed: 0,
        chunks_written,
        embeddings_generated: missing_hashes.len(),
        embeddings_reused: reused,
        index_version,
        validation_errors: registry.errors().to_vec(),
        warnings: registry.warnings().to_vec(),
        error: None,
    };
    write_report(settings, &report);
    Ok(report)
}

fn report_indexed(
    applied: &Option<crate::store::IndexInfo>,
    unchanged: usize,
    drafts: usize,
    seen: usize,
) -> usize {
    if applied.is_some() {
        seen.saturating_sub(unchanged).saturating_sub(drafts)
    } else {
        0
    }
}

fn write_report(settings: &Settings, report: &IngestionReport) {
    let path = &settings.ingestion_report_path;
    let result = (|| -> Result<(), std::io::Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(report).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();

    if let Err(error) = result {
        tracing::warn!(path = %path.display(), %error, "could not write ingestion report");
    }
}

fn now_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error("knowledge validation failed with {} error(s)", .0.len())]
    Validation(Vec<ValidationIssue>),
    #[error("embeddings are missing but no embedding provider is configured")]
    EmbeddingUnavailable,
    #[error("invalid provider response: {0}")]
    InvalidProviderResponse(String),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("knowledge error: {0}")]
    Knowledge(#[from] crate::knowledge::KnowledgeError),
}

/// Loads a registry and validates it without touching the store. Used by the
/// `validate` CLI subcommand and tests.
pub fn validate(settings: &Settings) -> Result<KnowledgeRegistry, IngestError> {
    let registry = KnowledgeRegistry::load(&settings.knowledge_dir)?;
    if registry.errors().is_empty() {
        Ok(registry)
    } else {
        Err(IngestError::Validation(registry.errors().to_vec()))
    }
}

/// Helper for tests and tooling: writes a report to an explicit path.
pub fn write_report_to(path: &Path, report: &IngestionReport) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(report).map_err(std::io::Error::other)?;
    std::fs::write(path, bytes)
}
