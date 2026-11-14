-- Additive staging-only gateway tables. No vector model or Mem0 SDK required.
-- Apply to the isolated mem0stage database before starting the new gateway.
BEGIN;
SET LOCAL lock_timeout = '5s';
SET LOCAL statement_timeout = '30s';

CREATE SCHEMA IF NOT EXISTS charlie_mem0_stage;

CREATE TABLE IF NOT EXISTS charlie_mem0_stage.semantic_notes (
    id uuid PRIMARY KEY,
    namespace text NOT NULL
        CHECK (namespace ~ '^pr_[0-9a-f]{64}$'),
    content text NOT NULL
        CHECK (length(content) BETWEEN 1 AND 10000),
    content_hash text NOT NULL
        CHECK (content_hash ~ '^[0-9a-f]{64}$'),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (namespace, content_hash)
);

CREATE INDEX IF NOT EXISTS semantic_notes_search_idx
ON charlie_mem0_stage.semantic_notes
USING gin (to_tsvector('simple'::regconfig, content));

CREATE INDEX IF NOT EXISTS semantic_notes_namespace_idx
ON charlie_mem0_stage.semantic_notes (namespace, updated_at DESC);

-- The worker recovers an effect before attempting a replacement.
-- Insert the receipt in the SAME transaction as apply_private_fact().
CREATE TABLE IF NOT EXISTS charlie_mem0_stage.private_fact_operation_receipts (
    namespace text NOT NULL
        CHECK (namespace ~ '^pr_[0-9a-f]{64}$'),
    operation_id text NOT NULL
        CHECK (operation_id ~ '^[A-Za-z0-9_-]{8,128}$'),
    fact_id uuid NOT NULL,
    revision integer NOT NULL CHECK (revision > 0),
    outcome text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (namespace, operation_id)
);

COMMIT;
