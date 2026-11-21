# Phase 5.4 V20 transactional Windows install. Requires explicit owner authorization.
# Components are installed and restarted only when explicitly requested.
# Development worktrees are refused as sources; release staging is accepted only
# after its SHA-256 manifest verifies completely.
param(
  [switch]$OwnerAuthorized,
  [switch]$DryRun,
  [ValidateSet("Gateway", "Companion", "Both")][string]$Component = "Companion",
  [ValidateSet("None", "Gateway", "Companion")][string]$Restart = "None",
  [string]$TargetRuntime = "",
  [string]$PythonPath = "",
  [int]$InjectFailureAfterFile = 0,
  [int]$InterruptAfterFile = 0,
  [switch]$SimulateRestartFailure,
  [scriptblock]$RestartStub
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\deployment-common.ps1"

$productionRuntime = "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)"
$isRehearsal = [bool]$TargetRuntime
$runtime = if ($TargetRuntime) { $TargetRuntime } else { $productionRuntime }
$py = if ($PythonPath) { $PythonPath } else { (Join-Path $runtime ".venv\Scripts\python.exe") }
$source = Join-Path $PSScriptRoot "windows-install"

# Never accept a dev worktree as a source; require a fully verified manifest.
Test-ReleaseStaging -ScriptRoot $PSScriptRoot | Out-Null
if (-not (Test-Path $py)) { throw "Python executable missing: $py" }
foreach ($helper in @("staged-origin-check.py", "staged-consent-smoke.py")) {
  if (-not (Test-Path (Join-Path $PSScriptRoot $helper))) { throw "Missing installer helper: $helper" }
}

$files = @(Get-ComponentManifest -ScriptRoot $PSScriptRoot -Component $Component)
if ($files.Count -eq 0) { throw "Empty component manifest for $Component" }
$expected = @{}
foreach ($row in $files) { $expected[$row.path] = $row.sha256 }
foreach ($rel in $expected.Keys) {
  $src = Join-Path $source $rel
  if (-not (Test-Path $src)) { throw "Missing staged file: $src" }
  if ((Get-FileHashLower $src) -ne $expected[$rel]) { throw "Staged hash mismatch: $rel" }
}

if ($DryRun) {
  Write-Host "DRY RUN OK: $($files.Count) verified $Component files from a manifest-verified release tree; source=$PSScriptRoot target=$runtime restart=$Restart"
  exit 0
}
if (-not $OwnerAuthorized) { throw "Explicit owner authorization is required" }
if ($Restart -ne "None" -and -not $OwnerAuthorized) { throw "Process restart requires owner authorization" }

$stamp = (Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ")
$backup = Join-Path $env:LOCALAPPDATA "Charlie\backups\phase54-v20-$stamp"
$stage = Join-Path $env:LOCALAPPDATA "Charlie\staging\phase54-v20-$stamp"
New-Item -ItemType Directory -Force $backup, $stage | Out-Null

# Snapshot every target, including files that do not yet exist.
$snapshot = @()
foreach ($row in $files) {
  $rel = $row.path
  $live = Join-Path $runtime $rel
  $snapshotPath = Join-Path $backup $rel
  New-Item -ItemType Directory -Force (Split-Path $snapshotPath) | Out-Null
  $existed = Test-Path $live
  if ($existed) { Copy-Item $live $snapshotPath -Force }
  $snapshot += [pscustomobject]@{
    path = $rel
    existed = $existed
    sha256 = if ($existed) { Get-FileHashLower $snapshotPath } else { "" }
  }
  if ($existed -and (Get-FileHashLower $snapshotPath) -ne (Get-FileHashLower $live)) {
    throw "Backup verification failed: $rel"
  }
  if (-not $existed -and (Test-Path $snapshotPath)) { throw "Absent file unexpectedly backed up: $rel" }
}
$snapshot | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $backup "manifest.json") -Encoding UTF8

Copy-VerifiedFiles -Expected $expected -FromRoot $source -ToRoot $stage
$compileFiles = @($files | Where-Object { $_.path -like "*.py" } | ForEach-Object { $_.path })
if ($compileFiles.Count) { Invoke-StagedCompile -Python $py -ModuleRoot $stage -Files $compileFiles }

$modules = @()
if ($Component -in @("Gateway", "Both")) {
  $modules += @("charlie.consent_policy", "charlie.desktop.windows", "charlie.app_control",
                "charlie.native_executor", "charlie.device_gateway")
}
if ($Component -in @("Companion", "Both")) {
  $modules += @("charlie.request_context", "charlie.owner_authority", "charlie.voice_response",
                "charlie.voice_pipeline", "charlie.turn_contracts")
}
$modules = @($modules | Select-Object -Unique)
Assert-ModuleOrigin -Python $py -ModuleRoot $stage -Modules $modules -SupportPaths @($runtime) | Out-Null

function Restore-Snapshot {
  param($Rows, [string]$RuntimeRoot, [string]$BackupRoot)
  $failures = @()
  foreach ($row in $Rows) {
    $dst = Join-Path $RuntimeRoot $row.path
    try {
      if ($row.existed) {
        $src = Join-Path $BackupRoot $row.path
        if (-not (Test-Path $src)) { throw "missing backup file" }
        Copy-Item $src $dst -Force
        if ((Get-FileHashLower $dst) -ne $row.sha256) { throw "restore hash mismatch" }
      } elseif (Test-Path $dst) {
        Remove-Item $dst -Force
      }
    } catch {
      $failures += ("{0}: {1}" -f $row.path, $_.Exception.Message)
    }
  }
  return [pscustomobject]@{ succeeded = ($failures.Count -eq 0); failures = $failures }
}

$recovery = $null
$statusBefore = $null
$statusPath = Join-Path $env:LOCALAPPDATA "Charlie\device-gateway.status.json"
if (Test-Path $statusPath) { $statusBefore = (Get-Content $statusPath -Raw | ConvertFrom-Json).device_id }
try {
  $index = 0
  foreach ($row in $files) {
    $index += 1
    $src = Join-Path $stage $row.path
    $dst = Join-Path $runtime $row.path
    if ((Get-FileHashLower $src) -ne $row.sha256) { throw "Staged hash changed before install: $($row.path)" }
    New-Item -ItemType Directory -Force (Split-Path $dst) | Out-Null
    Copy-Item $src $dst -Force
    if ((Get-FileHashLower $dst) -ne $row.sha256) { throw "Installed hash mismatch: $($row.path)" }
    if ($InjectFailureAfterFile -eq $index) { throw "Injected failure after replacing file $index" }
    if ($InterruptAfterFile -eq $index) { throw "Interrupted after replacing file $index" }
  }

  $restartResult = "not_requested"
  if ($Restart -ne "None") {
    if ($RestartStub) {
      & $RestartStub $Restart "stop"
      & $RestartStub $Restart "start"
    } elseif ($Restart -eq "Gateway") {
      Invoke-GatewayLauncher -Python $py -Runtime $runtime -Action stop
      Invoke-GatewayLauncher -Python $py -Runtime $runtime -Action start
    } else {
      Invoke-CompanionLauncher -Python $py -Runtime $runtime -Action stop
      Invoke-CompanionLauncher -Python $py -Runtime $runtime -Action start
    }
    if ($SimulateRestartFailure) { throw "Simulated process restart failure" }
    $restartResult = "$($Restart)_restarted"
  }

  $health = if ($isRehearsal) { "not_verified_isolated_rehearsal" } else { "code_installed_process_not_restarted" }
  if (-not $isRehearsal -and $Restart -eq "Gateway") {
    Start-Sleep -Seconds 10
    $after = (Get-Content $statusPath -Raw | ConvertFrom-Json)
    if ($after.state -ne "connected" -or $after.device_id -ne $statusBefore) {
      throw "Gateway reconnect verification failed after install"
    }
    $health = "gateway_connected_same_device"
  }
  if (-not $isRehearsal -and $Restart -eq "Companion") {
    $health = "companion_restarted_runtime_health_not_verified"
  }

  $result = [pscustomobject]@{
    component = $Component; files_replaced = $files.Count; backup = $backup; stage = $stage
    restart = $restartResult; health = $health; recovery = $null
    owner_mode_activated = $false; grant_created = $false
    consent_or_pairing_touched = $false
  }
  $result | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $backup "install-result.json") -Encoding UTF8
  Write-Host ($result | ConvertTo-Json -Depth 5)
} catch {
  $original = $_.Exception.Message
  $recovery = Restore-Snapshot -Rows $snapshot -RuntimeRoot $runtime -BackupRoot $backup
  $result = [pscustomobject]@{
    component = $Component; files_attempted = $files.Count; backup = $backup; stage = $stage
    original_error = $original; recovery = $recovery
    consent_or_pairing_touched = $false
  }
  $result | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $backup "recovery-result.json") -Encoding UTF8
  Write-Error ("INSTALL FAILED: {0}; recovery_succeeded={1}; failures={2}" -f `
    $original, $recovery.succeeded, ($recovery.failures -join "; "))
  throw
}
