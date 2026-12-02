//! Application configuration.
//!
//! Configuration is read from `.env` (when present) and the process
//! environment. Every value has a safe default except credentials, which stay
//! optional until the service can use them. [`Settings::load`] normalizes and
//! validates the result before anything binds a port.

use std::{fmt, path::PathBuf};

use axum::http::HeaderValue;
use serde::{Deserialize, Deserializer};

use crate::secret::SecretString;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppEnv {
    #[default]
    Development,
    Test,
    Production,
}

impl fmt::Display for AppEnv {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Development => "development",
            Self::Test => "test",
            Self::Production => "production",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    #[default]
    Pretty,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StoreBackend {
    /// PostgreSQL when `DATABASE_URL` is set, otherwise an in-memory snapshot.
    #[default]
    Auto,
    Memory,
    Postgres,
}

impl StoreBackend {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Memory => "memory",
            Self::Postgres => "postgres",
        }
    }
}

impl fmt::Display for StoreBackend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Validated application settings.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub app_env: AppEnv,
    pub bind_host: String,
    pub bind_port: u16,
    pub log_level: LogLevel,
    pub log_format: LogFormat,
    pub knowledge_dir: PathBuf,
    pub knowledge_strict: bool,

    #[serde(
        default = "default_cors_origins",
        deserialize_with = "deserialize_csv_list"
    )]
    pub cors_allowed_origins: Vec<String>,
    pub request_body_limit_bytes: usize,
    pub request_timeout_secs: u64,
    pub trust_proxy: bool,

    pub store_backend: StoreBackend,
    pub index_snapshot_path: PathBuf,
    pub database_url: Option<SecretString>,
    pub database_max_connections: u32,
    pub database_auto_migrate: bool,
    pub ingest_on_startup: bool,
    pub ingestion_report_path: PathBuf,

    pub service_api_key: Option<SecretString>,
    pub system_prompt_path: PathBuf,
    pub rag_instructions_path: PathBuf,

    pub gemini_api_key: Option<SecretString>,
    pub gemini_api_base_url: String,
    pub gemini_generation_model: String,
    #[serde(default)]
    pub gemini_force_mock: bool,
    #[serde(
        default = "default_generation_fallbacks",
        deserialize_with = "deserialize_csv_list"
    )]
    pub gemini_generation_fallbacks: Vec<String>,
    pub gemini_embedding_model: String,
    pub gemini_embedding_dimensions: u16,
    pub gemini_timeout_secs: u64,
    pub gemini_max_retries: u32,
    pub gemini_max_concurrency: usize,

    pub retrieval_vector_limit: usize,
    pub retrieval_keyword_limit: usize,
    pub retrieval_top_k: usize,
    pub rrf_k: f64,
    pub min_vector_similarity: f32,
    pub context_max_tokens: usize,
    pub final_max_chunks: usize,
    pub max_chunks_per_document: usize,
    pub max_output_tokens: u32,
    pub temperature: f32,

    pub max_history_turns: usize,
    pub max_question_chars: usize,

    pub rate_limit_per_minute: u32,
    pub rate_limit_per_day: u32,
    pub global_rate_limit_per_minute: u32,
    pub max_concurrent_generations: usize,
    pub concurrency_wait_ms: u64,
    pub daily_token_budget: u64,

    pub retrieval_cache_ttl_secs: u64,
    pub response_cache_ttl_secs: u64,
    pub cache_max_entries: u64,

    pub ingestion_target_tokens: usize,
    pub ingestion_max_tokens: usize,
    pub ingestion_overlap_tokens: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            app_env: AppEnv::Development,
            bind_host: "127.0.0.1".to_owned(),
            bind_port: 8080,
            log_level: LogLevel::Info,
            log_format: LogFormat::Pretty,
            knowledge_dir: PathBuf::from("knowledge"),
            knowledge_strict: true,
            cors_allowed_origins: default_cors_origins(),
            request_body_limit_bytes: 64 * 1024,
            request_timeout_secs: 60,
            trust_proxy: false,
            store_backend: StoreBackend::Auto,
            index_snapshot_path: PathBuf::from("data/index.json"),
            database_url: None,
            database_max_connections: 10,
            database_auto_migrate: true,
            ingest_on_startup: false,
            ingestion_report_path: PathBuf::from("data/ingestion-report.json"),

            service_api_key: None,
            system_prompt_path: PathBuf::from("prompts/system.md"),
            rag_instructions_path: PathBuf::from("prompts/rag-instructions.md"),
            gemini_api_key: None,
            gemini_api_base_url: "https://generativelanguage.googleapis.com/v1beta".to_owned(),
            gemini_generation_model: "gemini-3.5-flash-lite".to_owned(),
            gemini_force_mock: false,
            gemini_generation_fallbacks: default_generation_fallbacks(),
            gemini_embedding_model: "gemini-embedding-2".to_owned(),
            gemini_embedding_dimensions: 768,
            gemini_timeout_secs: 45,
            gemini_max_retries: 3,
            gemini_max_concurrency: 8,
            retrieval_vector_limit: 30,
            retrieval_keyword_limit: 30,
            retrieval_top_k: 8,
            rrf_k: 60.0,
            min_vector_similarity: 0.20,
            context_max_tokens: 6_000,
            final_max_chunks: 8,
            max_chunks_per_document: 2,
            max_output_tokens: 800,
            temperature: 0.2,
            max_history_turns: 6,
            max_question_chars: 1_000,
            rate_limit_per_minute: 10,
            rate_limit_per_day: 100,
            global_rate_limit_per_minute: 120,
            max_concurrent_generations: 8,
            concurrency_wait_ms: 1_500,
            daily_token_budget: 500_000,
            retrieval_cache_ttl_secs: 600,
            response_cache_ttl_secs: 3_600,
            cache_max_entries: 2_000,
            ingestion_target_tokens: 500,
            ingestion_max_tokens: 800,
            ingestion_overlap_tokens: 80,
        }
    }
}

impl Settings {
    /// Loads `.env` (if present), reads the environment, then validates.
    pub fn load() -> Result<Self, ConfigError> {
        let _ = dotenvy::dotenv();

        let source = config::Config::builder()
            .add_source(
                config::Environment::default()
                    .try_parsing(true)
                    .ignore_empty(true),
            )
            .build()?;

        let mut settings: Self = source.try_deserialize()?;

        // Render sets PORT automatically; use it if BIND_PORT is not set
        if std::env::var("PORT").is_ok() && std::env::var("BIND_PORT").is_err() {
            if let Ok(port) = std::env::var("PORT") {
                if let Ok(parsed) = port.parse::<u16>() {
                    settings.bind_port = parsed;
                }
            }
        }
        // Render requires binding to 0.0.0.0
        if std::env::var("PORT").is_ok() && std::env::var("BIND_HOST").is_err() {
            settings.bind_host = "0.0.0.0".to_owned();
        }

        settings.normalize();
        settings.validate()?;
        Ok(settings)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let mut problems = Vec::new();

        if self.bind_host.trim().is_empty() {
            problems.push("BIND_HOST must not be empty.".to_owned());
        }
        if self.bind_port == 0 {
            problems.push("BIND_PORT must be between 1 and 65535.".to_owned());
        }
        if self.knowledge_dir.as_os_str().is_empty() {
            problems.push("KNOWLEDGE_DIR must not be empty.".to_owned());
        }
        if self.gemini_generation_model.trim().is_empty() {
            problems.push("GEMINI_GENERATION_MODEL must not be empty.".to_owned());
        }
        if self.gemini_embedding_model.trim().is_empty() {
            problems.push("GEMINI_EMBEDDING_MODEL must not be empty.".to_owned());
        }
        if !(128..=3072).contains(&self.gemini_embedding_dimensions) {
            problems.push(
                "GEMINI_EMBEDDING_DIMENSIONS must be between 128 and 3072 (768 recommended)."
                    .to_owned(),
            );
        }
        if self.request_body_limit_bytes < 1024 {
            problems.push("REQUEST_BODY_LIMIT_BYTES must be at least 1024.".to_owned());
        }
        if self.request_timeout_secs == 0 {
            problems.push("REQUEST_TIMEOUT_SECS must be at least 1.".to_owned());
        }
        if self.gemini_timeout_secs == 0 {
            problems.push("GEMINI_TIMEOUT_SECS must be at least 1.".to_owned());
        }
        if self.gemini_max_concurrency == 0 || self.gemini_max_concurrency > 64 {
            problems.push("GEMINI_MAX_CONCURRENCY must be between 1 and 64.".to_owned());
        }
        if self.gemini_max_retries > 10 {
            problems.push("GEMINI_MAX_RETRIES must be 10 or less.".to_owned());
        }
        if self.retrieval_top_k == 0 || self.retrieval_top_k > 20 {
            problems.push("RETRIEVAL_TOP_K must be between 1 and 20.".to_owned());
        }
        if self.retrieval_vector_limit == 0 || self.retrieval_vector_limit > 200 {
            problems.push("RETRIEVAL_VECTOR_LIMIT must be between 1 and 200.".to_owned());
        }
        if self.retrieval_keyword_limit == 0 || self.retrieval_keyword_limit > 200 {
            problems.push("RETRIEVAL_KEYWORD_LIMIT must be between 1 and 200.".to_owned());
        }
        if !(0.0..=1.0).contains(&self.min_vector_similarity) {
            problems.push("MIN_VECTOR_SIMILARITY must be between 0.0 and 1.0.".to_owned());
        }
        if self.context_max_tokens < 512 {
            problems.push("CONTEXT_MAX_TOKENS must be at least 512.".to_owned());
        }
        if self.final_max_chunks == 0 || self.final_max_chunks > 20 {
            problems.push("FINAL_MAX_CHUNKS must be between 1 and 20.".to_owned());
        }
        if self.max_chunks_per_document == 0 || self.max_chunks_per_document > 10 {
            problems.push("MAX_CHUNKS_PER_DOCUMENT must be between 1 and 10.".to_owned());
        }
        if self.max_output_tokens < 64 || self.max_output_tokens > 8_192 {
            problems.push("MAX_OUTPUT_TOKENS must be between 64 and 8192.".to_owned());
        }
        if !(0.0..=2.0).contains(&self.temperature) {
            problems.push("TEMPERATURE must be between 0.0 and 2.0.".to_owned());
        }
        if self.max_question_chars < 32 || self.max_question_chars > 4_000 {
            problems.push("MAX_QUESTION_CHARS must be between 32 and 4000.".to_owned());
        }
        if self.max_history_turns > 20 {
            problems.push("MAX_HISTORY_TURNS must be 20 or less.".to_owned());
        }
        if self.rate_limit_per_minute == 0
            || self.rate_limit_per_day == 0
            || self.global_rate_limit_per_minute == 0
        {
            problems.push("Rate limits must be greater than zero.".to_owned());
        }
        if self.max_concurrent_generations == 0 || self.max_concurrent_generations > 128 {
            problems.push("MAX_CONCURRENT_GENERATIONS must be between 1 and 128.".to_owned());
        }
        if self.daily_token_budget < 1_000 {
            problems.push("DAILY_TOKEN_BUDGET must be at least 1000.".to_owned());
        }
        if self.cache_max_entries == 0 {
            problems.push("CACHE_MAX_ENTRIES must be greater than zero.".to_owned());
        }
        if self.ingestion_target_tokens < 100
            || self.ingestion_max_tokens < self.ingestion_target_tokens
            || self.ingestion_overlap_tokens >= self.ingestion_target_tokens
        {
            problems.push(
                "Ingestion token sizes are invalid: require target >= 100, max >= target, overlap < target."
                    .to_owned(),
            );
        }
        if self.cors_allowed_origins.is_empty() {
            problems.push("CORS_ALLOWED_ORIGINS must contain at least one origin.".to_owned());
        }

        let allows_any_origin = self.cors_allowed_origins.iter().any(|origin| origin == "*");

        if self.app_env == AppEnv::Production && allows_any_origin {
            problems.push(
                "CORS_ALLOWED_ORIGINS cannot contain \"*\" in production; list explicit origins."
                    .to_owned(),
            );
        }

        if self.effective_store_backend() == StoreBackend::Postgres
            && self.gemini_embedding_dimensions != 768
        {
            problems.push(
                "The PostgreSQL schema stores 768-dimensional vectors; set GEMINI_EMBEDDING_DIMENSIONS=768 or add a matching migration."
                    .to_owned(),
            );
        }

        if self.app_env == AppEnv::Production {
            if self.effective_store_backend() == StoreBackend::Memory {
                problems.push(
                    "Production requires PostgreSQL: set DATABASE_URL and STORE_BACKEND=postgres."
                        .to_owned(),
                );
            }
            if self.gemini_api_key.is_none() {
                problems.push("GEMINI_API_KEY is required in production.".to_owned());
            }
        }

        for origin in &self.cors_allowed_origins {
            if origin == "*" {
                continue;
            }
            if HeaderValue::from_str(origin).is_err() {
                problems.push(format!(
                    "CORS_ALLOWED_ORIGINS contains an invalid header value: {origin}"
                ));
                continue;
            }
            if !(origin.starts_with("http://") || origin.starts_with("https://")) {
                problems.push(format!(
                    "CORS_ALLOWED_ORIGINS entries must be absolute http(s) origins: {origin}"
                ));
            }
        }

        if problems.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::Invalid(problems))
        }
    }

    /// Non-fatal setup notes surfaced once at startup.
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();

        if self.gemini_api_key.is_none() {
            warnings.push(
                "GEMINI_API_KEY is not set; /chat will return 503 until it is configured."
                    .to_owned(),
            );
        }
        if self.effective_store_backend() == StoreBackend::Memory {
            warnings.push(format!(
                "Using the in-memory knowledge store with snapshot {}; set DATABASE_URL for PostgreSQL.",
                self.index_snapshot_path.display()
            ));
        }
        if self.app_env == AppEnv::Production && self.database_auto_migrate {
            warnings.push(
                "DATABASE_AUTO_MIGRATE is enabled in production; prefer running migrations as a deploy step."
                    .to_owned(),
            );
        }
        if self.app_env != AppEnv::Production
            && self.cors_allowed_origins.iter().any(|origin| origin == "*")
        {
            warnings
                .push("CORS allows any origin; this is acceptable in development only.".to_owned());
        }
        if self.trust_proxy {
            warnings.push(
                "TRUST_PROXY is enabled; only expose this service behind a proxy that overwrites X-Forwarded-For."
                    .to_owned(),
            );
        }

        warnings
    }

    pub fn effective_store_backend(&self) -> StoreBackend {
        match self.store_backend {
            StoreBackend::Auto => {
                if self.database_url.is_some() {
                    StoreBackend::Postgres
                } else {
                    StoreBackend::Memory
                }
            }
            other => other,
        }
    }

    pub fn assistant_configured(&self) -> bool {
        self.gemini_api_key.is_some()
    }

    fn normalize(&mut self) {
        self.bind_host = self.bind_host.trim().to_owned();
        self.knowledge_dir = PathBuf::from(self.knowledge_dir.to_string_lossy().trim().to_owned());
        self.index_snapshot_path =
            PathBuf::from(self.index_snapshot_path.to_string_lossy().trim().to_owned());
        self.ingestion_report_path = PathBuf::from(
            self.ingestion_report_path
                .to_string_lossy()
                .trim()
                .to_owned(),
        );
        self.system_prompt_path =
            PathBuf::from(self.system_prompt_path.to_string_lossy().trim().to_owned());
        self.rag_instructions_path = PathBuf::from(
            self.rag_instructions_path
                .to_string_lossy()
                .trim()
                .to_owned(),
        );
        self.gemini_api_base_url = self.gemini_api_base_url.trim_end_matches('/').to_owned();
        self.gemini_generation_model = self.gemini_generation_model.trim().to_owned();
        self.gemini_embedding_model = self.gemini_embedding_model.trim().to_owned();
        self.gemini_generation_fallbacks =
            normalize_list(std::mem::take(&mut self.gemini_generation_fallbacks));
        self.cors_allowed_origins = normalize_list(std::mem::take(&mut self.cors_allowed_origins));
        self.gemini_api_key = normalize_secret(self.gemini_api_key.take());
        self.database_url = normalize_secret(self.database_url.take());
        self.service_api_key = normalize_secret(self.service_api_key.take());
    }
}

fn normalize_list(values: Vec<String>) -> Vec<String> {
    let mut seen = Vec::with_capacity(values.len());
    for value in values {
        let value = value.trim().to_owned();
        if value.is_empty() || seen.contains(&value) {
            continue;
        }
        seen.push(value);
    }
    seen
}

fn normalize_secret(value: Option<SecretString>) -> Option<SecretString> {
    value
        .map(|secret| SecretString::new(secret.expose().trim()))
        .filter(|secret| !secret.is_empty())
}

fn default_cors_origins() -> Vec<String> {
    vec!["http://localhost:3000".to_owned()]
}

fn default_generation_fallbacks() -> Vec<String> {
    vec![
        "gemini-4-hydrogen".to_owned(),
        "gemini-3.8-flash".to_owned(),
    ]
}

/// Accepts a comma-separated environment value or a YAML/JSON list.
fn deserialize_csv_list<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum RawList {
        List(Vec<String>),
        Text(String),
    }

    Ok(match RawList::deserialize(deserializer)? {
        RawList::List(values) => values,
        RawList::Text(text) => text
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
    })
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not load configuration: {0}")]
    Load(#[from] config::ConfigError),
    #[error("invalid configuration:\n{}", format_problems(.0))]
    Invalid(Vec<String>),
}

fn format_problems(problems: &[String]) -> String {
    problems
        .iter()
        .map(|problem| format!("  - {problem}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{AppEnv, ConfigError, Settings, StoreBackend};

    #[test]
    fn defaults_are_valid() {
        Settings::default().validate().expect("defaults are valid");
    }

    #[test]
    fn cors_accepts_comma_separated_env_style_value() {
        let settings: Settings = serde_json::from_value(json!({
            "cors_allowed_origins": "http://localhost:3000, https://portfolio-eta-ashy-5n7lwz6qmv.vercel.app"
        }))
        .expect("deserialize");

        assert_eq!(
            settings.cors_allowed_origins,
            vec![
                "http://localhost:3000".to_owned(),
                "https://portfolio-eta-ashy-5n7lwz6qmv.vercel.app".to_owned()
            ]
        );
    }

    #[test]
    fn fallbacks_accept_comma_separated_value() {
        let settings: Settings = serde_json::from_value(json!({
            "gemini_generation_fallbacks": "gemini-3.8-flash, gemini-3.5-flash-lite"
        }))
        .expect("deserialize");

        assert_eq!(settings.gemini_generation_fallbacks.len(), 2);
    }

    #[test]
    fn rejects_zero_port() {
        let settings = Settings {
            bind_port: 0,
            ..Settings::default()
        };

        assert!(matches!(settings.validate(), Err(ConfigError::Invalid(_))));
    }

    #[test]
    fn rejects_wildcard_cors_in_production() {
        let settings = Settings {
            app_env: AppEnv::Production,
            cors_allowed_origins: vec!["*".to_owned()],
            ..Settings::default()
        };

        let error = settings.validate().expect_err("must reject wildcard");
        assert!(error.to_string().contains("cannot contain"));
    }

    #[test]
    fn allows_wildcard_cors_in_development() {
        let settings = Settings {
            cors_allowed_origins: vec!["*".to_owned()],
            ..Settings::default()
        };

        settings
            .validate()
            .expect("development wildcard is allowed");
    }

    #[test]
    fn rejects_memory_store_in_production() {
        let settings = Settings {
            app_env: AppEnv::Production,
            store_backend: StoreBackend::Memory,
            gemini_api_key: Some(crate::secret::SecretString::new("test")),
            ..Settings::default()
        };

        assert!(settings.validate().is_err());
    }

    #[test]
    fn rejects_out_of_range_embedding_dimensions() {
        let settings = Settings {
            gemini_embedding_dimensions: 4096,
            ..Settings::default()
        };

        assert!(settings.validate().is_err());
    }
}
