# Runbook - Portfolio Intelligence

## Service endpoints

| Path | Method | Purpose |
| ---- | ------ | ------- |
| `/api/v1/health` | GET | Liveness |
| `/api/v1/ready` | GET | Readiness (use for orchestration probes) |
| `/api/v1/knowledge/status` | GET | Discovery counts |
| `/api/v1/metrics` | GET | Prometheus text metrics |
| `/api/v1/openapi.json` | GET | OpenAPI document |
| `/api/v1/chat` | POST | Grounded answer |
| `/api/v1/chat/stream` | POST | SSE answer |

## Starting the service

```bash
source "$HOME/.cargo/env"
cp .env.example .env   # fill in GEMINI_API_KEY
cargo run
```

The service binds `127.0.0.1:8080` by default. Set `BIND_HOST=0.0.0.0` inside
containers.

## Configuration

Configuration is validated at startup; invalid values stop the process before
the port opens. Required in production:

- `GEMINI_API_KEY` (server-side only)
- `DATABASE_URL` (PostgreSQL + pgvector) when `APP_ENV=production`
- `STORE_BACKEND=postgres` or `DATABASE_URL` set (auto-selects Postgres)

## Ingestion (rebuild the derived index)

```bash
cargo run -- validate      # validate knowledge frontmatter/IDs
cargo run -- ingest        # build/apply the index
cargo run -- ingest --dry-run   # preview only
```

The ingestion report is written to `data/ingestion-report.json` (or
`INGESTION_REPORT_PATH`). The index snapshot is persisted to
`data/index.json` when using the in-memory store.

## Health checks

- Liveness: `GET /api/v1/health` → 200 when the process can serve.
- Readiness: `GET /api/v1/ready` → 200 when knowledge, index and generation are
  available. Use this for Kubernetes/liveness-readiness probes.

## Metrics

`GET /api/v1/metrics` returns Prometheus text (counter totals for HTTP/chat
requests, refusals, provider errors, rate limits, injection blocks, tokens and
cache hits/misses). Scrape this endpoint from your monitoring stack.

## Troubleshooting

| Symptom | Likely cause | Action |
| ------- | ------------ | ------ |
| `ready` returns 503 | No index or generation not configured | Run `cargo run -- ingest`; set `GEMINI_API_KEY` |
| `/chat` returns 503 / `provider_error` | Gemini `generateContent` unavailable | Confirm model access; set `GEMINI_FORCE_MOCK=true` locally only |
| Validation errors at startup | Bad frontmatter in `knowledge/` | Fix files; re-run `cargo run -- validate` |
| Restricted content leaked | Should not happen | Store applies visibility filter on every query |

## Security

- Never commit `.env`; it is gitignored.
- The Gemini key never reaches the browser or Next.js bundle.
- `CORS_ALLOWED_ORIGINS` must not contain `*` in production.

## Docker

```bash
docker compose up --build   # requires GEMINI_API_KEY and DATABASE_URL in .env
```

The Docker daemon must be running; compose profiles are not used for the main
service. The `postgres` service is opt-in for local development.

## CI

`.github/workflows/ci.yml` runs `cargo fmt --check`, `cargo clippy -- -D
warnings`, `cargo test --all-targets` and a release build on push/PR to `main`.
