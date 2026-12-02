# Project Plan - Portfolio Intelligence

**Status:** Phases 1-7 complete (2026-12-02); Phase 8 deployment files added
**Backend:** Rust + Axum (this repository)
**Client:** existing Next.js portfolio at `../portfolio` (integrated via server-side proxy at `app/api/assistant/route.ts`)

## 1. Purpose

Build a production-quality RAG backend that answers questions about Pankaj's
professional profile using a Markdown knowledge base as the only source of
truth. The service is provider-independent at the architecture level; Gemini is
the first implementation of the embedding and generation interfaces.

This is not a general-purpose chatbot. Every answer must be grounded in the
portfolio knowledge base, attributable to a source document, and safe to expose
on a public website.

## 2. Scope

In scope:

- Markdown knowledge base with YAML frontmatter and an ingestion pipeline.
- Incremental indexing with content hashing.
- Gemini embeddings and generation behind provider traits.
- Hybrid retrieval (pgvector + PostgreSQL full-text search) with Reciprocal
  Rank Fusion.
- Citations to source documents and sections.
- SSE streaming for the Next.js UI.
- Multi-layer caching with correct invalidation.
- Public-API abuse protection, rate limits and cost budgets.
- Tests, docs and deployment configuration.

Out of scope unless requested later:

- User accounts, saved conversations, analytics dashboards.
- Multi-tenant knowledge bases.
- Fine-tuning or training custom models.
- A separate vector database (Qdrant is a future option, not a Phase 1 need).
- Editing the existing Next.js portfolio from this repository.

## 3. Constraints and assumptions

1. Markdown files are the source of truth. The database is derived state and can
   be rebuilt.
2. The Gemini API key exists only in the Rust process environment. It never
   reaches the browser, the Next.js bundle or logs.
3. The API is publicly reachable, so it must assume hostile traffic. CORS is not
   authentication.
4. The existing Next.js app is the client. This repository must not require
   changes to it until the integration phase, and must not rewrite it.
5. Knowledge templates are drafts. Ingestion must not treat `draft: true`
   documents as publishable content.

## 4. Verified provider facts

Verified against `ai.google.dev` on **2026-12-02**. Re-verify before Phase 3 and
before changing defaults; Gemini model names and limits change frequently.

| Fact | Verified value | Source |
| --- | --- | --- |
| REST base | `https://generativelanguage.googleapis.com/v1beta` | Gemini embeddings docs |
| Auth header | `x-goog-api-key` | Gemini embeddings docs (REST examples) |
| Embedding model | `gemini-embedding-2` (stable, multimodal) | Models + embeddings docs |
| Text-only embedding alternative | `gemini-embedding-001` | Embeddings docs |
| Embedding 2 input limit | 8,192 tokens | Embeddings docs |
| Embedding 001 input limit | 2,048 tokens | Embeddings docs |
| Output dimensions | 128-3072; 768 / 1536 / 3072 recommended | Embeddings docs |
| Default dimensions | 3072 | Embeddings docs |
| Truncated-dimension normalization | Embedding 2 auto-normalizes; 001 must be normalized manually | Embeddings docs |
| Embedding 2 task selection | Task prefix in text, e.g. `task: search result \| query: ...`; `task_type` is not supported | Embeddings docs |
| Embedding 001 task selection | `task_type` field (`RETRIEVAL_DOCUMENT`, `RETRIEVAL_QUERY`, ...) | Embeddings docs |
| Current generation family | `gemini-4-carbon`, `gemini-4-neon`, `gemini-4-hydrogen`, `gemini-4-argon` | Models docs |
| Previous stable family | `gemini-3.8-flash`, `gemini-3.5-flash-lite`, `gemini-3.1-flash-lite` | Models docs |
| Deprecated | `gemini-2.5-flash` and `gemini-2.5-pro` (auto-route to newer models) | Models docs |

Defaults chosen in `.env.example`:

- Generation: `gemini-4-hydrogen` (current, cost-efficient, recommended for new
  projects). Re-check access and pricing in Phase 3.
- Embeddings: `gemini-embedding-2`, 768 dimensions (auto-normalized, lower
  storage cost, near-3072 quality on the published MTEB table).

Model IDs live in configuration, never in application code.

## 5. Phases and exit criteria

| Phase | Deliverable | Exit criteria | Status |
| --- | --- | --- | --- |
| 1 | Foundation and docs | Project builds; config validated; structured logs; knowledge tree + templates; health/ready endpoints; tests green | **Done** |
| 2 | Knowledge and ingestion | Frontmatter parser + validator; heading-aware chunking; content hashing; incremental index; `validate` and `ingest` CLI; unit tests | **Done** |
| 3 | Gemini provider | Trait-based provider; embeddings + generation; timeouts, bounded retries, error mapping, usage accounting; mocked tests; real smoke test (needs API key; generation endpoint currently 404/503 in this env) | **Done** (provider implemented; live generation depends on provider availability) |
| 4 | PostgreSQL + vector index | Migrations for documents, chunks, embeddings, ingestion state, index versions; idempotent indexing; retrieval SQL; in-memory store for local/dev/tests | **Done** |
| 5 | RAG engine | Hybrid retrieval, RRF, filters, context assembly, grounded generation, citation validation; evaluation harness designed | **Done** |
| 6 | Caching and security | Embedding/retrieval/response caches; invalidation; rate limits; budgets; injection defenses; security tests | **Done** |
| 7 | API and Next.js integration | `/chat`, `/chat/stream` (SSE), structured errors, OpenAPI; Next.js server-side proxy + demo fallback | **Done** |
| 8 | Hardening and deployment | Docker, compose, CI, load tests, monitoring, runbooks | **Files added** (Docker daemon unavailable for runtime validation) |

## 6. Milestone checklist

| Deliverable | Result |
| --- | --- |
| Cargo project | `portfolio-intelligence` binary + library, Rust 2024 edition |
| Configuration | `.env` + process env, typed and validated at startup; production guardrails |
| Knowledge folder | 20 validated Markdown documents across 7 categories (no TODOs in published docs) |
| Templates | Replaced with verified portfolio content; drafts skipped by ingestion |
| Ingestion | Frontmatter validation, heading-aware chunking, content hashing, incremental re-embed |
| Logging | `tracing`, pretty or JSON, request IDs, no secrets |
| Error handling | Shared `AppError` + stable JSON envelope |
| Retrieval | Hybrid vector + full-text search, RRF, citation validation |
| Generation | Gemini provider with bounded retries, fallbacks, and mock escape hatch |
| API | `/chat`, `/chat/stream` (SSE), OpenAPI, metrics; Next.js proxy integration |
| Testing | 65 tests (lib + HTTP contracts); `cargo fmt --check` and clippy `-D warnings` green |
| Documentation | Plan, architecture, security, RAG design, authoring guide, README |

## 7. Decisions

| ID | Decision | Reason |
| --- | --- | --- |
| D1 | PostgreSQL + pgvector instead of a dedicated vector DB | One store for metadata, vectors and full-text search; small corpus |
| D2 | Markdown + YAML frontmatter as source of truth | Editable without Rust changes; easy review and version control |
| D3 | Provider traits for embeddings and generation | Avoid coupling retrieval/prompting to Gemini |
| D4 | Hybrid retrieval with RRF | Handles both semantic paraphrases and exact skill names |
| D5 | No reranker initially | Add only after evaluation shows a measurable gain |
| D6 | Ingestion stays CLI-first | Admin HTTP endpoints add attack surface without need |
| D7 | No conversation storage by default | Minimises PII and compliance risk |
| D8 | CORS allowlist enforced in config; wildcard rejected in production | Prevent accidental production exposure |
| D9 | Secrets wrapped in `SecretString` | Redacted `Debug`, explicit access at provider boundary |
| D10 | Request IDs on every response | Correlate client reports with structured logs |

## 8. Open decisions

1. **Public API authentication.** Recommended: same-origin Next.js route handler
   that proxies to Rust, per-IP + global rate limits, and a lightweight
   human-verification gate (for example Cloudflare Turnstile). Confirm before
   Phase 6.
2. **Hosting.** Single container plus managed PostgreSQL is the simplest
   production shape. Confirm provider before Phase 8.
3. **Rate-limit values.** Proposal in `docs/SECURITY.md`; tune after measuring
   real traffic.
4. **Conversation history.** Send a bounded recent history from the client, or
   make the API stateless per question? Recommendation: stateless, with at most
   the last few turns included in the request.
5. **Reranking.** Deferred until the Phase 5 evaluation set exists.
6. **Retention.** Default: no request bodies or answers persisted. Metrics only.

## 9. Risks and mitigations

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Model churn / deprecation | Broken calls | Model IDs in config; startup validation; re-verify docs each phase |
| Embedding model change invalidates vectors | Retrieval quality collapses | Store model + dimensions with each vector; re-embed job; version index |
| Prompt injection in Markdown or user input | Policy bypass | Treat context as data; delimiters; instruction hierarchy; answer validation |
| Public API cost abuse | Unexpected bill | Per-IP + global limits, budgets, concurrency caps, caching, alerting |
| Stale knowledge after edits | Wrong answers | Content hashes, index version, cache invalidation on re-index |
| Unreviewed draft content published | False claims about Pankaj | `draft: true`; Phase 2 validation skips drafts by default |
| Leaking paths or provider errors | Information disclosure | Generic client errors; structured server logs; response validation |

## 10. Definition of done (per phase)

1. Behaviour implemented, not scaffolded.
2. `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`,
   `cargo test --all-targets` pass.
3. Documentation updated to match reality.
4. Security implications reviewed.
5. Limitations stated explicitly.
6. No secrets or real credentials in the repository or test fixtures.

## 11. Phase 1 verification

```bash
source "$HOME/.cargo/env"
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo run
```

Then:

```bash
curl -s localhost:8080/api/v1/health | jq
curl -s localhost:8080/api/v1/ready | jq
curl -s localhost:8080/api/v1/knowledge/status | jq
```
