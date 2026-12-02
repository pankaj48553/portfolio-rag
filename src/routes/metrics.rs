//! Prometheus-style text metrics.

use axum::{
    extract::State,
    http::header::{CONTENT_TYPE, HeaderValue},
    response::{IntoResponse, Response},
};

use crate::app::AppState;

pub async fn metrics(State(state): State<AppState>) -> Response {
    let body = state.metrics().render();
    let mut response = body.into_response();
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; version=0.0.4"),
    );
    response
}
