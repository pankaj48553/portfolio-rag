//! Knowledge base status endpoint.
//!
//! Reports what Phase 1 can actually observe: discovered Markdown files and
//! their size. Index, chunk and embedding counts stay `null` until Phase 4.

use axum::{Json, extract::State};
use serde::Serialize;

use crate::app::AppState;

#[derive(Debug, Serialize)]
pub struct KnowledgeStatusResponse {
    /// `not_indexed` until Phase 4 builds the vector index.
    status: &'static str,
    source: &'static str,
    documents: usize,
    bytes: u64,
    scanned_at_unix_seconds: u64,
    index_version: Option<String>,
    chunks: Option<u64>,
    embeddings: Option<u64>,
}

pub async fn status(State(state): State<AppState>) -> Json<KnowledgeStatusResponse> {
    let knowledge = state.knowledge();

    Json(KnowledgeStatusResponse {
        status: "not_indexed",
        source: "markdown",
        documents: knowledge.document_count(),
        bytes: knowledge.total_bytes(),
        scanned_at_unix_seconds: knowledge.scanned_at_unix_seconds(),
        index_version: None,
        chunks: None,
        embeddings: None,
    })
}
