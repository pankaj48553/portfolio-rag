# syntax=docker/dockerfile:1
ARG RUST_VERSION=1.85
FROM rust:${RUST_VERSION}-bookworm AS builder

WORKDIR /app
# Cache dependencies separately from source.
COPY Cargo.toml Cargo.lock ./
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked

COPY src ./src
COPY migrations ./migrations
COPY prompts ./prompts
COPY knowledge ./knowledge
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libpq5 && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/target/release/portfolio-intelligence /usr/local/bin/portfolio-intelligence
COPY migrations ./migrations
COPY prompts ./prompts
COPY knowledge ./knowledge

ENV APP_ENV=production \
    BIND_HOST=0.0.0.0 \
    BIND_PORT=8080 \
    LOG_LEVEL=info \
    LOG_FORMAT=json \
    KNOWLEDGE_DIR=knowledge \
    DATABASE_AUTO_MIGRATE=true

EXPOSE 8080

# Run as a non-root user when possible; the image is built as root but the
# process should be started with `USER` overridden by the orchestrator.
ENTRYPOINT ["portfolio-intelligence"]
