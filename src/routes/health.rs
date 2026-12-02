//! Liveness and readiness endpoints.

use axum::{Json, extract::State, http::StatusCode, response::IntoResponse};
use serde::Serialize;

use crate::app::AppState;

const SERVICE_NAME: &str = "portfolio-intelligence";

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    status: &'static str,
    service: &'static str,
    version: &'static str,
    uptime_seconds: u64,
    generation_configured: bool,
}

#[derive(Debug, Serialize)]
pub struct ReadyResponse {
    status: &'static str,
    checks: ReadyChecks,
}

#[derive(Debug, Serialize)]
pub struct ReadyChecks {
    knowledge_base: &'static str,
    index: &'static str,
    generation: &'static str,
}

/// Liveness: the process can serve requests.
pub async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: SERVICE_NAME,
        version: env!("CARGO_PKG_VERSION"),
        uptime_seconds: state.uptime_seconds(),
        generation_configured: state.rag().generation_configured(),
    })
}

/// Readiness: knowledge is present and at least one document is indexed.
pub async fn ready(State(state): State<AppState>) -> impl IntoResponse {
    let status = state.store().status().await;
    let knowledge_ready = state.knowledge().document_count() > 0;
    let index_ready = status
        .as_ref()
        .map(|status| status.public_documents > 0 && status.chunks > 0)
        .unwrap_or(false);

    let ready = knowledge_ready && index_ready;
    let body = ReadyResponse {
        status: if ready { "ready" } else { "not_ready" },
        checks: ReadyChecks {
            knowledge_base: if knowledge_ready {
                "ok"
            } else {
                "no_documents"
            },
            index: if index_ready { "ok" } else { "not_built" },
            generation: if state.rag().generation_configured() {
                "ok"
            } else {
                "not_configured"
            },
        },
    };

    let status_code = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    (status_code, Json(body))
}
