//! Structured logging setup.
//!
//! `RUST_LOG` wins when present; otherwise `LOG_LEVEL` controls the filter.
//! `LOG_FORMAT=json` emits one JSON object per event for log collectors.

use std::io::IsTerminal;

use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

use crate::config::{LogFormat, Settings};

/// Installs the global tracing subscriber. Safe to call once per process.
pub fn init(settings: &Settings) -> Result<(), TelemetryError> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(settings.log_level.as_str()));
    let registry = tracing_subscriber::registry().with(filter);
    let use_ansi = std::io::stdout().is_terminal();

    let result = match settings.log_format {
        LogFormat::Json => registry.with(fmt::layer().json()).try_init(),
        LogFormat::Pretty => registry.with(fmt::layer().with_ansi(use_ansi)).try_init(),
    };

    result.map_err(|error| TelemetryError::Init(error.to_string()))
}

#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    #[error("failed to install tracing subscriber: {0}")]
    Init(String),
}
