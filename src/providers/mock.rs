//! Deterministic provider used by tests and local development without a key.
//!
//! Embeddings are hashed bag-of-words vectors: they are not semantically deep,
//! but shared vocabulary produces useful similarity so retrieval tests exercise
//! the real ranking path. Generation returns a grounded, cited sentence.

use async_trait::async_trait;
use sha2::{Digest, Sha256};

use super::{
    EmbeddingInput, EmbeddingProvider, GenerationProvider, GenerationRequest, GenerationResponse,
    ProviderError, normalize_vector,
};

pub struct MockProvider {
    dimensions: usize,
    model: String,
}

impl MockProvider {
    pub fn new(dimensions: usize) -> Self {
        Self {
            dimensions: dimensions.max(8),
            model: "mock-embedding-v1".to_owned(),
        }
    }

    fn embed_text(&self, text: &str) -> Vec<f32> {
        let mut vector = vec![0.0f32; self.dimensions];
        for token in text
            .to_lowercase()
            .split(|character: char| {
                !character.is_alphanumeric() && character != '+' && character != '#'
            })
            .filter(|token| token.len() > 1)
        {
            let mut hasher = Sha256::new();
            hasher.update(token.as_bytes());
            let digest = hasher.finalize();
            let bucket = (u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]])
                as usize)
                % self.dimensions;
            let sign = if digest[4] & 1 == 0 { 1.0 } else { -0.5 };
            vector[bucket] += sign;
        }
        normalize_vector(&mut vector);
        if vector.iter().all(|value| *value == 0.0) {
            vector[0] = 1.0;
        }
        vector
    }
}

#[async_trait]
impl EmbeddingProvider for MockProvider {
    fn model(&self) -> &str {
        &self.model
    }

    fn dimensions(&self) -> usize {
        self.dimensions
    }

    async fn embed_documents(
        &self,
        inputs: &[EmbeddingInput],
    ) -> Result<Vec<Vec<f32>>, ProviderError> {
        Ok(inputs
            .iter()
            .map(|input| self.embed_text(&input.text))
            .collect())
    }

    async fn embed_query(&self, query: &str) -> Result<Vec<f32>, ProviderError> {
        Ok(self.embed_text(query))
    }
}

#[async_trait]
impl GenerationProvider for MockProvider {
    fn model(&self) -> &str {
        "mock-generation-v1"
    }

    async fn generate(
        &self,
        request: &GenerationRequest,
    ) -> Result<GenerationResponse, ProviderError> {
        let has_context = request.prompt.contains("[S1]");
        let text = if has_context {
            "Based on the supplied portfolio sources, Pankaj's relevant experience and project work are described here [S1].".to_owned()
        } else {
            "I don't have that information in the portfolio knowledge base. I can help with Pankaj's experience, skills, projects, services and collaboration details.".to_owned()
        };
        Ok(GenerationResponse {
            text,
            model: "mock-generation-v1".to_owned(),
            input_tokens: Some((request.prompt.len() / 4) as u32),
            output_tokens: Some(20),
        })
    }
}
