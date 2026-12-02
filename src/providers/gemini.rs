//! Google Gemini REST provider.
//!
//! Verified against `generativelanguage.googleapis.com/v1beta` on 2026-12-02:
//! `gemini-embedding-2:embedContent` accepts `output_dimensionality` and task
//! prefixes. Generation uses `:generateContent`; the model name is configurable
//! because Google's preview catalogue changes frequently.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use futures::{StreamExt, stream};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::{config::Settings, secret::SecretString};

use super::{
    EmbeddingInput, EmbeddingProvider, GenerationProvider, GenerationRequest, GenerationResponse,
    ProviderError, ProviderErrorKind, normalize_vector,
};

/// Builds a Gemini provider when `GEMINI_API_KEY` is configured.
pub fn from_settings(settings: &Settings) -> Result<Option<GeminiProvider>, ProviderError> {
    let Some(api_key) = settings.gemini_api_key.clone() else {
        return Ok(None);
    };

    let mut models = Vec::with_capacity(1 + settings.gemini_generation_fallbacks.len());
    models.push(settings.gemini_generation_model.clone());
    for model in &settings.gemini_generation_fallbacks {
        if !models.contains(model) {
            models.push(model.clone());
        }
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(settings.gemini_timeout_secs))
        .user_agent(concat!(
            "portfolio-intelligence/",
            env!("CARGO_PKG_VERSION")
        ))
        .build()
        .map_err(|error| ProviderError::new(ProviderErrorKind::Configuration, error.to_string()))?;

    Ok(Some(GeminiProvider {
        client,
        api_base: settings.gemini_api_base_url.clone(),
        api_key,
        embedding_model: settings.gemini_embedding_model.clone(),
        dimensions: settings.gemini_embedding_dimensions as usize,
        generation_models: models,
        max_retries: settings.gemini_max_retries,
        concurrency: Arc::new(Semaphore::new(settings.gemini_max_concurrency)),
    }))
}

pub struct GeminiProvider {
    client: Client,
    api_base: String,
    api_key: SecretString,
    embedding_model: String,
    dimensions: usize,
    generation_models: Vec<String>,
    max_retries: u32,
    concurrency: Arc<Semaphore>,
}

impl GeminiProvider {
    async fn embed_one(&self, text: &str) -> Result<Vec<f32>, ProviderError> {
        let url = format!(
            "{}/models/{}:embedContent",
            self.api_base, self.embedding_model
        );
        let body = json!({
            "model": format!("models/{}", self.embedding_model),
            "content": { "parts": [{ "text": text }] },
            "output_dimensionality": self.dimensions,
        });

        let mut last_error = None;
        for attempt in 0..=self.max_retries {
            if attempt > 0 {
                tokio::time::sleep(backoff(attempt)).await;
            }

            let response = self
                .client
                .post(&url)
                .header("x-goog-api-key", self.api_key.expose())
                .json(&body)
                .send()
                .await;

            match response {
                Ok(response) => {
                    let status = response.status();
                    let bytes = response.bytes().await.map_err(|error| {
                        ProviderError::new(ProviderErrorKind::Network, error.to_string())
                    })?;

                    if status.is_success() {
                        let parsed: EmbeddingResponse =
                            serde_json::from_slice(&bytes).map_err(|error| {
                                ProviderError::new(
                                    ProviderErrorKind::InvalidResponse,
                                    format!("embedding response was not valid JSON: {error}"),
                                )
                            })?;
                        let mut values = parsed.embedding.values;
                        if values.len() != self.dimensions {
                            return Err(ProviderError::new(
                                ProviderErrorKind::InvalidResponse,
                                format!(
                                    "embedding model returned {} values, expected {}",
                                    values.len(),
                                    self.dimensions
                                ),
                            ));
                        }
                        normalize_vector(&mut values);
                        return Ok(values);
                    }

                    let provider_error = status_error(status, &bytes);
                    if provider_error.retryable() && attempt < self.max_retries {
                        last_error = Some(provider_error);
                        continue;
                    }
                    return Err(provider_error);
                }
                Err(error) => {
                    let provider_error = network_error(error);
                    if provider_error.retryable() && attempt < self.max_retries {
                        last_error = Some(provider_error);
                        continue;
                    }
                    return Err(provider_error);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            ProviderError::new(
                ProviderErrorKind::Unavailable,
                "embedding request exhausted retries",
            )
        }))
    }

    async fn generate_with_model(
        &self,
        model: &str,
        request: &GenerationRequest,
    ) -> Result<GenerationResponse, ProviderError> {
        let url = format!("{}/models/{}:generateContent", self.api_base, model);
        let body = json!({
            "systemInstruction": { "parts": [{ "text": request.system }] },
            "contents": [{
                "role": "user",
                "parts": [{ "text": request.prompt }],
            }],
            "generationConfig": {
                "temperature": request.temperature,
                "maxOutputTokens": request.max_output_tokens,
            },
        });

        let mut last_error = None;
        for attempt in 0..=self.max_retries {
            if attempt > 0 {
                tokio::time::sleep(backoff(attempt)).await;
            }

            let response = self
                .client
                .post(&url)
                .header("x-goog-api-key", self.api_key.expose())
                .json(&body)
                .send()
                .await;

            match response {
                Ok(response) => {
                    let status = response.status();
                    let bytes = response.bytes().await.map_err(|error| {
                        ProviderError::new(ProviderErrorKind::Network, error.to_string())
                    })?;

                    if status.is_success() {
                        return parse_generation(model, &bytes);
                    }

                    let provider_error = status_error(status, &bytes);
                    if provider_error.retryable() && attempt < self.max_retries {
                        last_error = Some(provider_error);
                        continue;
                    }
                    return Err(provider_error);
                }
                Err(error) => {
                    let provider_error = network_error(error);
                    if provider_error.retryable() && attempt < self.max_retries {
                        last_error = Some(provider_error);
                        continue;
                    }
                    return Err(provider_error);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            ProviderError::new(
                ProviderErrorKind::Unavailable,
                "generation request exhausted retries",
            )
        }))
    }
}

#[async_trait]
impl EmbeddingProvider for GeminiProvider {
    fn model(&self) -> &str {
        &self.embedding_model
    }

    fn dimensions(&self) -> usize {
        self.dimensions
    }

    async fn embed_documents(
        &self,
        inputs: &[EmbeddingInput],
    ) -> Result<Vec<Vec<f32>>, ProviderError> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }

        let results = stream::iter(inputs.iter().cloned().enumerate())
            .map(|(index, input)| async move {
                let permit = self
                    .concurrency
                    .acquire()
                    .await
                    .expect("embedding semaphore is never closed");
                let result = self.embed_one(&input.text).await;
                drop(permit);
                (index, result)
            })
            .buffer_unordered(self.concurrency.available_permits().max(1))
            .collect::<Vec<_>>()
            .await;

        let mut ordered = results;
        ordered.sort_by_key(|(index, _)| *index);

        let mut vectors = Vec::with_capacity(ordered.len());
        for (_, result) in ordered {
            vectors.push(result?);
        }
        Ok(vectors)
    }

    async fn embed_query(&self, query: &str) -> Result<Vec<f32>, ProviderError> {
        let text = format!("task: search result | query: {}", query.trim());
        self.embed_one(&text).await
    }
}

#[async_trait]
impl GenerationProvider for GeminiProvider {
    fn model(&self) -> &str {
        self.generation_models
            .first()
            .map(String::as_str)
            .unwrap_or("gemini")
    }

    async fn generate(
        &self,
        request: &GenerationRequest,
    ) -> Result<GenerationResponse, ProviderError> {
        let mut last_error = None;

        for model in &self.generation_models {
            match self.generate_with_model(model, request).await {
                Ok(response) => return Ok(response),
                Err(error) => {
                    // A missing model or exhausted quota should not prevent a
                    // fallback model from answering. Auth and malformed-request
                    // errors will fail identically on every model.
                    let should_fallback = matches!(
                        error.kind,
                        ProviderErrorKind::Unavailable
                            | ProviderErrorKind::RateLimited
                            | ProviderErrorKind::ContentBlocked
                    ) || error.status == Some(404);
                    tracing::warn!(
                        model = %model,
                        kind = ?error.kind,
                        status = ?error.status,
                        "generation model failed"
                    );
                    last_error = Some(error);
                    if !should_fallback {
                        break;
                    }
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            ProviderError::new(
                ProviderErrorKind::Unavailable,
                "no generation model is configured",
            )
        }))
    }
}

#[derive(Debug, Deserialize)]
struct EmbeddingResponse {
    embedding: EmbeddingValues,
}

#[derive(Debug, Deserialize)]
struct EmbeddingValues {
    values: Vec<f32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenerationResponseBody {
    #[serde(default)]
    candidates: Vec<Candidate>,
    #[serde(default)]
    usage_metadata: Option<UsageMetadata>,
    #[serde(default)]
    prompt_feedback: Option<PromptFeedback>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    #[serde(default)]
    content: Option<Content>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Content {
    #[serde(default)]
    parts: Vec<Part>,
}

#[derive(Debug, Deserialize)]
struct Part {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UsageMetadata {
    #[serde(default)]
    prompt_token_count: Option<u32>,
    #[serde(default)]
    candidates_token_count: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptFeedback {
    #[serde(default)]
    block_reason: Option<String>,
}

fn parse_generation(model: &str, bytes: &[u8]) -> Result<GenerationResponse, ProviderError> {
    let parsed: GenerationResponseBody = serde_json::from_slice(bytes).map_err(|error| {
        ProviderError::new(
            ProviderErrorKind::InvalidResponse,
            format!("generation response was not valid JSON: {error}"),
        )
    })?;

    if let Some(reason) = parsed
        .prompt_feedback
        .as_ref()
        .and_then(|feedback| feedback.block_reason.as_deref())
    {
        return Err(ProviderError::new(
            ProviderErrorKind::ContentBlocked,
            format!("request blocked by provider safety policy: {reason}"),
        ));
    }

    let candidate = parsed
        .candidates
        .first()
        .ok_or_else(|| ProviderError::new(ProviderErrorKind::InvalidResponse, "no candidates"))?;

    if candidate.finish_reason.as_deref() == Some("SAFETY") {
        return Err(ProviderError::new(
            ProviderErrorKind::ContentBlocked,
            "candidate blocked by provider safety policy",
        ));
    }

    let text = candidate
        .content
        .as_ref()
        .map(|content| {
            content
                .parts
                .iter()
                .filter_map(|part| part.text.as_deref())
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
        .trim()
        .to_owned();

    if text.is_empty() {
        return Err(ProviderError::new(
            ProviderErrorKind::InvalidResponse,
            "provider returned an empty answer",
        ));
    }

    Ok(GenerationResponse {
        text,
        model: model.to_owned(),
        input_tokens: parsed
            .usage_metadata
            .as_ref()
            .and_then(|usage| usage.prompt_token_count),
        output_tokens: parsed
            .usage_metadata
            .as_ref()
            .and_then(|usage| usage.candidates_token_count),
    })
}

fn status_error(status: StatusCode, bytes: &[u8]) -> ProviderError {
    let message = serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| format!("provider returned HTTP {status}"));

    let kind = match status.as_u16() {
        401 | 403 => ProviderErrorKind::Authentication,
        429 => ProviderErrorKind::RateLimited,
        408 | 504 => ProviderErrorKind::Timeout,
        500..=599 => ProviderErrorKind::Unavailable,
        404 => ProviderErrorKind::Unavailable,
        _ => ProviderErrorKind::InvalidResponse,
    };

    ProviderError::new(kind, message).with_status(status.as_u16())
}

fn network_error(error: reqwest::Error) -> ProviderError {
    let kind = if error.is_timeout() {
        ProviderErrorKind::Timeout
    } else {
        ProviderErrorKind::Network
    };
    ProviderError::new(kind, error.to_string())
}

fn backoff(attempt: u32) -> Duration {
    Duration::from_millis(350 * 2u64.pow(attempt.min(5)))
}

#[cfg(test)]
mod tests {
    use super::{parse_generation, status_error};
    use crate::providers::ProviderErrorKind;
    use reqwest::StatusCode;

    #[test]
    fn parses_generation_text_and_usage() {
        let body = br#"{
            "candidates": [{"content": {"parts": [{"text": "Hello "}, {"text": "[S1]"}]}}],
            "usageMetadata": {"promptTokenCount": 12, "candidatesTokenCount": 3}
        }"#;
        let response = parse_generation("test-model", body).expect("parse");
        assert_eq!(response.text, "Hello [S1]");
        assert_eq!(response.input_tokens, Some(12));
        assert_eq!(response.output_tokens, Some(3));
    }

    #[test]
    fn detects_safety_blocks() {
        let body = br#"{"promptFeedback": {"blockReason": "SAFETY"}}"#;
        let error = parse_generation("test-model", body).expect_err("blocked");
        assert_eq!(error.kind, ProviderErrorKind::ContentBlocked);
    }

    #[test]
    fn maps_auth_and_rate_limit_statuses() {
        assert_eq!(
            status_error(StatusCode::UNAUTHORIZED, b"{}").kind,
            ProviderErrorKind::Authentication
        );
        assert_eq!(
            status_error(StatusCode::TOO_MANY_REQUESTS, b"{}").kind,
            ProviderErrorKind::RateLimited
        );
        assert!(status_error(StatusCode::SERVICE_UNAVAILABLE, b"{}").retryable());
    }
}
