# Charlie Phase 5.3 — Deployment Package Defect Fix Verification Report

Date: 2026-11-20
Scope: isolated Windows worktree `charlie-phase53-computer-control` and Ubuntu worktree `charlie-ubuntu-appclose` only. No production deployment, consent activation, Gateway restart, Git push/merge, pairing or preferred-device change.

## V7 — dynamic Compose configuration correction (owner-authorized, NOT deployed)

Owner authorized correcting the V6 package to support the verified 19-file production Compose configuration, with deployment withheld pending this report. Evidence class: **REAL HOST** for live checks (SSH to `home-server`/`phoenix`); package/integrity checks are file-level.

| # | Step | Result | Evidence |
|---|---|---|---|
| 1 | Identify and verify the 19th Compose file | **PASS** | `/home/phoenix/charlie-workflow-backups/phase5-live-release.8DWx7jCT/release-image.yml` — api/worker image pin to `charlie/phase5-production:1ee593eeb517`, the currently deployed image. Created 2026-11-18 23:31 IST, before container creation 2026-11-18T18:04:38Z. |
| 2 | Compare live config with previous 18-file baseline | **PASS** | Rendered 19-file vs 18-file configs byte-identical (0 changed lines); the pin is a no-op. |
| 3 | No incompatible change from the new file | **PASS** | Baseline render 1150 lines; deploy override normalized diff changed only `image:` lines; rollback override render byte-identical to live. |
| 4 | Replace hardcoded count with exact live config | **PASS** | Both scripts parse the container's `config_files` label, validate every path exists, and assert `COMPOSE_FILE_COUNT > 0` and `COMPOSE_ARG_COUNT == COMPOSE_FILE_COUNT * 2`. No `-eq 18` remains; interface test guards against reintroduction. |
| 5 | Re-run configuration-diff, rollback, syntax, integrity | **PASS** | `bash -n` both scripts 0 errors; interface test passed; corrected `--check` dry runs passed; live dynamic count `19 files / 38 args`; deploy/rollback config diffs passed. |
| 6 | Corrected package SHA-256 and report | **PASS** | V7 package built; SHA-256 and manifest reported to owner. |

Live production remained unchanged throughout: both containers `sha256:5dfac919d812bf7edbff1283dc145cf3b4914b085357f6bb60669b0d4b6542b2`, `healthy`, tag `charlie/phase5-production:1ee593eeb517`, `GIT_SHA=1ee593ee…`. No worktree, image, volume, DB, service or Git state was created or modified on the host.

## Findings

| # | Finding | Result | Change / evidence |
|---|---|---|---|
| 1 | Ubuntu artifact transfer path mismatch | **PASS** | Both `scp-transfer.ps1` and `ubuntu-deploy.sh` now use the fixed paths `/tmp/phase53-appclose.patch` and `/tmp/run-tools-user-computer-close.ts`. The transfer script verifies local hashes, uploads, parses remote `sha256sum` and verifies **both** remote hashes. The deploy script verifies both local hashes before any worktree work. Contract in `contracts/artifact-transfer.json`; enforced by `test-transfer-interface.ps1` (passed). Read-only `ubuntu-deploy.sh --check` passed with both artifacts OK. |
| 2 | windowList response compatibility | **PASS** | `NativeExecutor.dispatch("app_window_list")` now delegates to `app_control.window_list`, emitting `{ok:true, name:"", state:"listed", windows:[...], count:n}`; the Gateway returns that value unchanged. Shared fixture `deployment/contracts/window-list.response.json` (identical in both worktrees). Python contract test exercises NativeExecutor + real Gateway request path; Ubuntu handler test asserts the exact shape is accepted without failure. |
| 3 | Windows service lifecycle safety | **PASS** | `Invoke-NativeChecked` throws on any native exit code; `Assert-GatewayStopped` verifies process/status before file replacement; reconnection requires connected status, same paired device and a **new pid**; failures restore exact backup files and recover Gateway. Tests cover simulated exceptions **and** real nonzero exit codes (7 and 9). Equivalent protections in `windows-rollback.ps1`. |
| 4 | Validate actual staged Windows candidate | **PASS** | Removed all hardcoded dev-worktree imports. Staged validation runs from the stage root with `PYTHONPATH` pinned to it; activation/revocation run from the installed runtime root. `Assert-ModuleOrigin` verifies `charlie.__file__` is under the chosen root and refuses a stale/different package. Deploy `-DryRun` verifies the five staged hashes before any mutation. |
| 5 | windowManage outcomes | **PASS** | `app_control.window_manage` now revalidates pid+create_time, calls `ShowWindow`, polls `window_display_state`, and returns `unconfirmed`/`ok:false` unless the observed Win32 state matches. Ambiguous, stale and wrong-target refusals preserved. Regression tests cover minimize/maximize/restore verification, no-op `ShowWindow`, stale and ambiguous targets. |
| 6 | Strengthen provenance | **PASS** | `GIT_SHA` build arg preserved. `ubuntu-deploy.sh` adds image labels `charlie.deployment.kind=phase53-appclose` and `charlie.patch.sha256=…`, records `provenance.json` with source/base SHA, patch SHA, test SHA, image tag, patched image ID and previous image ID, and verifies labels. `ubuntu-rollback.sh` verifies original `GIT_SHA`, absence of patch labels and exact previous image ID. |
| 7 | Rebuild final deployment package | **PASS** | All manifests and SHA-256 hashes regenerated. Fresh ZIP produced with runbook, verification report, source patch, scripts, contracts and test evidence (see `PACKAGE-MANIFEST.json`). |

## Test results

| Suite | Result |
|---|---|
| Windows focused Python regression (scoped consent, computer control, consent policy, windowList contract, PTT/voice/pipeline, Phase 5.2) | **121 passed** |
| Windows PowerShell deployment lifecycle helper tests (ordering, nonzero native exit codes, stopped verification, module-origin guard, consent backup) | **passed** |
| Ubuntu focused vitest (host-computer-protocol, close/window tools, launch, computer mode) | **82 passed (5 files)** |
| Ubuntu typecheck (`tsc --noEmit -p tsconfig.json`, `@rakazo/adapters`) | **exit 0** |
| PowerShell parse checks (7 scripts) | **0 errors** |
| Bash syntax (`bash -n` on deploy/rollback) | **exit 0** |
| Cross-platform windowList contract (Python fixture + Ubuntu handler mirror) | **passed** |
| Transfer/deployment interface test | **passed** |
| Read-only dry runs (Windows deploy/rollback, Ubuntu deploy/rollback) | **all passed, no mutation** |
| Authorization gate (Windows install without owner authorization) | **blocked before mutation** |

Evidence classification: TEST/MOCK for all functional suites (fake windows, mocked devices, synthetic requests); SANDBOXED RUNTIME for local vitest/tsc and PowerShell/bash checks. No REAL HOST or REAL RUNTIME deployment acceptance was performed.

## Bugs found and fixed during this pass

- `msvcrt.LK_UNLOCK` → `LK_UNLCK` (prior pass; retained).
- `windowList` returned only `{"windows": ...}`, causing `ok:false` in the Ubuntu handler.
- `windowManage` reported success from `ShowWindow` without reading observed state.
- Native `| Out-Null` discarded launcher exit codes; nonzero failures were not detected.
- Hardcoded dev-worktree imports could validate the wrong `charlie` package.

## Remaining blockers

1. Live scoped `appClose` grant absent (owner activation after install).
2. Owner authorization for Ubuntu deployment.
3. Owner authorization for controlled Windows Gateway restart.
4. Physical acceptance (voice close, interference, windowManage, browser/file/multi-step, barge-in).

Stop before production deployment.

## V8 - Owner Mode integration (isolated, NOT deployed)

| # | Behavior | Result | Evidence |
|---|---|---|---|
| 1 | Persistent, revocable Windows `computer_control` authority; owner/device/pairing bound; DPAPI + audit preserved | PASS | `test_phase53_owner_mode_consent.py`: 20 passed, including attestation binding, no repeat prompt, revoke, re-pairing invalidation, force-field refusal, temp-grant coexistence, scope separation. |
| 2 | Windows independently enforces at execution; revocation immediate | PASS | `_computer_control_allows` re-reads policy each decision; gateway attestation test ignores request-supplied identity. |
| 3 | Ubuntu close gate uses device attestation; asks when absent/revoked/wrong device/owner/pairing | PASS | `run-tools-user-computer-owner-mode.test.ts`: 10 scenarios; 49 focused tests passed across 4 files. |
| 4 | Workspace authority uses supported `always_allow` pathway; deny rules win; no global bypass | PASS | `owner-workspace-authority.test.ts`: scope mapping, deny precedence, no privilege outside scope; identity binding via `createRunTrustLoaders`. |
| 5 | Existing non-owner/unauthorized behavior preserved | PASS | Existing close/protocol/launch tests unchanged and passing; non-owner runs load no authority rules. |
| 6 | V7 dynamic Compose fix preserved | PASS | V7 scripts/hashes unchanged; package rebuilt from V7 with only owner-mode additions. |

Typecheck: adapters and db packages 0 errors. Activation/revocation procedures documented; no live consent, service, pairing, DB or Git mutation performed.
