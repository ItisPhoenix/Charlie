# Charlie persistent memory gateway (self-hosted)

This is **Charlie's** model-free persistent memory backend. It is **not** the upstream Mem0 Python SDK, and does not run an extra LLM or embedding model. The existing account Main Model decides what to remember and uses returned memory. A dedicated PostgreSQL store persists private notes/facts and authorized shared documents. Access is guarded with scoped HMAC tokens signed inside the Charlie application.

## Source layout

- `gateway.py`, `gateway_crud.py`, `gateway_documents.py`, `gateway_private_facts.py`, `gateway_private_facts_main.py`: private HTTP gateway (port 18744).
- `schema_lexical.sql`: additive semantic-note and operation-receipt migration.
- `schema.production.sql`: full production database schema, **when exported from the validated Charlie deployment**; do not assume `schema_lexical.sql` alone initializes the other tables/procedures.
- `Dockerfile`: builds a stand-alone gateway from public Python dependencies.

## Runtime contract

Charlie API and Worker require `CHARLIE_MEMORY_BACKEND=mem0` and `CHARLIE_MEM0_GATEWAY_URL=http://gateway:18744`. Each mounts the **same root-provisioned private signing key** read-only at `/run/secrets/charlie-mem0-gateway`. The gateway takes `MEM0_GATEWAY_SECRET` (64+ lowercase hexadecimal characters) and `MEM0_STAGE_DB_PASSWORD` from a private environment file. The historical variable name and database role (`mem0stage`) are retained for compatibility with the verified live installation.

The memory database uses the DNS alias `db:5432` on a private Docker network. The gateway is aliased `gateway` on a separate restricted network shared only with API and Worker. It must not publish port 18744 on the host or to the Internet. No credentials, database dumps, or real personal memories belong in source control.

## Updates and recovery

This implementation was validated in a live Charlie deployment with a cross-conversation save/recall and a persistent PostgreSQL record. On the host, the dedicated named volume is `charlie-mem0-prod-pgdata`; do **not** prune it. Keep the root-owned production Compose override in every API/Worker redeployment. The one-shot migration scripts in the historical integration branch relied on disposable staging containers and dated snapshots; they are intentionally not used as a production update procedure.

Before production upgrades, back up the memory database, confirm exact application image compatibility, preserve the current API/Worker images and Compose configuration, and change only the requested services. Reuse current Main Model sign-in; never copy OAuth tokens or secrets to GitHub.
