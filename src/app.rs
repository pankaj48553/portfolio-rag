//! Application state and HTTP router assembly.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{
        HeaderName, HeaderValue, Method, Request, StatusCode,
        header::{AUTHORIZATION, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS},
    },
    routing::{get, post},
};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    set_header::SetResponseHeaderLayer,
    timeout::TimeoutLayer,
    trace::{DefaultOnFailure, DefaultOnResponse, TraceLayer},
};
use tracing::{Level, Span};

use crate::{
    cache::Caches,
    config::{ConfigError, Settings},
    ingest::{IngestOptions, IngestionReport},
    knowledge::KnowledgeRegistry,
    metrics::Metrics,
    providers::{EmbeddingProvider, GenerationProvider, gemini},
    rag::{Prompts, RagService},
    retrieval::RetrievalService,
    routes,
    security::{RateLimiter, TokenBudget},
    store::{KnowledgeStore, load_store},
};

const REQUEST_ID_HEADER: &str = "x-request-id";

/// Shared, immutable dependencies handed to every request.
#[derive(Clone)]
pub struct AppState {
    settings: Arc<Settings>,
    knowledge: Arc<KnowledgeRegistry>,
    store: Arc<dyn KnowledgeStore>,
    caches: Arc<Caches>,
    metrics: Arc<Metrics>,
    limiter: Arc<RateLimiter>,
    budget: Arc<TokenBudget>,
    rag: Arc<RagService>,
    started_at: Instant,
}

impl AppState {
    /// Loads the registry, store and providers, optionally ingesting at startup.
    pub async fn initialize(settings: Settings) -> Result<Self, StartupError> {
        let knowledge = KnowledgeRegistry::load(&settings.knowledge_dir)?;

        if settings.knowledge_strict && !knowledge.errors().is_empty() {
            return Err(StartupError::Validation(knowledge.errors().to_vec()));
        }

        let store = load_store(&settings).await?;

        let (embedder, generator) = if settings.gemini_force_mock {
            tracing::warn!("GEMINI_FORCE_MOCK is enabled; using the mock provider");
            let mock = Arc::new(crate::providers::mock::MockProvider::new(
                settings.gemini_embedding_dimensions as usize,
            ));
            let mock_embed: Arc<dyn EmbeddingProvider> = mock.clone();
            let mock_gen: Arc<dyn GenerationProvider> = mock;
            (Some(mock_embed), Some(mock_gen))
        } else {
            let provider = gemini::from_settings(&settings)?.map(Arc::new);
            (
                provider
                    .clone()
                    .map(|provider| provider as Arc<dyn EmbeddingProvider>),
                provider.map(|provider| provider as Arc<dyn GenerationProvider>),
            )
        };

        if settings.ingest_on_startup && knowledge.errors().is_empty() {
            match crate::ingest::run(
                &settings,
                &knowledge,
                store.as_ref(),
                embedder.as_deref(),
                IngestOptions::default(),
            )
            .await
            {
                Ok(report) => log_ingestion(&report),
                Err(error) => {
                    tracing::warn!(%error, "startup ingestion failed; serving the existing index")
                }
            }
        }

        let prompts = Prompts::load(&settings)?;
        Ok(Self::from_parts(
            settings, knowledge, store, embedder, generator, prompts,
        ))
    }

    /// Builds state from already-constructed dependencies. Used by tests and
    /// by custom embeddings during evaluation.
    pub fn from_parts(
        settings: Settings,
        knowledge: KnowledgeRegistry,
        store: Arc<dyn KnowledgeStore>,
        embedder: Option<Arc<dyn EmbeddingProvider>>,
        generator: Option<Arc<dyn GenerationProvider>>,
        prompts: Prompts,
    ) -> Self {
        let caches = Arc::new(Caches::new(
            settings.cache_max_entries,
            settings.retrieval_cache_ttl_secs,
            settings.response_cache_ttl_secs,
        ));
        let metrics = Arc::new(Metrics::new());
        let budget = Arc::new(TokenBudget::new(settings.daily_token_budget));
        let limiter = Arc::new(RateLimiter::new(
            settings.rate_limit_per_minute,
            settings.rate_limit_per_day,
            settings.global_rate_limit_per_minute,
        ));
        let retrieval = Arc::new(RetrievalService::new(
            &settings,
            store.clone(),
            embedder,
            caches.clone(),
        ));
        let rag = Arc::new(RagService::new(
            &settings,
            retrieval,
            generator,
            prompts,
            caches.clone(),
            metrics.clone(),
            budget.clone(),
        ));

        Self {
            settings: Arc::new(settings),
            knowledge: Arc::new(knowledge),
            store,
            caches,
            metrics,
            limiter,
            budget,
            rag,
            started_at: Instant::now(),
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn knowledge(&self) -> &KnowledgeRegistry {
        &self.knowledge
    }

    pub fn store(&self) -> &Arc<dyn KnowledgeStore> {
        &self.store
    }

    pub fn rag(&self) -> &Arc<RagService> {
        &self.rag
    }

    pub fn metrics(&self) -> &Arc<Metrics> {
        &self.metrics
    }

    pub fn limiter(&self) -> &Arc<RateLimiter> {
        &self.limiter
    }

    pub fn budget(&self) -> &Arc<TokenBudget> {
        &self.budget
    }

    pub fn caches(&self) -> &Arc<Caches> {
        &self.caches
    }

    pub fn uptime_seconds(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }
}

fn log_ingestion(report: &IngestionReport) {
    tracing::info!(
        status = %report.status,
        documents_indexed = report.documents_indexed,
        documents_unchanged = report.documents_unchanged,
        chunks_written = report.chunks_written,
        embeddings_generated = report.embeddings_generated,
        "startup ingestion finished"
    );
}

/// Builds the HTTP router, including cross-cutting middleware.
///
/// Layer order (outermost first): CORS, timeout, security headers, request-id
/// propagation, request-id assignment, tracing, body limit, routes.
pub fn build_router(state: AppState) -> Result<Router, ConfigError> {
    let cors = cors_layer(state.settings())?;
    let body_limit = state.settings().request_body_limit_bytes;
    let timeout = Duration::from_secs(state.settings().request_timeout_secs);
    let request_id_header = HeaderName::from_static(REQUEST_ID_HEADER);

    let api: Router = Router::new()
        .route("/health", get(routes::health))
        .route("/ready", get(routes::ready))
        .route("/knowledge/status", get(routes::knowledge_status))
        .route("/metrics", get(routes::metrics))
        .route("/openapi.json", get(routes::openapi))
        .route("/chat", post(routes::chat))
        .route("/chat/stream", post(routes::chat_stream))
        .with_state(state);

    Ok(Router::new()
        .nest("/api/v1", api)
        .fallback(routes::not_found)
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(trace_span)
                .on_response(DefaultOnResponse::new().level(Level::INFO))
                .on_failure(DefaultOnFailure::new().level(Level::ERROR)),
        )
        .layer(PropagateRequestIdLayer::new(request_id_header.clone()))
        .layer(SetRequestIdLayer::new(request_id_header, MakeRequestUuid))
        .layer(SetResponseHeaderLayer::if_not_present(
            X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            timeout,
        ))
        .layer(cors))
}

fn cors_layer(settings: &Settings) -> Result<CorsLayer, ConfigError> {
    let layer = CorsLayer::new()
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([
            CONTENT_TYPE,
            AUTHORIZATION,
            HeaderName::from_static(REQUEST_ID_HEADER),
            HeaderName::from_static("x-client-version"),
        ])
        .expose_headers([HeaderName::from_static(REQUEST_ID_HEADER)])
        .max_age(Duration::from_secs(600));

    if settings
        .cors_allowed_origins
        .iter()
        .any(|origin| origin == "*")
    {
        return Ok(layer.allow_origin(AllowOrigin::any()));
    }

    let origins = settings
        .cors_allowed_origins
        .iter()
        .map(|origin| {
            HeaderValue::from_str(origin).map_err(|_| {
                ConfigError::Invalid(vec![format!(
                    "CORS_ALLOWED_ORIGINS contains an invalid origin: {origin}"
                )])
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(layer.allow_origin(AllowOrigin::list(origins)))
}

fn trace_span<B>(request: &Request<B>) -> Span {
    let request_id = request
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("-");

    tracing::info_span!(
        "http.request",
        method = %request.method(),
        path = %request.uri().path(),
        request_id = %request_id,
    )
}

#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Knowledge(#[from] crate::knowledge::KnowledgeError),
    #[error("knowledge validation failed: {0:?}")]
    Validation(Vec<crate::knowledge::ValidationIssue>),
    #[error(transparent)]
    Store(#[from] crate::store::StoreError),
    #[error(transparent)]
    Provider(#[from] crate::providers::ProviderError),
    #[error(transparent)]
    Prompt(#[from] crate::rag::PromptError),
}
