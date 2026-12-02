//! Portfolio Intelligence - grounded RAG backend for the portfolio assistant.
//!
//! The crate is split into a provider-independent core (knowledge, ingestion,
//! retrieval and answer assembly) and thin adapters (Gemini, PostgreSQL,
//! Axum). Markdown is the source of truth; all vector data is derived and
//! rebuildable.

pub mod app;
pub mod cache;
pub mod cli;
pub mod config;
pub mod error;
pub mod ingest;
pub mod knowledge;
pub mod metrics;
pub mod providers;
pub mod rag;
pub mod retrieval;
pub mod routes;
pub mod secret;
pub mod security;
pub mod store;
pub mod telemetry;

pub use app::{AppState, build_router};
pub use config::Settings;
pub use knowledge::KnowledgeRegistry;

/// Runs the HTTP server with already-loaded settings. Used by both the binary
/// entry point and the `serve` CLI subcommand (which lives in the library so it
/// can be tested without starting a real server).
pub async fn run_with_settings(settings: Settings) -> Result<(), Box<dyn std::error::Error>> {
    crate::telemetry::init(&settings)?;

    for warning in settings.warnings() {
        tracing::warn!("{warning}");
    }

    let state = crate::app::AppState::initialize(settings).await?;
    tracing::info!(
        environment = %state.settings().app_env,
        version = env!("CARGO_PKG_VERSION"),
        knowledge_directory = %state.knowledge().root().display(),
        knowledge_documents = state.knowledge().document_count(),
        gemini_configured = state.settings().gemini_api_key.is_some(),
        store_backend = state.store().backend(),
        "starting portfolio intelligence"
    );

    let bind_address = format!(
        "{}:{}",
        state.settings().bind_host,
        state.settings().bind_port
    );
    let router = crate::app::build_router(state.clone())?;

    let listener = tokio::net::TcpListener::bind(&bind_address)
        .await
        .map_err(|error| {
            std::io::Error::new(
                error.kind(),
                format!("failed to bind {bind_address}: {error}"),
            )
        })?;
    let local_address = listener.local_addr()?;

    tracing::info!(address = %local_address, "listening");

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("shutdown complete");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("shutdown signal received");
}
