# Charlie Phase 5.3 — corrected coordinated deployment runbook

Status: **V3 SAFETY CORRECTIONS APPLIED AND ISOLATED VERIFICATION PASSED; NOT DEPLOYED.**
The seven v2 package findings and the four additional V2 safety findings (application identity, Win32 close evidence, pinned staged compile, durable activation transaction) are corrected. No production mutation, consent activation, Gateway restart, Ubuntu modification, Git push/merge, pairing or consent change was performed. Deployment remains blocked on owner authorization and physical acceptance.

Date: 2026-11-20
Base: `bb8c7b8689f2da969819367505e16ce1d28eddc2`
Windows worktree: `D:\Charlie-Phase53\windows-worktree` (branch `charlie/phase5.3-computer-control`)
Ubuntu worktree: `D:\Charlie-Phase53\ubuntu-worktree` (branch `charlie/ubuntu-appclose-integration`)

## 1. Readiness table

| Item | Status | Evidence |
|---|---|---|
| Ubuntu API/Worker images, GIT_SHA, health | **PASS** | both `Up (healthy)`, tag `charlie/phase5-production:1ee593eeb517`, image `sha256:5dfac919…`, `GIT_SHA=1ee593ee…` on both. |
| Compose handling | **PASS** | exact 18 file paths read from running container label; all exist; temp override dry run changed only the two api/worker `image:` lines; normalized diff identical. |
| Ubuntu Git location / patch provenance | **PASS** | production repo `/home/phoenix/Charlie`, remote `origin=https://github.com/ItisPhoenix/Charlie.git`; deployed commit `1ee593ee…` present locally; nominal base `bb8c7b8…` is not. Patch applies cleanly to the deployed commit; touched files byte-identical at both commits. |
| Build prerequisites / metadata | **PASS** | Docker 29.9.3, Compose 5.7.0, buildx 0.38.1, Node 24.22.2, Corepack 0.36.0, 83 GB free. Only Dockerfile build arg is `GIT_SHA`; build preserves it and adds separate provenance labels. |
| Windows Gateway/companion/deps | **PASS** | Gateway connected pid 28880, device `cmwnr2muf002i07pivtbk1oej`; companion 26720; one ASR worker; required Python modules installed. |
| Windows five-file scope + backups | **PASS** | exact hashes in §3; rollback backup in `deployment/rollback-backup-current-live`. |
| Command syntax checks | **PASS** | all PowerShell scripts parse with 0 errors; both bash scripts pass `bash -n`; Compose dry run passed. |
| Authorization UX (Ubuntu) | **PASS** | appClose always asks; voice approval routed back to origin. windowList needs only its own read approval. |
| Independent Windows consent mechanism | **PASS (isolated)** | scoped, device-bound, app-specific, time-bounded, revocable grant; enforced in Gateway; isolated dry run proves grant/deny/revoke. |
| Active Windows grant on live consent | **FAIL (expected)** | live policy remains `apps,files,screen,shell` with no restriction. Correctly absent before installation; activation is a later owner action. |
| Install ordering | **PASS (isolated)** | no grant dependency in installer; native exit codes checked; termination verified before file swap; reconnection verified with new pid; auto-rollback restores files and recovers Gateway. |
| appClose app identity | **PASS (isolated)** | Calculator grant closes only windows whose live executable is a verified Calculator variant (`calc.exe` / `CalculatorApp.exe`); other apps titled "Calculator" and unknown identities are refused. |
| Close verification | **PASS (isolated)** | success requires Win32 `IsWindow(HWND)=0`; hidden-but-alive handles report blocked, never success. |
| Staged compile | **PASS (isolated)** | five staged files compiled from absolute paths with cwd pinned to the stage root; verified from unrelated directories. |
| Activation recovery | **PASS (isolated)** | durable unique transaction id persisted before grant creation; targeted revoke-by-transaction recovers orphaned grants without touching unrelated grants. |
| Partial stop recovery | **PASS (isolated)** | Gateway state is checked after any stop failure; a terminated-but-nonzero stop restarts Gateway without overwriting runtime files; original error preserved and recovery status reported. |
| Backup selection | **PASS (isolated)** | `-Discover` selects only five-file installation backups, excludes activation backups, verifies all hashes before mutation. |
| Partial install copy failure | **PASS (isolated)** | any copy failure after mutation starts restores all five backup files before Gateway recovery; no mixed runtime remains. |
| Manual rollback resilience | **PASS (isolated)** | stop/restore/restart failures are recovered; success requires all five file hashes + connected Gateway; partial-stop, restart and restoration failures all tested. |
| Staged origin validation | **PASS (isolated)** | origin check spec-loads the five staged modules by exact path (namespace-safe), accepts missing `__init__.py`, refuses missing modules and missing supporting modules. |
| Overall deployment readiness | **FAIL** | blocked only on owner authorization, then activation, then physical acceptance. |

## 2. Authorization finding and owner-controlled activation

- Ubuntu: `run-tools-user-computer.ts:102-103` always asks; voice approval is spoken and routed to the originating channel.
- Windows: `device_gateway.py` injects the locally authenticated paired device id into consent and never trusts a server-supplied id. `consent_policy.decide()` requires a matching active, unexpired, device-bound, app-specific `appClose` grant. Generic `apps` scope cannot authorize it. Forced-close fields are refused at policy and Gateway dispatch.
- Live consent unchanged: standing scopes `apps,files,screen,shell`, no restrictions. No live grant has been created.

### 2A. Owner activation (NOT executed)

Activation is a separate step after successful code installation and Gateway reconnect. The installer never creates a grant.

**Default - persistent Owner Mode (recommended).** Run from the installed runtime with the verified owner principal id:

```powershell
cd "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)"
.\.venv\Scripts\python.exe -m charlie.consent_policy grant-computer-control --owner <verified-owner-principal-id> --granted-by owner --confirm-explicit-owner-grant
.\.venv\Scripts\python.exe -m charlie.consent_policy computer-control-status
```

Or use the packaged `windows-activate-owner-mode.ps1 -Owner <verified-owner-principal-id> -ConfirmOwnerGrant`, which pins the installed consent hash, backs up consent metadata and verifies the attestation. It is non-expiring, bound to owner, paired device and pairing session, revocable, and covers routine app/window control only. Shell/file/screen/browser/destructive scopes are not created.

**Optional - temporary app-specific grant** (only for a deliberate time-limited exception):

```powershell
.\.venv\Scripts\python.exe -m charlie.consent_policy grant-app-close --device cmwnr2muf002i07pivtbk1oej --app <app> --minutes 30 --granted-by owner --confirm-explicit-owner-grant
```

Revocation: `python -m charlie.consent_policy revoke-computer-control` (default Owner Mode) or `revoke-app-close --grant-id <id>` (optional temporary grant). `windows-activate-appclose.ps1` is retained for the optional path only.
## 3. Source provenance, transfer contract and hashes

### Transfer/deployment contract (fixed paths — both scripts agree)

| Artifact | Remote path | SHA-256 |
|---|---|---|
| patch | `/tmp/phase53-appclose.patch` | `44e80ec6f4f013b2aa71ca3449791bd0bac2587c45ddea74486e6a22b6658ba1` |
| test | `/tmp/run-tools-user-computer-close.ts` | `16226491285e525213680278eeefc876e4d98b04528d87c2f9c189e750a2f7ea` |

`scp-transfer.ps1` verifies local hashes, uploads to the exact fixed paths, then parses `sha256sum` output and verifies **both** remote hashes. `ubuntu-deploy.sh` uses the same paths and verifies both hashes before creating any worktree. The contract is recorded in `contracts/artifact-transfer.json` and enforced by `test-transfer-interface.ps1`.

### Artifact hashes

Ubuntu (`charlie-ubuntu-appclose/deployment`):
- `ubuntu-appclose.patch` SHA-256 `44e80ec6f4f013b2aa71ca3449791bd0bac2587c45ddea74486e6a22b6658ba1`
- `run-tools-user-computer-close.test.ts` SHA-256 `16226491285e525213680278eeefc876e4d98b04528d87c2f9c189e750a2f7ea`
- `manifest.json` SHA-256 `e00ad34395b2fd9cce7c02de5cb0738afc151cb2ec7818b16fc2149e33fe15af`
- `contracts/artifact-transfer.json` SHA-256 `72bff108f3e9336e7bbf5903b14c2b50442d175f2c0d5fbe08b5287cb302acc9`
- `contracts/window-list.response.json` SHA-256 `dd9d268b7e4e1b0c2e20fe886ceb8c37a95d7583e93e22ba88ab4f1a8ca98d9f`
- `scp-transfer.ps1` SHA-256 `49dfd9e64ef6d131c92faaca380dd750ab19d4b82ba70375376aef6ef695f01b`
- `ubuntu-deploy.sh` SHA-256 `d1c169cfc1ad7090f1c04f084755ea3060e5b6a8937c0687b50add006c702991`
- `ubuntu-rollback.sh` SHA-256 `7c95bbb0d5edb5c4f550f0893e0e49f54f36fc6a0606ff0b7aca02d98096f3b8`
- `test-transfer-interface.ps1` SHA-256 `4f2c3d8e0f0165a2878ccb813eba16ae6f59e8bfa6f924a89573b39c5acb6923`

Windows (`D:\Charlie-Phase53\windows-worktree`):
- `deployment-common.ps1` SHA-256 `82bb9a4c088639b9029fcb565a30f761f77d46ac4ef51351667978ba5ad2156d`
- `windows-deploy.ps1` SHA-256 `b28e6546c100a9dc20a1c4d6ce1eb8b97750dfe6fe76ae6d60e04575ce6420f9`
- `windows-activate-owner-mode.ps1` SHA-256 `d1dd03279dd6955288ed07f7748a184729d3cc1b4d2a8a767ef819079cfae4bb`
- `windows-rollback.ps1` SHA-256 `a8004cf9f3dce3b2f0c75942d1f54f6b4baf24cf19661e6f0928d3355e9af177`
- `windows-manifest.json` SHA-256 `07bfb770a2b5592232d51407aa5751cca76b647f70ae89db668d6da414ff6242`
- `contracts/window-list.response.json` SHA-256 `dd9d268b7e4e1b0c2e20fe886ceb8c37a95d7583e93e22ba88ab4f1a8ca98d9f`
- `tests/test_phase53_deployment_scripts.ps1` SHA-256 `db5144b436c820d4a1827a855fc27e5f37e2c14f813b7467244d6a3caba2cb1f`
- `deployment/staged-origin-check.py` SHA-256 `481c536e78db87d7c7c6b456841f348c2a6789a3ab1cb064c4b750efd59859e1`
- `deployment/staged-consent-smoke.py` SHA-256 `6b06f1fa074ec62014ad7f77e74109dacfc577c3b23b3939042572c1bed0e5b9`

Five staged Windows files (exact-copy + hash):
- `charlie/desktop/windows.py` `f7472baf99fd95cb2faff14dda3d8be8c3f43bc5712b7b418834058530d2070d`
- `charlie/app_control.py` `5451a6b563f5c4029d6f9a930c76f5ff8a9abd3e91f4de0fa9d98ebb0da7f604`
- `charlie/native_executor.py` `7a4c1cf31b2e0ba4e74451dc14ecfa0ab475c5c771e096b8a3097cefc63901b5`
- `charlie/device_gateway.py` `6932b095c05d69a6cd5437c4fffe2f1f46be575afb87fd9a875dd98e4afb79d8`
- `charlie/consent_policy.py` `0ddf5d0311bf6400fea2453fe7ae122e35ba751effdce62dd20889c9ea0f4a55`

All scripts syntax-checked. No Git fetch/push/merge/rebase is needed on Ubuntu: the deployed commit is present locally.

## 4. Backups and rollback readiness

Ubuntu recorded by `ubuntu-deploy.sh` into `/home/phoenix/charlie-upgrade-backups/phase53-appclose-$STAMP`:
- exact 18 compose file paths, rendered config before/after, API/Worker and previous image IDs
- `provenance.json` (source/base SHA, patch SHA, test SHA, image tag, patched image ID, previous image ID)
- generated `api-worker-image.yml`; rollback creates `rollback-image.yml` and verifies exact rendered config equality before recreation.

Windows backups recorded in `D:\Charlie-Phase53\windows-worktree\rollback-dryrun-backup (validation fixture; live backups are discovered with -Discover)`:
- `windows.py` `bc260e89…`, `app_control.py` `2f6f6a31…`, `native_executor.py` `e6c421dd…`, `device_gateway.py` `354e4654…`, `consent_policy.py` `4450bf31…`.

`windows-deploy.ps1` checks native exit codes, verifies Gateway termination before the file swap, verifies reconnection on a new pid, and spec-loads the five staged modules by exact path with an isolated-LOCALAPPDATA consent smoke test (supporting modules from the installed runtime). Any failure restores the exact backup files and recovers Gateway. Companion is never stopped. Consent metadata is backed up as ciphertext/audit only.

## 5. Exact Ubuntu deployment commands (script-equivalent)

```bash
# After scp-transfer.ps1, remote paths are fixed:
PATCH=/tmp/phase53-appclose.patch
NEWTEST=/tmp/run-tools-user-computer-close.ts
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
SOURCE_SHA=1ee593eeb5170416a2d3b348029d3267844df4de
BACKUP_DIR=/home/phoenix/charlie-upgrade-backups/phase53-appclose-${STAMP}
SOURCE_TREE=/home/phoenix/charlie-worktrees/phase53-appclose-${STAMP}
IMAGE_TAG=charlie/phase5-production:appclose-44e80ec6

echo "44e80ec6f4f013b2aa71ca3449791bd0bac2587c45ddea74486e6a22b6658ba1  $PATCH" | sha256sum -c -
echo "16226491285e525213680278eeefc876e4d98b04528d87c2f9c189e750a2f7ea  $NEWTEST" | sha256sum -c -
git -C /home/phoenix/Charlie cat-file -e "${SOURCE_SHA}^{commit}"
git -C /home/phoenix/Charlie worktree add --detach "$SOURCE_TREE" "$SOURCE_SHA"
git -C "$SOURCE_TREE" apply --check "$PATCH"
git -C "$SOURCE_TREE" apply "$PATCH"
cp "$NEWTEST" "$SOURCE_TREE/packages/adapters/src/run-tools-user-computer-close.test.ts"
# ... compose extraction, rendered-before, tests/typecheck ...
docker build -f infra/compose/Dockerfile --build-arg GIT_SHA="${SOURCE_SHA}" \
  --label "charlie.deployment.kind=phase53-appclose" \
  --label "charlie.patch.sha256=44e80ec6f4f013b2aa71ca3449791bd0bac2587c45ddea74486e6a22b6658ba1" \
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
& "D:\Charlie-Phase53\windows-worktree\windows-deploy.ps1" -OwnerAuthorized
```

Native exit codes are checked on stop/start; the five staged files are compiled from absolute paths with the working directory pinned to the stage root (safe from unrelated directories); Gateway termination is verified before file replacement; reconnection is verified on the existing device with a new pid. Any failure — including an interrupted copy after some files changed — restores all five backup files and recovers Gateway; recovery status is reported via `-RecoveryStatus`.

Activate the grant separately (owner action):

```powershell
& "D:\Charlie-Phase53\windows-worktree\windows-activate-owner-mode.ps1" `
  -Owner <verified-owner-principal-id> -ConfirmOwnerGrant
```

Activation and revocation execute from the installed runtime working directory with `PYTHONPATH` pinned to that root; `Assert-ModuleOrigin` refuses a stale or different `charlie` package. Activation writes a durable unique transaction id under `%LOCALAPPDATA%\Charlie\pending-activations` **before** the grant reaches persistent storage and passes it to the grant command. If activation fails before the grant id reaches PowerShell, failure recovery revokes by that transaction id; a later run also recovers orphaned transactions at startup. Only grants carrying that exact transaction id are revoked — standing scopes, unrelated grants and unrelated files are never touched. Record the `activation_txn` from `activation-record.json` for the acceptance ledger.

## 7. Exact rollback commands and read-only dry runs

Read-only dry runs (no mutation; safe to execute now):

```powershell
& "...\deployment\windows-deploy.ps1" -DryRun
& "D:\Charlie-Phase53\windows-worktree\windows-rollback.ps1" -Discover -DryRun
```
Before any installation, `-Discover -DryRun` is expected to report "No valid five-file installation backup found" — there is no installation backup to roll back to yet. After installation it verifies the discovered backup and exits without mutation. An explicit `-BackupDir <path> -DryRun` can be run at any time against a supplied five-file backup.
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
& "D:\Charlie-Phase53\windows-worktree\windows-rollback.ps1" -Discover [-OwnerModeActivationRecord <record.json>]
```
`-Discover` selects only `phase53-appclose-<stamp>` installation backups, excludes `phase53-appclose-activation-<stamp>` backups, skips backups with an invalid five-file manifest, and verifies every backup hash before any mutation. An explicit `-BackupDir <installation-backup>` is also accepted but is refused if it is an activation backup or has an invalid manifest.

If a grant was activated, revoke only its recorded grant as a separate step (from the matching activation backup):
```powershell
$activationBk = Get-ChildItem "$env:LOCALAPPDATA\Charlie\backups" -Directory -Filter "phase53-appclose-activation-*" | Sort-Object Name -Descending | Select-Object -First 1 -ExpandProperty FullName
$grantId = (Get-Content (Join-Path $activationBk "activation-record.json") -Raw | ConvertFrom-Json).grant_id
& "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)\.venv\Scripts\python.exe" -m charlie.consent_policy revoke-app-close --grant-id $grantId
```
Do not pass an activation backup as `-BackupDir` to the runtime rollback. If persistent Owner Mode was activated after installation, pass its `-OwnerModeActivationRecord` so the exact authority id is revoked before the previous runtime is restored; unrelated consent is preserved.

## 8. Health/device/rollback acceptance checks

- Ubuntu: api and worker healthy; `GIT_SHA` compatibility; patch label and recorded image ID present; compose rendered diff only intended images.
- Windows: Gateway `state=connected`, `device_id=cmwnr2muf002i07pivtbk1oej`, one launcher + one worker; companion unchanged. Physical close acceptance must show a Calculator executable was the target and `IsWindow=0` after close; a hidden-but-alive window must be reported blocked.
- Rollback: exact rendered config; original tag/GIT_SHA and no patch label; Gateway connected with original device; no consent/pairing/preference change.

## 9. Remaining blockers

1. **FAIL — active grant**: mechanism implemented and tested; no live grant exists. Owner must run §2A after Windows deployment. No silent grant.
2. Owner authorization for Ubuntu deployment.
3. Owner authorization for controlled Windows Gateway restart.
4. Physical acceptance tests (voice close, interference, windowManage, browser/file/multi-step, barge-in) remain unexecuted.

Stop here. All defects are fixed and isolated verification passed; deployment is NOT authorized and NOT performed.

## Owner Mode activation (V8, NOT executed)

Persistent computer-control authority is a separate, explicit owner action after installation:
```powershell
cd "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)"
.\.venv\Scripts\python.exe -m charlie.consent_policy grant-computer-control --owner <verified-owner-principal-id> --granted-by owner --confirm-explicit-owner-grant
.\.venv\Scripts\python.exe -m charlie.consent_policy computer-control-status
```
Revoke only this authority with `python -m charlie.consent_policy revoke-computer-control`. The gateway re-reads policy on every decision, so revocation takes effect immediately. No grant was activated during packaging.

## V13 - transaction-bound Owner Mode activation recovery

- `grant_computer_control()` accepts `--activation-txn` and stores that id atomically inside the DPAPI-protected `computer_control` record (same `mutate_policy` write as the authority itself). `revoke_computer_control()` accepts `--activation-txn` and matches it exactly; it never matches a different transaction or any app-close grant.
- `windows-activate-owner-mode.ps1` writes the durable txn to the pending file before granting and passes the same txn into the grant. Any failure revokes by txn (and by authority id when available). A crash after grant persistence but before the result is read is therefore recoverable from the txn alone.
- `Clear-OrphanedOwnerModeActivation` in `deployment-common.ps1` now revokes by txn first, then by authority id for older records, and removes only its own pending file. `windows-rollback.ps1` passes `-OwnerModeActivationRecord.txn` into the same exact revocation before runtime restore.
- Unrelated consent is never touched: revocation is scoped to the single `computer_control` slot and an exact txn/id match. Standing scopes, temporary app-close grants, preferences, pairing and other devices are unaffected.
- Verification: Windows pytest 86 passed (5 new txn/crash/CLI tests); PowerShell lifecycle and txn recovery tests passed; staged-consent smoke passed; install/rollback dry runs PASS. Ubuntu V12 patch, tests and deploy scripts are unchanged.

## V24/V25 - Signed global revocation directives (Option B)

The earlier WSS-only decision has been superseded by explicit owner authorization.
WSS transport authentication remains mandatory, but it is no longer the sole
trust boundary: every Ubuntu-to-Windows revocation directive must now carry a
valid Ed25519 signature over the complete identity-bound event.

- WSS transport authentication: TLS certificate and hostname validation on the
  paired endpoint, the paired-device bearer token (hash lookup, constant-time
  comparison, revocation and session checks), and deviceId + connectionId + userId
  route binding on every request. A 401/403 or a TLS mismatch stops the connection
  with no fallback processing.
- Mandatory directive signature: the API signs the event (id/eventId, authorityId,
  activationTxn, user, space, device, pairing, scopes, origin, nonce, issuedAt and
  expiresAt) and sends the base64url envelope. Windows requires the `envelope`
  field, verifies it with `verify_directive()`, and compares the outer eventId,
  authorityId and deviceId against the verified signed event.
- Private/public key separation: the signing private key exists only on Ubuntu;
  the verification public key exists only on Windows. No private key material is
  placed in Git, Docker images, the Worker environment, logs, the database or any
  release manifest.

### Protected key storage and provisioning

- Ubuntu: the API-only key file is mounted read-only into the API container at
  `/run/secrets/charlie-revocation-signing.key`. `CHARLIE_REVOCATION_SIGNING_KEY_PATH`
  on the host selects the 0600 regular file to mount; the default `/dev/null`
  keeps local stacks valid and makes the loader fail closed. The loader rejects
  symlinks, group/world-accessible files and non-Ed25519 keys.

#### Exact Ubuntu key installation and verification

The API image runs as `node`, UID 1000. The host key file must therefore be
owned by UID 1000 and be mode 0600 (do not relax the mode or grant group/world
read access to compensate):

```bash
sudo install -o 1000 -g 1000 -m 0600 <generated-private-key.pem> /etc/charlie/revocation-signing.key
```

Set `CHARLIE_REVOCATION_SIGNING_KEY_PATH=/etc/charlie/revocation-signing.key`
in the environment used to render Compose. The only mount is the API service's
read-only bind mount; the Worker never receives the path or the file:

```yaml
- ${CHARLIE_REVOCATION_SIGNING_KEY_PATH:-/dev/null}:/run/secrets/charlie-revocation-signing.key:ro
```

Verify that the running API can actually read the mounted key without printing
its contents:

```bash
docker exec <api-container> test -r /run/secrets/charlie-revocation-signing.key
docker exec <api-container> node -e 'const fs=require("node:fs");const {createPrivateKey}=require("node:crypto");const k=createPrivateKey(fs.readFileSync("/run/secrets/charlie-revocation-signing.key","utf8"));if(k.asymmetricKeyType!=="ed25519")process.exit(1);console.log("REVOCATION_KEY_READABLE=Ed25519")'
```

A failed check must leave the outbox drain disabled; never fall back to an
unsigned directive.
- Windows: the Ubuntu public key is pinned in DPAPI-protected local trust state at
  `%LOCALAPPDATA%\Charlie\ubuntu-revocation-public-key.json`. It is established only
  by the narrow owner-authorized local operation `rt.enroll_ubuntu_public_key(...)`
  run on the Windows host. It is never taken from a revocation message, so there
  is no trust-on-first-use. Provisioning this pin is a separate owner action and
  a prerequisite before signed directives can be accepted.

Exact owner-run local provisioning command (PowerShell on the Windows host,
after copying the Ubuntu public DER key to a local file):

Step 1 — display the proposed key's SHA-256 fingerprint (no state is written):

```powershell
python -c "from charlie import revocation_tombstone as rt; print(rt.describe_ubuntu_public_key(open('ubuntu-revocation-public.der.b64','r',encoding='utf-8').read().strip()))"
```

Step 2 — after the owner has compared the printed fingerprint out of band,
install the DPAPI-protected pin using that exact fingerprint as confirmation:

```powershell
python -c "from charlie import revocation_tombstone as rt; k=open('ubuntu-revocation-public.der.b64','r',encoding='utf-8').read().strip(); print(rt.enroll_ubuntu_public_key(k, confirm_owner=True, confirm_fingerprint='<printed-sha256>'))"
```

`confirm_owner=True` is not sufficient on its own; the confirmation must repeat
the displayed fingerprint. An existing pin that cannot be decrypted, parsed or
validated is never overwritten and requires an explicit owner-authorized
recovery procedure. Rotation additionally requires the verified previous
fingerprint and explicit replacement confirmation:

```powershell
python -c "from charlie import revocation_tombstone as rt; k=open('new-public.der.b64','r',encoding='utf-8').read().strip(); print(rt.describe_ubuntu_public_key(k)); print(rt.enroll_ubuntu_public_key(k, confirm_owner=True, confirm_fingerprint='<new-sha256>', replace=True, replace_confirm=True, expected_previous_fingerprint='<previous-sha256>'))"
```

There is no remote gateway request or bot tool for this operation.

### Key rotation

Rotate by generating a new Ed25519 pair on Ubuntu, installing the new private key
file (0600) and re-pointing `CHARLIE_REVOCATION_SIGNING_KEY_PATH`, then re-running
`rt.enroll_ubuntu_public_key(...)` with the new public key on Windows. Directives
signed with the previous key are rejected after the pin is replaced, so sequence
the change during a maintenance window and rely on outbox retries.

### Fail-closed and honest status

A missing/invalid Ubuntu signing key disables the outbox drain: no unsigned
directive is sent and no event is acknowledged. A missing/invalid Windows pin,
a missing envelope, a tampered signature, an identity mismatch, a replayed nonce
or an expired/future directive are all rejected before the tombstone is written.
A disconnected or unauthenticated socket prevents a bound acknowledgement, so the
event stays pending and GLOBAL_REVOKED is never claimed from one side. Both
enforcement states and both acknowledgements are required before GLOBAL_REVOKED.

### Device-to-Ubuntu signing is unchanged

Windows-originated revocation reports are still signed with the locally enrolled
device key and verified on Ubuntu with the enrolled device public key. Owner
activation proofs, owner session proofs and computer-control attestations keep
their existing Ed25519 verification. No owner mode, consent or pairing behavior
is changed by this directive-signature requirement.
