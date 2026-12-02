//! HTTP contract tests for the Phase 2-7 API surface.
//!
//! Providers and the store are mocked so no network, API key, or database is
//! required.

use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
    response::Response,
};
use http_body_util::BodyExt;
use portfolio_intelligence::{
    KnowledgeRegistry,
    app::{AppState, build_router},
    config::Settings,
    providers::mock::MockProvider,
    rag::{ChatAnswer, Prompts},
    store::{KnowledgeStore, memory::MemoryStore},
};
use serde_json::Value;
use std::sync::Arc;
use tempfile::TempDir;
use tower::ServiceExt;

fn make_state() -> (TempDir, AppState) {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("profile/about.md");
    std::fs::create_dir_all(path.parent().unwrap()).expect("create profile dir");
    std::fs::write(
        path,
        "---\nid: profile-about\ntitle: \"About Pankaj\"\ncategory: profile\ntype: profile\nvisibility: public\npriority: high\ntags:\n  - about\ndraft: false\nupdated_at: \"2026-12-02\"\n---\n\n# About Pankaj\n\nPankaj is a frontend engineer.\n",
    )
    .expect("write knowledge document");

    let settings = Settings {
        knowledge_dir: directory.path().to_path_buf(),
        ..Settings::default()
    };
    settings.validate().expect("valid test settings");

    let knowledge = KnowledgeRegistry::load(directory.path()).expect("load knowledge registry");
    assert!(
        knowledge.is_valid(),
        "registry should be valid: {:?}",
        knowledge.errors()
    );

    let store: Arc<dyn KnowledgeStore> = Arc::new(MemoryStore::new());
    let provider = Arc::new(MockProvider::new(16));
    let embedder: Arc<dyn portfolio_intelligence::providers::EmbeddingProvider> = provider.clone();
    let generator: Arc<dyn portfolio_intelligence::providers::GenerationProvider> = provider;

    futures::executor::block_on(portfolio_intelligence::ingest::run(
        &settings,
        &knowledge,
        store.as_ref(),
        Some(embedder.as_ref()),
        portfolio_intelligence::ingest::IngestOptions::default(),
    ))
    .expect("test ingestion");

    let prompts = Prompts::embedded();

    let state = AppState::from_parts(
        settings,
        knowledge,
        store,
        Some(embedder),
        Some(generator),
        prompts,
    );
    (directory, state)
}

fn app_with_state(state: AppState) -> axum::Router {
    build_router(state).expect("router")
}

async fn send(app: axum::Router, request: Request<Body>) -> Response {
    app.oneshot(request).await.expect("router response")
}

async fn json_body(response: Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("json body")
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("request")
}

fn post_json(uri: &str, json: &str) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json.to_owned()))
        .expect("request")
}

#[tokio::test]
async fn health_reports_service_metadata() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let response = send(app, get("/api/v1/health")).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    assert!(response.headers().contains_key("x-request-id"));

    let body = json_body(response).await;
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], "portfolio-intelligence");
    assert!(body["version"].is_string());
    assert!(body["uptime_seconds"].is_u64());
    assert!(body["generation_configured"].is_boolean());
}

#[tokio::test]
async fn ready_is_ok_when_indexed() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let response = send(app, get("/api/v1/ready")).await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["status"], "ready");
}

#[tokio::test]
async fn knowledge_status_reports_counts() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let response = send(app, get("/api/v1/knowledge/status")).await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["documents"], 1);
    assert_eq!(body["source"], "markdown");
}

#[tokio::test]
async fn chat_returns_grounded_answer() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let response = send(
        app,
        post_json("/api/v1/chat", r#"{"question":"What did Pankaj build?"}"#),
    )
    .await;

    let status = response.status();
    let body_bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    eprintln!("RESPONSE STATUS: {status}");
    eprintln!("RESPONSE BODY: {}", String::from_utf8_lossy(&body_bytes));

    assert_eq!(status, StatusCode::OK);
    let body: ChatAnswer = serde_json::from_slice(&body_bytes).expect("chat answer");
    assert!(!body.answer.is_empty());
    assert!(!body.request_id.is_empty());
}

#[tokio::test]
async fn chat_requires_a_question() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let response = send(app, post_json("/api/v1/chat", r#"{}"#)).await;

    // Axum rejects a missing required field with 422.
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn chat_rejects_an_empty_question() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let response = send(app, post_json("/api/v1/chat", r#"{"question":""}"#)).await;

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn unknown_routes_return_the_error_envelope() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let response = send(app, get("/api/v1/nope")).await;

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = json_body(response).await;
    assert_eq!(body["error"]["code"], "not_found");
}

#[tokio::test]
async fn cors_preflight_allows_the_configured_origin() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let request = Request::builder()
        .method(Method::OPTIONS)
        .uri("/api/v1/chat")
        .header(header::ORIGIN, "http://localhost:3000")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .body(Body::empty())
        .expect("request");

    let response = send(app, request).await;
    assert_eq!(
        response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "http://localhost:3000"
    );
}

#[tokio::test]
async fn openapi_is_served() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let response = send(app, get("/api/v1/openapi.json")).await;

    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["openapi"], "3.0.3");
    assert!(body["paths"]["/chat"].is_object());
}

#[tokio::test]
async fn metrics_endpoint_returns_text() {
    let (_directory, state) = make_state();
    let app = app_with_state(state);
    let response = send(app, get("/api/v1/metrics")).await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/plain; version=0.0.4"
    );
}
