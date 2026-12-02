//! Markdown knowledge base: discovery, frontmatter validation and chunking.

pub mod chunker;
pub mod frontmatter;
pub mod hash;

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use regex::Regex;
use serde::{Deserialize, Serialize};

use self::{
    frontmatter::{
        Category, Frontmatter, Priority, ProjectStatus, Visibility, allowed_types, is_valid_id,
        parse_document, parse_updated_at,
    },
    hash::{normalize_markdown, sha256_hex},
};

const MAX_DEPTH: usize = 16;

/// A validated knowledge document. `content` excludes YAML frontmatter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeDocument {
    pub id: String,
    pub title: String,
    pub category: Category,
    pub doc_type: String,
    pub visibility: Visibility,
    pub priority: Priority,
    pub tags: Vec<String>,
    pub draft: bool,
    pub updated_at: String,
    pub project_status: Option<ProjectStatus>,
    pub needs_confirmation: bool,
    pub url: Option<String>,
    pub aliases: Vec<String>,
    pub relative_path: String,
    pub content: String,
    pub content_hash: String,
    pub frontmatter: Frontmatter,
    pub bytes: u64,
}

impl KnowledgeDocument {
    pub fn is_public(&self) -> bool {
        self.visibility == Visibility::Public && !self.draft
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ValidationIssue {
    pub path: String,
    pub message: String,
}

/// Registry of every Markdown file under the knowledge root.
#[derive(Debug, Clone)]
pub struct KnowledgeRegistry {
    root: PathBuf,
    documents: Vec<KnowledgeDocument>,
    errors: Vec<ValidationIssue>,
    warnings: Vec<ValidationIssue>,
    total_bytes: u64,
    scanned_at: SystemTime,
}

impl KnowledgeRegistry {
    /// Discovers and validates every Markdown file under `root`.
    ///
    /// Per-document parse and validation failures are collected in
    /// [`Self::errors`] so one bad file does not hide the rest of the report.
    pub fn load(root: impl Into<PathBuf>) -> Result<Self, KnowledgeError> {
        let root = root.into();
        let metadata = fs::metadata(&root).map_err(|source| {
            if source.kind() == io::ErrorKind::NotFound {
                KnowledgeError::NotFound(root.clone())
            } else {
                KnowledgeError::Io {
                    path: root.clone(),
                    source,
                }
            }
        })?;
        if !metadata.is_dir() {
            return Err(KnowledgeError::NotADirectory(root));
        }

        let mut files = Vec::new();
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        walk(&root, &root, 0, &mut files, &mut errors, &mut warnings)?;
        files.sort_by(|left, right| left.0.cmp(&right.0));

        let mut documents = Vec::new();
        let mut total_bytes = 0u64;

        for (path, bytes) in files {
            let relative_path = path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");

            let raw = match fs::read_to_string(&path) {
                Ok(raw) => raw,
                Err(error) => {
                    errors.push(issue(
                        &relative_path,
                        format!("could not read file: {error}"),
                    ));
                    continue;
                }
            };

            let parsed = match parse_document(&raw) {
                Ok(parsed) => parsed,
                Err(error) => {
                    errors.push(issue(&relative_path, error.to_string()));
                    continue;
                }
            };

            let mut document_errors = Vec::new();
            let mut document_warnings = Vec::new();
            let path_category = Category::from_path(&relative_path);
            if path_category.is_none() {
                document_errors.push(issue(
                    &relative_path,
                    "file must live under a category directory (profile, experience, skills, projects, services, contact, faq)",
                ));
            }
            if path_category.is_some_and(|category| category != parsed.frontmatter.category) {
                document_errors.push(issue(
                    &relative_path,
                    format!(
                        "category `{}` does not match its directory",
                        parsed.frontmatter.category
                    ),
                ));
            }

            validate_metadata(
                &parsed.frontmatter,
                &relative_path,
                &parsed.body,
                &root,
                &path,
                &mut document_errors,
                &mut document_warnings,
            );

            let content = normalize_markdown(&parsed.body);
            if content.is_empty() {
                document_errors.push(issue(&relative_path, "Markdown body is empty"));
            }
            if document_errors
                .iter()
                .any(|entry| entry.path == relative_path)
            {
                errors.extend(document_errors);
                warnings.extend(document_warnings);
                continue;
            }

            let frontmatter_json = serde_json::to_string(&parsed.frontmatter).unwrap_or_default();
            let content_hash = sha256_hex(format!("{frontmatter_json}\n{content}"));
            let tags = normalize_tags(&parsed.frontmatter.tags);

            documents.push(KnowledgeDocument {
                id: parsed.frontmatter.id.clone(),
                title: parsed.frontmatter.title.trim().to_owned(),
                category: parsed.frontmatter.category,
                doc_type: parsed.frontmatter.doc_type.clone(),
                visibility: parsed.frontmatter.visibility,
                priority: parsed.frontmatter.priority,
                tags,
                draft: parsed.frontmatter.draft,
                updated_at: parsed.frontmatter.updated_at.clone(),
                project_status: parsed.frontmatter.project_status,
                needs_confirmation: parsed.frontmatter.needs_confirmation,
                url: parsed.frontmatter.url.clone(),
                aliases: parsed.frontmatter.aliases.clone(),
                relative_path,
                content,
                content_hash,
                frontmatter: parsed.frontmatter,
                bytes,
            });
            total_bytes += bytes;
            warnings.extend(document_warnings);
        }

        // Duplicate IDs make citations ambiguous, so they are hard errors.
        let mut seen: HashMap<String, String> = HashMap::new();
        for document in &documents {
            if let Some(first_path) = seen.get(&document.id) {
                errors.push(issue(
                    &document.relative_path,
                    format!(
                        "duplicate id `{}` (first seen in {})",
                        document.id, first_path
                    ),
                ));
            } else {
                seen.insert(document.id.clone(), document.relative_path.clone());
            }
        }

        documents.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));

        Ok(Self {
            root,
            documents,
            errors,
            warnings,
            total_bytes,
            scanned_at: SystemTime::now(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn documents(&self) -> &[KnowledgeDocument] {
        &self.documents
    }

    pub fn document(&self, id: &str) -> Option<&KnowledgeDocument> {
        self.documents.iter().find(|document| document.id == id)
    }

    pub fn document_count(&self) -> usize {
        self.documents.len()
    }

    pub fn indexed_count(&self) -> usize {
        self.documents
            .iter()
            .filter(|document| !document.draft)
            .count()
    }

    pub fn draft_count(&self) -> usize {
        self.documents
            .iter()
            .filter(|document| document.draft)
            .count()
    }

    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    pub fn errors(&self) -> &[ValidationIssue] {
        &self.errors
    }

    pub fn warnings(&self) -> &[ValidationIssue] {
        &self.warnings
    }

    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    pub fn scanned_at_unix_seconds(&self) -> u64 {
        self.scanned_at
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or_default()
    }
}

fn validate_metadata(
    frontmatter: &Frontmatter,
    relative_path: &str,
    body: &str,
    root: &Path,
    absolute_path: &Path,
    errors: &mut Vec<ValidationIssue>,
    warnings: &mut Vec<ValidationIssue>,
) {
    if !is_valid_id(&frontmatter.id) {
        errors.push(issue(
            relative_path,
            "id must be lower-case kebab-case (letters, digits and single hyphens)",
        ));
    }
    if frontmatter.title.trim().is_empty() {
        errors.push(issue(relative_path, "title must not be empty"));
    }
    if !allowed_types(frontmatter.category).contains(&frontmatter.doc_type.as_str()) {
        errors.push(issue(
            relative_path,
            format!(
                "type `{}` is not allowed for category `{}`; allowed: {}",
                frontmatter.doc_type,
                frontmatter.category,
                allowed_types(frontmatter.category).join(", ")
            ),
        ));
    }
    if parse_updated_at(&frontmatter.updated_at).is_none() {
        errors.push(issue(
            relative_path,
            "updated_at must be an ISO date: YYYY-MM-DD",
        ));
    }
    if frontmatter.tags.is_empty() {
        errors.push(issue(relative_path, "tags must contain at least one value"));
    }
    if frontmatter.tags.iter().any(|tag| tag.trim().is_empty()) {
        errors.push(issue(relative_path, "tags must not contain empty values"));
    }

    if let Some(url) = &frontmatter.url {
        let url = url.trim();
        let valid =
            url.starts_with("https://") || url.starts_with("http://") || url.starts_with('/');
        if !valid || url.to_ascii_lowercase().starts_with("javascript:") {
            errors.push(issue(
                relative_path,
                "url must be an absolute http(s) URL or a site-relative path",
            ));
        }
    }

    let stem = absolute_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    if !frontmatter.id.ends_with(stem) {
        warnings.push(issue(
            relative_path,
            format!(
                "id `{}` does not end with the file stem `{stem}`",
                frontmatter.id
            ),
        ));
    }

    let upper_body = body.to_ascii_uppercase();
    let has_placeholder = upper_body.contains("TODO")
        || upper_body.contains("TBD")
        || upper_body.contains("PLACEHOLDER");
    if has_placeholder {
        if frontmatter.draft {
            warnings.push(issue(
                relative_path,
                "draft still contains TODO/TBD/PLACEHOLDER markers",
            ));
        } else {
            errors.push(issue(
                relative_path,
                "published document contains TODO/TBD/PLACEHOLDER markers",
            ));
        }
    }

    if frontmatter.category == Category::Projects && frontmatter.project_status.is_none() {
        warnings.push(issue(
            relative_path,
            "project document has no project_status (completed_professional | in_development | personal_project)",
        ));
    }
    if frontmatter.needs_confirmation {
        warnings.push(issue(
            relative_path,
            "metadata marks this document as needing confirmation",
        ));
    }
    if frontmatter.draft {
        warnings.push(issue(
            relative_path,
            "draft document is excluded from retrieval",
        ));
    }

    if !body.trim_start().starts_with("# ") {
        warnings.push(issue(relative_path, "document does not start with an H1"));
    }

    if let Some(pattern) = secret_pattern() {
        if pattern.is_match(body) {
            errors.push(issue(
                relative_path,
                "document contains a credential-like string; remove secrets from knowledge files",
            ));
        }
    }

    validate_links(relative_path, body, root, absolute_path, warnings);
}

fn validate_links(
    relative_path: &str,
    body: &str,
    root: &Path,
    absolute_path: &Path,
    warnings: &mut Vec<ValidationIssue>,
) {
    let Some(regex) = link_regex() else {
        return;
    };
    let document_dir = absolute_path.parent().unwrap_or(root);
    let mut reported = Vec::new();

    for capture in regex.captures_iter(body) {
        let link = capture
            .get(1)
            .map(|value| value.as_str())
            .unwrap_or_default();
        if link.starts_with("http://") || link.starts_with("https://") || link.starts_with('#') {
            continue;
        }
        let target = link.split('#').next().unwrap_or(link);
        if target.is_empty() {
            continue;
        }
        let candidates = [
            document_dir.join(target),
            root.join(target),
            root.join(target.trim_start_matches('/')),
        ];
        if candidates.iter().any(|candidate| candidate.exists()) {
            continue;
        }
        if reported.iter().any(|seen| seen == target) {
            continue;
        }
        reported.push(target.to_owned());
        warnings.push(issue(
            relative_path,
            format!("relative link does not resolve: {target}"),
        ));
    }
}

fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut normalized = Vec::with_capacity(tags.len());
    for tag in tags {
        let tag = tag.trim().to_owned();
        if !tag.is_empty() && !normalized.contains(&tag) {
            normalized.push(tag);
        }
    }
    normalized
}

fn issue(path: &str, message: impl Into<String>) -> ValidationIssue {
    ValidationIssue {
        path: path.to_owned(),
        message: message.into(),
    }
}

fn link_regex() -> Option<&'static Regex> {
    static REGEX: OnceLock<Option<Regex>> = OnceLock::new();
    REGEX
        .get_or_init(|| Regex::new(r"\]\(([^)\s]+\.md(?:#[^)]*)?)\)").ok())
        .as_ref()
}

fn secret_pattern() -> Option<&'static Regex> {
    static REGEX: OnceLock<Option<Regex>> = OnceLock::new();
    REGEX
        .get_or_init(|| {
            Regex::new(
                r"(?x)
                AIza[0-9A-Za-z_\-]{30,}
                |sk-[A-Za-z0-9]{20,}
                |ghp_[A-Za-z0-9]{20,}
                |xox[baprs]-[A-Za-z0-9\-]{10,}
                |postgres(?:ql)?://[^\s]+
                |-----BEGIN [A-Z ]*PRIVATE KEY-----
                ",
            )
            .ok()
        })
        .as_ref()
}

fn walk(
    directory: &Path,
    root: &Path,
    depth: usize,
    files: &mut Vec<(PathBuf, u64)>,
    errors: &mut Vec<ValidationIssue>,
    warnings: &mut Vec<ValidationIssue>,
) -> Result<(), KnowledgeError> {
    if depth > MAX_DEPTH {
        warnings.push(issue(
            &directory
                .strip_prefix(root)
                .unwrap_or(directory)
                .to_string_lossy(),
            "directory nesting exceeds the maximum depth and was skipped",
        ));
        return Ok(());
    }

    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(source) => {
            if directory == root {
                return Err(KnowledgeError::Io {
                    path: directory.to_path_buf(),
                    source,
                });
            }
            errors.push(issue(
                &directory
                    .strip_prefix(root)
                    .unwrap_or(directory)
                    .to_string_lossy(),
                format!("could not read directory: {source}"),
            ));
            return Ok(());
        }
    };

    let mut entries = entries
        .collect::<Result<Vec<_>, io::Error>>()
        .map_err(|source| KnowledgeError::Io {
            path: directory.to_path_buf(),
            source,
        })?;
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name.starts_with('_') || name == "README.md" {
            continue;
        }

        let path = entry.path();
        let file_type = entry.file_type().map_err(|source| KnowledgeError::Io {
            path: path.clone(),
            source,
        })?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            walk(&path, root, depth + 1, files, errors, warnings)?;
            continue;
        }
        if !file_type.is_file() || !is_markdown(&path) {
            continue;
        }

        let metadata = entry.metadata().map_err(|source| KnowledgeError::Io {
            path: path.clone(),
            source,
        })?;
        files.push((path, metadata.len()));
    }

    Ok(())
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
}

#[derive(Debug, thiserror::Error)]
pub enum KnowledgeError {
    #[error("knowledge directory does not exist: {0}")]
    NotFound(PathBuf),
    #[error("knowledge path is not a directory: {0}")]
    NotADirectory(PathBuf),
    #[error("failed to read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{KnowledgeError, KnowledgeRegistry};

    fn write(directory: &std::path::Path, relative: &str, body: &str) {
        let path = directory.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("mkdir");
        }
        fs::write(path, body).expect("write");
    }

    fn document(id: &str, category: &str, doc_type: &str, body: &str) -> String {
        format!(
            "---\nid: {id}\ntitle: \"Test\"\ncategory: {category}\ntype: {doc_type}\nvisibility: public\npriority: medium\ntags:\n  - test\ndraft: false\nupdated_at: \"2026-12-02\"\n---\n\n{body}\n"
        )
    }

    #[test]
    fn loads_and_sorts_valid_documents() {
        let directory = tempfile::tempdir().expect("tempdir");
        write(
            directory.path(),
            "profile/about.md",
            &document("profile-about", "profile", "profile", "# About\n\nText."),
        );
        write(
            directory.path(),
            "projects/example.md",
            &document(
                "project-example",
                "projects",
                "project",
                "# Project\n\nText.",
            ),
        );

        let registry = KnowledgeRegistry::load(directory.path()).expect("load");
        assert!(registry.is_valid());
        assert_eq!(registry.document_count(), 2);
        assert_eq!(registry.documents()[0].relative_path, "profile/about.md");
        assert_eq!(registry.documents()[1].relative_path, "projects/example.md");
    }

    #[test]
    fn reports_duplicate_ids() {
        let directory = tempfile::tempdir().expect("tempdir");
        write(
            directory.path(),
            "profile/about.md",
            &document("profile-about", "profile", "profile", "# About\n\nOne."),
        );
        write(
            directory.path(),
            "profile/other.md",
            &document("profile-about", "profile", "profile", "# Other\n\nTwo."),
        );

        let registry = KnowledgeRegistry::load(directory.path()).expect("load");
        assert!(!registry.is_valid());
        assert!(
            registry
                .errors()
                .iter()
                .any(|error| error.message.contains("duplicate id"))
        );
    }

    #[test]
    fn rejects_category_directory_mismatch() {
        let directory = tempfile::tempdir().expect("tempdir");
        write(
            directory.path(),
            "profile/about.md",
            &document("profile-about", "projects", "project", "# About\n\nText."),
        );

        let registry = KnowledgeRegistry::load(directory.path()).expect("load");
        assert!(!registry.is_valid());
        assert!(
            registry
                .errors()
                .iter()
                .any(|error| error.message.contains("does not match"))
        );
    }

    #[test]
    fn rejects_todo_in_published_documents() {
        let directory = tempfile::tempdir().expect("tempdir");
        write(
            directory.path(),
            "profile/about.md",
            &document(
                "profile-about",
                "profile",
                "profile",
                "# About\n\nTODO: write this.",
            ),
        );

        let registry = KnowledgeRegistry::load(directory.path()).expect("load");
        assert!(!registry.is_valid());
    }

    #[test]
    fn allows_todo_in_drafts() {
        let directory = tempfile::tempdir().expect("tempdir");
        let content = document(
            "profile-about",
            "profile",
            "profile",
            "# About\n\nTODO: write this.",
        )
        .replace("draft: false", "draft: true");
        write(directory.path(), "profile/about.md", &content);

        let registry = KnowledgeRegistry::load(directory.path()).expect("load");
        assert!(registry.is_valid());
        assert_eq!(registry.draft_count(), 1);
        assert!(
            registry
                .warnings()
                .iter()
                .any(|warning| warning.message.contains("draft"))
        );
    }

    #[test]
    fn rejects_credentials() {
        let directory = tempfile::tempdir().expect("tempdir");
        write(
            directory.path(),
            "profile/about.md",
            &document(
                "profile-about",
                "profile",
                "profile",
                "# About\n\nKey: AIzaabcdefghijklmnopqrstuvwxyz0123456789",
            ),
        );

        let registry = KnowledgeRegistry::load(directory.path()).expect("load");
        assert!(!registry.is_valid());
        assert!(
            registry
                .errors()
                .iter()
                .any(|error| error.message.contains("credential"))
        );
    }

    #[test]
    fn ignores_hidden_and_readme_files() {
        let directory = tempfile::tempdir().expect("tempdir");
        write(
            directory.path(),
            ".hidden.md",
            &document("hidden", "profile", "profile", "# Hidden\n\nText."),
        );
        write(
            directory.path(),
            "README.md",
            &document("readme", "profile", "profile", "# Readme\n\nText."),
        );
        let registry = KnowledgeRegistry::load(directory.path()).expect("load");
        assert_eq!(registry.document_count(), 0);
    }

    #[test]
    fn missing_directory_reports_not_found() {
        let directory = tempfile::tempdir().expect("tempdir");
        let missing = directory.path().join("does-not-exist");

        assert!(matches!(
            KnowledgeRegistry::load(&missing),
            Err(KnowledgeError::NotFound(path)) if path == missing
        ));
    }
}
