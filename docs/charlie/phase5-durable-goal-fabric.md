# Charlie Phase 5 — Durable Autonomous Goal Fabric

**Status:** Staging implementation started, not deployed.
**Base:** df9e4c513c7cee8bf19b214cd256752d63f92715 (Phase 4 skill verification in production).
**Objective:** Owner states a goal; Charlie discovers, plans, delegates, acts, verifies, recovers, learns and adapts. No separate runtime or new memory backend.

## End-to-end architecture

    Owner goal and standing authority
                |
       Charlie executive intelligence
                |
       PostgreSQL durable goal graph <---- Mem0 recall
          /          |          \
    ready tasks     waits      problems/replanning
       |                         |
    Existing run/lease/recovery/effect machinery
       |
    Specialists / authorized browser, host, device and coding tools
       |
    Independent verification --> result evidence --> Mem0 and reviewed skills

## Evidence from Charlie's existing source

- docs/run-execution.md and packages/adapters/src/run-wakeup.ts: durable leased runs, process handoff and recovery scans; reuse rather than duplicating.
- packages/adapters/src/job-reconciler.ts: leader-locked reconciliation and existing hooks. Extend with bounded goal reconciliation instead of adding another scheduler.
- packages/adapters/src/bot-messages.ts and background-helpers.ts: one-hop specialist delegation, idempotent send and result return; multi-wave dependencies need a durable parent graph.
- packages/db/prisma/schema.prisma: Task and Run are single-execution records, not a goal DAG. ExternalEffect has idempotency keys and status; preserve them.
- Phase 4 skill verification and Mem0 are already in place. Consume them; don't replace their storage or invent new owner authority.
- docs/charlie/phase3-generalization-20261111.md explicitly notes direct delegation does not provide arbitrary-depth graph orchestration.
- Upstream Rakazo v0.12.0 (2026-11-16) improves delegation, deploy/run recovery, loops and security. Compare and selectively adapt individual fixes, including the recent shell rollback fix; don't merge blindly into Charlie's live Compose stack.
- Open-source inspirations: Temporal/Restate durability, LangGraph explicit dependencies, OpenHands tools, Hermes/OpenClaw/Agent Zero iteration. Import patterns, not their execution runtimes.

## Contract

Persist Goals (owner, Space, objective, standing authority reference, graph generation, status, timestamps, total budgets, cancellation), GoalNodes (logical id, goal id, assigned agent, plan generation, task, dependency keys, verification conditions, run/attempt/effect references, state and evidence), and append-only transition/revision history. All APIs and claims are tenant scoped.

Node states: pending, running, awaiting_verification, verified, failed, uncertain, cancelled. Ready, waiting and blocked are derived states for pending nodes; never assume model text marked completed is verified.

Invariants:
1. Cycles, duplicate identities, missing prerequisites and cross-Space edges fail closed. Initial guardrails: 64 nodes, 256 edges, 16 levels.
2. A node cannot start until its direct prerequisites have *verified* evidence. Tool exit 0 alone is not proof of application-level success.
3. One live run per node+generation, atomic claim/lease fence, stable idempotency keys, bounded retry with backoff and explicit budgets.
4. Any uncertain non-idempotent effect halts dependent work until reconciliation. Never retry just because the model proposes it.
5. Replanning creates a new auditable graph revision and never erases committed external effects.
6. Cancellation stops new dispatch, reconciles in-flight effects and leaves an accurate trail.
7. Authenticated owner/Space boundaries are inherited by delegates. Untrusted web/mail/model text cannot elevate permissions.
8. Mem0 is existing source for long-term owner/context facts. Skills remain procedural and owner-attested for verification; no privileged background learning.

## Implementation work packages

### 5A — Goal graph and storage
- Add a pure, deterministic goal DAG validator/frontier evaluator, bounds and unit tests.
- Add additive PostgreSQL Goal/GoalNode/GoalRevision and events schema with RLS, indexes, CAS updates, immutable history and rollback plan for Postgres 16.
- Add tenant-scoped goal CRUD and inspection APIs; default feature-disabled until integration passes.
- **Acceptance:** persisted plans survive process restart; dependency ordering, bounds, unauthorized access and concurrent claims are proven with PostgreSQL tests.

### 5B — Delegation and coordination
- Extend existing run/job and bot messaging; bind goal node generations to durable child Run IDs and stable delivery keys.
- Atomically schedule ready nodes, bounded parallel fan-out/fan-in, multi-wave dependencies, single consolidated final report.
- Child results/evidence bind to the initiating goal node; no duplicate delivery on retry/restart.
- **Acceptance:** parallel and dependent agent work reconcile to correct nodes, including a restarted worker.

### 5C — Authorized execution
- Route through Gordon, Gary, Annie, Ivy or dynamically discovered specialists and tools, not hardcoded model or bot names.
- Preserve owner-mode authority, effect checks, approval modes, device permissions, trusted origins, and evidence. No unrelated host-service restarts.
- **Acceptance:** different ordinary-language real-world tasks succeed with factual results and no privilege escalation.

### 5D — Recovery and steering
- Atomic graph claim/heartbeat/reconciliation within existing worker, not another scheduler.
- Recover lost publications, expired leases and provider errors. Reconcile uncertain tool outcomes before retry.
- Support owner feedback, pauses, cancellations, bounded retries, graph revision and explicit blocked reasons.
- **Acceptance:** interrupted multi-wave task resumes once, no duplicated externally visible action.

### 5E — Memory, improvement and visibility
- Bounded Mem0 recall feeds planning and revisions; independent evidence goes to learning only after verified outcomes.
- Proactive opportunity discovery: reuse existing routine, monitoring and event triggers, propose goals with source provenance, standing owner authority and clear opt-out; never treat untrusted outside content as a new owner command.
- Capability gaps: discover existing tools/skills first, then acquire or build a bounded, tested capability with rollback rather than hallucinating a missing tool. Permanent specialist creation and temporary subagents are distinct, versioned actions.
- Per-goal and per-node token/time/tool limits, error summaries, progress and event-linked evidence; preserve privacy. Prioritize working backend and device execution; build a polished UI only after live acceptance.
- **Acceptance:** resumes across sessions, learns a correct procedural lesson and does not claim causal improvement without evidence.

### 5F — Live evaluation and release
- Full TS/Biome/test/build + PostgreSQL RLS and real-world integration checks.
- Real scenarios: Ubuntu diagnose/fix/verify; software change with coding specialist; three-specialist multi-wave goal.
- Fault injections: worker restart, dropped enqueue, repeated notification, API restart, provider timeout, uncertain host effect, owner cancel, ambiguous plan, cross-Space attempt.
- Verify at-most-once effects, one honest final response, owned scopes, no unintended service disruption, and Mem0 continuity.
- Snapshot DB/config/images; guarded API/Worker-only deployment with exact rollback.
- **Acceptance:** real evidence demonstrates durable autonomous completion *and* accurate failure handling.

## Execution cadence

Use one isolated feature branch and reviewable commits. One consolidated SSH test block per coherent implementation batch, not dozens of tiny checkpoints. Do not deploy an incomplete architecture.

## Progress (November 17, 2026)

- [x] Existing run leases, effects, recovery, Mem0 and coordination audited; isolated Phase 5 branch created.
- [x] Phase 5A goal DAG: TypeScript, nine tests and Biome passed on Ubuntu.
- [x] PostgreSQL draft ledger migration, owner-scoped RLS, idempotent drafts; 6 real PostgreSQL integration tests passed, plus 24 graph/contract/repository tests and the complete unauthenticated RPC coverage test.
- [x] Runtime role SQL quoting fixed and independently provisioned on a fresh isolated PostgreSQL container; production unchanged.
- [x] Added authenticated draft APIs, gated with `CHARLIE_GOALS_DRAFT_ENABLED`.
- [x] **Phase 5B staged, not yet validated:** activation/review APIs gated separately by `CHARLIE_GOALS_DISPATCH_ENABLED`, goal-plan digest revalidation, locked transactional run dispatch, 2 global active-run slots, existing queue wake/recovery, read-only outcome observation and explicit owner evidence gate. Uses existing leader-elected Worker reconciliation, no new runtime and no auto-verification from model output.
- [x] Added isolated PostgreSQL two-wave dispatch tests (lost notification, idempotence, dependency gating, owner attestation, failed runs, owner loss and tampered drafts), plus authenticated draft API test; not yet executed.
- [x] Phase 5B initial code accepted on Ubuntu: Prisma, six TypeScript checks, 34 unit/regression tests, 11 real PostgreSQL tests, and 2 selected API tests passed; code quality passed; production unchanged.
- [x] **Next hardening staged, not yet tested:** serialize cross-goal global concurrency using a PostgreSQL transaction advisory lock; add owner-only cancellation that remains callable after dispatch is switched off, uses existing Run cancellation and marks in-flight effect outcome uncertain; add separate-client persistence/recovery and multi-goal race tests.
- [x] Concurrency/cancellation/actor-scope hardening validated on isolated PostgreSQL: 16/16 integration tests, 34/34 unit tests, and 2/2 selected authenticated API tests; production unchanged.
- [x] **Staged, not yet validated:** separate Node process exit/restart smoke test of the real goal-reconciliation DB entrypoint, including durable first-wave replay suppression, terminal outcome observation and verified dependency release. This does **not** simulate a full Worker/container with tool effects or queue polling.
- [x] **New verification safeguards staged, not yet validated:** owner review cannot satisfy independent-verification node rules; owner evidence digests are rechecked; failed, cancelled or uncertain goal nodes pause the graph with a recorded blocker rather than leaving it deceptively active.
- [ ] Run staging TypeScript/Biome and the new PostgreSQL process-boundary, independent-mode and blocked-goal integration tests; then add full Worker restart and effect reconciliation test in an isolated environment.
- [x] **Staged, pending Ubuntu verification:** goal terminal-run scans and owner review both reject unsettled external effects; changed effect state after completion pauses goal before downstream work. Added real PostgreSQL regression tests for ambiguous effects and late status regression.
- [ ] Verify the external-effect safety tests and run the *complete* authorization test file in an isolated database. Then run full Worker/queue restart injection with real effect evidence and introduce a trusted independent verifier, not model self-attestation.
- [ ] Implement independent evidence verification, robust goal pause/cancel/revision, specialist fan-in, live resource budget and end-to-end recovery tests before any production dispatch.
- [ ] Phase 5C–5F real host/device and automation acceptance with backups, controlled rollout and demonstrated rollback.

**Safety:** A run reaching `completed` moves its node only to `awaiting_verification`. An explicit, authenticated Space-owner evidence review currently unlocks a dependency; later independent verification must replace manual review for autonomous multi-step goals. No environment flag has been enabled or production services changed by this branch.
