# Step 57 — Evidence-backed learned skill verification (staging)

Source base: `5dba7ebd64349517875c06d2ee2ca460c3491666` (production; unchanged by this branch).

## Meaning of `verified`

A `verified` learned skill has an owner-reviewed, evidence-supported **procedure** at a pinned SHA-256 digest. It does **not** mean proven causal improvement, guaranteed application success, permission elevation or authorization to run host commands. Do not fabricate a numerical quality score.

Verification criteria are gates, not a model's rating:

1. The skill was created by Charlie's unattended learning mechanism with backend-controlled provenance (`sourceRunId`), remains unshared and is not builtin/plugin/owner-authored.
2. Current SKILL.md bytes match the SHA-256 the reviewer inspected.
3. Original source run is a completed real owner-triggered task and has recorded finished computer-command evidence.
4. A **different**, later completed owner-triggered run consulted the exact skill ID and has recorded finished computer-command evidence.
5. The owner independently reviewed whether the skill's important steps match the observed commands and outputs, and checked error handling, uncertainty, read-only boundaries, and system-specific assumptions.
6. Owner submits a substantive evidence summary and explicit confirmations. The backend verifies event existence and consistency; it does **not** infer procedural correctness from exit code 0, task completion, or a model assessment alone.
7. Verification changes **only metadata**, not content or tools. It does not grant additional authority.

Unattended reviewer/curator updates remain limited to `candidate`; `verified` is intentionally frozen from autonomous edits. Explicit owner editing or rollback archives the former SKILL.md plus former verification metadata and changes current status to `needs_reverification`. Archived history can be selected by revision number; restoration never automatically reattests the restored bytes.

## Evidence checked for SystemdTimerAudit

- Skill ID: `cmwjh0wth008a07nao5si4rkp`
- Current content SHA-256 at the audit: `c79e2087271a3fa5da4051f419cf05aefe949d18b28b4e3707bee13b335d89ce`
- Source task: `cmwjgvusi007e07namfwtcve3`
- Reuse task: `cmwjhdhek008e07na9c3jhgrd`
- Source task: seven-day Ubuntu maintenance investigation; initially failed SSH attempt followed by a successful retry. Live service/timer/journal evidence distinguished successful main maintenance from helper failures, and treated randomized delays and accepted nonzero exits cautiously.
- Reuse: distinct 72-hour package maintenance/log rotation request. Decrypted events show `skill_read`, `skill.consulted` for this ID, then four shell calls. Host outputs and final report correlate schedule, service journals, APT logs and logrotate state, with limitations.
- Caveats: shell exit code 0 for a multi-command script does not prove every constituent command succeeded. Truncated evidence exports did not permit independent rechecking of every count. **No controlled baseline proved performance uplift.**

Verdict: sound candidate for owner-attested procedural verification once the staged code has passed tests and live dry-run review.

## Operational safeguards

- New owner-only RPCs: `agentSkills.revisions`, `agentSkills.promote`, `agentSkills.rollback`. They are **not** agent tool capabilities.
- Authorization is based on a **fresh database lookup of the authenticated actor's Space membership role** (`owner`) for every call, with promotion/rollback checks inside the transaction. The retired `isDeploymentOwner` actor field is always false and is deliberately not used. A Space member or missing membership is denied.
- Promotion is compare-and-swap guarded by both `updatedAt` and current content, with expected SHA-256 input.
- Promotion records source and reuse IDs, verification digest, reviewer identity, time and the owner's evidence summary.
- Rollback requires exact current content digest, existing saved revision and unchanged skill identity; old content is archived first and becomes unverified.
- No PostgreSQL migration, Docker change, new Hermes runtime or background service is included.

## Acceptance before rollout

1. TypeScript check and targeted unit tests for core, contracts, adapters and API.
2. Review race behavior, authorization, encrypted event reads, status demotion and rollback; failure must be fail-closed.
3. Staging test with **actual** `SystemdTimerAudit` records and an authenticated owner, confirming successful promotion changes only the intended skill metadata.
4. Verify owner-authored `superpowers` remains protected, background reviewer/curator cannot edit verified content, and unrelated services remain untouched.
5. Back up the exact row and production image/compose before deployment; preserve rollback.

No live verification, DB mutation, deployment or claims of score improvement were performed by this source-only patch.
