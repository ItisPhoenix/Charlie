# Charlie branch inventory and disposition register — 2026-11-20

**Status:** read-only comparative review; no branch deletion, cherry-picking or production rollout. Baseline `origin/main` `bb8c7b8689f2da969819367505e16ce1d28eddc2`. Source is GitHub compare API and operator's read-only `git rev-list` inventory.

## Summary

- 15 `origin/charlie/*` branches are Git ancestors of `main`. **Merged/contained**, not automatically proof of deployed functionality.
- 18 branches have unique commits not on `main`: 17 old or parallel candidates plus the current integration branch.
- Unique Git commits can be functionally superseded by later commits; **`ahead > 0` does not prove missing features.**
- Do not delete any branch until runtime tests, equivalence checks and an archived commit pointer establish its disposition.

## Candidate inventory

| Candidate branch (`charlie/` prefix omitted) | Ahead/behind `main` | Unique change surface | First disposition |
|---|---:|---|---|
| fix-expo-ci-20261114 | +1 / -229 | Mobile package and lockfile | Review/compare with current mobile CI |
| fix-ghcr-lowercase-20261114 | +1 / -228 | Publish-image workflow | Review, likely replaced by current publishing path |
| fix-private-ghcr-attestation-20261114 | +1 / -225 | GHCR publishing action | Security review against current action |
| fix-private-ghcr-publish-20261114 | +3 / -226 | GHCR publish scripts and smoke | Security review against current action |
| fix/honcho-fast-local-recall-20261110 | +3 / -288 | Honcho provider logic | Compare with active Mem0 first; do not restore obsolete provider |
| independence/reviewed-upstream-updates | +1 / -256 | Repository independence policy | Docs-only: align with current no-bulk-merge policy |
| integrate-mem0-main-20261114 | +17 / -227 | Mem0 gateway and adapter | **Core provider factory and gateway files identical to main**; remaining paths and live privacy/recall tests still required |
| mem0-main-model | +35 / -431 | Mem0 gateway, temporary builder scripts | Legacy prototype: inspect for unique safe fixes, avoid importing deployment utilities blindly |
| phase1/gordon-owner-authorization-v1 | +5 / -259 | Owner origin, run-tool gate, computer tooling | High-security: compare exact lineage/gate invariants |
| phase234-closure-upstream-20261120 | +11 / -0 at inventory | Current adaptation, docs + logging + backup | Staging source; 20 focused tests + Biome passed |
| phase4-integration-20261114 | +1 / -226 | CI/nightly/publish workflow | Compare workflow coverage with current main |
| phase4-reliability-20261114 | +2 / -223 | CI/nightly/publish, run-turn | **Both unique commits patch-equivalent to main** (git cherry: 0 unmatched, 2 equivalent); retain branch for traceability |
| phase4-skill-chat-cards-20261115 | +6 / -183 | Learning, run-turn, events | **Core decision codes and internal audit event already implemented in newer Hermes-native main**; do not cherry-pick obsolete patch; live review and reuse acceptance remain |
| phase5-verification-20261118 | +1 / -15 | Evidence challenge schema and receipt | Distinct work; **future-dated migration name 20261212** needs ordering review |
| phase5-verifier-integrity-20261118 | +115 / -3 | Host observer, source/goal DB, Worker | Preserve isolated staging; Steps 116–118 accepted, not deployed |
| phase52-lan-first | +2 / -2 | Windows Gateway LAN code and tests | Compare with latest main Windows fix |
| phase52-lan-proxy-hotfix | +1 / -1 | Windows Gateway proxy and WS tests | Compare with latest main Windows fix |
| phase52-windows-gateway | +4 / -7 | Windows execution/voice/browser gateway | Compare and run physical Windows acceptance |

## Production from operator report

API and Worker: `charlie/phase5-production:1ee593eeb517` (healthy). Web:
`charlie/unified-phase4-candidate:524a8d5b6`. Supervisor:
`charlie/rakazo-autonomy:charlie-phase4-a94a01751`. Database:
**PostgreSQL 16.15 (Debian)**. Backup path `/var/backups/rakazo`
requires privileged metadata access.

**Do not** use an upstream Compose default that switches PostgreSQL to
18 or changes volume layout. Source and production image tags differ;
a Git merge, even a successful one, is not an operational deployment.

## Exit gates for each candidate

1. Compare unique commits and current main behavior by actual source
   diff and targeted regressions; classify **already equivalent**,
   **needs adaptation**, **blocked**, or **out of scope**.
2. Preserve authored intent and evidence links; adapt only unresolved
   functionality into a single reviewed release candidate.
3. Run TS/Biome/CI and disposable database/RLS and device acceptance as
   applicable, including recovery/authorization under failure.
4. Before touching production, obtain root-readable backup metadata and
   **restore-drill** proof, check free space and DB compatibility, capture
   exact image SHA and Compose overrides. Never expose secrets in logs.
5. Stage production-equivalent API/Worker/Web build with explicit
   rollback, then deploy only after every intended change is accepted.
6. Keep archival branches available. Cleanup is separate maintenance,
   never prerequisite for upgrade.

**Next:** read-only privileged backup and live Compose introspection; followed
by targeted comparison of Phase 4 learning, owner authorization and Mem0.

## Second-pass comparison evidence

The operator ran `git cherry` for six priority branches. Phase 4 reliability
was 0 unmatched / 2 patch-equivalent. Mem0 provider factory
(`packages/adapters/src/memory-provider-factory.ts`) and gateway
(`infra/mem0-gateway/gateway.py`) have **identical Git blob IDs**
between `main` and the Mem0 integration branch. This is source equivalence
for those files, **not full Mem0 completion**.

Subsequent source inspection of `main` confirms
`packages/adapters/src/hermes-native-learning.ts` contains
`hermesLearningDecision` and the bounded decision code list;
`packages/adapters/src/run-turn.ts` emits
`learning.review.decision`; `packages/contracts/src/events.ts`
registers that event type. The older Phase 4 skill-chat-cards implementation
is therefore **functionally superseded for the specific audit code path**,
not generally verified to be complete in production.

The old Gordon branch's `apps/api/src/owner-command.ts` and
`apps/api/src/owner-origin.ts` are absent from `main`, which
uses other host-control mechanisms. This is **NOT** evidence that
authorization is missing. Exact owner-thread lineage, restricted
root execution and replay tests must be compared against the active
deployment before changing any guardian authority gate.

The separate `charlie/phase5-verification-20261118` branch adds
a different evidence receipt implementation and future-named migration
`20261212130000_charlie_evidence_challenges`. Do **not** cherry-pick
it into the older Phase 5 staging branch without schema ordering,
proof origin, immutable lineage and RLS analysis.

Production backup evidence supplied by operator: encrypted artifact
`/mnt/Storage1/rakazo-backups/20261119T220617Z/rakazo-20261119T220617Z.tar.gz.gpg`,
1,620,848,142 bytes, SHA-256 matched stored manifest, and GPG
packet validation passed. **Full decrypt + isolated restore
not yet performed**. Preserve this exact snapshot and the
GPG private decryption key off-server; never echo keys in logs.

## Gordon local security baseline — 2026-11-20 IST

Source: operator's isolated Ubuntu worktree, current HEAD
`09644f19664213145546783ccc71000a1687be24`.
`pnpm --filter @rakazo/db generate` successfully generated Prisma
7.10.1 client. After fixing the test environment (first attempt had
0 tests due to missing generated client), two Vitest suites passed:
`packages/adapters/src/executor-readonly-approval.test.ts`
(270 tests) and `packages/adapters/src/charlie-verifier-tool-policy.test.ts`
(3 tests), **273 passing, 0 failing**.

These are local regression passes, **not** live verification of the
production Guardian service or a proof that the old Gordon owner
authorization branch is semantically unnecessary. Keep Gordon disposition
open until owner-thread grant provenance, anti-replay, recovery and
real-host routing have been compared against current runtime.

## Phase 4 Hermes learning baseline — 2026-11-20 IST

In the isolated `phase234-upstream-compat-20261120` worktree, the
operator confirmed `run-turn.ts` invokes `hermesLearningDecision`
and emits `learning.review.decision` from internal learning runs;
`events.ts` registers that event. After local Prisma generation,
`pnpm exec vitest run packages/adapters/src/post-task-learning.test.ts
packages/adapters/src/hermes-native-learning.test.ts` passed:
**17/17 tests across 2 files**, 0 failures. No production change.

**Limits:** This verifies unit-level learning policies only. It does
not establish durable memory persistence, cross-run skill reuse,
genuine user feedback uptake, or deployment acceptance; Phase 4
remains open for end-to-end testing.

## Phase 5 verification branch risk boundary

`charlie/phase5-verifier-integrity-20261118` contains mocked
Worker evidence-job and read-only observer tests, and a Step 118
signed host archive acceptance harness. The branch explicitly states
that successful signature validation proves *provenance*, not goal
completion; verifier dispatch remains development-only and disabled.

Separately, `charlie/phase5-verification-20261118` adds
`packages/db/src/charlie-evidence-receipt.ts`,
`packages/db/src/charlie-evidence-consumption.ts` and migration
`20261212130000_charlie_evidence_challenges`. Its receipt tests
cover signature forgery, context binding, replay, key identity,
freshness, malformed and unsupported algorithms.

**Do not run either migration against production.** Run isolated
test fixtures first, then reconcile schema + RLS + proof rules in a
new candidate after preserving both source branches. Releasing
dependent goal nodes requires independently verified outcome criteria,
not just valid signed host observations.

## Phase 5 isolated observer regression baseline — 2026-11-21 IST

Operator executed `pnpm exec vitest run` in clean detached staging worktree
`phase5-ubuntu-automation-20261118` at
`a536cf5d284aa60407758c4eee50a1660fee09b4`, against:
- `packages/adapters/src/charlie-host-observer-protocol.test.ts`: **7 passed**
- `apps/worker/src/charlie-host-observer-evidence.test.ts`: **4 passed**
- `apps/worker/src/charlie-host-evidence-job.test.ts`: **11 passed**

**22/22 tests across 3 files**, zero failures. No production change.
This proves neither real signed host outcome criteria nor production
deployment; Step 118 and dependent-task autonomous release remain separate gates.

Next audit gate: isolate `charlie/phase5-verification-20261118`
(`42d530e62f67966799fc8ec5a59eabcbcbabd87c`)
in a new detached worktree, run its receipt provenance unit tests,
but **do not deploy the evidence-challenges migration**.

## Signed receipt + mocked consumption baseline — 2026-11-21 IST

On the isolated receipt worktree at `2ca9780071d7741dafa80f55dd15c185b14ce7ee`,
the operator ran:
- `charlie-evidence-receipt.test.ts`: **8/8** passes;
- `charlie-evidence-consumption.test.ts`: **9/9** passes;
- `pnpm --filter @rakazo/db check`: pass;
- `pnpm exec biome check packages/db/src/charlie-evidence-consumption.test.ts`: pass;
- clean Git worktree and **no production migrations**.

**Limit:** receipt tests exercise actual Ed25519 signatures; the
consumption test injects a **mocked** transaction and does not
establish PostgreSQL locking, RLS, atomicity, concurrent replay or
database migration compatibility.

The installed project's generic integration harness defaults to a
throwaway `postgres:18-alpine` Testcontainers image. Production is
PostgreSQL **16.15**, so the next integration test must explicitly
use a **disposable PostgreSQL 16** database and cannot use the
production `DATABASE_URL`. Validate runtime and migration
credentials separately; never deploy the evidence-challenges
migration to production merely because isolated tests pass.
