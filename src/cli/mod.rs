//! CLI entry points: `ingest`, `validate`, `serve`.
//!
//! The `serve` subcommand is optional (the binary defaults to serving); the
//! others are for maintainers, not visitors.

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;

use crate::config::Settings;
use crate::ingest::{IngestOptions, run as ingest_run};
use crate::providers::gemini;

#[derive(Debug, Parser)]
#[command(name = "portfolio-intelligence", version = env!("CARGO_PKG_VERSION"))]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Validate the knowledge base without building an index.
    Validate {
        /// Knowledge directory (defaults to KNOWLEDGE_DIR).
        #[arg(long)]
        knowledge_dir: Option<PathBuf>,
    },
    /// Run incremental ingestion and write a report.
    Ingest {
        /// Knowledge directory (defaults to KNOWLEDGE_DIR).
        #[arg(long)]
        knowledge_dir: Option<PathBuf>,
        /// Preview only; do not embed or apply changes.
        #[arg(long)]
        dry_run: bool,
    },
    /// Start the HTTP API server.
    Serve {
        /// Bind host (defaults to BIND_HOST).
        #[arg(long)]
        host: Option<String>,
        /// Bind port (defaults to BIND_PORT).
        #[arg(long)]
        port: Option<u16>,
    },
}

impl Cli {
    pub async fn run(self) -> Result<(), CliError> {
        match self.command {
            Some(Command::Validate { knowledge_dir }) => {
                let mut settings = Settings::load().map_err(CliError::Config)?;
                if let Some(dir) = knowledge_dir {
                    settings.knowledge_dir = dir;
                }
                match crate::ingest::validate(&settings) {
                    Ok(registry) => {
                        println!(
                            "knowledge valid: {} documents ({} public), {} warning(s)",
                            registry.document_count(),
                            registry.indexed_count(),
                            registry.warnings().len()
                        );
                        for warning in registry.warnings() {
                            println!("  warning [{}] {}", warning.path, warning.message);
                        }
                        Ok(())
                    }
                    Err(error) => {
                        eprintln!("validation failed: {error}");
                        if let crate::ingest::IngestError::Validation(issues) = &error {
                            for issue in issues {
                                eprintln!("  error [{}] {}", issue.path, issue.message);
                            }
                        }
                        Err(CliError::InvalidInput)
                    }
                }
            }
            Some(Command::Ingest {
                knowledge_dir,
                dry_run,
            }) => {
                let mut settings = Settings::load().map_err(CliError::Config)?;
                if let Some(dir) = knowledge_dir {
                    settings.knowledge_dir = dir;
                }
                let registry = match crate::ingest::validate(&settings) {
                    Ok(registry) => registry,
                    Err(error) => {
                        eprintln!("validation failed: {error}");
                        return Err(CliError::InvalidInput);
                    }
                };

                let store = crate::store::load_store(&settings)
                    .await
                    .map_err(CliError::Store)?;
                let provider = gemini::from_settings(&settings).map_err(CliError::Provider)?;
                let embedder =
                    provider.map(|p| Arc::new(p) as Arc<dyn crate::providers::EmbeddingProvider>);

                let report = ingest_run(
                    &settings,
                    &registry,
                    store.as_ref(),
                    embedder.as_deref(),
                    IngestOptions { dry_run },
                )
                .await
                .map_err(CliError::Ingest)?;

                println!(
                    "ingestion {}: {} seen, {} indexed, {} unchanged, {} skipped draft, {} removed, {} chunks, {} embeddings generated",
                    report.status,
                    report.documents_seen,
                    report.documents_indexed,
                    report.documents_unchanged,
                    report.documents_skipped_draft,
                    report.documents_removed,
                    report.chunks_written,
                    report.embeddings_generated,
                );
                for error in &report.validation_errors {
                    println!("  error [{}] {}", error.path, error.message);
                }
                Ok(())
            }
            Some(Command::Serve { host, port }) => {
                let mut settings = Settings::load().map_err(CliError::Config)?;
                if let Some(host) = host {
                    settings.bind_host = host;
                }
                if let Some(port) = port {
                    settings.bind_port = port;
                }
                crate::run_with_settings(settings)
                    .await
                    .map_err(|error| CliError::Server(error.to_string()))?;
                Ok(())
            }
            None => {
                let settings = Settings::load().map_err(CliError::Config)?;
                crate::run_with_settings(settings)
                    .await
                    .map_err(|error| CliError::Server(error.to_string()))?;
                Ok(())
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CliError {
    #[error("configuration error: {0}")]
    Config(#[from] crate::config::ConfigError),
    #[error("store error: {0}")]
    Store(#[from] crate::store::StoreError),
    #[error("provider error: {0}")]
    Provider(#[from] crate::providers::ProviderError),
    #[error("ingestion error: {0}")]
    Ingest(#[from] crate::ingest::IngestError),
    #[error("server error: {0}")]
    Server(String),
    #[error("invalid input")]
    InvalidInput,
}
