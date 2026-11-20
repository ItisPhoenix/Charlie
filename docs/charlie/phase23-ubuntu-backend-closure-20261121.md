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
