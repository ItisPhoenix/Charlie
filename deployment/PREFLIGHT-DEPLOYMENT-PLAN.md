# Charlie Phase 5.3 Ã¢â‚¬â€ corrected coordinated deployment runbook

Status: **DEFECTS FIXED AND ISOLATED VERIFICATION PASSED; NOT DEPLOYED.**
All seven independent-review findings are corrected in the isolated worktrees. No production mutation, consent activation, Gateway restart, Git push/merge, pairing, preferred-device or consent change was performed. Deployment remains blocked on owner authorization and physical acceptance.

Date: 2026-11-20
Base: `bb8c7b8689f2da969819367505e16ce1d28eddc2`
Windows worktree: `C:\Users\abhi2\AppData\Local\Temp\opencode\charlie-phase53-computer-control` (branch `charlie/phase5.3-computer-control`)
Ubuntu worktree: `C:\Users\abhi2\AppData\Local\Temp\opencode\charlie-ubuntu-appclose` (branch `charlie/ubuntu-appclose-integration`)

## 1. Readiness table

| Item | Status | Evidence |
|---|---|---|
| Ubuntu API/Worker images, GIT_SHA, health | **PASS** | both `Up (healthy)`, tag `charlie/phase5-production:1ee593eeb517`, image `sha256:5dfac919Ã¢â‚¬Â¦`, `GIT_SHA=1ee593eeÃ¢â‚¬Â¦` on both. |
| Compose handling | **PASS** | exact 19 file paths read from running container label; all exist; no hardcoded count (legacy `-eq 18` miscounted `-f`/path pairs and was obsolete); temp override dry run changed only the two api/worker `image:` lines; normalized diff identical. |
| Ubuntu Git location / patch provenance | **PASS** | production repo `/home/phoenix/Charlie`, remote `origin=https://github.com/ItisPhoenix/Charlie.git`; deployed commit `1ee593eeÃ¢â‚¬Â¦` present locally; nominal base `bb8c7b8Ã¢â‚¬Â¦` is not. Patch applies cleanly to the deployed commit; touched files byte-identical at both commits. |
| Build prerequisites / metadata | **PASS** | Docker 29.9.3, Compose 5.7.0, buildx 0.38.1, Node 24.22.2, Corepack 0.36.0, 83 GB free. Only Dockerfile build arg is `GIT_SHA`; build preserves it and adds separate provenance labels. |
| Windows Gateway/companion/deps | **PASS** | Gateway connected pid 28880, device `cmwnr2muf002i07pivtbk1oej`; companion 26720; one ASR worker; required Python modules installed. |
| Windows five-file scope + backups | **PASS** | exact hashes in Ã‚Â§3; rollback backup in `deployment/rollback-backup-current-live`. |
| Command syntax checks | **PASS** | all PowerShell scripts parse with 0 errors; both bash scripts pass `bash -n`; Compose dry run passed. |
| Authorization UX (Ubuntu) | **PASS** | appClose always asks; voice approval routed back to origin. windowList needs only its own read approval. |
| Independent Windows consent mechanism | **PASS (isolated)** | scoped, device-bound, app-specific, time-bounded, revocable grant; enforced in Gateway; isolated dry run proves grant/deny/revoke. |
| Active Windows grant on live consent | **FAIL (expected)** | live policy remains `apps,files,screen,shell` with no restriction. Correctly absent before installation; activation is a later owner action. |
| Install ordering | **PASS (isolated)** | no grant dependency in installer; native exit codes checked; termination verified before file swap; reconnection verified with new pid; auto-rollback restores files and recovers Gateway. |
| Overall deployment readiness | **FAIL** | blocked only on owner authorization, then activation, then physical acceptance. |

## 2. Authorization finding and owner-controlled activation

- Ubuntu: `run-tools-user-computer.ts:102-103` always asks; voice approval is spoken and routed to the originating channel.
- Windows: `device_gateway.py` injects the locally authenticated paired device id into consent and never trusts a server-supplied id. `consent_policy.decide()` requires a matching active, unexpired, device-bound, app-specific `appClose` grant. Generic `apps` scope cannot authorize it. Forced-close fields are refused at policy and Gateway dispatch.
- Live consent unchanged: standing scopes `apps,files,screen,shell`, no restrictions. No live grant has been created.

### 2A. Exact owner activation command (NOT executed)

Activation is a separate step after successful code installation and Gateway reconnect. The installer never creates a grant. From the **installed Windows runtime**:

```powershell
cd "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)"
.\.venv\Scripts\python.exe -m charlie.consent_policy grant-app-close `
  --device cmwnr2muf002i07pivtbk1oej --app Calculator --minutes 30 `
  --granted-by owner --confirm-explicit-owner-grant
```

Capture the exact generated ID without a placeholder:

```powershell
$grant = (& .\.venv\Scripts\python.exe -m charlie.consent_policy grant-app-close `
  --device cmwnr2muf002i07pivtbk1oej --app Calculator --minutes 30 `
  --granted-by owner --confirm-explicit-owner-grant) | ConvertFrom-Json
$grant.grant_id
```

The 30-minute expiry starts when this command creates the grant, not at deployment preparation. No shell/file/browser/screen or other-app permission is created.

Revocation (owner action):

```powershell
.\.venv\Scripts\python.exe -m charlie.consent_policy revoke-app-close --grant-id $grant.grant_id
```

Or use the packaged `windows-activate-appclose.ps1` / `windows-rollback.ps1 -ActivationRecord`, which activate/revoke only the recorded grant from the installed runtime working directory.

## 3. Source provenance, transfer contract and hashes

### Transfer/deployment contract (fixed paths Ã¢â‚¬â€ both scripts agree)

| Artifact | Remote path | SHA-256 |
|---|---|---|
| patch | `/tmp/phase53-appclose.patch` | `0de2cb5f7037a1055ff34396f69c6df27f7badf1283a73084ed72fbc61fc3f93` |
| test | `/tmp/run-tools-user-computer-close.ts` | `16226491285e525213680278eeefc876e4d98b04528d87c2f9c189e750a2f7ea` |

`scp-transfer.ps1` verifies local hashes, uploads to the exact fixed paths, then parses `sha256sum` output and verifies **both** remote hashes. `ubuntu-deploy.sh` uses the same paths and verifies both hashes before creating any worktree. The contract is recorded in `contracts/artifact-transfer.json` and enforced by `test-transfer-interface.ps1`.

### Artifact hashes

Ubuntu (`charlie-ubuntu-appclose/deployment`):
- `ubuntu-appclose.patch` SHA-256 `0de2cb5f7037a1055ff34396f69c6df27f7badf1283a73084ed72fbc61fc3f93`
- `run-tools-user-computer-close.test.ts` SHA-256 `16226491285e525213680278eeefc876e4d98b04528d87c2f9c189e750a2f7ea`
- `manifest.json` SHA-256 `e00ad34395b2fd9cce7c02de5cb0738afc151cb2ec7818b16fc2149e33fe15af`
- `contracts/artifact-transfer.json` SHA-256 `72bff108f3e9336e7bbf5903b14c2b50442d175f2c0d5fbe08b5287cb302acc9`
- `contracts/window-list.response.json` SHA-256 `dd9d268b7e4e1b0c2e20fe886ceb8c37a95d7583e93e22ba88ab4f1a8ca98d9f`
- `scp-transfer.ps1` SHA-256 `49dfd9e64ef6d131c92faaca380dd750ab19d4b82ba70375376aef6ef695f01b`
- `ubuntu-deploy.sh` SHA-256 `d1c169cfc1ad7090f1c04f084755ea3060e5b6a8937c0687b50add006c702991`
- `ubuntu-rollback.sh` SHA-256 `7c95bbb0d5edb5c4f550f0893e0e49f54f36fc6a0606ff0b7aca02d98096f3b8`
- `test-transfer-interface.ps1` SHA-256 `4f2c3d8e0f0165a2878ccb813eba16ae6f59e8bfa6f924a89573b39c5acb6923`

Windows (`charlie-phase53-computer-control/deployment`):
- `deployment-common.ps1` SHA-256 `183b0282f2dbeb7eb7a18717115bf1026c157474ffe68a0916ee5d8a5b432917`
- `windows-deploy.ps1` SHA-256 `7e25b81d9b4c6630b59d4e887471620589ddf50d212a3dc34cc5a6c6368ea4c0`
- `windows-activate-appclose.ps1` SHA-256 `5af20a413c9486d1f87a8892d18ca738589cb0db1556ec09a9824c5202ac3635`
- `windows-rollback.ps1` SHA-256 `845ba4350772a6eaead7625c243ae3045999d4bfd4fd332835083372320b059c`
- `windows-manifest.json` SHA-256 `83ebc2dce76cf5b03dd97cffafb2b49d26708b5c51204f90d31577aec6f87762`
- `contracts/window-list.response.json` SHA-256 `dd9d268b7e4e1b0c2e20fe886ceb8c37a95d7583e93e22ba88ab4f1a8ca98d9f`
- `tests/test_phase53_deployment_scripts.ps1` SHA-256 `94f50ffc75fdd349183b22c9724eced87d4b2dd30019afc831a8f739987095af`

Five staged Windows files (exact-copy + hash):
- `charlie/desktop/windows.py` `03e63be717cbcb365ec95466799217fb389c6597601fc70437560aabd35de571`
- `charlie/app_control.py` `5645084f713614d74e83e3f945ffc778e0adff255563eedee18df1c78ad327dd`
- `charlie/native_executor.py` `48fde134e4f0ed3c9e63da0a065845046b4560f53500121fe0995387158a5053`
- `charlie/device_gateway.py` `49cf54acda2771831e3fe709ac65064d1b34034947a5948ee748f8336e45f9a0`
- `charlie/consent_policy.py` `9a73401a0e45a84cf4404240ec5bac2e9816ba56032e7882b0cb1503b9d6939f`

All scripts syntax-checked. No Git fetch/push/merge/rebase is needed on Ubuntu: the deployed commit is present locally.

## 4. Backups and rollback readiness

Ubuntu recorded by `ubuntu-deploy.sh` into `/home/phoenix/charlie-upgrade-backups/phase53-appclose-$STAMP`:
- exact live compose file paths (19 at verification time, discovered dynamically Ã¢â‚¬â€ no hardcoded count), rendered config before/after, API/Worker and previous image IDs
- `provenance.json` (source/base SHA, patch SHA, test SHA, image tag, patched image ID, previous image ID)
- generated `api-worker-image.yml`; rollback creates `rollback-image.yml` and verifies exact rendered config equality before recreation.

Windows backups recorded in `charlie-phase53-computer-control\deployment\rollback-backup-current-live`:
- `windows.py` `bc260e89Ã¢â‚¬Â¦`, `app_control.py` `2f6f6a31Ã¢â‚¬Â¦`, `native_executor.py` `e6c421ddÃ¢â‚¬Â¦`, `device_gateway.py` `354e4654Ã¢â‚¬Â¦`, `consent_policy.py` `4450bf31Ã¢â‚¬Â¦`.

`windows-deploy.ps1` checks native exit codes, verifies Gateway termination before the file swap, and verifies reconnection on a new pid; any failure restores the exact backup files and recovers Gateway. Companion is never stopped. Consent metadata is backed up as ciphertext/audit only.

## 5. Exact Ubuntu deployment commands (script-equivalent)

```bash
# After scp-transfer.ps1, remote paths are fixed:
PATCH=/tmp/phase53-appclose.patch
NEWTEST=/tmp/run-tools-user-computer-close.ts
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
SOURCE_SHA=1ee593eeb5170416a2d3b348029d3267844df4de
BACKUP_DIR=/home/phoenix/charlie-upgrade-backups/phase53-appclose-${STAMP}
SOURCE_TREE=/home/phoenix/charlie-worktrees/phase53-appclose-${STAMP}
IMAGE_TAG=charlie/phase5-production:appclose-0de2cb5f

echo "0de2cb5f7037a1055ff34396f69c6df27f7badf1283a73084ed72fbc61fc3f93  $PATCH" | sha256sum -c -
echo "16226491285e525213680278eeefc876e4d98b04528d87c2f9c189e750a2f7ea  $NEWTEST" | sha256sum -c -
git -C /home/phoenix/Charlie cat-file -e "${SOURCE_SHA}^{commit}"
git -C /home/phoenix/Charlie worktree add --detach "$SOURCE_TREE" "$SOURCE_SHA"
git -C "$SOURCE_TREE" apply --check "$PATCH"
git -C "$SOURCE_TREE" apply "$PATCH"
cp "$NEWTEST" "$SOURCE_TREE/packages/adapters/src/run-tools-user-computer-close.test.ts"
# ... compose extraction, rendered-before, tests/typecheck ...
docker build -f infra/compose/Dockerfile --build-arg GIT_SHA="${SOURCE_SHA}" \
  --label "charlie.deployment.kind=phase53-appclose" \
  --label "charlie.patch.sha256=0de2cb5f7037a1055ff34396f69c6df27f7badf1283a73084ed72fbc61fc3f93" \
  -t "$IMAGE_TAG" .
docker image inspect "$IMAGE_TAG" --format '{{.Id}}' > "$BACKUP_DIR/patched-image-id.txt"
# provenance.json records GIT_SHA compatibility plus patch SHA and resulting image ID.
# ... rendered-after diff (images only) ...
# ONLY after explicit owner authorization:
docker compose -p rakazo "${COMPOSE_ARGS[@]}" -f "$BACKUP_DIR/api-worker-image.yml" up -d --no-deps --force-recreate api worker
```

Health / provenance check:

```bash
for c in rakazo-api-1 rakazo-worker-1; do
  test "$(docker inspect "$c" --format '{{.State.Health.Status}}')" = "healthy"
  docker exec "$c" sh -c 'test "$(env | grep ^GIT_SHA=)" = "GIT_SHA=1ee593eeb5170416a2d3b348029d3267844df4de"'
  test "$(docker inspect "$c" --format '{{index .Config.Labels "charlie.deployment.kind"}}')" = "phase53-appclose"
done
```

The applied patch SHA and resulting image ID are recorded separately from `GIT_SHA`, so the patched deployment is distinguishable from the original production source.

## 6. Exact Windows deployment commands

Install code (owner action; no grant created):

```powershell
& "C:\Users\abhi2\AppData\Local\Temp\opencode\charlie-phase53-computer-control\deployment\windows-deploy.ps1" -OwnerAuthorized
```

Native exit codes are checked on stop/start; Gateway termination is verified before file replacement; reconnection is verified on the existing device with a new pid. Any failure restores the five backup files and recovers Gateway.

Activate the grant separately (owner action):

```powershell
& "C:\Users\abhi2\AppData\Local\Temp\opencode\charlie-phase53-computer-control\deployment\windows-activate-appclose.ps1" `
  -Device cmwnr2muf002i07pivtbk1oej -App Calculator -Minutes 30 -ConfirmOwnerGrant
```

Activation and revocation execute from the installed runtime working directory with `PYTHONPATH` pinned to that root; `Assert-ModuleOrigin` refuses a stale or different `charlie` package.

## 7. Exact rollback commands and read-only dry runs

Read-only dry runs (no mutation; safe to execute now):

```powershell
& "...\deployment\windows-deploy.ps1" -DryRun
& "...\deployment\windows-rollback.ps1" -BackupDir $bk -DryRun
```
```bash
bash deployment/ubuntu-deploy.sh --check
bash deployment/ubuntu-rollback.sh --check /path/to/backup-dir
```

Ubuntu rollback (owner action only):
```bash
bash /path/to/ubuntu-rollback.sh /home/phoenix/charlie-upgrade-backups/phase53-appclose-$STAMP
```
Verifies exact rendered config, original `GIT_SHA`, absence of the patch label, and the exact original image ID.

Windows rollback (owner action only):
```powershell
$bk = Get-ChildItem "$env:LOCALAPPDATA\Charlie\backups" -Directory -Filter "phase53-appclose-*" | Sort-Object Name -Descending | Select-Object -First 1 -ExpandProperty FullName
& "...\deployment\windows-rollback.ps1" -BackupDir $bk
```
If a grant was activated, add `-ActivationRecord (Join-Path $activationBk "activation-record.json")` to revoke only the recorded grant.

## 8. Health/device/rollback acceptance checks

- Ubuntu: api and worker healthy; `GIT_SHA` compatibility; patch label and recorded image ID present; compose rendered diff only intended images.
- Windows: Gateway `state=connected`, `device_id=cmwnr2muf002i07pivtbk1oej`, one launcher + one worker; companion unchanged.
- Rollback: exact rendered config; original tag/GIT_SHA and no patch label; Gateway connected with original device; no consent/pairing/preference change.

## 9. Remaining blockers

1. **FAIL Ã¢â‚¬â€ active grant**: mechanism implemented and tested; no live grant exists. Owner must run Ã‚Â§2A after Windows deployment. No silent grant.
2. Owner authorization for Ubuntu deployment.
3. Owner authorization for controlled Windows Gateway restart.
4. Physical acceptance tests (voice close, interference, windowManage, browser/file/multi-step, barge-in) remain unexecuted.

Stop here. All defects are fixed and isolated verification passed; deployment is NOT authorized and NOT performed.

## 10. V7 correction Ã¢â‚¬â€ dynamic Compose configuration (owner-authorized package fix, NOT deployed)

Authorized 2026-11-20: correct the V6 package to support the verified 19-file production Compose configuration. No production service, container, image, volume, database or Git state was changed. Deployment remains blocked pending a fresh owner authorization after this report.

**Finding (REAL HOST):** the live `rakazo-api-1` container label `com.docker.compose.project.config_files` contains **19** paths. The V6 `ubuntu-deploy.sh`/`ubuntu-rollback.sh` asserted `test "${#COMPOSE_ARGS[@]}" -eq 18`. Because each file appends two array elements (`-f` and the path), `18` actually represents 9 files; with 19 files the count is 38 and both scripts would abort under `set -e` before any build/recreate.

**19th file identified:** `/home/phoenix/charlie-workflow-backups/phase5-live-release.8DWx7jCT/release-image.yml` Ã¢â‚¬â€ an api/worker image pin to `charlie/phase5-production:1ee593eeb517` (the currently deployed image). Created 2026-11-18 23:31 IST, before the container's creation (2026-11-18T18:04:38Z), so it has always been part of this container's config.

**Baseline comparison (REAL HOST, read-only):** rendered config from 19 files vs the 18-file subset is byte-identical (0 changed lines); the pin is a no-op.

**Fix:** both scripts now build the exact live Compose argument list and validate `COMPOSE_FILE_COUNT > 0` plus `COMPOSE_ARG_COUNT == COMPOSE_FILE_COUNT * 2`; no fixed count. `test-transfer-interface.ps1` gained a guard against reintroducing a hardcoded count.

**Re-verification (REAL HOST, no mutation):** `bash -n` both scripts (0 errors); interface test passed; corrected `--check` dry runs passed; dynamic count against the live label returned `19 files / 38 args`; deploy rendered-after normalized diff passed; rollback rendered-rollback exact diff passed; both containers remained `sha256:5dfac919Ã¢â‚¬Â¦`, healthy, original tag. Status: **verification passed, not deployed**.

## 11. Owner Mode - persistent owner authority (V8, NOT deployed)

The trusted owner no longer receives repetitive workspace/app or computer-control approval prompts for actions inside granted standing authority.

**Windows (authoritative):** `charlie/consent_policy.py` now holds a dedicated, persistent, revocable `computer_control` authority bound to the verified owner principal, the paired device id and a fingerprint of the current pairing token. `charlie/device_gateway.py` exposes a read-only `computerControlAuthority` method over the authenticated channel; the attestation is derived only from local protected state and never echoes request-supplied identity. Execution re-checks current consent at every decision, so revocation takes effect immediately. Temporary scoped `appClose` grants remain as an optional mode; shell/file/screen/browser/destructive scopes are untouched.

**Ubuntu:** `userComputerGate` no longer asks unconditionally on close. It reads the device attestation over the authenticated channel and allows only when owner, device, pairing time and scope all match the run; otherwise it asks. Persistent workspace authority is stored in the existing confirmation tables under the inert `owner_authority` match kind and converted to ordinary `always_allow` tool rules by `owner-workspace-authority.ts`, but only for an owner-started run whose authenticated user/space matches. Deny rules still win and mandatory prompts are not bypassed.

**Activation (owner-run shell only, never by a model/tool/channel):**
```powershell
.\.venv\Scripts\python.exe -m charlie.consent_policy grant-computer-control --owner <verified-owner-principal-id> --granted-by owner --confirm-explicit-owner-grant
.\.venv\Scripts\python.exe -m charlie.consent_policy computer-control-status
```
```bash
pnpm exec tsx deployment/owner-authority.ts status --user <owner-user-id>
pnpm exec tsx deployment/owner-authority.ts grant --user <id> --space <space-id> --scopes computer_control,agent_delegation --confirm-explicit-owner-grant
```
**Revocation:** `python -m charlie.consent_policy revoke-computer-control` on Windows and `pnpm exec tsx deployment/owner-authority.ts revoke --user <id> --space <space-id> [--scopes ...]` on Ubuntu. Revocation removes only authority rows/rules; pairing, consent, preferences and other rules are unaffected. Neither activation nor revocation was executed.

## Explicit application and capability grants (V11)

The owner can grant persistent, revocable authority for explicitly selected applications and tool capabilities in one workspace. Grants are exact; no wildcards, prefixes, regex or catalog-wide patterns are accepted.

```bash
cd <isolated-deployed-source-tree>
pnpm exec tsx deployment/owner-authority.ts grant \
  --user <authenticated-owner-id> --space <workspace-id> \
  --capabilities computer_control \
  --apps gmail --tools gmail_send --connectors slack \
  --confirm-explicit-owner-grant
pnpm exec tsx deployment/owner-authority.ts status  --user <id> --space <space-id>
pnpm exec tsx deployment/owner-authority.ts revoke --user <id> --space <space-id> --grants tool:gmail_send
```

Resolution and safety: `--apps <id>` is resolved through the same `connectorKindFromToolName` helper the approval gate uses, and is refused unless the resolution exactly equals the granted id (no truncated or unknown-app grants); `--tools` and `--connectors` are exact names. Connector aliases and catalog-loaded actions are matched through the existing wrapperâ†’route alias mechanism only, never through a wildcard. Deny rules, mandatory approvals, purchases, credentials, destructive operations, explicit-identity actions and untrusted/background runs are never granted standing authority and always follow their existing approval path. Grants are written only to the owner's confirmation table for the given user/space and apply to subsequent owner-started runs in that workspace until revoked.