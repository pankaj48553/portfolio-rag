-- Portfolio Intelligence schema.
--
-- Markdown remains canonical. Every table here is derived and can be rebuilt
-- by running `cargo run -- ingest`.
--
-- The vector column is fixed at 768 dimensions (the service default). If you
-- change GEMINI_EMBEDDING_DIMENSIONS, add a migration and rebuild the index.

CREATE EXTENSION IF NOT EXISTS vector;

CREATE TABLE IF NOT EXISTS index_versions (
    version         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    created_at      timestamptz NOT NULL DEFAULT now(),
    document_count  integer NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS documents (
    id              text PRIMARY KEY,
    relative_path   text NOT NULL UNIQUE,
    title           text NOT NULL,
    category        text NOT NULL,
    doc_type        text NOT NULL,
    visibility      text NOT NULL,
    priority        text NOT NULL,
    draft           boolean NOT NULL DEFAULT false,
    content_hash    text NOT NULL,
    content         text NOT NULL,
    frontmatter     jsonb NOT NULL,
    url             text,
    updated_at      text NOT NULL,
    indexed_at      timestamptz NOT NULL DEFAULT now(),
    index_version   bigint NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS document_chunks (
    id              uuid PRIMARY KEY,
    document_id     text NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    chunk_index     integer NOT NULL,
    heading_path    text NOT NULL,
    content         text NOT NULL,
    content_hash    text NOT NULL,
    token_count     integer NOT NULL,
    search_tsv      tsvector GENERATED ALWAYS AS (to_tsvector('english', content)) STORED,
    UNIQUE (document_id, chunk_index)
);

CREATE TABLE IF NOT EXISTS embeddings (
    content_hash    text NOT NULL,
    model           text NOT NULL,
    dimensions      integer NOT NULL,
    embedding       vector(768) NOT NULL,
    created_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (content_hash, model, dimensions)
);

CREATE TABLE IF NOT EXISTS ingestion_runs (
    id                          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    started_at                  timestamptz NOT NULL,
    finished_at                 timestamptz NOT NULL,
    documents_seen              integer NOT NULL,
    documents_indexed           integer NOT NULL,
    documents_unchanged         integer NOT NULL,
    documents_skipped_draft     integer NOT NULL,
    documents_removed           integer NOT NULL,
    documents_failed            integer NOT NULL,
    chunks_written              integer NOT NULL,
    embeddings_generated        integer NOT NULL,
    embeddings_reused           integer NOT NULL,
    status                      text NOT NULL,
    error                       text
);

CREATE INDEX IF NOT EXISTS documents_public_idx
    ON documents (visibility, draft);

CREATE INDEX IF NOT EXISTS chunks_document_idx
    ON document_chunks (document_id);

CREATE INDEX IF NOT EXISTS chunks_search_idx
    ON document_chunks USING gin (search_tsv);

-- HNSW keeps vector search fast as the corpus grows. It is safe to create on an
-- empty table; PostgreSQL fills it during ingestion.
CREATE INDEX IF NOT EXISTS embeddings_hnsw_idx
    ON embeddings USING hnsw (embedding vector_cosine_ops);
