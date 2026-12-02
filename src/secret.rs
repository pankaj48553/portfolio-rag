//! Server-side secret handling.
//!
//! Wrapping credentials in [`SecretString`] keeps accidental `Debug` logging
//! from leaking values. The inner value is only available through
//! [`SecretString::expose`], which should be called at the provider boundary.

use std::fmt;

use serde::{Deserialize, Deserializer};

/// A string whose value is redacted in `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Returns the plaintext secret. Call only where the secret is consumed.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SecretString(<redacted>)")
    }
}

impl<'de> Deserialize<'de> for SecretString {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::SecretString;

    #[test]
    fn debug_output_is_redacted() {
        let secret = SecretString::new("AIza-super-secret");
        let rendered = format!("{secret:?}");

        assert_eq!(rendered, "SecretString(<redacted>)");
        assert!(!rendered.contains("AIza"));
        assert_eq!(secret.expose(), "AIza-super-secret");
    }
}
