# Isolated tests for deployment helpers. No live runtime, Gateway or consent is touched.
$ErrorActionPreference = "Stop"
. "D:\Charlie-Phase53\windows-worktree\deployment-common.ps1"

$py = "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)\.venv\Scripts\python.exe"
$root = Join-Path $env:TEMP "phase53-deploy-tests-$([guid]::NewGuid().ToString('N'))"
$stage = Join-Path $root "stage"; $backup = Join-Path $root "backup"; $runtime = Join-Path $root "runtime"
foreach ($d in @($stage,$backup,$runtime)) { New-Item -ItemType Directory -Force $d | Out-Null }
$file = "charlie\demo.py"
foreach ($d in @($stage,$backup,$runtime)) { New-Item -ItemType Directory -Force (Join-Path $d "charlie") | Out-Null }
Set-Content (Join-Path $stage $file) "new" -NoNewline
Set-Content (Join-Path $backup $file) "old" -NoNewline
Set-Content (Join-Path $runtime $file) "old" -NoNewline
$expected = @{ $file = (Get-FileHashLower (Join-Path $stage $file)) }
$backupExpected = @{ $file = (Get-FileHashLower (Join-Path $backup $file)) }

$events = [System.Collections.Generic.List[string]]::new()
$stop = { param() $events.Add("stop") | Out-Null }
$start = { param() $events.Add("start") | Out-Null }
$verifyOk = { param() $events.Add("verify") | Out-Null }
$verifyStoppedOk = { param() $events.Add("verify-stopped") | Out-Null }
Invoke-ControlledInstall -Expected $expected -Stage $stage -Runtime $runtime -Backup $backup `
  -StopGateway $stop -StartGateway $start -VerifyGateway $verifyOk `
  -VerifyStopped $verifyStoppedOk -BackupExpected $backupExpected
if ((Get-Content (Join-Path $runtime $file) -Raw) -ne "new") { throw "install failed" }
if (($events -join ",") -ne "stop,verify-stopped,start,verify") { throw "unexpected event order: $($events -join ',')" }

# Gateway start failure triggers file rollback and recovery; verify-stopped runs on both paths.
$events.Clear()
Set-Content (Join-Path $runtime $file) "old" -NoNewline
$verifyFail = { param() throw "simulated gateway restart failure" }
$failed = $false
try {
  Invoke-ControlledInstall -Expected $expected -Stage $stage -Runtime $runtime -Backup $backup `
    -StopGateway $stop -StartGateway $start -VerifyGateway $verifyFail `
    -VerifyStopped $verifyStoppedOk -BackupExpected $backupExpected
} catch { $failed = $true }
if (-not $failed) { throw "expected failure was not raised" }
if ((Get-Content (Join-Path $runtime $file) -Raw) -ne "old") { throw "rollback failed" }
$expectedOrder = "stop,verify-stopped,start,verify-stopped,start"
if (($events -join ",") -ne $expectedOrder) { throw "unexpected rollback order: $($events -join ',')" }

# Real nonzero native exit codes must be detected (PowerShell exceptions are not enough).
$nonzero = $false
try { Invoke-NativeChecked -FilePath $py -Arguments @("-c","raise SystemExit(7)") -What "nonzero probe" } catch { $nonzero = ($_.Exception.Message -match "exit code 7") }
if (-not $nonzero) { throw "nonzero native exit code was not detected" }
$zero = Invoke-NativeChecked -FilePath $py -Arguments @("-c","pass") -What "zero probe"
if ($zero -ne 0) { throw "zero exit code should return 0" }

# A real nonzero start scriptblock must trigger the same rollback path.
$events.Clear()
Set-Content (Join-Path $runtime $file) "old" -NoNewline
$failedStart = { param() Invoke-NativeChecked -FilePath $py -Arguments @("-c","raise SystemExit(9)") -What "gateway start" | Out-Null }
$failed = $false
try {
  Invoke-ControlledInstall -Expected $expected -Stage $stage -Runtime $runtime -Backup $backup `
    -StopGateway $stop -StartGateway $failedStart -VerifyGateway $verifyOk `
    -VerifyStopped $verifyStoppedOk -BackupExpected $backupExpected
} catch { $failed = $true }
if (-not $failed) { throw "nonzero start should fail the install" }
if ((Get-Content (Join-Path $runtime $file) -Raw) -ne "old") { throw "rollback after nonzero start failed" }

# Partial stop: Gateway terminates but the stop command returns nonzero. Recovery
# must be based on observed process state, must restart Gateway, must not copy
# files, must preserve the original error and must report recovery status.
$events.Clear()
$gw = @{ state = "connected" }
$partialStop = { param() $events.Add("stop-partial") | Out-Null; $gw.state = "stopped"; throw "partial stop exit 5" }
$stoppedState = { param() if ($gw.state -ne "stopped") { throw "gateway not stopped" } }
$restartGateway = { param() $events.Add("start") | Out-Null; $gw.state = "connected" }
$verifyGatewayState = { param() if ($gw.state -ne "connected") { throw "gateway not connected" } }
$status = $null
$originalError = $null
try {
  Invoke-ControlledInstall -Expected $expected -Stage $stage -Runtime $runtime -Backup $backup `
    -StopGateway $partialStop -StartGateway $restartGateway -VerifyGateway $verifyGatewayState `
    -VerifyStopped $stoppedState -BackupExpected $backupExpected -RecoveryStatus ([ref]$status)
} catch { $originalError = $_.Exception.Message }
if ($originalError -notmatch "partial stop exit 5") { throw "original partial-stop error was not preserved: $originalError" }
if (-not $status) { throw "recovery status was not reported" }
if (-not $status.succeeded) { throw "partial stop did not recover Gateway" }
if ($status.gateway_down_at_failure -ne $true) { throw "partial stop state was not detected from process evidence" }
if ($status.files_replaced -ne $false -or $status.action -ne "gateway_restarted") { throw "unexpected recovery action: $($status.action)" }
if ((Get-Content (Join-Path $runtime $file) -Raw) -ne "old") { throw "files changed during partial-stop recovery" }
if (($events -join ",") -ne "stop-partial,start") { throw "unexpected partial-stop event order: $($events -join ',')" }

# Assert-GatewayStopped checks the status file (process scan stubbed to isolate the test).
function Get-GatewayProcesses { @() }
$oldLocal = $env:LOCALAPPDATA
try {
  $testLocal = Join-Path $root "localappdata"
  New-Item -ItemType Directory -Force (Join-Path $testLocal "Charlie") | Out-Null
  $env:LOCALAPPDATA = $testLocal
  $status = Join-Path $testLocal "Charlie\device-gateway.status.json"
  '{"state":"connected","pid":1,"device_id":"dev"}' | Set-Content $status -NoNewline
  $caught = $false
  try { Assert-GatewayStopped } catch { $caught = $true }
  if (-not $caught) { throw "connected status should fail stopped verification" }
  '{"state":"stopped","pid":1,"device_id":"dev"}' | Set-Content $status -NoNewline
  Assert-GatewayStopped
} finally {
  $env:LOCALAPPDATA = $oldLocal
}

# Namespace-package origin acceptance: the staging tree has no __init__.py files,
# so package-level __file__ is None; origin validation must still pass against the
# exact staged paths.
$realRuntime = "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)"
$smokeStage = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot "windows-install"))
$hasInit = Get-ChildItem -Recurse (Join-Path $smokeStage "charlie") -Name | Where-Object { $_ -eq "__init__.py" }
if ($hasInit.Count -ne 0) { throw "stage tree unexpectedly has __init__.py" }
$originOut = Assert-ModuleOrigin -Python $py -ModuleRoot $smokeStage -SupportPaths @($realRuntime)
if (-not $originOut.Contains("MODULE charlie.consent_policy ") -or -not $originOut.Contains("ORIGIN_OK")) {
  throw "namespace-package origin not accepted:`n$originOut"
}
if (-not ($originOut -match ([regex]::Escape($smokeStage) + "\\charlie\\consent_policy\.py"))) {
  throw "consent_policy origin does not point at the staged file:`n$originOut"
}

# Missing staged module refused: consent_policy.py removed from a stage copy.
$badStage = Join-Path $root "stage-missing"
Copy-Item $smokeStage $badStage -Recurse -Force
Remove-Item (Join-Path $badStage "charlie\consent_policy.py") -Force
$missingCaught = $false
try { Assert-ModuleOrigin -Python $py -ModuleRoot $badStage -SupportPaths @($realRuntime) } catch { $missingCaught = ($_.Exception.Message -match "ORIGIN_BAD|MISSING") }
if (-not $missingCaught) { throw "missing staged module was not refused" }

# Missing supporting module refused: device_gateway needs charlie.capabilities/tools
# from the runtime; without the runtime path the spec load must fail.
$dlgCaught = $false
try { Assert-ModuleOrigin -Python $py -ModuleRoot $smokeStage -Modules @("charlie.device_gateway") -SupportPaths @() } catch { $dlgCaught = $true }
if (-not $dlgCaught) { throw "missing supporting module was not refused" }
# With the runtime as supporting path it must be accepted.
Assert-ModuleOrigin -Python $py -ModuleRoot $smokeStage -Modules @("charlie.device_gateway") -SupportPaths @($realRuntime) | Out-Null

# Full staged consent smoke via the actual Windows venv and isolated LOCALAPPDATA.
$smokeScript = Join-Path $smokeStage "staged-consent-smoke.py"
Copy-Item (Join-Path $PSScriptRoot "staged-consent-smoke.py") $smokeScript -Force
$smokeLocal = Join-Path $root "smoke-localappdata"
New-Item -ItemType Directory -Force (Join-Path $smokeLocal "Charlie") | Out-Null
$prevLocal = $env:LOCALAPPDATA
try {
  $env:LOCALAPPDATA = $smokeLocal
  # Run through Invoke-PythonRoot (the deploy path) and capture its stdout.
  $smokeOut = (Invoke-PythonInRoot -Python $py -ModuleRoot $smokeStage -SupportPaths @($realRuntime) `
    -Arguments @("staged-consent-smoke.py", $smokeStage, $realRuntime) -What "Staged consent smoke" 2>&1) | Out-String
} finally { $env:LOCALAPPDATA = $prevLocal }
foreach ($token in @("STAGED_ORIGIN_OK","STAGED_CONSENT_SMOKE_OK","allowed_after True","allowed_after_revoke False","allowed_standing_launch True","denied_standing_appclose False")) {
  if (-not $smokeOut.Contains($token)) { throw "smoke output missing '$token'`n$smokeOut" }
}

# Staged compile must use absolute paths from an explicitly pinned working directory.
$compileRoot = Join-Path $root "compile-root"
New-Item -ItemType Directory -Force (Join-Path $compileRoot "charlie") | Out-Null
Set-Content (Join-Path $compileRoot "charlie\ok.py") "x=1" -NoNewline
Push-Location $env:TEMP
try { Invoke-StagedCompile -Python $py -ModuleRoot $compileRoot -Files @("charlie\ok.py") } finally { Pop-Location }
$argFile = Join-Path $root "compile-args.txt"
$fakeCompilePy = Join-Path $root "record-compile-python.cmd"
"@echo %* > `"$argFile`"`n@echo %CD% >> `"$argFile`"" | Set-Content $fakeCompilePy -Encoding ASCII
Push-Location $env:TEMP
try { Invoke-StagedCompile -Python $fakeCompilePy -ModuleRoot $compileRoot -Files @("charlie\ok.py") } finally { Pop-Location }
$argLines = @(Get-Content $argFile)
$absPath = [System.IO.Path]::GetFullPath((Join-Path $compileRoot "charlie\ok.py"))
if (-not ($argLines[0] -match [regex]::Escape($absPath))) { throw "compile did not use absolute staged path: $($argLines[0])" }
if ($argLines[1].Trim() -ne $compileRoot) { throw "compile cwd not pinned to staging root: $($argLines[1])" }
$deployText = Get-Content "D:\Charlie-Phase53\windows-worktree\windows-deploy.ps1" -Raw
if (-not $deployText.Contains("Invoke-StagedCompile")) { throw "windows-deploy.ps1 does not use the pinned staged compile helper" }

# Orphaned activation recovery is targeted by transaction and removes only its own record.
$pending = Join-Path $root "pending"
New-Item -ItemType Directory -Force $pending | Out-Null
$txn = "txnlost1234567890"
$record = [pscustomobject]@{ txn=$txn; device="dev"; app="Calculator" }
$record | ConvertTo-Json -Compress | Set-Content (Join-Path $pending "$txn.json") -NoNewline
"keep" | Set-Content (Join-Path $pending "unrelated.txt") -NoNewline
$revokeLog = Join-Path $root "revoke-args.txt"
$fakeRevokePy = Join-Path $root "record-revoke-python.cmd"
"@echo %* > `"$revokeLog`"" | Set-Content $fakeRevokePy -Encoding ASCII
$recovered = Clear-OrphanedActivation -Python $fakeRevokePy -ModuleRoot $compileRoot -PendingDir $pending
if ($recovered -ne 1) { throw "expected exactly one recovered transaction" }
if (-not ((Get-Content $revokeLog -Raw) -match [regex]::Escape($txn))) { throw "recovery did not target the recorded transaction" }
if (Test-Path (Join-Path $pending "$txn.json")) { throw "recovered transaction file not removed" }
if (-not (Test-Path (Join-Path $pending "unrelated.txt"))) { throw "recovery touched an unrelated file" }
if ($recovered -eq 0 -and (Get-ChildItem $pending -Filter "*.json").Count -ne 0) { throw "pending transaction left behind" }
$activationText = Get-Content "D:\Charlie-Phase53\windows-worktree\windows-activate-appclose.ps1" -Raw
foreach ($needle in @("activation-txn","Clear-OrphanedActivation","NewGuid","pending-activations")) {
  if (-not $activationText.Contains($needle)) { throw "activation script missing durable transaction marker: $needle" }
}

# Backup discovery must ignore activation backups and require a valid five-file manifest.
$backupsRoot = Join-Path $root "backups"
New-Item -ItemType Directory -Force $backupsRoot | Out-Null
$installPaths = @("charlie\desktop\windows.py","charlie\app_control.py","charlie\native_executor.py","charlie\device_gateway.py","charlie\consent_policy.py")
$validInstall = Join-Path $backupsRoot "phase53-appclose-20260101T000000Z"
$activationBk = Join-Path $backupsRoot "phase53-appclose-activation-20260102T000000Z"
$invalidInstall = Join-Path $backupsRoot "phase53-appclose-20260103T000000Z"
foreach ($bk in @($validInstall, $activationBk, $invalidInstall)) {
  foreach ($rel in $installPaths) {
    $p = Join-Path $bk $rel
    New-Item -ItemType Directory -Force (Split-Path $p) | Out-Null
    "content-$rel" | Set-Content $p -NoNewline
  }
  $bkRows = @()
  foreach ($rel in $installPaths) { $bkRows += [pscustomobject]@{ path=$rel; sha256=(Get-FileHashLower (Join-Path $bk $rel)) } }
  $bkRows | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $bk "manifest.json") -Encoding UTF8
}
# Newest installation backup is invalid (missing file); it must be skipped.
Remove-Item (Join-Path $invalidInstall "charlie\consent_policy.py") -Force
$discovered = Get-InstallationBackup -BackupsRoot $backupsRoot
if ($discovered -ne $validInstall) { throw "discovery chose the wrong backup: $discovered" }
$activationRefused = $false
try { Assert-InstallationBackup -BackupDir $activationBk } catch { $activationRefused = ($_.Exception.Message -match "Activation backup") }
if (-not $activationRefused) { throw "activation backup was not refused as a runtime rollback source" }
$rollbackScript = "D:\Charlie-Phase53\windows-worktree\windows-rollback.ps1"
$dryRefused = $false
try { & $rollbackScript -BackupDir $activationBk -DryRun 2>&1 | Out-String | Out-Null } catch { $dryRefused = ($_.Exception.Message -match "Activation backup") }
if (-not $dryRefused) { throw "rollback -DryRun accepted an activation backup" }

# Defect 1: a partial installation copy failure must restore all five verified backups.
$events.Clear()
$root5 = Join-Path $root "install-partial"
$stage5 = Join-Path $root5 "stage"; $backup5 = Join-Path $root5 "backup"; $runtime5 = Join-Path $root5 "runtime"
$installFiles = @("charlie\a.py", "charlie\b.py", "charlie\c.py", "charlie\d.py", "charlie\e.py")
foreach ($rel in $installFiles) {
  foreach ($d in @($stage5, $backup5, $runtime5)) {
    New-Item -ItemType Directory -Force (Join-Path $d (Split-Path $rel)) | Out-Null
    $name = Split-Path $rel -Leaf
    Set-Content (Join-Path $d $rel) "new-$name" -NoNewline
  }
}
# Overwrite runtime with "old" baseline and backup with "old" so they differ from staged "new".
foreach ($rel in $installFiles) {
  Set-Content (Join-Path $backup5 $rel) "old-$rel" -NoNewline
  Set-Content (Join-Path $runtime5 $rel) "old-$rel" -NoNewline
}
$expected5 = @{}; $backupExpected5 = @{}
foreach ($rel in $installFiles) {
  $expected5[$rel] = (Get-FileHashLower (Join-Path $stage5 $rel))
  $backupExpected5[$rel] = (Get-FileHashLower (Join-Path $backup5 $rel))
}
# Remove the 3rd staged file so the main copy fails after two files are replaced.
Remove-Item (Join-Path $stage5 "charlie\c.py") -Force
$events5 = [System.Collections.Generic.List[string]]::new()
$stop5 = { param() $events5.Add("stop") | Out-Null }
$start5 = { param() $events5.Add("start") | Out-Null }
$verifyStopped5 = { param() $events5.Add("verify-stopped") | Out-Null }
$verifyOk5 = { param() $events5.Add("verify") | Out-Null }
$status5 = $null
$copyFailed = $false
try {
  Invoke-ControlledInstall -Expected $expected5 -Stage $stage5 -Runtime $runtime5 -Backup $backup5 `
    -StopGateway $stop5 -StartGateway $start5 -VerifyGateway $verifyOk5 -VerifyStopped $verifyStopped5 `
    -BackupExpected $backupExpected5 -RecoveryStatus ([ref]$status5)
} catch { $copyFailed = $true }
if (-not $copyFailed) { throw "partial copy failure should have propagated" }
if (-not $status5 -or -not $status5.mutation_started) { throw "mutation start was not tracked" }
foreach ($rel in $installFiles) {
  $dst = Join-Path $runtime5 $rel
  if (-not (Test-Path $dst)) { throw "missing runtime file after recovery: $rel" }
  if ((Get-FileHashLower $dst) -ne $backupExpected5[$rel]) {
    throw "file not restored to backup hash after partial copy failure: $rel"
  }
}
if (-not $status5.succeeded) { throw "recovery should have succeeded after partial copy failure" }
if ($status5.action -ne "files_restored_and_gateway_restarted") { throw "unexpected recovery action: $($status5.action)" }

# Defect 2: manual rollback — partial stop failure is recovered.
$rbRoot = Join-Path $root "rb"
$rbBackup = Join-Path $rbRoot "backup"; $rbRuntime = Join-Path $rbRoot "runtime"
New-Item -ItemType Directory -Force $rbBackup | Out-Null
New-Item -ItemType Directory -Force $rbRuntime | Out-Null
$rbExpected = @{}
foreach ($rel in $installPaths) {
  foreach ($d in @($rbBackup, $rbRuntime)) { New-Item -ItemType Directory -Force (Join-Path $d (Split-Path $rel)) | Out-Null; Set-Content (Join-Path $d $rel) "old-$rel" -NoNewline }
  $rbExpected[$rel] = (Get-FileHashLower (Join-Path $rbBackup $rel))
}
$rbState = @{ gw = "connected" }
$rbStopPartial = { param() $rbState.gw = "stopped"; throw "partial stop exit 5" }
$rbStart = { param() $rbState.gw = "connected" }
$rbVerifyStopped = { param() if ($rbState.gw -ne "stopped") { throw "not stopped" } }
$rbVerify = { param() if ($rbState.gw -ne "connected") { throw "not connected" } }
$rbRes = Invoke-ControlledRollback -Expected $rbExpected -BackupDir $rbBackup -Runtime $rbRuntime `
  -StopGateway $rbStopPartial -StartGateway $rbStart -VerifyGateway $rbVerify -VerifyStopped $rbVerifyStopped
if ($rbRes.rollback_succeeded -ne $true) { throw "rollback should succeed after partial stop failure" }
foreach ($rel in $installPaths) {
  $dst = Join-Path $rbRuntime $rel
  if (-not (Test-Path $dst) -or ((Get-FileHashLower $dst) -ne $rbExpected[$rel])) {
    throw "rollback file hash mismatch after partial stop: $rel"
  }
}

# Defect 2: manual rollback — gateway restart failure must fail the rollback.
$rb2State = @{ gw = "connected" }
$rbStop2 = { param() $rb2State.gw = "stopped" }
$rbStart2 = { param() throw "start exit 9" }
$rbVerifyStopped2 = { param() if ($rb2State.gw -ne "stopped") { throw "not stopped" } }
$rbFailed = $false
try {
  Invoke-ControlledRollback -Expected $rbExpected -BackupDir $rbBackup -Runtime $rbRuntime `
    -StopGateway $rbStop2 -StartGateway $rbStart2 -VerifyGateway $rbVerify -VerifyStopped $rbVerifyStopped2
} catch { $rbFailed = $true; $rbErr = $_.Exception.Message }
if (-not $rbFailed) { throw "gateway restart failure should propagate" }
if ($rbErr -notmatch "rollback_recovery=restart_failed") { throw "restart failure not reported: $rbErr" }

# Defect 2: manual rollback — restoration failure must fail the rollback.
$rb3Backup = Join-Path $rbRoot "backup-missing"
New-Item -ItemType Directory -Force $rb3Backup | Out-Null
foreach ($rel in $installPaths) {
  if ($rel -eq "charlie\c.py") { continue }  # missing backup file -> restore fails
  New-Item -ItemType Directory -Force (Join-Path $rb3Backup (Split-Path $rel)) | Out-Null
  Set-Content (Join-Path $rb3Backup $rel) "old-$rel" -NoNewline
}
$rb3Expected = @{}
foreach ($rel in $installPaths) {
  if ($rel -eq "charlie\c.py") { $rb3Expected[$rel] = "1111111111111111111111111111111111111111111111111111111111111111"; continue }
  $rb3Expected[$rel] = (Get-FileHashLower (Join-Path $rb3Backup $rel))
}
$rb3State = @{ gw = "connected" }
$rbStop3 = { param() $rb3State.gw = "stopped" }
$rbFail = $false
try {
  Invoke-ControlledRollback -Expected $rb3Expected -BackupDir $rb3Backup -Runtime $rbRuntime `
    -StopGateway $rbStop3 -StartGateway $rbStart -VerifyGateway $rbVerify -VerifyStopped $rbVerifyStopped
} catch { $rbFail = $true }
if (-not $rbFail) { throw "restoration failure should propagate" }

# Consent metadata backup copies ciphertext/audit only and records hashes.
$liveLocal = Join-Path $root "live-local"; New-Item -ItemType Directory -Force (Join-Path $liveLocal "Charlie") | Out-Null
Set-Content (Join-Path $liveLocal "Charlie\consent.json") "encrypted-placeholder" -NoNewline
Set-Content (Join-Path $liveLocal "Charlie\consent-audit.jsonl") "audit" -NoNewline
$meta = Join-Path $root "meta"
Backup-ConsentMetadata -LiveLocalAppData $liveLocal -BackupDir $meta | Out-Null
if (-not (Test-Path (Join-Path $meta "consent-metadata\consent.json"))) { throw "consent backup missing" }
if (-not (Test-Path (Join-Path $meta "consent-metadata\manifest.json"))) { throw "consent manifest missing" }

Remove-Item $root -Recurse -Force
Write-Host "deployment helper tests passed"

# Owner Mode activation-failure recovery and targeted rollback revocation.
$actText = Get-Content (Join-Path $PSScriptRoot "windows-activate-owner-mode.ps1") -Raw
if (-not $actText.Contains("Clear-OrphanedOwnerModeActivation")) { throw "owner activation missing orphan recovery" }
if (-not $actText.Contains("revoke-computer-control")) { throw "owner activation missing failure revocation" }
if (-not $actText.Contains("ACTIVATION_RECORD")) { throw "owner activation does not emit a targeted record" }
$commonText = Get-Content (Join-Path $PSScriptRoot "deployment-common.ps1") -Raw
if (-not $commonText.Contains("function Clear-OrphanedOwnerModeActivation")) { throw "owner recovery helper missing" }
if (-not $commonText.Contains("owner-mode-*.json")) { throw "owner recovery helper is not scoped to owner-mode records" }
$rollbackText = Get-Content (Join-Path $PSScriptRoot "windows-rollback.ps1") -Raw
if (-not $rollbackText.Contains("OwnerModeActivationRecord")) { throw "rollback missing owner-mode revocation parameter" }
if ($rollbackText.IndexOf("Owner Mode authority revocation") -gt $rollbackText.IndexOf("Invoke-ControlledRollback")) {
  throw "owner-mode revocation must happen before runtime restore"
}
$deployText = Get-Content (Join-Path $PSScriptRoot "windows-deploy.ps1") -Raw
if (-not $deployText.Contains("windows-activate-owner-mode.ps1")) { throw "installer still recommends obsolete activation" }
# Transaction-bound Owner Mode recovery: pending file with only a txn (crash after
# grant persistence, before authority_id was returned) must still revoke exactly.
$ownerRoot = Join-Path $env:TEMP "phase53-owner-recovery-$([guid]::NewGuid().ToString('N'))"
$ownerPending = Join-Path $ownerRoot "pending-activations"
New-Item -ItemType Directory -Force $ownerPending | Out-Null
$ownerTxn = "ownercrashtxn123"
[pscustomobject]@{ txn=$ownerTxn; owner="user-owner-1"; started_at="2026-01-01T00:00:00Z" } |
  ConvertTo-Json -Compress | Set-Content (Join-Path $ownerPending "owner-mode-$ownerTxn.json") -NoNewline
"keep" | Set-Content (Join-Path $ownerPending "owner-mode-unrelated.txt") -NoNewline
$ownerRevokeLog = Join-Path $ownerRoot "owner-revoke-args.txt"
$fakeOwnerPy = Join-Path $ownerRoot "record-owner-revoke-python.cmd"
"@echo %* > `"$ownerRevokeLog`"" | Set-Content $fakeOwnerPy -Encoding ASCII
$ownerRecovered = Clear-OrphanedOwnerModeActivation -Python $fakeOwnerPy -ModuleRoot $ownerRoot -PendingDir $ownerPending
if ($ownerRecovered -ne 1) { throw "expected one recovered Owner Mode transaction" }
$ownerArgs = Get-Content $ownerRevokeLog -Raw
if ($ownerArgs -notmatch [regex]::Escape($ownerTxn)) { throw "owner recovery did not target the recorded txn" }
if ($ownerArgs -notmatch "revoke-computer-control") { throw "owner recovery did not revoke computerControl" }
if ($ownerArgs -notmatch "--activation-txn") { throw "owner recovery did not use txn-bound revocation" }
if (Test-Path (Join-Path $ownerPending "owner-mode-$ownerTxn.json")) { throw "recovered owner record not removed" }
if (-not (Test-Path (Join-Path $ownerPending "owner-mode-unrelated.txt"))) { throw "owner recovery touched unrelated file" }
$actText = Get-Content (Join-Path $PSScriptRoot "windows-activate-owner-mode.ps1") -Raw
if (-not $actText.Contains("--activation-txn")) { throw "activation does not pass the durable txn into the grant" }
foreach ($needle in @("--activation-txn","Clear-OrphanedOwnerModeActivation","pending-activations")) {
  if (-not $actText.Contains($needle)) { throw "activation script missing txn marker: $needle" }
}
$rbText = Get-Content (Join-Path $PSScriptRoot "windows-rollback.ps1") -Raw
if ($rbText.IndexOf("ownerRecord.txn") -gt $rbText.IndexOf("ownerRecord.authority_id")) {
  throw "rollback should revoke by txn before authority id"
}
Remove-Item $ownerRoot -Recurse -Force
Write-Host "owner txn recovery tests passed"
# Gateway launcher must pin cwd + PYTHONPATH regardless of caller directory.
$gwRoot = Join-Path $env:TEMP "phase53-gwlaunch-$([guid]::NewGuid().ToString('N'))"
$gwRuntime = Join-Path $gwRoot "runtime"
New-Item -ItemType Directory -Force (Join-Path $gwRuntime "charlie") | Out-Null
Set-Content (Join-Path $gwRuntime "charlie\companion_launcher.py") "# stub" -NoNewline
$gwLog = Join-Path $gwRoot "launcher.log"
$fakePy = Join-Path $gwRoot "record-gw-python.cmd"
$gwCmd = '@echo %CD%^|%PYTHONPATH%^|%* >> "' + $gwLog + '"'
[System.IO.File]::WriteAllText($fakePy, $gwCmd, [System.Text.Encoding]::ASCII)

$callerCwd = (Get-Location).Path
foreach ($caller in @($gwRoot, $PSScriptRoot)) {
  Set-Content $gwLog "" -NoNewline
  Push-Location $caller
  try { Invoke-GatewayLauncher -Python $fakePy -Runtime $gwRuntime -Action stop } finally { Pop-Location }
  $gwParts = @((Get-Content $gwLog -Raw).Trim() -split '\|')
  if ($gwParts.Count -ne 3) { throw "launcher log incomplete from caller ${caller}" }
  if ($gwParts[0].Trim() -ne $gwRuntime) { throw "launcher cwd not pinned from caller ${caller}: $($gwParts[0])" }
  if ($gwParts[1].Trim() -notlike "$gwRuntime*") { throw "PYTHONPATH not pinned from caller ${caller}: $($gwParts[1])" }
  if ($gwParts[2].Trim() -ne "-B -m charlie.companion_launcher stop gateway") { throw "launcher args wrong from caller ${caller}: $($gwParts[2])" }
  if ((Get-Location).Path -ne $callerCwd) { throw "caller cwd not restored after launcher call" }
}

Set-Content $gwLog "" -NoNewline
Assert-GatewayLauncherImport -Python $fakePy -Runtime $gwRuntime
$importArgs = @((Get-Content $gwLog -Raw).Trim() -split '\|')[2]
if ($importArgs -notmatch "import charlie\.companion_launcher") { throw "import preflight did not import companion_launcher" }

$failPy = Join-Path $gwRoot "fail-python.cmd"
"@exit /b 7" | Set-Content $failPy -Encoding ASCII
$nativeFailed = $false
try { Invoke-NativeChecked -FilePath $failPy -Arguments @() -What "native failure test" } catch { $nativeFailed = $true }
if (-not $nativeFailed) { throw "nonzero native exit code was not detected" }

foreach ($script in @("windows-deploy.ps1", "windows-rollback.ps1")) {
  $text = Get-Content (Join-Path $PSScriptRoot $script) -Raw
  if (-not $text.Contains("Assert-GatewayLauncherImport")) { throw "$script missing launcher import preflight" }
  if (-not $text.Contains('Invoke-GatewayLauncher -Python $py -Runtime $runtime -Action stop')) { throw "$script stop not using shared launcher helper" }
  if (-not $text.Contains('Invoke-GatewayLauncher -Python $py -Runtime $runtime -Action start')) { throw "$script start not using shared launcher helper" }
  if ($text -match "Invoke-NativeChecked[^\r\n]*companion_launcher") { throw "$script still invokes launcher via raw native check" }
  $ctrl = if ($script -eq "windows-deploy.ps1") { "Invoke-ControlledInstall" } else { "Invoke-ControlledRollback" }
  if ($text.IndexOf("Assert-GatewayLauncherImport") -gt $text.IndexOf($ctrl)) { throw "$script import preflight must precede controlled lifecycle" }
}
# Both lifecycle scripts must also pass their read-only checks from any cwd,
# including the packaged staging directory.
$dryBackup = Join-Path $gwRoot "backup"
New-Item -ItemType Directory -Force $dryBackup | Out-Null
$dryRows = @()
foreach ($rel in @("charlie\desktop\windows.py", "charlie\app_control.py", "charlie\native_executor.py",
                   "charlie\device_gateway.py", "charlie\consent_policy.py")) {
  $dst = Join-Path $dryBackup $rel
  New-Item -ItemType Directory -Force (Split-Path $dst) | Out-Null
  Set-Content $dst "fixture-$rel" -NoNewline
  $dryRows += [pscustomobject]@{ path=$rel; sha256=(Get-FileHashLower $dst) }
}
$dryRows | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $dryBackup "manifest.json") -Encoding UTF8
foreach ($caller in @($gwRoot, $PSScriptRoot)) {
  Push-Location $caller
  try {
    $dOut = & (Join-Path $PSScriptRoot "windows-deploy.ps1") -DryRun *>&1 | Out-String
    if ($dOut -notlike "*DRY RUN OK*") { throw "deploy dry run failed from ${caller}: $dOut" }
    $rOut = & (Join-Path $PSScriptRoot "windows-rollback.ps1") -BackupDir $dryBackup -DryRun *>&1 | Out-String
    if ($rOut -notlike "*DRY RUN OK*") { throw "rollback dry run failed from ${caller}: $rOut" }
  } finally { Pop-Location }
}
Remove-Item $gwRoot -Recurse -Force
Write-Host "gateway launcher cwd regression tests passed"
exit 0
