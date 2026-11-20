# Charlie Phase 2–3 — Ubuntu Backend Closure Register

**Opened:** 2026-11-21 IST. **Status: OPEN — no production acceptance evidence yet.**

## Scope (explicit)
Executive intelligence, persistent owner goals, durable run/approval/effect
lineage, real Ubuntu host administration through Gordon, specialist delegation,
dependency-aware coordination and recovery. Includes API, Worker, PostgreSQL,
and the existing Ubuntu Guardian. Excludes Windows, Android, smartwatch,
gateway transport, UI redesign and unrelated upstream features.

## Existing implementation found in current Charlie main
- Durable goal graph and revisions: `packages/db/src/charlie-goals.ts`,
  `packages/db/src/charlie-goal-orchestration.ts`.
- Existing PostgreSQL acceptance-style tests
  `packages/db/src/charlie-goals.postgres.test.ts` cover draft creation,
  owner isolation, two-wave dependency gates, specialist/verifier separation,
  append-only events, failure/pause/cancel, budget caps, process restart,
  unsafe replay and recovered progress. **Presence is not proof of passing.**
- Durable execution recovery tests:
  `packages/adapters/src/run-wakeup.postgres.test.ts`,
  `packages/adapters/src/run-recovery.test.ts`.
- Delegation and return-flow tests:
  `packages/adapters/src/bot-messages.test.ts`,
  `packages/adapters/src/run-tools-messaging.test.ts`.
- `docs/charlie/phase3-generalization-20261111.md` explicitly limits
  direct specialist conversation gating to one origin run and directly
  requested specialists. Goal graph orchestration is a separate subsystem,
  not yet evidence of arbitrary live multiwave delegation.

## Phase 2 completion gate (live Ubuntu backend)
- [ ] Natural-language owner goal persists its objective, constraints,
  actual progress, identities and pending work in PostgreSQL.
- [ ] Owner and Space isolation; quoted content / bot messages cannot
  become owner authorization or broaden Gordon host authority.
- [ ] Owner cancellation/pause/resume and interrupted provider/Worker
  execution retain truthful outcome and recover exactly once.
- [ ] At least two distinct real owner goals, including a multi-step
  example and one deliberately interrupted execution.
- [ ] Redacted run IDs, goal IDs, immutable event sequence, effect IDs,
  timestamps and real host observation evidence are retained.
- [ ] Production-equivalent staging proof, controlled Ubuntu-only
  deployment, clean smoke and rollback artifacts.

## Phase 3 completion gate (live Ubuntu backend)
- [ ] At least three different ordinary-language tasks demonstrate
  correct specialist selection, permitted fan-out/fan-in, one final
  coordinator response and provenance for delegated results.
- [ ] Dependent multiwave tasks wait for genuine verification;
  a specialist message or model success claim cannot unlock work.
- [ ] Restart, lost notification, duplicate retries, recipient
  ambiguity, failed specialist, timeout and cancellation fail closed
  or recover once.
- [ ] No cross-Space leakage; no unexpected command or privilege
  escalation; real root-host effects audited by Gordon.
- [ ] Integration with deployed API/Worker confirmed, with no changes
  to Windows/device linkage.

## Ordered next actions
1. Run existing Phase 2–3 unit regressions in the clean isolated
   `phase234-upstream-compat-20261120` worktree.
2. Run `charlie-goals.postgres.test.ts` and
   `run-wakeup.postgres.test.ts` in a **disposable PostgreSQL 16**;
   confirm RLS and process-restart behavior, no production DB access.
3. Identify remaining backend orchestration gaps from exact source
   and actual test failures; implement on a review branch, not
   current running production.
4. Rehearse equivalent natural-language tasks in a staging
   API/Worker + isolated database first.
5. Inspect deployed image SHA, flags and available rollback; only then
   perform narrowly scoped production user-facing acceptance.
6. Mark phases complete only when all gates have redacted evidence;
   no test-pass-only closure.

## Separate, completed Phase 5 test checkpoint
On 2026-11-21 IST, operator reported temporary PostgreSQL **16.15**
deployment, successful isolated migrations and runtime role
provisioning, and **4/4 real PostgreSQL integration tests** for
`charlie-evidence-consumption.postgres.test.ts`: tenant RLS,
concurrent single-use consumption, rollback on event-write failure,
and forged-signature rejection. `PHASE5_POSTGRES16_INTEGRATION_PASSED`
and `PRODUCTION_UNCHANGED`. Phase 5 remains **unreleased** and
independent factual goal verification is still incomplete.

## Phase 2–3 isolated unit baseline — 2026-11-21 IST

Operator validated isolated worktree
`/home/phoenix/charlie-worktrees/phase234-upstream-compat-20261120`
at commit `45eaa1eaa49882e64ac9d05c7aaf67bfe535f334`.
Initial run gave 117/122 passes, 5 failures solely in
`run-tools-messaging.test.ts`: fixture `state: {}` omitted
real runtime's required `state.reply`, causing
`Cannot set properties of undefined (setting 'delegatedRequestSent')`.
Branch `charlie/phase23-delegation-regressions-20261121`
adds a minimally correct reply fixture and a new test ensuring request
delegations set the flag while status/result/FYI do not.

Rerun: **123/123 passed, eight test files**:
- `packages/db/src/charlie-goals.test.ts`: 12;
- `packages/core/src/goal-graph.test.ts`: 9;
- `packages/adapters/src/run-recovery.test.ts`: 1;
- `packages/adapters/src/run-tools-messaging.test.ts`: 19;
- `packages/adapters/src/run-wakeup.test.ts`: 23;
- `packages/adapters/src/bot-messages.test.ts`: 41;
- `packages/adapters/src/run-notifications.test.ts`: 15;
- `packages/adapters/src/run-lifecycle.test.ts`: 3.

Biome passed for changed file; worktree clean; **production unchanged**.
**Not proof of real DB/process/host/agent acceptance.**

Next gate: existing `packages/db/src/charlie-goals.postgres.test.ts`
and `packages/adapters/src/run-wakeup.postgres.test.ts` using the
repo's `pnpm test:integration --spec=...` harness against a
**disposable PostgreSQL 16.15 container**. The integration harness
creates separate migrated database clones for each suite; it must
receive a literal loopback `CI_POSTGRES_URL`, not production secrets
or production `DATABASE_URL`. Never enable live goal dispatch.

## Phase 2 disposable PostgreSQL 16 integration baseline — 2026-11-21 IST

The operator ran the existing `packages/db/src/charlie-goals.postgres.test.ts`
through the repository integration harness with a disposable PostgreSQL
**16.15** instance and separate provisioned `rakazo_app` runtime
login. All migrations were applied **only to that disposable database**.
**29/29 tests passed** in `13.56s` (29 test cases; 1 file).

Reported cases include owner-evidence gated dependent waves,
global specialist/verifier capacity, cancellation under in-flight
verifier work without erasing uncertainty, separate Node process
restart/resumption, and terminal verifier-failure pause without replay.
`PHASE2_POSTGRES16_INTEGRATION_PASSED`; `PRODUCTION_UNCHANGED`.

**Interpretation:** this is a real PostgreSQL integration baseline for
the reusable goal fabric. It does not alone establish that a real
ordinary-language request is admitted, executed, coordinated and
reported correctly by the deployed API/Worker/Gordon runtime.
Phase 2 remains **OPEN pending live acceptance**. Next isolated gate
is `packages/adapters/src/run-wakeup.postgres.test.ts` for Phase 3.

## Phase 3 disposable PostgreSQL 16 recovery baseline — 2026-11-21 IST

Operator ran `packages/adapters/src/run-wakeup.postgres.test.ts`
through the integration harness with a disposable PostgreSQL 16
instance. Fresh migrations succeeded, runtime login was provisioned,
and **12/12 real database tests passed** (3.59s).
`PHASE3_POSTGRES16_RECOVERY_PASSED`; `PRODUCTION_UNCHANGED`.

The Phase 2/3 unit and database suites are **164/164 passing**:
123 unit + 29 PostgreSQL goal orchestration + 12 PostgreSQL run wakeup.
They are regression baselines, not completed production acceptance.

Additional dedicated direct-specialist PostgreSQL tests were
authored in `packages/adapters/src/bot-messages.postgres.test.ts`
on the separate `charlie/phase23-delegation-regressions-20261121`
branch. These tests must be typechecked, linted and executed in
a disposable PG16 database before any result is claimed.

## Phase 3 disposable PostgreSQL 16 specialist delegation — 2026-11-21 IST

The operator confirmed `packages/adapters/src/bot-messages.postgres.test.ts`
on isolated source `28fc7e787393128302a389a4f7f06559a4c74463`
with fresh migrations and separate runtime-role provisioning in a
disposable PostgreSQL 16 database: **3/3 tests passed**, 2.72s.
Cases: persisted delegation and retry deduplication; cross-Space and
contradictory specialist identity denial; two-specialist fan-out,
durable result return and idempotent replay. No production change.

**Total Phase 2/3 baseline: 167/167** across separate executions:
123 unit + 29 real-DB goal orchestration + 12 real-DB wakeup + 3 real-DB
specialist delegation. This does **not** prove real model-produced
natural-language admission, live API/Worker execution or independent
goal-outcome verification. The next gate is non-mutating production
inventory and safely isolated staging of the API/Worker, followed by
controlled owner-facing acceptance. No rollout yet.

## Phase 2/3 isolated API authorization + Worker lifecycle — 2026-11-21 IST

Operator executed two independent integration harness passes with a
temporary PostgreSQL **16.15** database and separate `rakazo_app`
runtime login, against source `28fc7e787393128302a389a4f7f06559a4c74463`.
- `packages/testkit/src/authorization.test.ts`: **34/34 passed**,
  testing authenticated inert Charlie drafts, owner/Space isolation,
  auth/session, security/admin boundaries and API permissions.
- `packages/testkit/src/executor-lifecycle.test.ts`: **24/24 passed**,
  testing exclusive worker claims, lease fencing, uncertain-effect
  handling without blind replay, atomic terminal commits, durable
  recovery, interrupted sandbox boot, steering and cancellation.
- Better Auth's expected `Invalid JSON` and `Invalid password`
  test rejection messages were logged, but neither suite failed.
- All migrations and runtime-role provisioning occurred only on
  the isolated database; `PRODUCTION_UNCHANGED` reported.

**Cumulative isolated Phase 2/3 suites: 225/225 passed**
(123 unit, 29 goal PostgreSQL, 12 wakeup PostgreSQL,
3 bot-to-bot PostgreSQL, 34 API authorization, 24 Worker lifecycle).

**Not yet accepted:** run an actual API/Worker loop with ordinary-language
delegated tasks; restart/failed-provider tests under the staged executable;
live Ubuntu Guardian/owner identity lineage; independent outcome proof;
controlled release and rollback drills. Distinguish scripted agent
end-to-end runs from a live LLM and real host work.
