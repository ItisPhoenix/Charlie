# Owner-authorized activation of persistent computerControl Owner Mode.
# This is the DEFAULT activation path. Temporary appClose grants are optional.
param(
  [Parameter(Mandatory=$true)][string]$Owner,
  [Parameter(Mandatory=$true)][switch]$ConfirmOwnerGrant,
  [string]$Space,
  [string]$Challenge,
  [string]$OwnerProof,
  [string]$OwnerPublicKeys,
  [switch]$RequireOwnerProof
)
$ErrorActionPreference = "Stop"
. "$PSScriptRoot\deployment-common.ps1"
$runtime = "D:\C.H.A.R.L.I.E. (Completely Helpful And Rather Local Intelligent Engine)"
$py = "$runtime\.venv\Scripts\python.exe"
if (-not $ConfirmOwnerGrant) { throw "Explicit owner confirmation is required" }
$expectedConsent = "0ddf5d0311bf6400fea2453fe7ae122e35ba751effdce62dd20889c9ea0f4a55"
if ((Get-FileHashLower (Join-Path $runtime "charlie\consent_policy.py")) -ne $expectedConsent) {
  throw "Installed consent implementation does not match the verified staged hash"
}

$stamp = (Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ")
$backup = Join-Path $env:LOCALAPPDATA "Charlie\backups\phase53-owner-mode-$stamp"
New-Item -ItemType Directory -Force $backup | Out-Null
Backup-ConsentMetadata -LiveLocalAppData $env:LOCALAPPDATA -BackupDir $backup | Out-Null

$statusCode = @'
import json
from charlie.consent_policy import computer_control_attestation
print(json.dumps(computer_control_attestation() or {"active": False}))
'@
$getStatus = {
  (Invoke-PythonCapture -Python $py -ModuleRoot $runtime -Code $statusCode -What "Owner Mode status") | ConvertFrom-Json
}
$pendingDir = Join-Path $env:LOCALAPPDATA "Charlie\pending-activations"
New-Item -ItemType Directory -Force $pendingDir | Out-Null
# Recover any authority left active by an earlier crashed activation before doing new work.
Clear-OrphanedOwnerModeActivation -Python $py -ModuleRoot $runtime -PendingDir $pendingDir | Out-Null

$before = & $getStatus
if ($before.active) {
  Write-Host "OWNER_MODE_ALREADY_ACTIVE owner=$($before.owner) device=$($before.deviceId) authority=$($before.authorityId)"
  exit 0
}

$txn = [guid]::NewGuid().ToString("N")
$pendingFile = Join-Path $pendingDir "owner-mode-$txn.json"
[pscustomobject]@{ txn=$txn; owner=$Owner; started_at=(Get-Date).ToUniversalTime().ToString("o") } |
  ConvertTo-Json -Compress | Set-Content $pendingFile -Encoding UTF8 -NoNewline

$grantCode = @'
import os
import sys
import time
from charlie.consent_policy import main
args = ["grant-computer-control", "--owner", sys.argv[1], "--granted-by", "owner",
        "--activation-txn", sys.argv[2], "--confirm-explicit-owner-grant"]
# Owner Mode must always carry a finite, future expiry.
args.extend(["--expires-at", str(int(time.time()) + 90 * 24 * 60 * 60)])
for flag, value in (("--space", sys.argv[3]), ("--challenge", sys.argv[4]),
                    ("--owner-proof", sys.argv[5]), ("--owner-public-key", sys.argv[6])):
    if value:
        args.extend([flag, value])
if os.environ.get("CHARLIE_REQUIRE_OWNER_PROOF") == "1" or sys.argv[7] == "1":
    args.append("--require-owner-proof")
main(args)
'@
try {
  $raw = Invoke-PythonCapture -Python $py -ModuleRoot $runtime -Code $grantCode `
    -CodeArgs @($Owner, $txn, [string]$Space, [string]$Challenge, [string]$OwnerProof,
                [string]$OwnerPublicKeys, $(if ($RequireOwnerProof) { '1' } else { '0' })) `
    -What "Owner Mode activation"
  $grant = (($raw -split "`n") | Where-Object { $_ -match '^\{' } | Select-Object -Last 1) | ConvertFrom-Json
  if ($grant.owner -ne $Owner -or -not $grant.active -or -not $grant.authority_id) {
    throw "Owner Mode activation did not return a valid authority"
  }
  # Record the exact authority before any further work. The txn is already in
  # the durable pending file and inside the grant, so either id can drive recovery.
  [pscustomobject]@{ txn=$txn; owner=$Owner; authority_id=$grant.authority_id;
                     started_at=(Get-Date).ToUniversalTime().ToString("o") } |
    ConvertTo-Json -Compress | Set-Content $pendingFile -Encoding UTF8 -NoNewline
  $after = & $getStatus
  if (-not $after.active -or $after.owner -ne $Owner -or $after.authorityId -ne $grant.authority_id) {
    throw "Owner Mode attestation did not match the activated authority"
  }
  $record = Join-Path $backup "owner-mode-activation-$txn.json"
  [pscustomobject]@{ authority_id=$grant.authority_id; owner=$Owner; txn=$txn;
                     created_at=(Get-Date).ToUniversalTime().ToString("o") } |
    ConvertTo-Json -Compress | Set-Content $record -Encoding UTF8 -NoNewline
  Remove-Item $pendingFile -Force
  Write-Host "OWNER_MODE_ACTIVE owner=$($after.owner) device=$($after.deviceId) authority=$($after.authorityId)"
  Write-Host "ACTIVATION_RECORD=$record"
  Write-Host "BACKUP_DIR=$backup"
} catch {
  # Never leave a newly activated authority hidden. The txn is exact and always
  # available, including the crash case where authority_id was never returned.
  try {
    $newId = if ($grant -and $grant.authority_id) { [string]$grant.authority_id } else { "" }
    Invoke-PythonInRoot -Python $py -ModuleRoot $runtime -Arguments @(
      "-B","-m","charlie.consent_policy","revoke-computer-control","--activation-txn",$txn
    ) -What "Owner Mode activation rollback" | Out-Null
    if ($newId) {
      Invoke-PythonInRoot -Python $py -ModuleRoot $runtime -Arguments @(
        "-B","-m","charlie.consent_policy","revoke-computer-control","--authority-id",$newId
      ) -What "Owner Mode activation rollback (authority id)" | Out-Null
    }
    Write-Warning "Revoked failed Owner Mode activation: txn=$txn id=$newId"
  } catch {
    Write-Error "Owner Mode activation recovery failed: $($_.Exception.Message)"
  }
  Remove-Item $pendingFile -Force -ErrorAction SilentlyContinue
  throw
}
