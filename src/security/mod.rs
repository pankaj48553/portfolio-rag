//! Request hardening: input validation, abuse limits, token budgets and
//! prompt-injection detection.
//!
//! These controls complement CORS and body limits. CORS is not authentication.

pub mod budget;
pub mod injection;
pub mod rate_limit;

pub use budget::TokenBudget;
pub use injection::{InjectionAssessment, assess_question, normalize_question};
pub use rate_limit::{RateLimitDecision, RateLimiter};
