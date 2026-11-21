# Transfer Ubuntu patch artifacts from Windows to Ubuntu. Preflight only: not executed.
$ErrorActionPreference = "Stop"
$key = Join-Path $env:USERPROFILE ".ssh\charlie_codex_ed25519"
$hostUser = "phoenix@192.168.1.144"
$patch = "D:\Charlie-Phase53\ubuntu-worktree\deployment\ubuntu-appclose.patch"
$testFile = "D:\Charlie-Phase53\ubuntu-worktree\deployment\run-tools-user-computer-close.test.ts"
$authority = "/tmp/phase53-owner-authority.ts"
$authoritySha = "170e6d5bd50174147c8c889b20114ddfcb219c919acde812385535eb1da7e731"
# Contract: these EXACT remote paths and hashes are the transfer/deployment interface.
# ubuntu-deploy.sh uses the same paths and verifies the same hashes before any worktree work.
$remotePatch = "/tmp/phase53-appclose.patch"
$remoteTest = "/tmp/run-tools-user-computer-close.ts"
$patchSha = "0de2cb5f7037a1055ff34396f69c6df27f7badf1283a73084ed72fbc61fc3f93"
$testSha = "16226491285e525213680278eeefc876e4d98b04528d87c2f9c189e750a2f7ea"

if (-not (Test-Path $key)) { throw "SSH key missing: $key" }
$patchHash = (Get-FileHash $patch -Algorithm SHA256).Hash.ToLower()
$testHash = (Get-FileHash $testFile -Algorithm SHA256).Hash.ToLower()
if ($patchHash -ne $patchSha) { throw "local patch hash mismatch" }
if ($testHash -ne $testSha) { throw "local test hash mismatch" }

& scp -i $key -o BatchMode=yes $patch "${hostUser}:${remotePatch}"
if ($LASTEXITCODE -ne 0) { throw "scp patch failed with exit code $LASTEXITCODE" }
& scp -i $key -o BatchMode=yes $testFile "${hostUser}:${remoteTest}"
if ($LASTEXITCODE -ne 0) { throw "scp test failed with exit code $LASTEXITCODE" }
& scp -i $key -o BatchMode=yes (Join-Path $PSScriptRoot "owner-authority.ts") "${hostUser}:${authority}"
if ($LASTEXITCODE -ne 0) { throw "scp authority CLI failed with exit code $LASTEXITCODE" }

# Verify BOTH remote hashes; do not proceed on an unchecked or truncated upload.
$remoteHashLines = & ssh -i $key -o BatchMode=yes $hostUser "sha256sum $remotePatch $remoteTest $authority"
if ($LASTEXITCODE -ne 0) { throw "remote sha256sum failed with exit code $LASTEXITCODE" }
$remoteHashes = @{}
foreach ($line in @($remoteHashLines)) {
  $parts = @($line -split '\s+' | Where-Object { $_ })
  if ($parts.Count -ge 2) { $remoteHashes[$parts[1]] = $parts[0].ToLower() }
}
if (-not $remoteHashes.ContainsKey($remotePatch) -or $remoteHashes[$remotePatch] -ne $patchSha) {
  throw "remote patch hash mismatch at $remotePatch"
}
if (-not $remoteHashes.ContainsKey($remoteTest) -or $remoteHashes[$remoteTest] -ne $testSha) {
  throw "remote test hash mismatch at $remoteTest"
}
Write-Host "REMOTE_PATCH=$remotePatch"
Write-Host "REMOTE_TEST=$remoteTest"
Write-Host "PATCH_SHA256=$patchSha"
Write-Host "TEST_SHA256=$testSha"
Write-Host "AUTHORITY=$authority"
Write-Host "AUTHORITY_SHA256=$authoritySha"
