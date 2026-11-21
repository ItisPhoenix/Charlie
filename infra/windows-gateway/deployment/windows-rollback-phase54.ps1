# Phase 5.4 V20 transactional rollback from a verified install backup.
param(
  [Parameter(Mandatory=$true)][string]$BackupDir,
  [switch]$DryRun,
  [ValidateSet("None", "Gateway", "Companion")][string]$Restart = "None",
  [string]$TargetRuntime = "",
  [string]$PythonPath = "",
  [int]$InjectFailureAfterFile = 0,
  [switch]$SimulateRestartFailure,
  [scriptblock]$RestartStub
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\deployment-common.ps1"

$productionRuntime = "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)"
$isRehearsal = [bool]$TargetRuntime
$runtime = if ($TargetRuntime) { $TargetRuntime } else { $productionRuntime }
$py = if ($PythonPath) { $PythonPath } else { (Join-Path $runtime ".venv\Scripts\python.exe") }

Test-ReleaseStaging -ScriptRoot $PSScriptRoot | Out-Null
$manifestPath = Join-Path $BackupDir "manifest.json"
if (-not (Test-Path $manifestPath)) { throw "Missing backup manifest: $manifestPath" }
$rows = Get-Content $manifestPath -Raw | ConvertFrom-Json
if (-not $rows) { throw "Unreadable backup manifest: $manifestPath" }
if ($rows.Count -eq 0) { throw "Empty backup manifest" }
foreach ($row in $rows) {
  if (-not ($row.PSObject.Properties.Name -contains 'existed')) {
    throw "Backup manifest row has no 'existed' marker: $($row.path)"
  }
  if ($row.existed) {
    $src = Join-Path $BackupDir ($row.path -replace '/', '\')
    if (-not (Test-Path $src)) { throw "Missing backed-up file: $($row.path)" }
    if (-not $row.sha256) { throw "Backup manifest has no hash for $($row.path)" }
    if ((Get-FileHashLower $src) -ne $row.sha256) { throw "Backup hash mismatch: $($row.path)" }
  } elseif ($row.sha256) {
    throw "Absent-file backup row must not carry a hash: $($row.path)"
  }
}
if ($DryRun) {
  Write-Host "DRY RUN OK: $($rows.Count) verified backup files; target=$runtime restart=$Restart"
  exit 0
}
if (-not (Test-Path $py)) { throw "Python executable missing: $py" }

# Snapshot the current (post-install) state so a failed rollback can be undone.
$restorePoint = Join-Path $env:LOCALAPPDATA "Charlie\rollback-restore-points\$( (Get-Date).ToUniversalTime().ToString('yyyyMMddTHHmmssZ') )"
New-Item -ItemType Directory -Force $restorePoint | Out-Null
$current = @()
foreach ($row in $rows) {
  $live = Join-Path $runtime ($row.path -replace '/', '\')
  $snap = Join-Path $restorePoint ($row.path -replace '/', '\')
  New-Item -ItemType Directory -Force (Split-Path $snap) | Out-Null
  $existed = Test-Path $live
  if ($existed) { Copy-Item $live $snap -Force }
  $current += [pscustomobject]@{
    path = $row.path; existed = $existed
    sha256 = if ($existed) { Get-FileHashLower $snap } else { "" }
  }
}

function Restore-Current {
  param($Rows, [string]$RuntimeRoot, [string]$RestoreRoot)
  $failures = @()
  foreach ($row in $Rows) {
    $dst = Join-Path $RuntimeRoot ($row.path -replace '/', '\')
    try {
      if ($row.existed) {
        $src = Join-Path $RestoreRoot ($row.path -replace '/', '\')
        Copy-Item $src $dst -Force
        if ((Get-FileHashLower $dst) -ne $row.sha256) { throw "restore hash mismatch" }
      } elseif (Test-Path $dst) { Remove-Item $dst -Force }
    } catch { $failures += ("{0}: {1}" -f $row.path, $_.Exception.Message) }
  }
  return [pscustomobject]@{ succeeded = ($failures.Count -eq 0); failures = $failures }
}

$recovery = $null
try {
  $index = 0
  foreach ($row in $rows) {
    $index += 1
    $dst = Join-Path $runtime ($row.path -replace '/', '\')
    if ($row.existed) {
      $src = Join-Path $BackupDir ($row.path -replace '/', '\')
      New-Item -ItemType Directory -Force (Split-Path $dst) | Out-Null
      Copy-Item $src $dst -Force
      if ((Get-FileHashLower $dst) -ne $row.sha256) { throw "Restore hash mismatch: $($row.path)" }
    } elseif (Test-Path $dst) {
      # The file was created by the install; rollback must remove it.
      Remove-Item $dst -Force
      if (Test-Path $dst) { throw "Failed to remove installed file: $($row.path)" }
    }
    if ($InjectFailureAfterFile -eq $index) { throw "Injected rollback failure after file $index" }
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
    if ($SimulateRestartFailure) { throw "Simulated restart failure during rollback" }
    $restartResult = "$($Restart)_restarted"
  }
  $result = [pscustomobject]@{
    files_restored = $rows.Count; restart = $restartResult
    health = if ($isRehearsal) { "not_verified_isolated_rehearsal" } else { "operator_verification_required" }
    recovery = $null; consent_or_pairing_touched = $false; restore_point = $restorePoint
  }
  $result | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $BackupDir "rollback-result.json") -Encoding UTF8
  Write-Host ($result | ConvertTo-Json -Depth 4)
} catch {
  $original = $_.Exception.Message
  $recovery = Restore-Current -Rows $current -RuntimeRoot $runtime -RestoreRoot $restorePoint
  $result = [pscustomobject]@{
    original_error = $original; recovery = $recovery; consent_or_pairing_touched = $false
    restore_point = $restorePoint
  }
  $result | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $BackupDir "rollback-recovery-result.json") -Encoding UTF8
  Write-Error ("ROLLBACK FAILED: {0}; recovery_succeeded={1}; failures={2}" -f `
    $original, $recovery.succeeded, ($recovery.failures -join "; "))
  throw
}
