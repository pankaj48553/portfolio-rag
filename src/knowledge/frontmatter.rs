//! YAML frontmatter model and parser.

use std::{fmt, sync::OnceLock};

use chrono::NaiveDate;
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Profile,
    Experience,
    Skills,
    Projects,
    Services,
    Contact,
    Faq,
}

impl Category {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Experience => "experience",
            Self::Skills => "skills",
            Self::Projects => "projects",
            Self::Services => "services",
            Self::Contact => "contact",
            Self::Faq => "faq",
        }
    }

    pub fn from_path(relative_path: &str) -> Option<Self> {
        match relative_path.split('/').next()? {
            "profile" => Some(Self::Profile),
            "experience" => Some(Self::Experience),
            "skills" => Some(Self::Skills),
            "projects" => Some(Self::Projects),
            "services" => Some(Self::Services),
            "contact" => Some(Self::Contact),
            "faq" => Some(Self::Faq),
            _ => None,
        }
    }
}

impl fmt::Display for Category {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Public,
    Restricted,
}

impl Visibility {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Restricted => "restricted",
        }
    }
}

impl fmt::Display for Visibility {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    High,
    Medium,
    Low,
}

impl Priority {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

impl fmt::Display for Priority {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    /// Work delivered as part of professional employment.
    CompletedProfessional,
    /// A personal or internal product still being built.
    InDevelopment,
    /// A personal project that is complete but not client work.
    PersonalProject,
}

impl ProjectStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CompletedProfessional => "completed_professional",
            Self::InDevelopment => "in_development",
            Self::PersonalProject => "personal_project",
        }
    }
}

impl fmt::Display for ProjectStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Parsed YAML frontmatter. Unknown keys are rejected so typos do not silently
/// produce documents with missing semantics.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frontmatter {
    pub id: String,
    pub title: String,
    pub category: Category,
    #[serde(rename = "type")]
    pub doc_type: String,
    pub visibility: Visibility,
    pub priority: Priority,
    pub tags: Vec<String>,
    #[serde(default)]
    pub draft: bool,
    pub updated_at: String,
    #[serde(default)]
    pub project_status: Option<ProjectStatus>,
    #[serde(default)]
    pub needs_confirmation: bool,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedDocument {
    pub frontmatter: Frontmatter,
    pub body: String,
    /// Original frontmatter block, used for change detection.
    pub frontmatter_raw: String,
}

/// Parses `---` delimited YAML frontmatter and returns the Markdown body.
pub fn parse_document(raw: &str) -> Result<ParsedDocument, FrontmatterError> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let unified = raw.replace("\r\n", "\n").replace('\r', "\n");

    let Some(rest) = unified.strip_prefix("---\n") else {
        return Err(FrontmatterError::MissingOpening);
    };

    let mut frontmatter_lines = Vec::new();
    let mut body_start = None;
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            body_start = Some(offset + line.len());
            break;
        }
        frontmatter_lines.push(line.trim_end_matches('\n'));
        offset += line.len();
    }

    let Some(body_start) = body_start else {
        return Err(FrontmatterError::MissingClosing);
    };

    let frontmatter_raw = frontmatter_lines.join("\n");
    let body = rest[body_start..].trim_start_matches('\n').to_owned();
    let frontmatter: Frontmatter = serde_yaml_ng::from_str(&frontmatter_raw)
        .map_err(|error| FrontmatterError::Yaml(error.to_string()))?;

    Ok(ParsedDocument {
        frontmatter,
        body,
        frontmatter_raw,
    })
}

pub fn is_valid_id(id: &str) -> bool {
    id_regex().is_match(id)
}

fn id_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^[a-z0-9]+(?:-[a-z0-9]+)*$").expect("valid id regex"))
}

pub fn parse_updated_at(value: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").ok()
}

pub fn allowed_types(category: Category) -> &'static [&'static str] {
    match category {
        Category::Profile => &["profile", "background", "career_goals", "education"],
        Category::Experience => &["professional_experience"],
        Category::Skills => &["skill_group"],
        Category::Projects => &["project"],
        Category::Services => &[
            "service_offering",
            "ui_implementation",
            "web_applications",
            "dashboards",
            "pricing",
        ],
        Category::Contact => &["contact_information", "collaboration"],
        Category::Faq => &["faq"],
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FrontmatterError {
    #[error("file must start with a `---` frontmatter block")]
    MissingOpening,
    #[error("frontmatter is missing its closing `---` line")]
    MissingClosing,
    #[error("invalid YAML frontmatter: {0}")]
    Yaml(String),
}

#[cfg(test)]
mod tests {
    use super::{Category, Visibility, allowed_types, is_valid_id, parse_document};

    const VALID: &str = r#"---
id: profile-about
title: "About Pankaj"
category: profile
type: profile
visibility: public
priority: high
tags:
  - about
draft: false
updated_at: "2026-12-02"
---

# About
"#;

    #[test]
    fn parses_valid_frontmatter() {
        let doc = parse_document(VALID).expect("parse");
        assert_eq!(doc.frontmatter.id, "profile-about");
        assert_eq!(doc.frontmatter.category, Category::Profile);
        assert_eq!(doc.frontmatter.visibility, Visibility::Public);
        assert!(doc.body.starts_with("# About"));
    }

    #[test]
    fn rejects_missing_closing_delimiter() {
        let input = "---\nid: x\n# body";
        assert!(parse_document(input).is_err());
    }

    #[test]
    fn rejects_unknown_fields() {
        let input = VALID.replace("priority: high", "priority: high\nunknown: true");
        assert!(parse_document(&input).is_err());
    }

    #[test]
    fn validates_ids() {
        assert!(is_valid_id("project-realab-estate"));
        assert!(!is_valid_id("Project-Realab"));
        assert!(!is_valid_id("project_realab"));
    }

    #[test]
    fn type_vocabulary_is_category_scoped() {
        assert!(allowed_types(Category::Projects).contains(&"project"));
        assert!(!allowed_types(Category::Projects).contains(&"faq"));
    }
}
