//! HTTP route handlers.

mod chat;
mod health;
mod knowledge;
mod metrics;
mod openapi;

pub use chat::{chat, chat_stream};
pub use health::{health, ready};
pub use knowledge::status as knowledge_status;
pub use metrics::metrics;
pub use openapi::openapi;

use crate::error::AppError;

/// JSON 404 for unknown routes.
pub async fn not_found() -> AppError {
    AppError::NotFound
}
