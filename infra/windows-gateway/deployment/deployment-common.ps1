# Shared, testable helpers for Phase 5.3 Windows deployment.
$ErrorActionPreference = "Stop"

function Get-FileHashLower {
    param([Parameter(Mandatory=$true)][string]$Path)
    return (Get-FileHash $Path -Algorithm SHA256).Hash.ToLower()
}

function Copy-VerifiedFiles {
    param(
        [Parameter(Mandatory=$true)]$Expected,
        [Parameter(Mandatory=$true)][string]$FromRoot,
        [Parameter(Mandatory=$true)][string]$ToRoot
    )
    foreach ($rel in $Expected.Keys) {
        $src = Join-Path $FromRoot $rel
        $dst = Join-Path $ToRoot $rel
        if (-not (Test-Path $src)) { throw "Missing staged file: $src" }
        New-Item -ItemType Directory -Force (Split-Path $dst) | Out-Null
        Copy-Item $src $dst -Force
        if ((Get-FileHashLower $dst) -ne $Expected[$rel]) { throw "Hash mismatch after copy: $rel" }
    }
}

# Native exit codes are authoritative: a launcher that prints "stopped" but returns
# nonzero is a failure, and piping to Out-Null must never swallow that code.
function Invoke-NativeChecked {
    param(
        [Parameter(Mandatory=$true)][string]$FilePath,
        [string[]]$Arguments = @(),
        [Parameter(Mandatory=$true)][string]$What
    )
    & $FilePath @Arguments
    $code = $LASTEXITCODE
    if ($code -ne 0) { throw "$What failed with native exit code $code" }
    return $code
}

# Gateway launcher must never inherit the caller's cwd: `python -m charlie...`
# resolves modules from cwd, so an unrelated directory breaks start/stop.
function Invoke-GatewayPython {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$Runtime,
        [Parameter(Mandatory=$true)][string[]]$Arguments,
        [Parameter(Mandatory=$true)][string]$What
    )
    if (-not (Test-Path $Python)) { throw "Gateway Python interpreter missing: $Python" }
    if (-not (Test-Path (Join-Path $Runtime "charlie\companion_launcher.py"))) {
        throw "Gateway launcher module missing under runtime: $Runtime"
    }
    $prevPath = $env:PYTHONPATH
    $prevCwd = (Get-Location).Path
    $sep = [System.IO.Path]::PathSeparator
    $newPath = $Runtime
    if ($prevPath) { $newPath = $newPath + $sep + $prevPath }
    $env:PYTHONPATH = $newPath
    try {
        Set-Location $Runtime
        Invoke-NativeChecked -FilePath $Python -Arguments $Arguments -What $What | Out-Null
    } finally {
        Set-Location $prevCwd
        $env:PYTHONPATH = $prevPath
    }
}

function Assert-GatewayLauncherImport {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$Runtime
    )
    Invoke-GatewayPython -Python $Python -Runtime $Runtime `
        -Arguments @("-B", "-c", "import charlie.companion_launcher") `
        -What "Gateway launcher import preflight"
}

function Invoke-GatewayLauncher {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$Runtime,
        [Parameter(Mandatory=$true)][ValidateSet("start", "stop")][string]$Action
    )
    Invoke-GatewayPython -Python $Python -Runtime $Runtime `
        -Arguments @("-B", "-m", "charlie.companion_launcher", $Action, "gateway") `
        -What "Gateway $Action"
}

function Invoke-CompanionLauncher {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$Runtime,
        [Parameter(Mandatory=$true)][ValidateSet("start", "stop")][string]$Action
    )
    Invoke-GatewayPython -Python $Python -Runtime $Runtime `
        -Arguments @("-B", "-m", "charlie.companion_launcher", $Action, "companion") `
        -What "Companion $Action"
}

# A release staging tree is accepted only after its own SHA-256 manifest has
# been verified. Development worktrees are never valid install sources, even
# when they happen to contain a copied manifest.
function Test-ReleaseStaging {
    param([Parameter(Mandatory=$true)][string]$ScriptRoot)
    $normalized = [System.IO.Path]::GetFullPath($ScriptRoot).TrimEnd('\')
    $devRoots = @(
        "D:\Charlie-Phase53\windows-worktree",
        "D:\Charlie-Phase53\ubuntu-worktree",
        "D:\Charlie-Phase53\ubuntu-canonical",
        "D:\Charlie-Phase53\phase54-dev-backups"
    )
    foreach ($dev in $devRoots) {
        if ($normalized.StartsWith([System.IO.Path]::GetFullPath($dev), [System.StringComparison]::OrdinalIgnoreCase)) {
            throw "Refusing to install from a development worktree: $normalized"
        }
    }
    $shaPath = Join-Path $ScriptRoot "SHA256SUMS.txt"
    if (-not (Test-Path $shaPath)) { throw "Verified release manifest missing: $shaPath" }
    $isWindowsTree = Test-Path (Join-Path $ScriptRoot "windows-phase54-manifest.json")
    $platform = if ($isWindowsTree) { "windows" } else { "ubuntu" }
    $required = if ($isWindowsTree) { @("staged-origin-check.py", "staged-consent-smoke.py", "deployment-common.ps1") } else { @() }
    $listed = @{}
    $section = ""
    foreach ($line in (Get-Content $shaPath)) {
        if ($line -match '/ windows') { $section = "windows" }
        elseif ($line -match '/ ubuntu') { $section = "ubuntu" }
        if ($section -eq $platform -and $line -match '^([0-9a-f]{64})  (.+)$') {
            $listed[$Matches[2]] = $Matches[1]
        }
    }
    foreach ($rel in $required) {
        if (-not $listed.ContainsKey($rel)) { throw "Required helper not in release manifest: $rel" }
        $p = Join-Path $ScriptRoot $rel
        if (-not (Test-Path $p)) { throw "Missing required helper: $p" }
        if ((Get-FileHashLower $p) -ne $listed[$rel]) { throw "Helper hash mismatch: $rel" }
    }
    # Verify every entry of this platform's manifest section: any drift is rejected.
    foreach ($rel in $listed.Keys) {
        $p = Join-Path $ScriptRoot ($rel -replace '/', '\')
        if (-not (Test-Path $p)) { throw "Missing manifest-listed file: $rel" }
        if ((Get-FileHashLower $p) -ne $listed[$rel]) { throw "Manifest hash mismatch: $rel" }
    }
    return $true
}

function Get-ComponentManifest {
    param(
        [Parameter(Mandatory=$true)][string]$ScriptRoot,
        [Parameter(Mandatory=$true)][ValidateSet("Gateway","Companion","Both")]$Component
    )
    $result = @()
    if ($Component -in @("Gateway", "Both")) {
        $gatewayPath = Join-Path $ScriptRoot "windows-gateway-manifest.json"
        if (-not (Test-Path $gatewayPath)) { throw "Missing gateway manifest: $gatewayPath" }
        foreach ($row in (Get-Content $gatewayPath -Raw | ConvertFrom-Json)) {
            $result += [pscustomobject]@{
                path = ($row.artifact -replace '/', '\'); sha256 = $row.sha256
                component = "Gateway"
            }
        }
    }
    if ($Component -in @("Companion", "Both")) {
        $companionPath = Join-Path $ScriptRoot "windows-phase54-manifest.json"
        if (-not (Test-Path $companionPath)) { throw "Missing companion manifest: $companionPath" }
        foreach ($row in (Get-Content $companionPath -Raw | ConvertFrom-Json)) {
            $result += [pscustomobject]@{
                path = ($row.artifact -replace '/', '\'); sha256 = $row.sha256
                component = "Companion"
            }
        }
    }
    return $result
}

function Get-GatewayProcesses {
    @(Get-CimInstance Win32_Process | Where-Object {
        $_.Name -eq "python.exe" -and $_.CommandLine -match "run\.py.*--device-gateway"
    })
}

function Assert-GatewayStopped {
    $alive = Get-GatewayProcesses
    if ($alive.Count -ne 0) { throw "Gateway still running before file replacement: $($alive.Count) process(es)" }
    $statusPath = Join-Path $env:LOCALAPPDATA "Charlie\device-gateway.status.json"
    if (Test-Path $statusPath) {
        $status = Get-Content $statusPath -Raw | ConvertFrom-Json
        if ($status.state -eq "connected") { throw "Gateway status still connected after stop" }
    }
}

# Verifies that each staged module is really the file in the staging tree
# (namespace packages have __file__=None) by spec-loading it from the exact
# staged path and requiring the resolved origin to equal the staged path.
# Supporting modules (e.g. charlie.rakozo) resolve from SupportPaths.
$CANDIDATE_MODULES = @(
    "charlie.consent_policy",
    "charlie.desktop.windows",
    "charlie.app_control",
    "charlie.native_executor",
    "charlie.device_gateway"
)

function Assert-ModuleOrigin {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$ModuleRoot,
        [string[]]$Modules = $CANDIDATE_MODULES,
        [string[]]$SupportPaths = @()
    )
    $support = @(($SupportPaths) + (($env:PYTHONPATH -split ";") | Where-Object { $_ }))
    $out = & $Python (Join-Path $PSScriptRoot "staged-origin-check.py") `
        ($ModuleRoot) ([string]::Join(";", $support)) ([string]::Join(";", $Modules)) 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0 -or $out -notmatch "ORIGIN_OK") {
        throw "Module origin check failed for: $($Modules -join ", ")`n$out"
    }
    return $out
}

function Invoke-PythonInRoot {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$ModuleRoot,
        [Parameter(Mandatory=$true)][string[]]$Arguments,
        [Parameter(Mandatory=$true)][string]$What,
        [string[]]$SupportPaths = @()
    )
    $prevPath = $env:PYTHONPATH
    $prevCwd = (Get-Location).Path
    $roots = @(($ModuleRoot) + ($SupportPaths))
    $pathSep = [System.IO.Path]::PathSeparator
    $newPath = [string]::Join($pathSep, $roots)
    if ($prevPath) { $newPath = $newPath + $pathSep + $prevPath }
    $env:PYTHONPATH = $newPath
    try {
        Set-Location $ModuleRoot
        Assert-ModuleOrigin -Python $Python -ModuleRoot $ModuleRoot -SupportPaths $SupportPaths
        Invoke-NativeChecked -FilePath $Python -Arguments $Arguments -What $What
    } finally {
        Set-Location $prevCwd
        $env:PYTHONPATH = $prevPath
    }
}

function Invoke-PythonCapture {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$ModuleRoot,
        [Parameter(Mandatory=$true)][string]$Code,
        [Parameter(Mandatory=$true)][string]$What,
        [string[]]$CodeArgs = @()
    )
    $prevPath = $env:PYTHONPATH
    $prevCwd = (Get-Location).Path
    $env:PYTHONPATH = $ModuleRoot
    try {
        Set-Location $ModuleRoot
        Assert-ModuleOrigin -Python $Python -ModuleRoot $ModuleRoot -Modules @() -SupportPaths @()
        $out = & $Python -c $Code @CodeArgs | Out-String
        $code = $LASTEXITCODE
        if ($code -ne 0) { throw "$What failed with native exit code $code" }
        return $out.Trim()
    } finally {
        Set-Location $prevCwd
        $env:PYTHONPATH = $prevPath
    }
}

function Invoke-StagedCompile {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$ModuleRoot,
        [Parameter(Mandatory=$true)][string[]]$Files
    )
    # Compile absolute paths from an explicitly pinned staging directory. Invoking
    # the script from an unrelated cwd must never compile a different worktree.
    $abs = @("-m", "py_compile") + @($Files | ForEach-Object {
        [System.IO.Path]::GetFullPath((Join-Path $ModuleRoot $_))
    })
    $prevCwd = (Get-Location).Path
    try {
        Set-Location $ModuleRoot
        Invoke-NativeChecked -FilePath $Python -Arguments $abs -What "Staged compile" | Out-Null
    } finally {
        Set-Location $prevCwd
    }
}

function Clear-OrphanedActivation {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$ModuleRoot,
        [Parameter(Mandatory=$true)][string]$PendingDir
    )
    # Each pending file carries one unique transaction id. Recovery revokes only
    # grants from that transaction, then removes only that file. Unrelated grants
    # and unrelated files are never touched.
    if (-not (Test-Path $PendingDir)) { return 0 }
    $recovered = 0
    $prevPath = $env:PYTHONPATH
    $prevCwd = (Get-Location).Path
    try {
        $env:PYTHONPATH = $ModuleRoot
        Set-Location $ModuleRoot
        foreach ($file in @(Get-ChildItem $PendingDir -Filter "*.json" -File)) {
            try {
                $pending = Get-Content $file.FullName -Raw | ConvertFrom-Json
                $txn = [string]$pending.txn
                if (-not $txn -or $txn -notmatch '^[A-Za-z0-9_-]{1,128}$') {
                    Write-Warning "Ignoring malformed pending activation file: $($file.Name)"
                    continue
                }
                Invoke-NativeChecked -FilePath $Python -Arguments @(
                    "-B", "-m", "charlie.consent_policy", "revoke-app-close",
                    "--activation-txn", $txn
                ) -What "Orphaned activation recovery" | Out-Null
                Remove-Item $file.FullName -Force
                $recovered++
                Write-Warning "Recovered orphaned activation transaction: $txn"
            } catch {
                Write-Error "Activation recovery failed for $($file.Name): $($_.Exception.Message)"
                throw
            }
        }
    } finally {
        Set-Location $prevCwd
        $env:PYTHONPATH = $prevPath
    }
    return $recovered
}

function Clear-OrphanedOwnerModeActivation {
    param(
        [Parameter(Mandatory=$true)][string]$Python,
        [Parameter(Mandatory=$true)][string]$ModuleRoot,
        [Parameter(Mandatory=$true)][string]$PendingDir
    )
    # The transaction id is written before granting and stored atomically inside
    # the authority. Recovery therefore revokes by txn even when the crash happened
    # after persistence but before authority_id was returned. An authority_id from
    # an older record is also revoked, so no format leaves an active orphan. Only
    # the matching computerControl authority and this one pending file are touched.
    if (-not (Test-Path $PendingDir)) { return 0 }
    $recovered = 0
    $prevPath = $env:PYTHONPATH
    $prevCwd = (Get-Location).Path
    try {
        $env:PYTHONPATH = $ModuleRoot
        Set-Location $ModuleRoot
        foreach ($file in @(Get-ChildItem $PendingDir -Filter "owner-mode-*.json" -File)) {
            try {
                $pending = Get-Content $file.FullName -Raw | ConvertFrom-Json
                $txn = [string]$pending.txn
                if ($txn -notmatch '^[A-Za-z0-9_-]{1,128}$') {
                    Write-Warning "Ignoring malformed Owner Mode pending file: $($file.Name)"
                    continue
                }
                Invoke-NativeChecked -FilePath $Python -Arguments @(
                    "-B", "-m", "charlie.consent_policy", "revoke-computer-control",
                    "--activation-txn", $txn
                ) -What "Orphaned Owner Mode recovery" | Out-Null
                $authorityId = [string]$pending.authority_id
                if ($authorityId -match '^[A-Za-z0-9_-]{1,128}$') {
                    Invoke-NativeChecked -FilePath $Python -Arguments @(
                        "-B", "-m", "charlie.consent_policy", "revoke-computer-control",
                        "--authority-id", $authorityId
                    ) -What "Orphaned Owner Mode recovery (authority id)" | Out-Null
                }
                Remove-Item $file.FullName -Force
                $recovered++
                Write-Warning "Recovered orphaned Owner Mode transaction: $txn"
            } catch {
                Write-Error "Owner Mode recovery failed for $($file.Name): $($_.Exception.Message)"
                throw
            }
        }
    } finally {
        Set-Location $prevCwd
        $env:PYTHONPATH = $prevPath
    }
    return $recovered
}
function Invoke-ControlledInstall {
    param(
        [Parameter(Mandatory=$true)]$Expected,
        [Parameter(Mandatory=$true)][string]$Stage,
        [Parameter(Mandatory=$true)][string]$Runtime,
        [Parameter(Mandatory=$true)][string]$Backup,
        [Parameter(Mandatory=$true)][scriptblock]$StopGateway,
        [Parameter(Mandatory=$true)][scriptblock]$StartGateway,
        [Parameter(Mandatory=$true)][scriptblock]$VerifyGateway,
        [Parameter(Mandatory=$true)][scriptblock]$VerifyStopped,
        [Parameter(Mandatory=$true)]$BackupExpected,
        [ref]$RecoveryStatus
    )
    # Stop success is not inferred from the exit code: the launcher can terminate
    # the Gateway and still return nonzero. Recovery is decided from actual state.
    $stopAttempted = $false
    $filesReplaced = $false
    $mutationStarted = $false
    try {
        $stopAttempted = $true
        & $StopGateway
        & $VerifyStopped
        $mutationStarted = $true  # any copy from here can have partially replaced runtime
        Copy-VerifiedFiles -Expected $Expected -FromRoot $Stage -ToRoot $Runtime
        $filesReplaced = $true
        & $StartGateway
        & $VerifyGateway
    } catch {
        $original = $_.Exception.Message
        $gatewayDown = $false
        if ($stopAttempted) {
            try { & $VerifyStopped; $gatewayDown = $true } catch { }
        }
        $recovered = $false
        $action = "not_attempted"
        try {
            if ($stopAttempted) {
                if (-not $gatewayDown) {
                    # A partial stop may leave processes alive; retry, then trust
                    # only the independent termination check — never the exit code.
                    try { & $StopGateway | Out-Null } catch { }
                    & $VerifyStopped | Out-Null
                }
                if ($filesReplaced -or $mutationStarted) {
                    # Even an interrupted copy may have changed some runtime files;
                    # restore all five backup files before restarting anything.
                    Copy-VerifiedFiles -Expected $BackupExpected -FromRoot $Backup -ToRoot $Runtime
                    $action = "files_restored_and_gateway_restarted"
                } else {
                    $action = "gateway_restarted"
                }
                & $StartGateway | Out-Null
                & $VerifyGateway | Out-Null
                $recovered = $true
            }
        } catch {
            $action = "recovery_failed"
            Write-Error "AUTOMATIC RECOVERY FAILED: $($_.Exception.Message)"
        }
        if ($RecoveryStatus) {
            $RecoveryStatus.Value = [pscustomobject]@{
                attempted=$stopAttempted; gateway_down_at_failure=$gatewayDown
                mutation_started=$mutationStarted; files_replaced=$filesReplaced
                action=$action; succeeded=$recovered; original_error=$original
            }
        }
        Write-Warning ("Deployment failed; recovery succeeded={0} ({1}) after: {2}" -f $recovered, $action, $original)
        throw  # rethrow the original exception unchanged
    }
}

function Invoke-ControlledRollback {
    param(
        [Parameter(Mandatory=$true)]$Expected,
        [Parameter(Mandatory=$true)][string]$BackupDir,
        [Parameter(Mandatory=$true)][string]$Runtime,
        [Parameter(Mandatory=$true)][scriptblock]$StopGateway,
        [Parameter(Mandatory=$true)][scriptblock]$StartGateway,
        [Parameter(Mandatory=$true)][scriptblock]$VerifyGateway,
        [Parameter(Mandatory=$true)][scriptblock]$VerifyStopped
    )
    # Manual rollback must never claim success unless all five expected files
    # independently match their backup hashes AND the Gateway is connected.
    $stopAttempted = $false
    $restoreOk = $false
    $restartOk = $false
    try {
        $stopAttempted = $true
        & $StopGateway
        & $VerifyStopped
        Copy-VerifiedFiles -Expected $Expected -FromRoot $BackupDir -ToRoot $Runtime
        $restoreOk = $true
        & $StartGateway
        & $VerifyGateway
        $restartOk = $true
        return [pscustomobject]@{ rollback_succeeded=$true; verified_files=$($Expected.Count); recovery_action="none"; gateway_connected=$true }
    } catch {
        $original = $_.Exception.Message
        $gatewayDown = $false
        if ($stopAttempted) {
            try { & $VerifyStopped; $gatewayDown = $true } catch { }
        }
        $recoveryAction = "none"
        if ($stopAttempted) {
            if (-not $gatewayDown) {
                try { & $StopGateway | Out-Null } catch { }
                & $VerifyStopped | Out-Null
            }
            try {
                Copy-VerifiedFiles -Expected $Expected -FromRoot $BackupDir -ToRoot $Runtime
                $restoreOk = $true
                Write-Warning "Rollback restoration recovered all five files (retry)."
            } catch {
                $restoreOk = $false
                Write-Warning "Rollback restoration failed during retry: $($_.Exception.Message)"
            }
            if ($restoreOk) {
                try {
                    & $StartGateway | Out-Null
                    & $VerifyGateway | Out-Null
                    $restartOk = $true
                    $recoveryAction = "restarted_and_verified"
                } catch {
                    $recoveryAction = "restart_failed"
                    Write-Warning "Rollback Gateway restart failed during retry: $($_.Exception.Message)"
                }
            } else {
                $recoveryAction = "restoration_failed"
            }
        }
        # Independent final verification: every expected file hash matches AND
        # the Gateway is independently verified connected before claiming success.
        $filesOk = $false
        if ($restoreOk) {
            $filesOk = $true
            foreach ($rel in $Expected.Keys) {
                $dst = Join-Path $Runtime $rel
                if (-not (Test-Path $dst) -or ((Get-FileHashLower $dst) -ne $Expected[$rel])) {
                    $filesOk = $false; break
                }
            }
        }
        $gatewayOk = $false
        if ($filesOk -and $restartOk) {
            try { & $VerifyGateway | Out-Null; $gatewayOk = $true } catch { $gatewayOk = $false }
        }
        if ($filesOk -and $gatewayOk) {
            return [pscustomobject]@{ rollback_succeeded=$true; verified_files=$($Expected.Count); recovery_action=$recoveryAction; gateway_connected=$true }
        }
        throw "$original (rollback_recovery=$recoveryAction files_ok=$filesOk gateway_ok=$gatewayOk)"
    }
    return [pscustomobject]@{ rollback_succeeded=$true; verified_files=$($Expected.Count); recovery_action="none"; gateway_connected=$true }
}

function Assert-InstallationBackup {
    param(
        [Parameter(Mandatory=$true)][string]$BackupDir,
        [string[]]$ExpectedPaths = @(
            "charlie\desktop\windows.py", "charlie\app_control.py",
            "charlie\native_executor.py", "charlie\device_gateway.py",
            "charlie\consent_policy.py"
        )
    )
    # Install backups are "phase53-appclose-<stamp>"; activation backups are
    # "phase53-appclose-activation-<stamp>" and must never restore runtime files.
    $name = Split-Path $BackupDir -Leaf
    if ($name -like "phase53-appclose-activation-*") {
        throw "Activation backup cannot be used as a runtime rollback source: $BackupDir"
    }
    # Positive identification is the five-file manifest with verified hashes;
    # discovery additionally restricts the name to phase53-appclose-*.
    $manifest = Join-Path $BackupDir "manifest.json"
    if (-not (Test-Path $manifest)) { throw "Missing installation manifest: $manifest" }
    $parsed = Get-Content $manifest -Raw | ConvertFrom-Json
    $rows = @($parsed)  # assign before wrapping: PS 5.1 wraps a pipeline array as one object
    if ($rows.Count -ne 5) {
        throw "Installation manifest must list exactly five files, found $($rows.Count)"
    }
    $expectedSet = @($ExpectedPaths | ForEach-Object { ([string]$_).Replace('\', '/') } | Sort-Object)
    $actualSet = @($rows | ForEach-Object { ([string]$_.path).Replace('\', '/') } | Sort-Object)
    if (($expectedSet -join ",") -ne ($actualSet -join ",")) {
        throw "Installation manifest paths do not match the five runtime files"
    }
    foreach ($row in $rows) {
        $sha = [string]$row.sha256
        if ($sha -notmatch '^[0-9a-f]{64}$') {
            throw "Invalid hash in installation manifest: $($row.path)"
        }
        $src = Join-Path $BackupDir ([string]$row.path)
        if (-not (Test-Path $src)) { throw "Missing backup file: $src" }
        if ((Get-FileHashLower $src) -ne $sha) {
            throw "Backup hash mismatch: $($row.path)"
        }
    }
    return $true
}

function Get-InstallationBackup {
    param(
        [string]$BackupsRoot = (Join-Path $env:LOCALAPPDATA "Charlie\backups"),
        [string[]]$ExpectedPaths = @(
            "charlie\desktop\windows.py", "charlie\app_control.py",
            "charlie\native_executor.py", "charlie\device_gateway.py",
            "charlie\consent_policy.py"
        )
    )
    if (-not (Test-Path $BackupsRoot)) { throw "Backups root missing: $BackupsRoot" }
    $candidates = @(Get-ChildItem $BackupsRoot -Directory | Where-Object {
        $_.Name -like "phase53-appclose-*" -and $_.Name -notlike "phase53-appclose-activation-*"
    } | Sort-Object Name -Descending)
    foreach ($candidate in $candidates) {
        try {
            Assert-InstallationBackup -BackupDir $candidate.FullName -ExpectedPaths $ExpectedPaths | Out-Null
            return $candidate.FullName
        } catch {
            Write-Warning "Skipping invalid installation backup $($candidate.Name): $($_.Exception.Message)"
            continue
        }
    }
    throw "No valid five-file installation backup found under $BackupsRoot"
}

function Backup-ConsentMetadata {
    param(
        [Parameter(Mandatory=$true)][string]$LiveLocalAppData,
        [Parameter(Mandatory=$true)][string]$BackupDir
    )
    $target = Join-Path $BackupDir "consent-metadata"
    New-Item -ItemType Directory -Force $target | Out-Null
    $rows = @()
    foreach ($name in @("consent.json", "consent-audit.jsonl")) {
        $src = Join-Path $LiveLocalAppData "Charlie\$name"
        if (-not (Test-Path $src)) { continue }
        $dst = Join-Path $target $name
        Copy-Item $src $dst -Force
        $rows += [pscustomobject]@{ name=$name; sha256=(Get-FileHashLower $dst) }
    }
    $rows | ConvertTo-Json -Depth 4 | Set-Content (Join-Path $target "manifest.json") -Encoding UTF8
    return $rows
}
