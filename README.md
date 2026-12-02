# Portfolio Intelligence

Grounded RAG backend for Pankaj's portfolio assistant.

The Next.js portfolio remains the client. This repository owns the Rust API, the
Markdown knowledge base, ingestion, retrieval, Gemini integration, caching and
security boundaries.

## Status

Phases 1-7 are implemented:

1. Phase 1 - Foundation (done)
2. Phase 2 - Frontmatter validation, chunking, incremental ingestion CLI (done)
3. Phase 3 - Gemini provider (done; needs `GEMINI_API_KEY`)
4. Phase 4 - PostgreSQL + pgvector store (done; in-memory store for local/dev)
5. Phase 5 - Hybrid retrieval, RRF, grounded generation, citations (done)
6. Phase 6 - Caching, rate limits, token budgets, injection hardening (done)
7. Phase 7 - `/chat`, `/chat/stream` SSE, OpenAPI, Next.js proxy integration (done)
8. Phase 8 - Docker, CI, runbook (files added)

## Requirements

- Rust 1.85+ (`rustup` recommended). This machine has Rust 1.100.1 installed.
- PostgreSQL 16+ with pgvector (Phase 4+; optional locally).
- A Google AI Studio Gemini API key (Phase 3+; server-side only).

### Shell PATH note

Rust was installed with `--no-modify-path`. To use `cargo` in a new terminal,
either run:

```bash
source "$HOME/.cargo/env"
```

once per shell, or add this line to `~/.zshrc`:

```bash
source "$HOME/.cargo/env"
```

## Quickstart

```bash
source "$HOME/.cargo/env"
cp .env.example .env   # .env is gitignored; fill in GEMINI_API_KEY
cargo run
```

The server listens on `http://127.0.0.1:8080` by default.

```bash
curl -s localhost:8080/api/v1/health | jq
curl -s localhost:8080/api/v1/ready | jq
curl -s localhost:8080/api/v1/knowledge/status | jq
```

Expected shape:

```json
{
  "status": "ok",
  "service": "portfolio-intelligence",
  "version": "0.2.0",
  "uptime_seconds": 3
}
```

## CLI

Validate the knowledge base:

```bash
cargo run -- validate
```

Run incremental ingestion (rebuilds the derived index from Markdown):

```bash
cargo run -- ingest
```

Preview without applying:

```bash
cargo run -- ingest --dry-run
```

Serve (default when no subcommand is given):

```bash
cargo run -- serve --port 8080
```

## Endpoints

| Method | Path | Purpose |
| ------ | ---- | ------- |
| GET | `/api/v1/health` | Liveness, version, uptime, generation configured |
| GET | `/api/v1/ready` | Readiness (knowledge + index + generation) |
| GET | `/api/v1/knowledge/status` | Discovery counts |
| GET | `/api/v1/metrics` | Prometheus text metrics |
| GET | `/api/v1/openapi.json` | OpenAPI document |
| POST | `/api/v1/chat` | Grounded answer (JSON) |
| POST | `/api/v1/chat/stream` | Grounded answer as Server-Sent Events |

Chat request body:

```json
{ "question": "What did Pankaj build at Realab Estate?", "history": [] }
```

Chat response:

```json
{
  "answer": "... [S1]",
  "citations": [
    { "marker": "S1", "document_id": "project-realab-estate", "title": "Realab Estate", "path": "projects/realab-estate.md", "heading": "Overview", "url": "/work/realab-estate" }
  ],
  "grounded": true,
  "refused": false,
  "model": "gemini-4-hydrogen",
  "request_id": "..."
}
```

Every response includes `x-request-id`. Errors use a stable envelope:

```json
{ "error": { "code": "not_found", "message": "The requested resource was not found." } }
```

## Configuration

Copy `.env.example` to `.env`. Configuration is validated at startup; invalid
values stop the process before the port opens. The Gemini key is read only in
the Rust process and never reaches the browser.

| Variable | Default | Purpose |
| -------- | ------- | ------- |
| `APP_ENV` | `development` | `production` rejects wildcard CORS and requires PostgreSQL + Gemini |
| `BIND_HOST` / `BIND_PORT` | `127.0.0.1` / `8080` | Listener address |
| `LOG_LEVEL` / `LOG_FORMAT` | `info` / `pretty` | Logging (`json` in production) |
| `KNOWLEDGE_DIR` | `knowledge` | Markdown root; must exist |
| `KNOWLEDGE_STRICT` | `true` | Fail startup on validation errors |
| `CORS_ALLOWED_ORIGINS` | `http://localhost:3000` | Comma-separated allowlist |
| `INGEST_ON_STARTUP` | `false` | Ingest at startup |
| `GEMINI_API_KEY` | unset | Gemini key, server-side only |
| `GEMINI_FORCE_MOCK` | `false` | Use the deterministic mock provider (local testing only) |
| `GEMINI_GENERATION_MODEL` | `gemini-4-hydrogen` | Primary generation model |
| `GEMINI_EMBEDDING_MODEL` | `gemini-embedding-2` | Embedding model |
| `GEMINI_EMBEDDING_DIMENSIONS` | `768` | Embedding dimensions |
| `DATABASE_URL` | unset | PostgreSQL + pgvector (required in production) |

## Next.js integration

The portfolio at `../portfolio` calls the Rust service through a server-side
proxy at `app/api/assistant/route.ts` (`RUST_ASSISTANT_URL`, default
`http://127.0.0.1:8080`). When the Rust service is unavailable, the assistant
falls back to the built-in demo responses, preserving existing UI behavior.

## Tests

```bash
source "$HOME/.cargo/env"
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
```

No paid API calls are required to run the test suite (it uses a mock provider).

## Knowledge authoring

`knowledge/` is the source of truth. Replace every `TODO` with verified,
public information. Never invent experience, dates, titles, outcomes or contact
details. Drafts (`draft: true`) are skipped by ingestion. See
`docs/KNOWLEDGE_GUIDE.md`.

## Security

Never commit `.env`, keys or database credentials. CORS is not authentication.
Read `docs/SECURITY.md` before exposing the service publicly.
