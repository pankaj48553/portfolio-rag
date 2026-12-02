# Knowledge Authoring Guide

The `knowledge/` directory is the single source of truth for everything the
assistant is allowed to say. Retrieval quality cannot exceed the quality of these
files.

## Rules

1. **Never invent.** If a fact is not verified, leave a TODO or omit the section.
   An incomplete document is better than a confident lie.
2. **Only public information.** No phone numbers, home addresses, private emails,
   client secrets, internal URLs or anything you would not put on the website.
3. **Keep drafts marked.** Every template has `draft: true`. Remove the flag only
   after review. Phase 2 ingestion skips drafts by default.
4. **One topic per file.** Small, focused documents retrieve better than a single
   giant page.
5. **Write for questions.** Use the words a visitor would use ("Do you work with
   Nuxt?", "What did you build at Realab?") in headings or early sentences.
6. **Date your changes.** Update `updated_at` whenever content changes.
7. **Link related documents.** Relative links such as `projects/realab-estate.md`
   help authors navigate. Phase 2 will warn about broken links.

## Frontmatter reference

```yaml
---
id: experience-radial-code          # unique, stable, kebab-case
title: "Frontend Engineering at Radial Code"
category: experience                # profile | experience | skills | projects | services | contact | faq
type: professional_experience       # controlled vocabulary; do not invent values
visibility: public                  # only public documents are indexed
priority: high                      # high | medium | low (tie-breaker only)
tags:
  - React
  - Next.js
draft: true                         # remove only after review
updated_at: "2026-12-02"
---
```

Field notes:

- `id` is referenced by citations and caches. Changing it creates a new document.
- `title` must be quoted in YAML to avoid colon parsing issues.
- `category` must match the top-level folder.
- `priority` does not override relevance; it only breaks ties.
- `updated_at` is the editorial date, not the file-system timestamp.

## Document shape

```markdown
# Clear Title

## Overview

Two or three sentences answering the most likely question.

## Details

- Specific, verifiable points.
- Named technologies that were actually used.

## Related information

- `projects/example.md`
```

Guidelines:

- Put the most useful sentence first; chunking may split later sections.
- Use H2/H3 headings that describe the section ("Responsibilities",
  "Technologies", "Outcomes").
- Avoid enormous paragraphs. Lists and short sections chunk cleanly.
- Do not bury key facts in images, HTML or deeply nested tables.
- Do not duplicate the same fact in many files; it crowds retrieval results.
- Avoid marketing language and unverifiable superlatives.

## What not to include

- Private contact details or client names under NDA.
- Credentials, API keys, internal hostnames or database URLs.
- Unpublished compensation, personal identifiers or medical information.
- Claims about skills you cannot demonstrate.
- Content copied from another site without review and permission.

## Review workflow

1. Fill in the TODOs from a trusted source (your own records, the live portfolio,
   reviewed project notes).
2. Read the whole document aloud; remove anything you would not defend in an
   interview.
3. Check the frontmatter: `id`, `category`, `updated_at`.
4. Remove `draft: true`.
5. Run the validation command:

   ```bash
   cargo run -- validate
   ```

6. Re-index:

   ```bash
   cargo run -- ingest
   ```

7. Ask the assistant three questions this document should answer and verify the
   citations point here.

## Common mistakes

| Mistake | Consequence |
| --- | --- |
| Duplicate `id` | Validation fails; ambiguous citations |
| Missing `draft` removal | Document never reaches the assistant |
| One 3,000-word page | Poor chunk boundaries and vague citations |
| Facts only in a table image | Not retrievable |
| Unverified dates or titles | Confident wrong answers |
| Private email in `contact.md` | Potential public disclosure |

## Status

Ingestion and validation are implemented. Published documents (`draft: false`)
are indexed; drafts are skipped. Run `cargo run -- validate` and
`cargo run -- ingest` after editing knowledge files.
