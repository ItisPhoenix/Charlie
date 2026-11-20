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
| integrate-mem0-main-20261114 | +17 / -227 | Mem0 gateway and adapter | Verify functional equivalence to active Mem0, preserve private-fact isolation |
| mem0-main-model | +35 / -431 | Mem0 gateway, temporary builder scripts | Legacy prototype: inspect for unique safe fixes, avoid importing deployment utilities blindly |
| phase1/gordon-owner-authorization-v1 | +5 / -259 | Owner origin, run-tool gate, computer tooling | High-security: compare exact lineage/gate invariants |
| phase234-closure-upstream-20261120 | +11 / -0 at inventory | Current adaptation, docs + logging + backup | Staging source; 20 focused tests + Biome passed |
| phase4-integration-20261114 | +1 / -226 | CI/nightly/publish workflow | Compare workflow coverage with current main |
| phase4-reliability-20261114 | +2 / -223 | CI/nightly/publish, run-turn | Review recovery regression and event semantics |
| phase4-skill-chat-cards-20261115 | +6 / -183 | Learning, run-turn, events | Phase 4 skill visibility acceptance; compare schemas |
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
