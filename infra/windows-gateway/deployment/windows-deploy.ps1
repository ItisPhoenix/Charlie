# Phase 5.3 Windows runtime install. Requires explicit owner authorization.
# This script installs code only. It does NOT create a consent grant.
param([switch]$OwnerAuthorized, [switch]$DryRun)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\deployment-common.ps1"

$runtime = "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)"
$py = "$runtime\.venv\Scripts\python.exe"
$source = "$PSScriptRoot\windows-install"
$stamp = (Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ")
$backup = Join-Path $env:LOCALAPPDATA "Charlie\backups\phase53-appclose-$stamp"
$stage = Join-Path $env:LOCALAPPDATA "Charlie\staging\phase53-appclose-$stamp"
$expected = @{
  "charlie\desktop\windows.py" = "120cfed89d2db4c94b0c4428f08ad95c0b8b73dcb5b14bf6382a961ec0d43454"
  "charlie\app_control.py" = "5451a6b563f5c4029d6f9a930c76f5ff8a9abd3e91f4de0fa9d98ebb0da7f604"
  "charlie\native_executor.py" = "48fde134e4f0ed3c9e63da0a065845046b4560f53500121fe0995387158a5053"
  "charlie\device_gateway.py" = "6932b095c05d69a6cd5437c4fffe2f1f46be575afb87fd9a875dd98e4afb79d8"
  "charlie\consent_policy.py" = "b60d47c6fca5db55f440f6361184635c3ca0f45ec9d8a740132dd88f92a0a58a"
}
if (-not $DryRun -and -not $OwnerAuthorized) { throw "Explicit owner authorization is required" }
if ($DryRun) {
  # Read-only: verify the exact staged candidate, then exit before backup/stage/process work.
  foreach ($rel in $expected.Keys) {
    $src = Join-Path $source $rel
    if (-not (Test-Path $src)) { throw "Missing staged file: $src" }
    if ((Get-FileHashLower $src) -ne $expected[$rel]) { throw "Staged hash mismatch: $rel" }
  }
  Write-Host "DRY RUN OK: five staged files match verified hashes; no process, file, Gateway or consent mutation"
  exit 0
}

$gateway = @(Get-GatewayProcesses)
$companion = @(Get-CimInstance Win32_Process | Where-Object { $_.Name -eq "python.exe" -and $_.CommandLine -match "run\.py.*--companion" })
if ($gateway.Count -ne 2 -or $companion.Count -lt 2) { throw "Unexpected process set; aborting" }
$before = Get-Content (Join-Path $env:LOCALAPPDATA "Charlie\device-gateway.status.json") -Raw | ConvertFrom-Json
if ($before.state -ne "connected") { throw "Gateway is not connected before install" }

New-Item -ItemType Directory -Force $backup | Out-Null
New-Item -ItemType Directory -Force $stage | Out-Null

# Back up five runtime files and consent metadata (ciphertext/audit only; no plaintext secrets).
$backupManifest = @()
foreach ($rel in $expected.Keys) {
  $live = Join-Path $runtime $rel
  if (-not (Test-Path $live)) { throw "Missing live file: $live" }
  $dst = Join-Path $backup $rel
  New-Item -ItemType Directory -Force (Split-Path $dst) | Out-Null
  Copy-Item $live $dst -Force
  $backupManifest += [pscustomobject]@{ path=$rel; sha256=(Get-FileHashLower $dst) }
}
$backupManifest | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $backup "manifest.json") -Encoding UTF8
Backup-ConsentMetadata -LiveLocalAppData $env:LOCALAPPDATA -BackupDir $backup | Out-Null

# Stage all files; compile absolute staged paths from a pinned staging cwd.
Copy-VerifiedFiles -Expected $expected -FromRoot $source -ToRoot $stage
Invoke-StagedCompile -Python $py -ModuleRoot $stage -Files @(
  "charlie\desktop\windows.py", "charlie\app_control.py", "charlie\native_executor.py",
  "charlie\device_gateway.py", "charlie\consent_policy.py")

$testLocal = Join-Path $stage "isolated-localappdata"
New-Item -ItemType Directory -Force (Join-Path $testLocal "Charlie") | Out-Null
$liveConsent = Join-Path $env:LOCALAPPDATA "Charlie\consent.json"
if (Test-Path $liveConsent) { Copy-Item $liveConsent (Join-Path $testLocal "Charlie\consent.json") -Force }

# Copy the smoke script into the staging tree and run it against the staged modules
# plus the installed runtime's supporting modules (charlie.rakozo etc.) with an
# isolated LOCALAPPDATA. Smoke asserts staged origins and exercises grant/decide/
# revoke plus standing-scope behavior.
# The smoke script lives in the deployment dir; the five staged modules are validated
# by origin in both Assert-ModuleOrigin and the smoke itself. The install scope is the
# five charlie files only.
$smokeScript = Join-Path $PSScriptRoot "staged-consent-smoke.py"
$oldLocal = $env:LOCALAPPDATA
try {
  $env:LOCALAPPDATA = $testLocal
  Invoke-PythonInRoot -Python $py -ModuleRoot $stage -SupportPaths @($runtime) `
    -Arguments @("$smokeScript", $stage, $runtime) -What "Staged consent smoke validation" | Out-Null
} finally { $env:LOCALAPPDATA = $oldLocal }
$liveFpAfterValidation = if (Test-Path $liveConsent) { Get-FileHashLower $liveConsent } else { "" }

# Install code only; no grant is created here. Native exit codes are checked on every step.
# Prove the launcher imports from the pinned runtime before any Gateway stop.
Assert-GatewayLauncherImport -Python $py -Runtime $runtime
$stop = { Invoke-GatewayLauncher -Python $py -Runtime $runtime -Action stop }
$start = { Invoke-GatewayLauncher -Python $py -Runtime $runtime -Action start }
$verifyStopped = { Assert-GatewayStopped }
$verify = {
  Start-Sleep -Seconds 10
  $s = Get-Content (Join-Path $env:LOCALAPPDATA "Charlie\device-gateway.status.json") -Raw | ConvertFrom-Json
  if ($s.state -ne "connected" -or $s.device_id -ne $before.device_id) { throw "Gateway reconnect verification failed" }
  if ([int]$s.pid -eq [int]$before.pid) { throw "Gateway did not restart (pid unchanged)" }
}
$backupExpected = @{}
foreach ($row in $backupManifest) { $backupExpected[$row.path] = $row.sha256 }
Invoke-ControlledInstall -Expected $expected -Stage $stage -Runtime $runtime -Backup $backup `
  -StopGateway $stop -StartGateway $start -VerifyGateway $verify `
  -VerifyStopped $verifyStopped -BackupExpected $backupExpected

$result = [pscustomobject]@{
  backup=$backup; stage=$stage; device=$before.device_id
  consent_fingerprint_after_validation=$liveFpAfterValidation
  grant_created=$false
  next_step="Run windows-activate-owner-mode.ps1 -Owner <verified-owner-principal-id> with explicit owner authorization (default Owner Mode); temporary app-close grants are optional"
}
$result | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $backup "install-result.json") -Encoding UTF8
Write-Host ($result | ConvertTo-Json -Depth 4)
