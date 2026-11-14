--
-- PostgreSQL database dump
--

\restrict VqyW8ZLV0DDdu2HKapyQ1Bszhi3PubgGvmzhVPhFprLznaMfJOVvKSgYEA6AWFE

-- Dumped from database version 16.15 (Debian 16.15-1.pgdg12+2)
-- Dumped by pg_dump version 16.15 (Debian 16.15-1.pgdg12+2)

SET statement_timeout = 0;
SET lock_timeout = 0;
SET idle_in_transaction_session_timeout = 0;
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', false);
SET check_function_bodies = false;
SET xmloption = content;
SET client_min_messages = warning;
SET row_security = off;

--
-- Name: charlie_mem0_stage; Type: SCHEMA; Schema: -; Owner: -
--

CREATE SCHEMA charlie_mem0_stage;


--
-- Name: apply_private_fact(text, text, text, uuid, text, bigint); Type: FUNCTION; Schema: charlie_mem0_stage; Owner: -
--

CREATE FUNCTION charlie_mem0_stage.apply_private_fact(_namespace text, _operation_id text, _action text, _fact_id uuid, _content text, _expected_revision bigint) RETURNS TABLE(fact_id uuid, revision bigint, replay boolean, outcome text)
    LANGUAGE plpgsql
    AS $_$
DECLARE
    request_hash TEXT;
    previous_operation RECORD;
    existing_fact RECORD;
    result_id UUID;
    result_revision BIGINT;
    result_outcome TEXT;
    sync_required BOOLEAN := FALSE;
BEGIN
    IF _namespace IS NULL
       OR _namespace !~ '^pr_[0-9a-f]{64}$'
       OR _operation_id IS NULL
       OR char_length(_operation_id) NOT BETWEEN 8 AND 128
       OR _operation_id !~ '^[A-Za-z0-9_-]+$'
       OR _action IS NULL
       OR _action NOT IN ('add', 'replace', 'delete')
       OR _fact_id IS NULL
       OR _expected_revision IS NULL
       OR _expected_revision < 0
    THEN
        RAISE EXCEPTION USING
            ERRCODE = 'CD003',
            MESSAGE = 'invalid private fact operation';
    END IF;

    IF _action = 'delete' THEN
        IF _content IS NOT NULL OR _expected_revision < 1 THEN
            RAISE EXCEPTION USING
                ERRCODE = 'CD003',
                MESSAGE = 'invalid delete arguments';
        END IF;
    ELSE
        IF _content IS NULL
           OR char_length(_content) NOT BETWEEN 1 AND 10000
           OR char_length(btrim(_content)) = 0
        THEN
            RAISE EXCEPTION USING
                ERRCODE = 'CD003',
                MESSAGE = 'invalid private fact content';
        END IF;
    END IF;

    request_hash := encode(sha256(convert_to(
        jsonb_build_array(
            _namespace, _action, _fact_id,
            _content, _expected_revision
        )::TEXT, 'UTF8'
    )), 'hex');

    -- All cooperating writers for one private namespace serialize
    -- through this transaction lock.
    PERFORM pg_advisory_xact_lock(
        hashtextextended(
            'charlie-private-fact-v1|' || _namespace, 0
        )
    );

    SELECT o.fingerprint, o.fact_id, o.revision, o.outcome
    INTO previous_operation
    FROM charlie_mem0_stage.private_fact_operations AS o
    WHERE o.namespace = _namespace
      AND o.operation_id = _operation_id;

    IF FOUND THEN
        IF previous_operation.fingerprint <> request_hash THEN
            RAISE EXCEPTION USING
                ERRCODE = 'CD002',
                MESSAGE = 'private fact idempotency conflict';
        END IF;

        RETURN QUERY SELECT
            previous_operation.fact_id,
            previous_operation.revision,
            TRUE,
            previous_operation.outcome;
        RETURN;
    END IF;

    IF _action = 'add' THEN
        IF _expected_revision <> 0 THEN
            RAISE EXCEPTION USING
                ERRCODE = 'CD003',
                MESSAGE = 'invalid creation revision';
        END IF;

        SELECT f.fact_id, f.revision
        INTO existing_fact
        FROM charlie_mem0_stage.private_facts AS f
        WHERE f.namespace = _namespace
          AND NOT f.deleted
          AND f.content = _content
        ORDER BY f.created_at, f.fact_id
        LIMIT 1;

        IF FOUND THEN
            result_id := existing_fact.fact_id;
            result_revision := existing_fact.revision;
            result_outcome := 'unchanged';
        ELSE
            INSERT INTO charlie_mem0_stage.private_facts (
                namespace, fact_id, content, revision
            )
            VALUES (_namespace, _fact_id, _content, 1);

            result_id := _fact_id;
            result_revision := 1;
            result_outcome := 'created';
            sync_required := TRUE;
        END IF;

    ELSE
        IF _expected_revision < 1 THEN
            RAISE EXCEPTION USING
                ERRCODE = 'CD003',
                MESSAGE = 'invalid expected revision';
        END IF;

        SELECT f.content, f.revision, f.deleted
        INTO existing_fact
        FROM charlie_mem0_stage.private_facts AS f
        WHERE f.namespace = _namespace
          AND f.fact_id = _fact_id
        FOR UPDATE;

        IF NOT FOUND
           OR existing_fact.deleted
           OR existing_fact.revision <> _expected_revision
        THEN
            RAISE EXCEPTION USING
                ERRCODE = 'CD001',
                MESSAGE = 'private fact revision conflict';
        END IF;

        result_id := _fact_id;

        IF _action = 'replace' THEN
            IF existing_fact.content = _content THEN
                result_revision := existing_fact.revision;
                result_outcome := 'unchanged';
            ELSE
                UPDATE charlie_mem0_stage.private_facts AS f
                SET content = _content,
                    revision = f.revision + 1,
                    updated_at = clock_timestamp()
                WHERE f.namespace = _namespace
                  AND f.fact_id = _fact_id
                RETURNING f.revision INTO result_revision;

                result_outcome := 'replaced';
                sync_required := TRUE;
            END IF;
        ELSE
            UPDATE charlie_mem0_stage.private_facts AS f
            SET deleted = TRUE,
                revision = f.revision + 1,
                updated_at = clock_timestamp()
            WHERE f.namespace = _namespace
              AND f.fact_id = _fact_id
            RETURNING f.revision INTO result_revision;

            result_outcome := 'deleted';
            sync_required := TRUE;
        END IF;
    END IF;

    INSERT INTO charlie_mem0_stage.private_fact_operations (
        namespace, operation_id, fingerprint,
        fact_id, revision, outcome
    )
    VALUES (
        _namespace, _operation_id, request_hash,
        result_id, result_revision, result_outcome
    );

    IF sync_required THEN
        INSERT INTO charlie_mem0_stage.private_fact_sync_jobs AS j (
            namespace, fact_id, desired_revision, action, status
        )
        VALUES (
            _namespace, result_id, result_revision,
            CASE WHEN result_outcome = 'deleted'
                THEN 'delete' ELSE 'upsert' END,
            'pending'
        )
        ON CONFLICT ON CONSTRAINT private_fact_sync_jobs_pkey
        DO UPDATE SET
            desired_revision = EXCLUDED.desired_revision,
            action = EXCLUDED.action,
            status = 'pending',
            attempt_count = 0,
            retry_after = NULL,
            last_error = NULL,
            updated_at = clock_timestamp()
        WHERE j.desired_revision < EXCLUDED.desired_revision;
    END IF;

    RETURN QUERY
        SELECT result_id, result_revision, FALSE, result_outcome;
END;
$_$;


--
-- Name: put_shared_document(text, text, text, bigint, text); Type: FUNCTION; Schema: charlie_mem0_stage; Owner: -
--

CREATE FUNCTION charlie_mem0_stage.put_shared_document(_namespace text, _path text, _content text, _expected_revision bigint, _operation_id text) RETURNS TABLE(new_revision bigint, was_replay boolean)
    LANGUAGE plpgsql
    AS $_$
DECLARE
    fingerprint TEXT;
    existing_operation RECORD;
    written_revision BIGINT;
BEGIN
    IF _namespace IS NULL
       OR _namespace !~ '^sh_[0-9a-f]{64}$'
       OR _path IS NULL
       OR char_length(_path) NOT BETWEEN 1 AND 512
       OR _content IS NULL
       OR _expected_revision IS NULL
       OR _expected_revision < 0
       OR _operation_id IS NULL
       OR char_length(_operation_id) NOT BETWEEN 8 AND 128
    THEN
        RAISE EXCEPTION USING
            ERRCODE = 'CD003',
            MESSAGE = 'invalid document operation';
    END IF;

    fingerprint := encode(
        sha256(convert_to(
            jsonb_build_array(
                _namespace, _path, _content, _expected_revision
            )::TEXT, 'UTF8'
        )),
        'hex'
    );

    -- Serialize retries using the same operation ID.
    PERFORM pg_advisory_xact_lock(
        hashtextextended(_namespace || ':' || _operation_id, 0)
    );

    SELECT o.request_fingerprint, o.path, o.result_revision
    INTO existing_operation
    FROM charlie_mem0_stage.document_operations AS o
    WHERE o.namespace = _namespace
      AND o.operation_id = _operation_id;

    IF FOUND THEN
        IF existing_operation.request_fingerprint <> fingerprint
           OR existing_operation.path <> _path
        THEN
            RAISE EXCEPTION USING
                ERRCODE = 'CD002',
                MESSAGE = 'idempotency key reused with different input';
        END IF;

        RETURN QUERY
            SELECT existing_operation.result_revision, TRUE;
        RETURN;
    END IF;

    IF _expected_revision = 0 THEN
        INSERT INTO charlie_mem0_stage.shared_documents (
            namespace, path, content, revision
        )
        VALUES (_namespace, _path, _content, 1)
        ON CONFLICT (namespace, path) DO NOTHING
        RETURNING revision INTO written_revision;
    ELSE
        UPDATE charlie_mem0_stage.shared_documents AS d
        SET content = _content,
            revision = d.revision + 1,
            updated_at = clock_timestamp()
        WHERE d.namespace = _namespace
          AND d.path = _path
          AND d.revision = _expected_revision
        RETURNING d.revision INTO written_revision;
    END IF;

    IF written_revision IS NULL THEN
        RAISE EXCEPTION USING
            ERRCODE = 'CD001',
            MESSAGE = 'document revision conflict';
    END IF;

    INSERT INTO charlie_mem0_stage.document_operations (
        namespace, operation_id, request_fingerprint,
        path, result_revision
    )
    VALUES (
        _namespace, _operation_id, fingerprint,
        _path, written_revision
    );

    INSERT INTO charlie_mem0_stage.document_sync_jobs AS j (
        namespace, path, desired_revision, status
    )
    VALUES (_namespace, _path, written_revision, 'pending')
    ON CONFLICT (namespace, path)
    DO UPDATE SET
        desired_revision = EXCLUDED.desired_revision,
        status = 'pending',
        updated_at = clock_timestamp()
    WHERE j.desired_revision < EXCLUDED.desired_revision;

    RETURN QUERY SELECT written_revision, FALSE;
END;
$_$;


--
-- Name: reserve_document_chunks(text, text, bigint); Type: FUNCTION; Schema: charlie_mem0_stage; Owner: -
--

CREATE FUNCTION charlie_mem0_stage.reserve_document_chunks(_namespace text, _path text, _revision bigint) RETURNS TABLE(required_chunks integer, cleanup_ceiling integer)
    LANGUAGE plpgsql
    AS $_$
DECLARE
    current_revision BIGINT;
    queued_revision BIGINT;
    content_chars INTEGER;
    needed INTEGER;
    stored_ceiling INTEGER;
BEGIN
    IF _namespace IS NULL
       OR _namespace !~ '^sh_[0-9a-f]{64}$'
       OR _path IS NULL
       OR char_length(_path) NOT BETWEEN 1 AND 512
       OR _path !~ '^[A-Za-z0-9_./-]+$'
       OR _path LIKE '/%'
       OR _path LIKE '%//'
       OR _path LIKE '%/'
       OR '.' = ANY(string_to_array(_path, '/'))
       OR '..' = ANY(string_to_array(_path, '/'))
       OR _revision IS NULL
       OR _revision < 1
    THEN
        RAISE EXCEPTION USING
            ERRCODE = 'CD003',
            MESSAGE = 'invalid chunk reservation';
    END IF;

    SELECT d.revision, j.desired_revision, char_length(d.content)
    INTO current_revision, queued_revision, content_chars
    FROM charlie_mem0_stage.shared_documents AS d
    JOIN charlie_mem0_stage.document_sync_jobs AS j
      ON j.namespace = d.namespace AND j.path = d.path
    WHERE d.namespace = _namespace
      AND d.path = _path
    FOR UPDATE OF d, j;

    IF NOT FOUND THEN
        RAISE EXCEPTION USING
            ERRCODE = 'CD005',
            MESSAGE = 'document not found';
    END IF;

    IF current_revision <> _revision
       OR queued_revision <> _revision
    THEN
        RAISE EXCEPTION USING
            ERRCODE = 'CD001',
            MESSAGE = 'document revision changed';
    END IF;

    -- Same 1800-character chunks as the Python helper.
    needed := GREATEST(1, (content_chars + 1799) / 1800);

    IF needed > 4096 THEN
        RAISE EXCEPTION USING
            ERRCODE = 'CD003',
            MESSAGE = 'chunk safety ceiling exceeded';
    END IF;

    INSERT INTO charlie_mem0_stage.document_chunk_allocations AS a (
        namespace, path, high_water
    )
    VALUES (_namespace, _path, needed)
    ON CONFLICT (namespace, path)
    DO UPDATE SET
        high_water = GREATEST(a.high_water, EXCLUDED.high_water),
        updated_at = clock_timestamp()
    RETURNING high_water INTO stored_ceiling;

    RETURN QUERY SELECT needed, stored_ceiling;
END;
$_$;


SET default_tablespace = '';

SET default_table_access_method = heap;

--
-- Name: document_chunk_allocations; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.document_chunk_allocations (
    namespace text NOT NULL,
    path text NOT NULL,
    high_water integer NOT NULL,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT document_chunk_allocations_high_water_check CHECK (((high_water >= 1) AND (high_water <= 4096))),
    CONSTRAINT document_chunk_allocations_namespace_check CHECK ((namespace ~ '^sh_[0-9a-f]{64}$'::text)),
    CONSTRAINT document_chunk_allocations_path_check CHECK (((char_length(path) >= 1) AND (char_length(path) <= 512)))
);


--
-- Name: document_operations; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.document_operations (
    namespace text NOT NULL,
    operation_id text NOT NULL,
    request_fingerprint text NOT NULL,
    path text NOT NULL,
    result_revision bigint NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT document_operations_namespace_check CHECK ((namespace ~ '^sh_[0-9a-f]{64}$'::text)),
    CONSTRAINT document_operations_operation_id_check CHECK (((char_length(operation_id) >= 8) AND (char_length(operation_id) <= 128))),
    CONSTRAINT document_operations_request_fingerprint_check CHECK ((request_fingerprint ~ '^[0-9a-f]{64}$'::text)),
    CONSTRAINT document_operations_result_revision_check CHECK ((result_revision >= 1))
);


--
-- Name: document_sync_jobs; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.document_sync_jobs (
    namespace text NOT NULL,
    path text NOT NULL,
    desired_revision bigint NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    attempt_count integer DEFAULT 0 NOT NULL,
    retry_after timestamp with time zone,
    last_error text,
    CONSTRAINT document_sync_jobs_desired_revision_check CHECK ((desired_revision >= 1)),
    CONSTRAINT document_sync_jobs_namespace_check CHECK ((namespace ~ '^sh_[0-9a-f]{64}$'::text)),
    CONSTRAINT document_sync_jobs_status_check CHECK ((status = ANY (ARRAY['pending'::text, 'processing'::text, 'applied'::text, 'failed'::text])))
);


--
-- Name: private_fact_operation_receipts; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.private_fact_operation_receipts (
    namespace text NOT NULL,
    operation_id text NOT NULL,
    fact_id uuid NOT NULL,
    revision integer NOT NULL,
    outcome text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT private_fact_operation_receipts_namespace_check CHECK ((namespace ~ '^pr_[0-9a-f]{64}$'::text)),
    CONSTRAINT private_fact_operation_receipts_operation_id_check CHECK ((operation_id ~ '^[A-Za-z0-9_-]{8,128}$'::text)),
    CONSTRAINT private_fact_operation_receipts_revision_check CHECK ((revision > 0))
);


--
-- Name: private_fact_operations; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.private_fact_operations (
    namespace text NOT NULL,
    operation_id text NOT NULL,
    fingerprint text NOT NULL,
    fact_id uuid NOT NULL,
    revision bigint NOT NULL,
    outcome text NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT private_fact_operations_fingerprint_check CHECK ((fingerprint ~ '^[0-9a-f]{64}$'::text)),
    CONSTRAINT private_fact_operations_namespace_check CHECK ((namespace ~ '^pr_[0-9a-f]{64}$'::text)),
    CONSTRAINT private_fact_operations_operation_id_check CHECK (((char_length(operation_id) >= 8) AND (char_length(operation_id) <= 128))),
    CONSTRAINT private_fact_operations_outcome_check CHECK ((outcome = ANY (ARRAY['created'::text, 'replaced'::text, 'deleted'::text, 'unchanged'::text]))),
    CONSTRAINT private_fact_operations_revision_check CHECK ((revision >= 1))
);


--
-- Name: private_fact_sync_jobs; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.private_fact_sync_jobs (
    namespace text NOT NULL,
    fact_id uuid NOT NULL,
    desired_revision bigint NOT NULL,
    action text NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    attempt_count integer DEFAULT 0 NOT NULL,
    retry_after timestamp with time zone,
    last_error text,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT private_fact_sync_jobs_action_check CHECK ((action = ANY (ARRAY['upsert'::text, 'delete'::text]))),
    CONSTRAINT private_fact_sync_jobs_attempt_count_check CHECK ((attempt_count >= 0)),
    CONSTRAINT private_fact_sync_jobs_desired_revision_check CHECK ((desired_revision >= 1)),
    CONSTRAINT private_fact_sync_jobs_namespace_check CHECK ((namespace ~ '^pr_[0-9a-f]{64}$'::text)),
    CONSTRAINT private_fact_sync_jobs_status_check CHECK ((status = ANY (ARRAY['pending'::text, 'processing'::text, 'applied'::text, 'failed'::text])))
);


--
-- Name: private_facts; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.private_facts (
    namespace text NOT NULL,
    fact_id uuid NOT NULL,
    content text NOT NULL,
    revision bigint NOT NULL,
    deleted boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT private_facts_content_check CHECK (((char_length(content) >= 1) AND (char_length(content) <= 10000) AND (char_length(btrim(content)) > 0))),
    CONSTRAINT private_facts_namespace_check CHECK ((namespace ~ '^pr_[0-9a-f]{64}$'::text)),
    CONSTRAINT private_facts_revision_check CHECK ((revision >= 1))
);


--
-- Name: semantic_notes; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.semantic_notes (
    id uuid NOT NULL,
    namespace text NOT NULL,
    content text NOT NULL,
    content_hash text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT semantic_notes_content_check CHECK (((length(content) >= 1) AND (length(content) <= 10000))),
    CONSTRAINT semantic_notes_content_hash_check CHECK ((content_hash ~ '^[0-9a-f]{64}$'::text)),
    CONSTRAINT semantic_notes_namespace_check CHECK ((namespace ~ '^pr_[0-9a-f]{64}$'::text))
);


--
-- Name: shared_documents; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.shared_documents (
    namespace text NOT NULL,
    path text NOT NULL,
    content text NOT NULL,
    revision bigint NOT NULL,
    created_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    updated_at timestamp with time zone DEFAULT clock_timestamp() NOT NULL,
    CONSTRAINT shared_documents_namespace_check CHECK ((namespace ~ '^sh_[0-9a-f]{64}$'::text)),
    CONSTRAINT shared_documents_path_check CHECK (((char_length(path) >= 1) AND (char_length(path) <= 512))),
    CONSTRAINT shared_documents_revision_check CHECK ((revision >= 1))
);


--
-- Name: shared_write_grants; Type: TABLE; Schema: charlie_mem0_stage; Owner: -
--

CREATE TABLE charlie_mem0_stage.shared_write_grants (
    space_id text NOT NULL,
    bot_id text NOT NULL,
    enabled boolean DEFAULT false NOT NULL,
    grant_source text NOT NULL,
    approved_by_user_id text NOT NULL,
    granted_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT shared_write_grants_bot_id_check CHECK (((length(bot_id) >= 1) AND (length(bot_id) <= 256))),
    CONSTRAINT shared_write_grants_grant_source_check CHECK ((grant_source = 'owner_verified'::text)),
    CONSTRAINT shared_write_grants_space_id_check CHECK (((length(space_id) >= 1) AND (length(space_id) <= 256)))
);


--
-- Name: document_chunk_allocations document_chunk_allocations_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.document_chunk_allocations
    ADD CONSTRAINT document_chunk_allocations_pkey PRIMARY KEY (namespace, path);


--
-- Name: document_operations document_operations_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.document_operations
    ADD CONSTRAINT document_operations_pkey PRIMARY KEY (namespace, operation_id);


--
-- Name: document_sync_jobs document_sync_jobs_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.document_sync_jobs
    ADD CONSTRAINT document_sync_jobs_pkey PRIMARY KEY (namespace, path);


--
-- Name: private_fact_operation_receipts private_fact_operation_receipts_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.private_fact_operation_receipts
    ADD CONSTRAINT private_fact_operation_receipts_pkey PRIMARY KEY (namespace, operation_id);


--
-- Name: private_fact_operations private_fact_operations_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.private_fact_operations
    ADD CONSTRAINT private_fact_operations_pkey PRIMARY KEY (namespace, operation_id);


--
-- Name: private_fact_sync_jobs private_fact_sync_jobs_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.private_fact_sync_jobs
    ADD CONSTRAINT private_fact_sync_jobs_pkey PRIMARY KEY (namespace, fact_id);


--
-- Name: private_facts private_facts_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.private_facts
    ADD CONSTRAINT private_facts_pkey PRIMARY KEY (namespace, fact_id);


--
-- Name: semantic_notes semantic_notes_namespace_content_hash_key; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.semantic_notes
    ADD CONSTRAINT semantic_notes_namespace_content_hash_key UNIQUE (namespace, content_hash);


--
-- Name: semantic_notes semantic_notes_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.semantic_notes
    ADD CONSTRAINT semantic_notes_pkey PRIMARY KEY (id);


--
-- Name: shared_documents shared_documents_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.shared_documents
    ADD CONSTRAINT shared_documents_pkey PRIMARY KEY (namespace, path);


--
-- Name: shared_write_grants shared_write_grants_pkey; Type: CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.shared_write_grants
    ADD CONSTRAINT shared_write_grants_pkey PRIMARY KEY (space_id, bot_id);


--
-- Name: private_facts_active_ns_idx; Type: INDEX; Schema: charlie_mem0_stage; Owner: -
--

CREATE INDEX private_facts_active_ns_idx ON charlie_mem0_stage.private_facts USING btree (namespace) WHERE (NOT deleted);


--
-- Name: semantic_notes_namespace_idx; Type: INDEX; Schema: charlie_mem0_stage; Owner: -
--

CREATE INDEX semantic_notes_namespace_idx ON charlie_mem0_stage.semantic_notes USING btree (namespace, updated_at DESC);


--
-- Name: semantic_notes_search_idx; Type: INDEX; Schema: charlie_mem0_stage; Owner: -
--

CREATE INDEX semantic_notes_search_idx ON charlie_mem0_stage.semantic_notes USING gin (to_tsvector('simple'::regconfig, content));


--
-- Name: private_fact_sync_jobs private_fact_sync_jobs_namespace_fact_id_fkey; Type: FK CONSTRAINT; Schema: charlie_mem0_stage; Owner: -
--

ALTER TABLE ONLY charlie_mem0_stage.private_fact_sync_jobs
    ADD CONSTRAINT private_fact_sync_jobs_namespace_fact_id_fkey FOREIGN KEY (namespace, fact_id) REFERENCES charlie_mem0_stage.private_facts(namespace, fact_id);


--
-- PostgreSQL database dump complete
--

\unrestrict VqyW8ZLV0DDdu2HKapyQ1Bszhi3PubgGvmzhVPhFprLznaMfJOVvKSgYEA6AWFE

