# Charlie compatibility audit — Rakazo v0.10.0 to v0.13.0

**Prepared 2026-11-20. Status: partial implementation, not deployed or accepted.**
**Protected base:** Charlie `main` `bb8c7b8689f2da969819367505e16ce1d28eddc2`.
**Candidate branch:** `charlie/phase234-closure-upstream-20261120`.
**Latest release at audit:** `elie222/rakazo` v0.13.0, commit `5f66c8174b11beea7d30124de9a3edd8f9e9668d`.
**v0.10.0 baseline:** `174792604318c4ece47dc5a8f79723fe56c25115`.
**Release boundaries:** v0.11.0 `ef5c3dd97f83f9b92d1dffcb6cb22cc09f5e2d76`,
v0.12.0 `8b3dcd596dedc63021d98373107ab06665b0ad41`,
v0.13.0 `5f66c8174b11beea7d30124de9a3edd8f9e9668d`.
**Post-release upstream `main`:** audit snapshot at least `6dc1a58ccae4874ce2b5ea091c4431d35f28003f`; recapture before any future import.

Source: https://github.com/elie222/rakazo/blob/main/CHANGELOG.md
Source: https://github.com/elie222/rakazo/releases/tag/v0.13.0

## Compatibility policy

1. This is **NOT** a repository sync, rebasing strategy or `git merge upstream/main`.
   Git reports no common ancestor between Charlie `main` and upstream: a bulk
   merge is invalid. The >6,000 changed-file diff includes large original-fork
   divergence and is NOT a trustworthy measure of missing feature count.
2. Adapt individual security and reliability fixes to the existing Charlie code,
   preserving direct Ubuntu Gordon authority, executive delegation, owner/Space
   scoping, source and audit lineage, Mem0, Phase 5 staging, and Windows endpoints.
3. Avoid transferring upstream binaries, packaged releases, database volumes,
   Compose defaults, provider keys, registry paths or default feature flags.
4. Before production: compare exact deployed API/Worker/Web image SHA, DB
   major/version and migrations, mounted secrets, backup scripts and compose
   overrides; test restore with a disposable copy; perform controlled
   zero-unrelated-service rollout with explicit rollback.
5. Upstream documentation describes an optional Postgres 16 -> 18 volume
   migration for source-production Compose. Charlie's live database version is
   **not yet verified**; never change `POSTGRES_IMAGE` or run upstream
   `upgrade-postgres.sh` merely to apply a code fix.
6. A line item is complete only after compatible implementation, unit/security
   tests, build, disposable DB where appropriate, real-owner acceptance and
   verified production rollout. Importing code or an upstream release tag
   does not satisfy any phase's completion gate.

## Full release-scope triage

Legend: **Adapt** = needed, not proven imported; **Review** = applicability
unknown; **Defer** = optional for current owner goals; **Candidate** = staged
Charlie patch, not tested or deployed; **Existing** = verified equivalent
current Charlie behavior (do not assume without evidence).

| Release | Change area | Charlie decision | Required acceptance |
|---|---|---|---|
| 0.10 baseline | MCP error-stream bounds, IP parser ReDoS, computer process recovery, model stream timeouts | Review | Regression/fuzz, bounded memory, real timeout |
| 0.10 baseline | Windows/Mac direct computer access and device permissions | Review | Owner-scoped Windows gateway integration, identity and permissions |
| 0.10 baseline | conversation token budgets, voice fixes, deadlock prevention | Review | Real context/voice/delegation recovery |
| 0.11 | vulnerable HTTP/mail/XML/Markdown dependencies | Adapt | lockfile diff, provenance, test and scanner |
| 0.11 | development database cleanup injection guard | Adapt | safe generated-name deletion only, invalid input denial |
| 0.11 | deploy drain + worker/monitor CPU improvement | Adapt | in-flight task survives API/Worker restart |
| 0.11 | Docker home-file permissions recovery | Adapt | simulated restart and preserved files |
| 0.11 | Teams integration, public HTTPS routine watches | Defer | only after authenticated requirements and opt-in |
| 0.11 | Apple Silicon VM desktop path | Defer | not needed for Ubuntu+Windows runtime |
| 0.12 | outside-content approval for memory writes, email initiation and cloud agent tools | Adapt | prompt-injection tests and owner/Space permission checks |
| 0.12 | secure vault, connector credentials, native clipboard, authorization on unknown supervisor paths | Adapt | denied malicious input and no secret leakage |
| 0.12 | private memory endpoint operator consent | Adapt | local/remote public/private endpoint classification, explicit opt-in |
| 0.12 | malformed/model error redaction and bounded parsing | Adapt | adversarial inputs and no secret disclosure |
| 0.12 | HTTPS-only error monitoring | **Candidate** | logging TS and Vitest; plaintext HTTP (including localhost) denied |
| 0.12 | run interruption recovery, model retry/tool loops and delegation | Adapt | live owner mission, worker restart, truthful single result |
| 0.12 | timezone/backup/restore/storage and RLS changes | Adapt | full disposable DB, restarts, restore drill, scope enforcement |
| 0.12 | conversation memory and shared-scope model | Review | evaluate vs Charlie Mem0; avoid replacing memory architecture |
| 0.12 | memory skill catalogs, imports, model settings, extra speech/model providers | Review | isolated importer/provenance/owner-consent and compatibility |
| 0.12 | account/org billing, hosted credits, desktop/mac releases | Defer | not core to owner-goal closure |
| 0.13 | approval review of outside data, website exfiltration, 30-minute unattended expiry | Adapt | time-bound review; host Owner Mode unchanged except intended scope |
| 0.13 | protected skill creation, routine triggers and messaging approval | Adapt | no silent authority from outside text |
| 0.13 | credential garbage collection, screenshot job secrets isolation | Adapt | credential lifecycle and least-privilege test |
| 0.13 | safer source backups, restore and volume retention | **Candidate** | atomic staged source snapshots, failure-preserved prior backups |
| 0.13 | meeting bots, Google calendar, guest Spaces | Defer | new product surface; no default enabling |
| 0.13 | richer MCP questions/drafts, routines, bot handoffs, model picker, multiple device notifications | Review | fit actual clients; source/owner integration |
| 0.13 | upload formats, stopped-computer files, UI/voice/accessibility fixes | Review | compatibility and device-specific tests |
| 0.13 | optional stable updates, history retention, browser proxy/PAC | Defer | explicit operator opt-in only |
| post-0.13 | evolving upstream commits | Review | stable exact SHA first, no moving `main` during patch |

## First adapted candidate batch

### 1. Prevent plaintext Sentry reporting

`packages/logging/src/sentry.ts` now accepts only HTTPS DSN URLs; tests
reject public HTTP and localhost/loopback HTTP collectors. This closes a
specific exposure without changing Charlie's logger, pseudonymization or
other sinks. Requires focused TS, Vitest and security confirmation.

### 2. Preserve successful source-checkout backups

`scripts/backup.sh` now stages database dump and homes archive privately,
validates both before publishing, requires explicit database-only intent
when `data/` is missing, and **refuses to overwrite an existing snapshot**.
This stronger Charlie-specific non-replacement rule avoids deleting the
last known-good backup even when a same-stamp retry fails. Unit harness
`scripts/backup.test.mjs` simulates pg_dump failure, archive failure,
missing data, symlink denial, empty dumps and conflicting stamps.

**Neither candidate is deployed.** Production backups use
`infra/compose/backup-prod.sh`, not `scripts/backup.sh`. Its own hardening,
actual configured Compose stack and encrypted-offsite restore drill
remain separate, high-priority work.

## Phase closure tracking

See `docs/charlie/phase234-closure-upstream-20261120.md`.
Every old branch must be inventoried by commit, ancestry, unique diff,
tests and production presence. Classify as integrated, superseded, blocked,
or actionable, then land changes into the same release-candidate integration
branch **only** after verifying no conflicts. Do not delete archival branches
or make arbitrary completion claims.

## Next test gate

Create a fresh worktree of
`charlie/phase234-closure-upstream-20261120`, run:

- `bash -n scripts/backup.sh`
- `node --test scripts/backup.test.mjs` using fake Docker in temp directories
- `pnpm --filter @rakazo/logging check`
- `pnpm exec vitest run packages/logging/src/sentry.test.ts`
- `pnpm exec biome check packages/logging/src/sentry.ts packages/logging/src/sentry.test.ts scripts/backup.test.mjs`

Do NOT touch production, run a live backup, or install unattended
upstream updates in this step.
