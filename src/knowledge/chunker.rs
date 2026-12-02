//! Heading-aware Markdown chunking.
//!
//! Chunks follow H1-H3 boundaries, never split a fenced code block, and add a
//! small overlap only when a section must be split. The algorithm deliberately
//! uses a conservative character-based token estimate because Gemini does not
//! publish a tokenizer.

use serde::{Deserialize, Serialize};

use super::{
    KnowledgeDocument,
    hash::{estimate_tokens, normalize_markdown, sha256_hex},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Chunk {
    pub document_id: String,
    pub chunk_index: usize,
    pub heading_path: String,
    pub content: String,
    pub content_hash: String,
    pub token_count: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct ChunkingConfig {
    pub target_tokens: usize,
    pub max_tokens: usize,
    pub overlap_tokens: usize,
}

impl Default for ChunkingConfig {
    fn default() -> Self {
        Self {
            target_tokens: 500,
            max_tokens: 800,
            overlap_tokens: 80,
        }
    }
}

/// Chunks a document and assigns stable content hashes.
pub fn chunk_document(document: &KnowledgeDocument, config: &ChunkingConfig) -> Vec<Chunk> {
    let body = normalize_markdown(&document.content);
    let sections = split_sections(&body, &document.title);
    let sections = merge_small_sections(sections, config);
    let mut chunks = Vec::new();

    for section in sections {
        for part in split_oversized_section(&section, config) {
            let content = part.join("\n").trim().to_owned();
            if content.is_empty() {
                continue;
            }
            let token_count = estimate_tokens(&content);
            let content_hash = sha256_hex(format!(
                "{}|{}|{}",
                document.id, section.heading_path, content
            ));
            chunks.push(Chunk {
                document_id: document.id.clone(),
                chunk_index: chunks.len(),
                heading_path: section.heading_path.clone(),
                content,
                content_hash,
                token_count,
            });
        }
    }

    chunks
}

/// Text sent to the embedding model. Titles and headings are included to give
/// short sections enough context while the stored chunk stays unchanged.
pub fn embedding_text(document: &KnowledgeDocument, chunk: &Chunk) -> String {
    format!(
        "title: {} | text: {}\n{}",
        document.title, chunk.heading_path, chunk.content
    )
}

#[derive(Debug, Clone)]
struct Section {
    heading_path: String,
    lines: Vec<String>,
}

fn split_sections(body: &str, document_title: &str) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut current = Section {
        heading_path: document_title.to_owned(),
        lines: Vec::new(),
    };
    let mut heading_stack: Vec<(usize, String)> = Vec::new();
    let mut fence: Option<&'static str> = None;

    for line in body.lines() {
        let trimmed_start = line.trim_start();

        if let Some(marker) = fence {
            current.lines.push(line.to_owned());
            if trimmed_start.starts_with(marker) {
                fence = None;
            }
            continue;
        }

        if trimmed_start.starts_with("```") {
            fence = Some("```");
            current.lines.push(line.to_owned());
            continue;
        }
        if trimmed_start.starts_with("~~~") {
            fence = Some("~~~");
            current.lines.push(line.to_owned());
            continue;
        }

        if let Some((level, title)) = heading(line) {
            if current.lines.iter().any(|line| !line.trim().is_empty()) {
                sections.push(current);
            }

            while heading_stack
                .last()
                .is_some_and(|(previous_level, _)| *previous_level >= level)
            {
                heading_stack.pop();
            }
            heading_stack.push((level, title));

            let heading_path = heading_stack
                .iter()
                .map(|(_, title)| title.as_str())
                .collect::<Vec<_>>()
                .join(" > ");

            current = Section {
                heading_path,
                lines: vec![line.to_owned()],
            };
            continue;
        }

        current.lines.push(line.to_owned());
    }

    if current.lines.iter().any(|line| !line.trim().is_empty()) {
        sections.push(current);
    }

    if sections.is_empty() {
        sections.push(Section {
            heading_path: document_title.to_owned(),
            lines: body.lines().map(ToOwned::to_owned).collect(),
        });
    }

    sections
}

fn heading(line: &str) -> Option<(usize, String)> {
    let trimmed = line.trim_start();
    let level = trimmed
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.starts_with(' ') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    if title.is_empty() {
        return None;
    }
    Some((level, title.to_owned()))
}

fn merge_small_sections(sections: Vec<Section>, config: &ChunkingConfig) -> Vec<Section> {
    let minimum = (config.target_tokens / 8).max(40);
    let mut merged: Vec<Section> = Vec::new();

    for section in sections {
        let section_tokens = section_tokens(&section);
        if let Some(previous) = merged.last_mut() {
            let previous_tokens = section_tokens_of(&previous.lines);
            if section_tokens < minimum
                && previous_tokens < config.max_tokens
                && previous_tokens + section_tokens <= config.max_tokens
                && same_parent(&previous.heading_path, &section.heading_path)
            {
                previous.lines.push(String::new());
                previous.lines.extend(section.lines);
                continue;
            }
        }
        merged.push(section);
    }

    merged
}

fn same_parent(left: &str, right: &str) -> bool {
    parent(left) == parent(right)
}

fn parent(heading_path: &str) -> &str {
    heading_path
        .rsplit_once(" > ")
        .map(|(parent, _)| parent)
        .unwrap_or(heading_path)
}

fn split_oversized_section(section: &Section, config: &ChunkingConfig) -> Vec<Vec<String>> {
    if section_tokens(section) <= config.max_tokens {
        return vec![section.lines.clone()];
    }

    let blocks = paragraph_blocks(&section.lines);
    let mut parts: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut current_tokens = 0usize;

    for block in blocks {
        let block_tokens = estimate_tokens(&block.join("\n"));

        // A block that alone exceeds the maximum is split into pieces, each of
        // which stays at or below the maximum (plus overlap).
        if block_tokens > config.max_tokens {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
                current_tokens = 0;
            }
            for line in block {
                let line_tokens = estimate_tokens(&line);
                if line_tokens > config.max_tokens {
                    for piece in split_long_line(&line, config.max_tokens) {
                        let piece_tokens = estimate_tokens(&piece);
                        if current_tokens + piece_tokens > config.max_tokens && !current.is_empty()
                        {
                            parts.push(std::mem::take(&mut current));
                            current = overlap_tail(
                                parts.last().expect("just pushed"),
                                config.overlap_tokens,
                            );
                            current_tokens = estimate_tokens(&current.join("\n"));
                        }
                        current_tokens += piece_tokens;
                        current.push(piece);
                    }
                    continue;
                }
                if current_tokens + line_tokens > config.max_tokens && !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                    current =
                        overlap_tail(parts.last().expect("just pushed"), config.overlap_tokens);
                    current_tokens = estimate_tokens(&current.join("\n"));
                }
                current_tokens += line_tokens;
                current.push(line);
            }
            continue;
        }

        if !current.is_empty() && current_tokens + block_tokens > config.max_tokens {
            parts.push(std::mem::take(&mut current));
            current = overlap_tail(parts.last().expect("just pushed"), config.overlap_tokens);
            current_tokens = estimate_tokens(&current.join("\n"));
        }

        current.extend(block);
        current_tokens += block_tokens;
    }

    if !current.is_empty() {
        parts.push(current);
    }

    parts
}

/// Splits on blank lines while keeping fenced code blocks intact.
fn paragraph_blocks(lines: &[String]) -> Vec<Vec<String>> {
    let mut blocks = Vec::new();
    let mut current = Vec::new();
    let mut fence: Option<&'static str> = None;

    for line in lines {
        let trimmed = line.trim_start();
        if let Some(marker) = fence {
            current.push(line.clone());
            if trimmed.starts_with(marker) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            fence = Some("```");
            current.push(line.clone());
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence = Some("~~~");
            current.push(line.clone());
            continue;
        }

        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(line.clone());
    }

    if !current.is_empty() {
        blocks.push(current);
    }
    blocks
}

fn overlap_tail(lines: &[String], overlap_tokens: usize) -> Vec<String> {
    if overlap_tokens == 0 {
        return Vec::new();
    }
    let mut tail = Vec::new();
    let mut tokens = 0usize;
    for line in lines.iter().rev() {
        let line_tokens = estimate_tokens(line);
        if tokens + line_tokens > overlap_tokens {
            if tail.is_empty() {
                // A single line is longer than the overlap budget: take a
                // character slice of its end worth `overlap_tokens` tokens.
                let chars = overlap_tokens.saturating_mul(4).max(1);
                let suffix: String = line.chars().rev().take(chars).collect::<String>();
                tail.push(suffix.chars().rev().collect());
            }
            break;
        }
        tokens += line_tokens;
        tail.push(line.clone());
        if tokens >= overlap_tokens {
            break;
        }
    }
    tail.reverse();
    tail
}

fn split_long_line(line: &str, max_tokens: usize) -> Vec<String> {
    // Reserve room for the overlap tail so a piece plus overlap stays at or
    // below the maximum chunk size.
    let max_chars = (max_tokens.saturating_sub(80).max(16) * 4).max(16);
    line.chars()
        .collect::<Vec<_>>()
        .chunks(max_chars)
        .map(|chunk| chunk.iter().collect())
        .collect()
}

fn section_tokens(section: &Section) -> usize {
    section_tokens_of(&section.lines)
}

fn section_tokens_of(lines: &[String]) -> usize {
    estimate_tokens(&lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::{ChunkingConfig, chunk_document, embedding_text};
    use crate::knowledge::{
        KnowledgeDocument,
        frontmatter::{Category, Frontmatter, Priority, ProjectStatus, Visibility},
    };

    fn document(content: &str) -> KnowledgeDocument {
        KnowledgeDocument {
            id: "project-example".to_owned(),
            title: "Example Project".to_owned(),
            category: Category::Projects,
            doc_type: "project".to_owned(),
            visibility: Visibility::Public,
            priority: Priority::High,
            tags: vec!["example".to_owned()],
            draft: false,
            updated_at: "2026-12-02".to_owned(),
            project_status: Some(ProjectStatus::CompletedProfessional),
            needs_confirmation: false,
            url: None,
            aliases: Vec::new(),
            relative_path: "projects/example.md".to_owned(),
            content: content.to_owned(),
            content_hash: "hash".to_owned(),
            frontmatter: Frontmatter {
                id: "project-example".to_owned(),
                title: "Example Project".to_owned(),
                category: Category::Projects,
                doc_type: "project".to_owned(),
                visibility: Visibility::Public,
                priority: Priority::High,
                tags: vec!["example".to_owned()],
                draft: false,
                updated_at: "2026-12-02".to_owned(),
                project_status: Some(ProjectStatus::CompletedProfessional),
                needs_confirmation: false,
                url: None,
                aliases: Vec::new(),
            },
            bytes: content.len() as u64,
        }
    }

    fn long_section(heading: &str) -> String {
        format!(
            "{heading}\n\n{}",
            "This section contains enough words to exceed the minimum merge threshold so it stays as its own chunk. ".repeat(6)
        )
    }

    #[test]
    fn follows_heading_boundaries() {
        let content = format!(
            "# Project\n\n{}\n\n## Role\n\n{}\n\n## Features\n\n{}",
            long_section("Overview"),
            long_section("Role"),
            long_section("Features")
        );
        let chunks = chunk_document(&document(&content), &ChunkingConfig::default());

        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].heading_path, "Project");
        assert_eq!(chunks[1].heading_path, "Project > Role");
        assert_eq!(chunks[2].heading_path, "Project > Features");
        assert_eq!(chunks[2].chunk_index, 2);
    }

    #[test]
    fn heading_text_inside_code_fence_is_not_a_boundary() {
        let content = format!(
            "# Project\n\n```md\n# not a heading\n```\n\n## Next\n\n{}",
            long_section("Next")
        );
        let chunks = chunk_document(&document(&content), &ChunkingConfig::default());

        assert_eq!(chunks.len(), 2);
        assert!(chunks[0].content.contains("# not a heading"));
    }

    #[test]
    fn splits_large_sections_with_overlap() {
        let paragraph = "This is a sentence used to make the section long enough. ".repeat(80);
        let content = format!("# Project\n\n## Details\n\n{paragraph}\n\n{paragraph}");
        let config = ChunkingConfig {
            target_tokens: 200,
            max_tokens: 320,
            overlap_tokens: 40,
        };
        let chunks = chunk_document(&document(&content), &config);

        assert!(chunks.len() > 1);
        assert!(
            chunks
                .iter()
                .all(|chunk| chunk.token_count <= config.max_tokens + config.overlap_tokens),
            "chunks should stay close to the max size: {:?}",
            chunks.iter().map(|c| c.token_count).collect::<Vec<_>>()
        );
        assert!(
            chunks
                .iter()
                .skip(1)
                .all(|chunk| chunk.heading_path == "Project > Details")
        );
    }

    #[test]
    fn embedding_text_includes_title_and_heading() {
        let content = format!("# Project\n\n## Role\n\n{}", long_section("Role"));
        let chunks = chunk_document(&document(&content), &ChunkingConfig::default());
        assert_eq!(chunks[0].heading_path, "Project");
        assert_eq!(chunks[1].heading_path, "Project > Role");
        let text = embedding_text(&document(&content), &chunks[1]);

        assert!(text.contains("title: Example Project"));
        assert!(text.contains("text: Project > Role"));
    }
}
