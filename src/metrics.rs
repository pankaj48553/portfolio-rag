//! Lightweight process metrics.
//!
//! Kept dependency-free and exposed as Prometheus text for a single instance.
//! Multi-instance deployments should aggregate the same names from each pod.

use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct Metrics {
    pub http_requests: AtomicU64,
    pub chat_requests: AtomicU64,
    pub chat_stream_requests: AtomicU64,
    pub refusals: AtomicU64,
    pub provider_errors: AtomicU64,
    pub rate_limited: AtomicU64,
    pub injection_blocked: AtomicU64,
    pub tokens_in: AtomicU64,
    pub tokens_out: AtomicU64,
    pub cache_hits: AtomicU64,
    pub cache_misses: AtomicU64,
}

impl Metrics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn incr(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }

    pub fn add(counter: &AtomicU64, value: u64) {
        counter.fetch_add(value, Ordering::Relaxed);
    }

    pub fn render(&self) -> String {
        let mut output = String::new();
        for (name, counter) in [
            ("http_requests_total", &self.http_requests),
            ("chat_requests_total", &self.chat_requests),
            ("chat_stream_requests_total", &self.chat_stream_requests),
            ("refusals_total", &self.refusals),
            ("provider_errors_total", &self.provider_errors),
            ("rate_limited_total", &self.rate_limited),
            ("injection_blocked_total", &self.injection_blocked),
            ("tokens_input_total", &self.tokens_in),
            ("tokens_output_total", &self.tokens_out),
            ("cache_hits_total", &self.cache_hits),
            ("cache_misses_total", &self.cache_misses),
        ] {
            output.push_str(&format!(
                "# TYPE {name} counter\n{name} {}\n",
                counter.load(Ordering::Relaxed)
            ));
        }
        output
    }
}
