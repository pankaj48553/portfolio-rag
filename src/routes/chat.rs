//! Chat and Server-Sent Events endpoints.

use std::convert::Infallible;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, header},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use futures::stream;
use serde::Deserialize;

use crate::{
    app::AppState,
    error::AppError,
    metrics::Metrics,
    rag::{ChatAnswer, ChatTurn, REFUSAL_MESSAGE},
    security::{assess_question, normalize_question},
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatRequest {
    pub question: String,
    #[serde(default)]
    pub history: Vec<ChatTurn>,
    #[serde(default)]
    pub session_id: Option<String>,
}

pub async fn chat(
    State(state): State<AppState>,
    Json(request): Json<ChatRequest>,
) -> Result<Json<ChatAnswer>, AppError> {
    Metrics::incr(&state.metrics().http_requests);
    Metrics::incr(&state.metrics().chat_requests);
    let headers = HeaderMap::new();
    let answer = prepare(&state, &headers, request).await?;
    Ok(Json(answer))
}

pub async fn chat_stream(
    State(state): State<AppState>,
    Json(request): Json<ChatRequest>,
) -> Result<Response, AppError> {
    Metrics::incr(&state.metrics().http_requests);
    Metrics::incr(&state.metrics().chat_stream_requests);
    let headers = HeaderMap::new();
    let answer = prepare(&state, &headers, request).await?;

    let mut events = Vec::new();
    events.push(event(
        "meta",
        serde_json::json!({
            "request_id": answer.request_id,
            "model": answer.model,
            "index_version": answer.index_version,
            "grounded": answer.grounded,
            "refused": answer.refused,
            "cached": answer.cached,
        }),
    ));

    for chunk in split_for_stream(&answer.answer) {
        events.push(event("token", serde_json::json!({ "text": chunk })));
    }
    events.push(event(
        "citations",
        serde_json::json!({ "citations": answer.citations }),
    ));
    events.push(event(
        "done",
        serde_json::json!({
            "request_id": answer.request_id,
            "grounded": answer.grounded,
            "refused": answer.refused,
            "usage": answer.usage,
        }),
    ));

    let stream = stream::iter(events.into_iter().map(Ok::<_, Infallible>));
    let sse = Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(std::time::Duration::from_secs(15))
            .text("keep-alive"),
    );

    let mut response = sse.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response.headers_mut().insert(
        header::HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    Ok(response)
}

async fn prepare(
    state: &AppState,
    headers: &HeaderMap,
    request: ChatRequest,
) -> Result<ChatAnswer, AppError> {
    check_service_auth(state, headers)?;

    let question = normalize_question(&request.question, state.settings().max_question_chars)
        .map_err(AppError::Validation)?;
    let _ = request.session_id;

    let client_key = client_key(headers, state.settings().trust_proxy);
    let decision = state.limiter().check(&client_key);
    if !decision.allowed {
        Metrics::incr(&state.metrics().rate_limited);
        return Err(AppError::RateLimited {
            retry_after_secs: decision.retry_after_secs,
        });
    }

    let request_id = request_id(headers);

    if assess_question(&question).blocked {
        Metrics::incr(&state.metrics().injection_blocked);
        Metrics::incr(&state.metrics().refusals);
        return Ok(ChatAnswer {
            answer: REFUSAL_MESSAGE.to_owned(),
            citations: Vec::new(),
            grounded: false,
            refused: true,
            model: "none".to_owned(),
            index_version: None,
            cached: false,
            request_id,
            usage: None,
        });
    }

    state
        .rag()
        .answer(&question, &request.history, &request_id)
        .await
}

fn check_service_auth(state: &AppState, headers: &HeaderMap) -> Result<(), AppError> {
    let Some(expected) = state.settings().service_api_key.as_ref() else {
        return Ok(());
    };
    let provided = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    if provided == expected.expose() {
        Ok(())
    } else {
        Err(AppError::Unauthorized)
    }
}

fn client_key(headers: &HeaderMap, trust_proxy: bool) -> String {
    if trust_proxy {
        if let Some(forwarded) = headers
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(',').next())
        {
            let forwarded = forwarded.trim();
            if !forwarded.is_empty() {
                return forwarded.to_owned();
            }
        }
    }

    "unknown".to_owned()
}

fn request_id(headers: &HeaderMap) -> String {
    headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "unknown".to_owned())
}

fn event(name: &'static str, data: serde_json::Value) -> Event {
    Event::default().event(name).data(data.to_string())
}

fn split_for_stream(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut count = 0usize;

    for character in text.chars() {
        current.push(character);
        count += 1;
        if count >= 48 && (character.is_whitespace() || matches!(character, '.' | ',' | '!' | '?'))
        {
            chunks.push(std::mem::take(&mut current));
            count = 0;
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::split_for_stream;

    #[test]
    fn streaming_never_splits_utf8() {
        let chunks =
            split_for_stream("Pankaj builds thoughtful interfaces and reliable frontend systems.");
        assert!(chunks.len() > 1);
        assert_eq!(
            chunks.concat(),
            "Pankaj builds thoughtful interfaces and reliable frontend systems."
        );
    }
}
