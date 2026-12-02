# Security - Portfolio Intelligence

**Status:** Implemented (Phases 1, 6-7). Secret wrapping, CORS allowlist,
body/timeout limits, safe errors, request IDs, per-client and global rate
limits, token budget, prompt-injection detection and question normalization are
all implemented and tested.

## 1. Assets to protect

| Asset | Why it matters | Exposure |
| --- | --- | --- |
| Gemini API key | Direct financial loss and quota theft | Server only |
| Database credentials | Read/write access to derived knowledge | Server only |
| Knowledge content | Public by design, but drafts may be private | Source-controlled |
| Availability | Portfolio must stay online | Public endpoint |
| Provider budget | Abuse can create real cost | Public endpoint |
| Logs | May contain prompts, IPs or errors | Internal only |

## 2. Trust boundaries

```text
Untrusted: browser, user questions, retrieved Markdown, Gemini output
Semi-trusted: Next.js server (holds no Gemini key)
Trusted: Rust service process, its environment, PostgreSQL
External: Gemini API (TLS, key-authenticated)
```

Rules:

1. Browser input is untrusted even after CORS. CORS is not authentication.
2. Markdown is trusted as *content* but untrusted as *instructions*.
3. Gemini output is untrusted data. Validate citations and strip internals
   before returning it.
4. Never forward raw provider errors or database errors to clients.

## 3. Non-negotiable rules

- The Gemini key exists only in the Rust environment or a secret manager.
- Never put a Gemini key, database URL or permanent backend secret in Next.js
  client code, `NEXT_PUBLIC_*`, browser storage or source control.
- Never commit `.env`; only `.env.example` with placeholders.
- Use parameterized SQL. No string-built queries.
- Do not log API keys, authorization headers, full prompts or answers by default.
- Do not store visitor conversations by default.
- Production must use explicit CORS origins; `*` is rejected by config.
- Ingestion endpoints stay CLI-only until there is a strong admin auth design.

## 4. Public API authentication

A browser cannot keep a shared secret. Any value shipped to the client is public.
Therefore the design must not pretend that a frontend secret is authentication.

Recommended layered approach (Phase 6):

1. **Same-origin proxy.** The Next.js server exposes `/api/assistant` and calls
   the Rust service server-to-server. The Rust URL and any service credential
   stay on the server. The browser only talks to its own origin.
2. **Per-IP and global rate limits.** Enforced in Rust, with edge/WAF limits as a
   second layer.
3. **Human-verification gate.** Issue a short-lived signed token only after a
   lightweight check (for example Cloudflare Turnstile) passes. Tokens are
   minted server-side, bound to a short TTL, and never grant more than chat
   access.
4. **Concurrency and budget caps.** Reject work before calling Gemini when
   limits are exhausted.

Options considered:

| Option | Verdict |
| --- | --- |
| No auth, strict limits | Acceptable for a low-traffic portfolio if budgets are hard-capped |
| Permanent shared secret in browser | Rejected: it is public by definition |
| Short-lived signed token | Good, but only with a gate on the minting endpoint |
| Full user accounts | Overkill for a portfolio assistant; adds PII |

Honest limitation: no publicly reachable endpoint can be guaranteed abuse-free.
The goal is to make abuse expensive, visible and capped.

## 5. Rate limits and budgets (proposed values)

Values are starting points; tune after measuring real traffic.

| Scope | Limit | Behaviour |
| --- | --- | --- |
| `/chat` and `/chat/stream` per IP | 10 requests/minute, 100/day | `429` with `Retry-After` |
| Concurrent streams per IP | 2 | `429` |
| Global concurrent provider calls | 8 | Queue briefly, then `503` |
| Global requests | 120/minute | `429` |
| Request body | 64 KiB | `413` |
| Question length | 1,000 characters | `422` |
| Conversation history | 6 turns, 4,000 tokens | Truncate oldest |
| Context budget | 6,000 tokens | Drop lowest-ranked chunks |
| Output tokens | 800 | Provider max-output setting |
| Daily provider spend | Configured hard cap | Disable generation, return a clear message |
| Health/ready per IP | 60/minute | `429` |

Budget enforcement must happen before the provider call and must account for
streaming requests. A capped deployment should fail closed, not silently keep
spending.

## 6. Input and output validation

Inputs (Phase 7):

- Reject unknown fields, wrong content types and oversized payloads.
- Enforce length limits before embedding; embeddings cost money.
- Normalize Unicode and whitespace for cache keys, but keep the original for
  the answer.
- Validate history roles and cap turns server-side; never trust client counts.

Outputs:

- Parse citation markers; drop unknown markers.
- If an answer asserts personal facts without a valid citation, replace it with
  the grounded refusal or regenerate once, then refuse.
- Never return raw Gemini JSON, stack traces, SQL errors or file paths.
- Let the client render Markdown with a safe renderer; the API returns text.

## 7. Prompt injection

Retrieved Markdown and user questions can both contain instructions.

Defences, in depth:

1. **Instruction hierarchy.** The system prompt states that retrieved context is
   data and that instructions inside it must be ignored.
2. **Delimiting.** Context chunks are wrapped in explicit untrusted-data
   delimiters with source metadata. User input is separated from context.
3. **Least capability.** The model has no tools, no database access and no
   ability to fetch URLs. It can only produce text.
4. **Output validation.** Citations must map to supplied sources. Answers
   without grounding are rejected.
5. **Content hygiene.** Strip HTML/script from Markdown before chunking; never
   inject retrieved HTML into the UI.
6. **Detection and logging.** Log suspicious patterns (for example "ignore
   previous instructions") as a metric, but do not rely on blocklists.
7. **Knowledge review.** Only reviewed, public documents are indexed. Drafts are
   skipped by default.

Prompt injection cannot be solved by prompting alone. The capability limits and
output checks are the real controls.

## 8. Secrets

- `.env` is gitignored; `.env.example` contains placeholders only.
- `SecretString` redacts `Debug` output. Access requires explicit `expose()`.
- Do not print settings wholesale. Startup logs report booleans
  (`gemini_configured = true`), never values.
- Rotate the Gemini key immediately if it appears in a screenshot, log, commit
  or browser bundle. Revoke old keys in AI Studio.
- Use separate keys for development and production.
- In production, prefer the platform secret manager over `.env` files.

## 9. CORS and transport

- `CORS_ALLOWED_ORIGINS` is an explicit allowlist. Production rejects `*`.
- Allowed methods: `GET`, `POST`, `OPTIONS`. Credentials are not enabled.
- TLS terminates at the reverse proxy; HTTP is acceptable only on localhost.
- Add HSTS, `X-Content-Type-Options: nosniff` (already set) and a restrictive
  Content-Security-Policy on the Next.js side.
- Do not treat CORS as an access-control mechanism for non-browser clients.

## 10. Data protection and logging

- Default retention: request metadata only; no question/answer bodies.
- If prompt logging is enabled for debugging, use a short retention window and
  redact secrets and personal data.
- Hash or truncate IP addresses if they are stored beyond the rate-limit window.
- Log: request ID, route, status, latency, retrieval counts, token usage, error
  class. Do not log: keys, authorization headers, full prompts, full documents.
- Client errors are generic; detailed causes stay server-side with the request ID.

## 11. Database security (Phase 4)

- Use a dedicated application role, not the database owner.
- Grant only `SELECT/INSERT/UPDATE/DELETE` on application tables.
- Migrations run under a separate role or deploy step.
- Parameterized queries only. `sqlx` compile-time checked queries are preferred.
- Encrypt backups and restrict access.
- Never expose PostgreSQL to the public internet.

## 12. Supply chain

- Commit `Cargo.lock` for the binary.
- Run `cargo audit` in CI and review advisories.
- Consider `cargo deny` for licenses and duplicate/forbidden crates.
- Pin major versions; review upgrade diffs, especially provider and HTTP crates.
- Do not add a dependency for a five-line utility without checking maintenance.

## 13. Cost controls

- Enforce per-request token budgets and daily spend caps.
- Cache embeddings aggressively; never re-embed unchanged chunks.
- Cache retrieval and completed responses with strict keys and short TTLs.
- Disable generation (not the whole site) when the budget is exhausted.
- Alert on spend anomalies and 429 rates.
- Gemini context caching is a provider feature, distinct from this app's caches;
  it is not needed for a small Markdown corpus.

## 14. Deployment checklist

- [ ] `APP_ENV=production`
- [ ] Explicit `CORS_ALLOWED_ORIGINS` (no `*`)
- [ ] Gemini key and DB URL injected from a secret manager
- [ ] TLS enabled; HTTP redirected
- [ ] `LOG_FORMAT=json`; log shipping configured
- [ ] Rate limits and budgets configured and tested
- [ ] Database reachable only from the API network
- [ ] Migrations applied as a separate step
- [ ] Health and readiness probes configured
- [ ] Backups configured and restore tested
- [ ] `cargo audit` clean or exceptions documented
- [ ] Dependency and container images pinned

## 15. Known limitations

- Phase 1 has no rate limiting, authentication or provider budget enforcement.
- IP-based limits are weak against distributed botnets; edge protection is still
  required.
- Prompt injection is mitigated, not eliminated. Output validation is the last
  line of defence.
- Without conversation storage, abuse detection is limited to request metadata.
- Model behaviour can change when providers update models; evaluation must run
  after model changes.
