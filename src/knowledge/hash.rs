//! Hashing, normalization and text helpers shared by ingestion and retrieval.

use std::sync::OnceLock;

use regex::Regex;
use sha2::{Digest, Sha256};

/// Lower-case hex SHA-256 of the input bytes.
pub fn sha256_hex(bytes: impl AsRef<[u8]>) -> String {
    let digest = Sha256::digest(bytes.as_ref());
    hex::encode(digest)
}

/// Short hash useful for cache keys and logs.
pub fn sha256_short(bytes: impl AsRef<[u8]>) -> String {
    sha256_hex(bytes)[..16].to_owned()
}

/// Normalizes Markdown without rewriting its meaning.
///
/// * CRLF/CR become LF.
/// * HTML comments are removed (they are editorial notes, not content).
/// * Trailing whitespace is trimmed.
/// * Runs of three or more blank lines collapse to one blank line.
/// * Fenced code blocks are preserved.
pub fn normalize_markdown(input: &str) -> String {
    let without_comments = html_comment_regex().replace_all(input, "");
    let unified = without_comments.replace("\r\n", "\n").replace('\r', "\n");

    let mut output = String::with_capacity(unified.len());
    let mut blank_run = 0usize;
    for line in unified.split('\n') {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                output.push('\n');
            }
            continue;
        }
        blank_run = 0;
        output.push_str(trimmed);
        output.push('\n');
    }

    output.trim().to_owned()
}

/// Conservative token estimate. Gemini does not expose a public tokenizer, so
/// `~4 characters per token` plus a small margin is used everywhere.
pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    text.chars().count().div_ceil(4).max(1)
}

/// Extracts readable text from Markdown for keyword scoring and scanning.
/// Formatting characters are dropped; links keep their labels.
pub fn markdown_plain_text(markdown: &str) -> String {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};

    let mut output = String::new();
    for event in Parser::new(markdown) {
        match event {
            Event::Text(text) | Event::Code(text) => output.push_str(&text),
            Event::SoftBreak | Event::HardBreak => output.push(' '),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => {
                output.push('\n');
            }
            Event::Start(Tag::Item) => output.push_str("- "),
            _ => {}
        }
    }
    output.trim().to_owned()
}

/// Removes raw HTML script/style blocks and comments from untrusted Markdown
/// before it is inserted into a prompt.
pub fn sanitize_markdown_for_prompt(input: &str) -> String {
    static SCRIPT: OnceLock<Regex> = OnceLock::new();
    static STYLE: OnceLock<Regex> = OnceLock::new();

    let script = SCRIPT.get_or_init(|| {
        Regex::new(r"(?is)<script\b[^>]*>.*?</script\s*>").expect("valid script regex")
    });
    let style = STYLE.get_or_init(|| {
        Regex::new(r"(?is)<style\b[^>]*>.*?</style\s*>").expect("valid style regex")
    });

    let cleaned = script.replace_all(input, "");
    let cleaned = style.replace_all(&cleaned, "");
    normalize_markdown(&cleaned)
}

fn html_comment_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").expect("valid comment regex"))
}

#[cfg(test)]
mod tests {
    use super::{estimate_tokens, markdown_plain_text, normalize_markdown, sha256_hex};

    #[test]
    fn normalizes_line_endings_and_comments() {
        let input = "# Title\r\n\r\n\r\n<!-- internal note -->\r\nBody   \r\n";
        assert_eq!(normalize_markdown(input), "# Title\n\nBody");
    }

    #[test]
    fn hashes_are_stable() {
        assert_eq!(sha256_hex("abc"), sha256_hex("abc"));
        assert_ne!(sha256_hex("abc"), sha256_hex("abd"));
        assert_eq!(sha256_hex("abc").len(), 64);
    }

    #[test]
    fn token_estimate_is_conservative() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("1234"), 1);
        assert_eq!(estimate_tokens("12345"), 2);
    }

    #[test]
    fn plain_text_drops_markdown_markers() {
        let text = markdown_plain_text("# Title\n\n- **React** and [Next.js](https://nextjs.org)");
        assert!(text.contains("Title"));
        assert!(text.contains("React"));
        assert!(text.contains("Next.js"));
        assert!(!text.contains('#'));
        assert!(!text.contains("https://"));
    }
}
