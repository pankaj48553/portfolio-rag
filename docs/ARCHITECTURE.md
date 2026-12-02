# Architecture - Portfolio Intelligence

**Status:** Phases 1-7 implemented; Phase 8 deployment files added.

## 1. System context

```text
Browser (visitor)
   │  HTTPS
   ▼
Next.js portfolio (../portfolio)
   │  server-side proxy / fallback to demo responses
   ▼
Rust API (this repository)
   ├── Axum HTTP layer: validation, CORS, limits, rate limits
   ├── RAG engine: retrieval → ranking → context → answer
   ├── Gemini provider: embeddings + generation (server-side only)
   ├── Ingestion CLI: Markdown → chunks → embeddings
   └── Cache layers: embedding, retrieval, response
        │                    │
        ▼                    ▼
   PostgreSQL + pgvector    Gemini API
        ▲
        │
   knowledge/*.md (source of truth)
```

## 2. Principles

1. **Markdown is canonical.** Deleting the database must not lose knowledge;
   re-ingestion reconstructs it.
2. **Provider-independent core.** Retrieval, chunking, caching and prompt
   assembly depend on traits, not on Gemini response types.
3. **Security at the boundary.** Untrusted browser input and untrusted Markdown
   both enter through explicit validation.
4. **Derived state is versioned.** Embeddings carry model and dimensions; the
   index has a version so caches can be invalidated safely.
5. **Small modules, explicit types.** No god-services, no hidden globals.
6. **Observable by default.** Structured logs, request IDs, cache and provider
   metrics.

## 3. Implemented modules

| Component | File | Responsibility |
| --- | --- | --- |
| Process lifecycle | `src/main.rs` | CLI parse, load config, logging, serve, graceful shutdown |
| Server runner | `src/lib.rs` | `run_with_settings`: shared server startup used by binary and CLI |
| Router + middleware | `src/app.rs` | State, route tree, CORS, body limit, timeout, request IDs, tracing, security headers |
| Configuration | `src/config.rs` | Env loading, defaults, normalisation, validation, production guardrails |
| Error contract | `src/error.rs` | `AppError` → stable JSON envelope; internal detail stays in logs |
| Knowledge registry | `src/knowledge/mod.rs` | Discovery, frontmatter parsing/validation, duplicate-ID detection, heading-aware chunking |
| Hashing & text helpers | `src/knowledge/hash.rs` | SHA-256, Markdown normalization, token estimate, plain-text extraction |
| Chunking | `src/knowledge/chunker.rs` | Heading-aware sectioning, overlap splits, embedding text |
| Frontmatter | `src/knowledge/frontmatter.rs` | YAML frontmatter model, ID/date/type vocabulary validation |
| Ingestion | `src/ingest/mod.rs` | Incremental pipeline, change detection, embedding reuse, report, CLI |
| Providers (traits) | `src/providers/mod.rs` | Embedding and generation traits, errors, vector normalization |
| Gemini provider | `src/providers/gemini.rs` | REST client, bounded retries/fallbacks, safety-block mapping |
| Mock provider | `src/providers/mock.rs` | Deterministic test/local provider |
| RAG engine | `src/rag/mod.rs` | Prompts, grounded generation, citation validation, refusal, budget |
| Retrieval | `src/retrieval/mod.rs` | Hybrid vector + keyword search, RRF, context assembly |
| Store (trait) | `src/store/mod.rs` | `KnowledgeStore` abstraction, SQL helpers |
| In-memory store | `src/store/memory.rs` | Snapshot-backed dev/test store |
| PostgreSQL store | `src/store/postgres.rs` | pgvector store, migrations, parameterized retrieval SQL |
| Caches | `src/cache/mod.rs` | Moka embedding/retrieval/response caches with stats |
| Metrics | `src/metrics.rs` | Prometheus text metrics |
| Security | `src/security/` | Rate limiting, token budget, injection detection, normalization |
| CLI | `src/cli/mod.rs` | `validate`, `ingest`, `serve` subcommands |
| Routes | `src/routes/` | health, ready, knowledge status, metrics, OpenAPI, chat, chat/stream |
| Secret wrapper | `src/secret.rs` | Redacted `Debug`; explicit `expose()` |
| Logging | `src/telemetry.rs` | `tracing` subscriber, `RUST_LOG` or `LOG_LEVEL`, pretty/JSON |
| HTTP tests | `tests/api.rs` | Endpoint contracts, CORS, error envelope |

### Startup sequence

1. `Settings::load()`: load `.env` if present, read environment, normalise, validate.
   Invalid configuration stops the process before the listener opens.
2. `telemetry::init()`: install the global subscriber.
3. Emit configuration warnings (missing Gemini/DB credentials, permissive dev CORS).
4. `KnowledgeRegistry::load()`: discover and validate Markdown files; fail startup
   when `KNOWLEDGE_STRICT` and validation errors exist.
5. `load_store()`: build the in-memory or PostgreSQL store; run migrations when enabled.
6. Providers: build Gemini provider (or mock when `GEMINI_FORCE_MOCK`).
7. Optionally ingest at startup (`INGEST_ON_STARTUP`).
8. Build `AppState` (settings, registry, store, caches, metrics, limiter, budget, RAG).
9. `build_router()`: construct middleware and routes.
10. Bind the TCP listener, log the actual address, serve with graceful shutdown.

### Request lifecycle

```text
TCP accept
  → CORS
  → timeout (408 on expiry)
  → nosniff response header
  → request ID assignment (x-request-id)
  → request ID propagation to response
  → HTTP tracing span + access log
  → body limit
  → route handler (auth, rate limit, injection check, RAG)
  → JSON response
```

Unknown routes return the same JSON error envelope as handlers.

### State

`AppState` is immutable and cheap to clone:

- `Arc<Settings>` - validated configuration.
- `Arc<KnowledgeRegistry>` - validated Markdown knowledge base.
- `Arc<dyn KnowledgeStore>` - in-memory snapshot or PostgreSQL + pgvector.
- `Arc<Caches>` - embedding, retrieval and response caches.
- `Arc<Metrics>` - Prometheus text metrics.
- `Arc<RateLimiter>` / `Arc<TokenBudget>` - per-client and global abuse protection.
- `Arc<RagService>` - retrieval + generation + citation validation.
- `Instant` - process start time for uptime.

No global mutable state.

## 4. Module layout

```text
src/
├── main.rs
├── lib.rs
├── app.rs
├── config.rs
├── error.rs
├── secret.rs
├── telemetry.rs
├── metrics.rs
├── cli/
│   └── mod.rs
├── ingest/
│   └── mod.rs
├── knowledge/
│   ├── mod.rs
│   ├── frontmatter.rs
│   ├── chunker.rs
│   └── hash.rs
├── providers/
│   ├── mod.rs
│   ├── gemini.rs
│   └── mock.rs
├── store/
│   ├── mod.rs
│   ├── memory.rs
│   └── postgres.rs
├── retrieval/
│   └── mod.rs
├── rag/
│   └── mod.rs
├── cache/
│   └── mod.rs
├── security/
│   ├── mod.rs
│   ├── rate_limit.rs
│   ├── budget.rs
│   └── injection.rs
└── routes/
    ├── mod.rs
    ├── chat.rs
    ├── health.rs
    ├── knowledge.rs
    ├── metrics.rs
    └── openapi.rs
```

## 5. API surface

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/health` | Liveness: process, version, uptime, generation configured |
| GET | `/api/v1/ready` | Readiness: knowledge, index, generation |
| GET | `/api/v1/knowledge/status` | Discovery counts (Markdown source) |
| GET | `/api/v1/metrics` | Prometheus text metrics |
| GET | `/api/v1/openapi.json` | OpenAPI 3.0 document |
| POST | `/api/v1/chat` | Non-streaming grounded answer + citations |
| POST | `/api/v1/chat/stream` | SSE answer + citations + completion event |

Admin ingestion is CLI-first (`cargo run -- validate | ingest`) and is not
exposed over HTTP, avoiding a second public attack surface.

### Error envelope

```json
{
  "error": {
    "code": "not_found",
    "message": "The requested resource was not found."
  }
}
```

Codes are stable strings. Internal errors never include provider responses,
database errors, file paths or stack information. Every response carries an
`x-request-id` that matches the server log entry.

## 6. Data model

The store persists derived state (documents, chunks, embeddings, ingestion runs)
that is fully rebuildable by re-ingesting `knowledge/`. See `migrations/0001_init.sql`
for the PostgreSQL + pgvector schema; the in-memory store mirrors it as a JSON
snapshot.
```sql
documents
  id                text primary key          -- frontmatter id, stable
  relative_path     text unique not null
  title             text not null
  category          text not null
  doc_type          text not null
  visibility        text not null
  priority          text not null
  content_hash      text not null
  content           text not null
  frontmatter       jsonb not null
  updated_at        timestamptz not null
  indexed_at        timestamptz
  index_version     bigint not null

document_chunks
  id                uuid primary key
  document_id       text references documents(id) on delete cascade
  chunk_index       integer not null
  heading_path      text not null
  content           text not null
  content_hash      text not null
  token_count       integer not null
  search_tsv        tsvector generated always as (to_tsvector('english', content)) stored
  unique (document_id, chunk_index, index_version)

chunk_embeddings
  chunk_id          uuid references document_chunks(id) on delete cascade
  model             text not null
  dimensions        integer not null
  embedding         vector(768) not null
  created_at        timestamptz not null
  primary key (chunk_id, model, dimensions)

ingestion_runs
  id                uuid primary key
  started_at        timestamptz not null
  finished_at       timestamptz
  documents_seen    integer not null default 0
  documents_changed integer not null default 0
  chunks_written    integer not null default 0
  embeddings_called integer not null default 0
  status            text not null
  error             text

index_versions
  version           bigint primary key
  created_at        timestamptz not null
  document_count    integer not null
  chunk_count       integer not null
  embedding_model   text not null
  dimensions        integer not null
```

Notes:

- Embeddings live in a separate table keyed by `(chunk_id, model, dimensions)` so
  a model change does not destroy the previous index mid-rebuild.
- `vector(768)` is set by migration to match configuration. Changing dimensions
  requires a new migration and a full re-embed; document this in the runbook.
- Full-text search uses a generated `tsvector`; queries use
  `websearch_to_tsquery('english', $1)`.
- No conversation or visitor table exists by default.

## 7. Provider abstraction

Provider-independent traits live in `src/providers/mod.rs`:

- `EmbeddingProvider`: `embed_documents`, `embed_query`, `model`, `dimensions`.
- `GenerationProvider`: `generate` (system + prompt → text + usage).

`GeminiProvider` implements both against `generativelanguage.googleapis.com/v1beta`.
`MockProvider` is used by tests and via `GEMINI_FORCE_MOCK` for local testing.
Provider-specific JSON stays inside `providers/gemini.rs`. Generation uses
`generateContent` (single call, buffered answer); provider token streaming is
deferred, and the SSE path emits validated, buffered answer chunks.

## 8. Configuration

Flat environment variables map to `Settings` fields. Unknown variables are
ignored.

| Variable | Default | Phase | Notes |
| --- | --- | --- | --- |
| `APP_ENV` | `development` | 1 | `production` enables strict CORS rules |
| `BIND_HOST` | `127.0.0.1` | 1 | Use `0.0.0.0` in containers |
| `BIND_PORT` | `8080` | 1 | 1-65535 |
| `LOG_LEVEL` | `info` | 1 | Overridden by `RUST_LOG` |
| `LOG_FORMAT` | `pretty` | 1 | `json` in production |
| `KNOWLEDGE_DIR` | `knowledge` | 1 | Must exist at startup |
| `CORS_ALLOWED_ORIGINS` | `http://localhost:3000` | 1 | Comma-separated; `*` dev only |
| `REQUEST_BODY_LIMIT_BYTES` | `65536` | 1 | Chat payloads are small |
| `REQUEST_TIMEOUT_SECS` | `60` | 1 | Phase 7 revisits streaming timeouts |
| `GEMINI_API_KEY` | unset | 3 | Optional until Gemini is wired |
| `GEMINI_GENERATION_MODEL` | `gemini-4-hydrogen` | 3 | Verified 2026-12-02 |
| `GEMINI_EMBEDDING_MODEL` | `gemini-embedding-2` | 3 | Verified 2026-12-02 |
| `GEMINI_EMBEDDING_DIMENSIONS` | `768` | 3 | 128-3072; must match DB |
| `DATABASE_URL` | unset | 4 | Required in production; optional locally (in-memory store) |

Credentials are wrapped in `SecretString`; `Debug` output is redacted.

## 9. Deployment topology

```text
Internet
  → CDN / reverse proxy (TLS, WAF, coarse rate limits)
  → Next.js (static pages + chat UI)
  → Rust API container (1..n)
  → managed PostgreSQL + pgvector (production)
  → Gemini API (egress only, server-side)
```

- Rust binds `0.0.0.0` inside the container; TLS terminates at the proxy.
- Health checks use `/api/v1/health`; orchestration readiness uses
  `/api/v1/ready`.
- In-memory Moka caches are per instance. Add Redis only when multiple
  instances make cache skew measurable.
- Database migrations run as a separate deploy step, never on request paths.
- `Dockerfile`, `docker-compose.yml` and `.github/workflows/ci.yml` provide
  containerization and CI.

## 10. Known limitations

- `knowledge/status` reports Markdown discovery counts; per-store index fields
  come from `/api/v1/ready` and the store-specific status.
- Generation uses `gemini-4-hydrogen` with bounded retries and fallbacks. The
  Gemini `generateContent` endpoint has intermittently returned 404/503 in this
  environment; `GEMINI_FORCE_MOCK=true` enables a deterministic local provider,
  and production should confirm the generation model is reachable before
  depending on `/chat`.
- Caches are per-instance (Moka). Multi-instance deployments should aggregate
  metrics or move shared state to Redis.
- No conversation history table; history is passed per request and cached
  answers are single-turn only.
