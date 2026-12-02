# syntax=docker/dockerfile:1
ARG RUST_VERSION=1.85
FROM rust:${RUST_VERSION}-bookworm AS builder

WORKDIR /app

# Copy manifests first for dependency caching
COPY Cargo.toml Cargo.lock ./

# Copy source code BEFORE building so cargo finds the targets
COPY src ./src
COPY migrations ./migrations
COPY prompts ./prompts
COPY knowledge ./knowledge

# Build the release binary and copy to a known location
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked && \
    BINARY=$(ls /app/target/release/portfolio-* | head -1) && \
    cp "$BINARY" /app/binary

# Runtime stage
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libpq5 && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/binary /usr/local/bin/portfolio-intelligence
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

ENTRYPOINT ["portfolio-intelligence"]
