# Rollback Windows runtime files and, optionally, one scoped grant.
param(
  [string]$BackupDir,
  [switch]$Discover,
  [string]$ActivationRecord,
  [string]$OwnerModeActivationRecord,
  [switch]$DryRun
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\deployment-common.ps1"
$runtime = "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)"
$py = "$runtime\.venv\Scripts\python.exe"
$expectedPaths = @(
  "charlie\desktop\windows.py", "charlie\app_control.py", "charlie\native_executor.py",
  "charlie\device_gateway.py", "charlie\consent_policy.py"
)
if ($BackupDir -and $Discover) { throw "Specify either -BackupDir or -Discover, not both" }
if (-not $BackupDir -and -not $Discover) { throw "Specify -BackupDir or -Discover" }
if ($Discover) { $BackupDir = Get-InstallationBackup -ExpectedPaths $expectedPaths }

# Validate the exact five-file installation backup before ANY mutation. This also
# refuses activation backups even when passed explicitly as -BackupDir.
Assert-InstallationBackup -BackupDir $BackupDir -ExpectedPaths $expectedPaths | Out-Null

$parsedRows = Get-Content (Join-Path $BackupDir "manifest.json") -Raw | ConvertFrom-Json
$rows = @($parsedRows)
if ($DryRun) {
  Write-Host "DRY RUN OK: valid five-file installation backup with verified hashes; no restart, copy or revocation"
  exit 0
}

if ($ActivationRecord -and (Test-Path $ActivationRecord)) {
  $record = Get-Content $ActivationRecord -Raw | ConvertFrom-Json
  if ($record.grant_id) {
    Invoke-PythonInRoot -Python $py -ModuleRoot $runtime -Arguments @(
      "-B","-m","charlie.consent_policy","revoke-app-close","--grant-id",[string]$record.grant_id
    ) -What "Scoped grant revocation" | Out-Null
    Write-Host "Revoked only grant $($record.grant_id)"
  }
}

# Persistent Owner Mode authority must be revoked BEFORE the previous runtime is
# restored, otherwise the new authority would remain dormant in consent state and
# could reactivate on a later install. Revocation targets one authority id only.
if ($OwnerModeActivationRecord -and (Test-Path $OwnerModeActivationRecord)) {
  $ownerRecord = Get-Content $OwnerModeActivationRecord -Raw | ConvertFrom-Json
  # Transaction id is the primary, always-present bound identifier; authority id
  # is revoked too so no format can leave an active authority behind. Both are exact.
  if ($ownerRecord.txn) {
    Invoke-PythonInRoot -Python $py -ModuleRoot $runtime -Arguments @(
      "-B","-m","charlie.consent_policy","revoke-computer-control",
      "--activation-txn",[string]$ownerRecord.txn
    ) -What "Owner Mode authority revocation" | Out-Null
    Write-Host "Revoked only computerControl authority for txn $($ownerRecord.txn)"
  }
  if ($ownerRecord.authority_id) {
    Invoke-PythonInRoot -Python $py -ModuleRoot $runtime -Arguments @(
      "-B","-m","charlie.consent_policy","revoke-computer-control",
      "--authority-id",[string]$ownerRecord.authority_id
    ) -What "Owner Mode authority revocation (authority id)" | Out-Null
    Write-Host "Revoked only computerControl authority $($ownerRecord.authority_id)"
  }
}

$expected = @{}
foreach ($row in $rows) { $expected[$row.path] = $row.sha256 }

# Same pinned launcher path as installation, with an import check before any stop.
Assert-GatewayLauncherImport -Python $py -Runtime $runtime
$stop = { Invoke-GatewayLauncher -Python $py -Runtime $runtime -Action stop }
$start = { Invoke-GatewayLauncher -Python $py -Runtime $runtime -Action start }
$verifyStopped = { Assert-GatewayStopped }
$verify = {
  Start-Sleep -Seconds 10
  $s = Get-Content (Join-Path $env:LOCALAPPDATA "Charlie\device-gateway.status.json") -Raw | ConvertFrom-Json
  if ($s.state -ne "connected" -or $s.device_id -ne "cmwnr2muf002i07pivtbk1oej") { throw "Gateway rollback verification failed" }
}

$result = Invoke-ControlledRollback -Expected $expected -BackupDir $BackupDir -Runtime $runtime `
  -StopGateway $stop -StartGateway $start -VerifyGateway $verify -VerifyStopped $verifyStopped
if ($result.rollback_succeeded -ne $true) { throw "rollback was not fully verified" }
Write-Host ($result | ConvertTo-Json -Depth 3)
Write-Host "Gateway rollback verified"
