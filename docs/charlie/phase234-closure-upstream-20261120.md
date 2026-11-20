# Charlie — Phase 2/3/4 closure and Rakazo upstream integration

**Audit opened:** 2026-11-20. **Status:** NOT complete. This is a planning and evidence register, not an acceptance declaration.
**Charlie repository:** `ItisPhoenix/Charlie`. **Isolated branch:** `charlie/phase234-closure-upstream-20261120`, based on Charlie `main` at `bb8c7b8689f2da969819367505e16ce1d28eddc2`.
**Upstream:** `elie222/rakazo` is READ-ONLY; do not push to it, nor copy its deployment defaults into Charlie.
**Upstream reference observed:** stable release `v0.13.0` (2026-11-19 changelog); upstream `main` at `5c5b543aabde24035c373e1ba361440a94dc5045` (2026-11-20 16:18:21 UTC). Reconfirm immediately before selecting patches.

## Non-negotiable boundaries

- Current production deployment is authoritative for **what is live**, not the GitHub branch or model assumptions. Record exact deployed image digests, source SHA, database migration version, feature flags, owned secrets boundaries and known-good rollback. Do not publish or restart anything during audit.
- Preserve Gordon and audited owner-mode host controls, dynamic specialists/existing agent coordination, Mem0 memory boundaries, Windows/mobile integrations and existing independent verification protections.
- **No blanket upstream merge, hard reset, rebase of running worktrees or production `compose pull/up`.** Import selected commits with review, tests and a documented rollback. Never push to Rakazo upstream.
- Keep the existing Phase 5 verifier-integrity worktree and branch unchanged. Phase 2–4 closure must not inadvertently ship unreleased Phase 5 features or change unrelated Ubuntu services.
- Maintain authenticated owner/Space lineage, stored evidence, replay-safe effects, explicit trust labels, non-fabricated results and deny-by-default treatment of untrusted content.
- Production changes only after backup, successful disposable tests, migration/RLS checks, controlled rollout and live smoke + rollback acceptance.

## Phase 2 — persistent owner missions / context

Closure requires real owner-facing behavior, not only unit tests:

- [ ] Owner expresses a goal in natural language; Charlie records goal, scope, constraints, progress and pending work without repeated prompts.
- [ ] Work survives Worker restart and an interrupted/failed provider call; one resumed execution and no duplicate irreversible effects.
- [ ] Correct owner and Space isolation during continuation; no external message/agent/tool response becomes a new owner authorization.
- [ ] Clear truthful progress, block/timeout/cancel and final outcome, including independent verification where required.
- [ ] Demonstrate at least two different live goal types, including one multi-step goal and one deliberately interrupted run.
- [ ] Capture run IDs, events, timestamps, effect IDs and before/after statuses as redacted acceptance evidence.

## Phase 3 — delegation / multi-agent execution and recovery

Reference: `docs/charlie/phase3-generalization-20261111.md` currently limits the direct-delegation gate to one origin Run and direct specialists.

- [ ] Ordinary-language tasks select appropriate existing specialists dynamically, no hardcoded bot names.
- [ ] At least three distinct real tasks demonstrate useful outputs and a single correct consolidated final response.
- [ ] Fan-out/fan-in with dependencies and delegated result provenance (where promised by the phase), including failure and multiple waves; avoid silently treating one-hop delegation as arbitrary-depth goal graphs.
- [ ] Worker restart, lost notification, timeout, failed specialist, ambiguous recipient, unauthorized cross-Space recipient and duplicate retry cases all fail safely or recover exactly once.
- [ ] Stop/cancel, approval boundaries, effects, budgets and unverified-result reporting behave correctly.
- [ ] Run and record live acceptance across the production API/Worker/agent routing without disrupting other services.

## Phase 4 — durable memory, autonomous learning and evolution

References: `docs/charlie/phase4-learning-integration.md`, `docs/charlie/hermes-native-learning.md`, `docs/charlie/step57-skill-quality.md`. Those documents explicitly leave real acceptance/skill quality promotion incomplete.

- [ ] Multi-session, multi-agent and multiple Space memory tests: stable long-term recall, corrections, scoping, stale-fact handling and owner opt-out.
- [ ] Real owner task creates an eligible private post-task review; it does not recursively create reviews or gain shell/external mutation authority.
- [ ] Reviewed procedural skill is created/updated only with evidence, bounded provenance, revision history and owner-controllable rollback.
- [ ] A DIFFERENT later real task automatically consults the exact skill; its actual effects/outcome are checked. Do not claim causal improvement without a controlled comparison.
- [ ] Owner-reviewed skill verification freezes verified content from unattended mutation; skill promotion and rollback have digest/CAS, strict owner authority and audit trail.
- [ ] Idle curator obeys owner-inactivity/budget and scope, never edits protected/owner-authored skills.
- [ ] Restart while review/curation is pending yields once-only recovery; cross-Space reads/writes and unexpected host effects denied.
- [ ] Prove behavior on actual deployed API/Worker with redacted screenshots/logs and clean rollback.

## Upstream Rakazo v0.13 review gate

- [ ] Fetch public upstream into an **audit-only ref** and compute the exact common ancestor and per-path divergence with Charlie's current main, Phase 5 branch and production source. No assumptions from commit-count alone.
- [ ] Prioritize security/compatibility patches: approvals after outside content, sensitive MCP/credential handling, auth/session and memory scope, model and worker recovery, source-backup safety. Exclude product-only features by default.
- [ ] Check changed DB migrations, schema, Prisma client, packages, lockfile, Compose/env flags and feature behavior. Create a per-patch applicability decision (import/adapt/defer/reject) with evidence.
- [ ] Specifically preserve Charlie Owner Mode while keeping independent scope, audit and effect controls. Do not silently enable Rakazo routines or hosted/billing defaults.
- [ ] Build and test selected patches in a separate Charlie branch; verify a clean API/Worker packaging build and permission/RLS behavior, then controlled rollout.
- [ ] Record exact upstream SHA(s), Charlie commit(s) and verification artifacts. No phase accepted without its tests and real owner-facing evidence.

## Required first action

Run a read-only Ubuntu source/production/upstream inventory. Confirm this branch and the Phase 5 branch are separate, inspect the exact deployed image versions, fetch upstream without merging and quantify file-scope changes. Do not copy upstream code before this report is reviewed.

## Closure definition

A phase is COMPLETE only when all required acceptance cases are demonstrated on the intended real runtime, artifacts and rollback are retained, owner/Space boundaries remain intact and unresolved gaps are either fixed or explicitly changed in the owner-approved scope. A green build/test suite by itself is not full closure.
