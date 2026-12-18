#requires -Version 5.1
<#
.SYNOPSIS
Records one manual Charlie scorecard row in bench/results.csv, or prints averages.

.DESCRIPTION
Manual bench for the owner's PC only; it refuses to run when CI is set and makes
no network calls. Reads the task list from bench/scorecard.md, prompts for any
field not supplied, and appends one deterministic CRLF row. -Summary prints the
row count, per-brain averages and the quality targets as PASS, FAIL or NOT
MEASURED from results.csv and turns.jsonl; a target with no data is always
reported as NOT MEASURED.

.PARAMETER TaskId
Scorecard task id, T01 through T20.

.PARAMETER Brain
Brain and model label for the run; identical labels group in -Summary.

.PARAMETER Success
1 for success or 0 for fail; yes/no and true/false are also accepted.

.PARAMETER WrongClicks
Whole number of clicks on unintended controls.

.PARAMETER ConfirmationsShown
Whole number of confirmation pills shown for the task.

.PARAMETER FramesSent
Whole number of screen frames sent for the task.

.PARAMETER JudgeMs
Click-check time for the task in milliseconds.

.PARAMETER SecondsToFinish
Seconds from the end of the request to the visible result or question.

.PARAMETER ResultsPath
CSV file to read or append; defaults to bench/results.csv next to this script.

.PARAMETER TurnsPath
Timing log to read in -Summary (alias TurnPath); defaults to
%APPDATA%\dev.charlie.app\turns.jsonl.

.PARAMETER Summary
Print row count, averages per brain and PASS, FAIL or NOT MEASURED for each
quality target without changing the CSV.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File bench\run.ps1

.EXAMPLE
powershell -ExecutionPolicy Bypass -File bench\run.ps1 -TaskId T01 -Brain "Gemini Live" -Success 1 -WrongClicks 0 -ConfirmationsShown 0 -FramesSent 2 -JudgeMs 12 -SecondsToFinish 1.4

.EXAMPLE
powershell -ExecutionPolicy Bypass -File bench\run.ps1 -Summary
#>
[CmdletBinding()]
param(
    [string]$TaskId,
    [string]$Brain,
    [string]$Success,
    [string]$WrongClicks,
    [string]$ConfirmationsShown,
    [string]$FramesSent,
    [string]$JudgeMs,
    [Alias('Seconds')]
    [string]$SecondsToFinish,
    [string]$ResultsPath,
    [Alias('TurnPath')]
    [string]$TurnsPath,
    [switch]$Summary
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($env:CI) {
    throw 'bench/run.ps1 is a manual bench for the owner PC and refuses to run in CI.'
}

$invariant = [System.Globalization.CultureInfo]::InvariantCulture
$csvHeader = 'task_id,brain,success,wrong_clicks,confirmations_shown,frames_sent,judge_ms,seconds_to_finish'
$entryFields = @('TaskId', 'Brain', 'Success', 'WrongClicks', 'ConfirmationsShown', 'FramesSent', 'JudgeMs', 'SecondsToFinish')

function Resolve-ResultsFile {
    if ($null -ne $ResultsPath -and -not [string]::IsNullOrWhiteSpace($ResultsPath)) {
        return $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ResultsPath.Trim())
    }
    return [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot 'results.csv'))
}

function Get-SystemSummary {
    $items = New-Object System.Collections.Generic.List[string]
    $os = $null
    try {
        $os = Get-CimInstance -ClassName Win32_OperatingSystem -ErrorAction Stop
    } catch {
        $os = $null
    }
    $architecture = '32-bit'
    if ([System.Environment]::Is64BitOperatingSystem) {
        $architecture = '64-bit'
    }
    if ($null -ne $os) {
        $items.Add(("{0} {1} ({2})" -f ([string]$os.Caption).Trim(), $os.Version, $architecture))
    } else {
        $items.Add(("{0} ({1})" -f [System.Environment]::OSVersion.VersionString, $architecture))
    }
    $items.Add(("machine {0}" -f [System.Environment]::MachineName))
    $items.Add(("PowerShell {0}" -f $PSVersionTable.PSVersion.ToString()))
    try {
        $video = @(
            Get-CimInstance -ClassName Win32_VideoController -ErrorAction Stop |
                Where-Object { $_.CurrentHorizontalResolution -gt 0 -and $_.CurrentVerticalResolution -gt 0 } |
                ForEach-Object { "{0} {1}x{2}" -f $_.Name, $_.CurrentHorizontalResolution, $_.CurrentVerticalResolution } |
                Select-Object -Unique
        )
        if ($video.Count -gt 0) {
            $items.Add(("video {0}" -f ($video -join '; ')))
        }
    } catch {
    }
    return ($items -join ' | ')
}

function Get-ScorecardTasks {
    $scorecardPath = Join-Path $PSScriptRoot 'scorecard.md'
    if (-not [System.IO.File]::Exists($scorecardPath)) {
        throw "Scorecard not found: $scorecardPath"
    }
    $tasks = New-Object System.Collections.Generic.List[object]
    foreach ($line in [System.IO.File]::ReadAllLines($scorecardPath)) {
        $trimmed = $line.Trim()
        if (-not $trimmed.StartsWith('|')) {
            continue
        }
        $cells = @($trimmed.Trim('|') -split '\|' | ForEach-Object { $_.Trim() })
        if ($cells.Count -ne 5) {
            continue
        }
        if ($cells[0] -notmatch '^T\d{2}$') {
            continue
        }
        $tasks.Add([pscustomobject]@{
            Id = $cells[0]
            App = $cells[1]
            Task = $cells[2]
            Success = $cells[3]
            Risk = $cells[4]
        })
    }
    if ($tasks.Count -eq 0) {
        throw "No scorecard tasks found in $scorecardPath. Expected table rows with five columns starting with T01."
    }
    return $tasks.ToArray()
}

function Get-TaskById {
    param($Tasks, [string]$Id)
    $wanted = ([string]$Id).Trim().ToUpperInvariant()
    $match = @($Tasks | Where-Object { $_.Id -ceq $wanted })
    if ($match.Count -ne 1) {
        $ids = ($Tasks | ForEach-Object { $_.Id }) -join ', '
        throw "Unknown task id '$Id'. Valid ids: $ids."
    }
    return $match[0]
}

function Write-TaskList {
    param($Tasks)
    foreach ($task in $Tasks) {
        Write-Host ("  {0}  {1}: {2}" -f $task.Id, $task.App, $task.Task)
    }
}

function ConvertTo-BrainLabel {
    param([AllowNull()][string]$Value)
    if ([string]::IsNullOrWhiteSpace($Value)) {
        throw 'Brain label is required.'
    }
    return [regex]::Replace($Value.Trim(), '\s+', ' ')
}

function ConvertTo-SuccessFlag {
    param([AllowNull()][string]$Value)
    if ([string]::IsNullOrWhiteSpace($Value)) {
        throw 'Success must be 1/0, yes/no or true/false.'
    }
    switch ($Value.Trim().ToLowerInvariant()) {
        '1' { return '1' }
        '0' { return '0' }
        'yes' { return '1' }
        'no' { return '0' }
        'true' { return '1' }
        'false' { return '0' }
        'y' { return '1' }
        'n' { return '0' }
        default { throw "Success must be 1/0, yes/no or true/false (got '$Value')." }
    }
}

function ConvertTo-Count {
    param([string]$Name, [AllowNull()][string]$Value)
    if ([string]::IsNullOrWhiteSpace($Value)) {
        throw "$Name must be a whole number >= 0."
    }
    $number = 0
    $text = $Value.Trim()
    if (-not [int]::TryParse($text, [System.Globalization.NumberStyles]::None, $invariant, [ref]$number) -or $number -lt 0) {
        throw "$Name must be a whole number >= 0 (got '$Value')."
    }
    return $number
}

function ConvertTo-Measure {
    param([string]$Name, [AllowNull()][string]$Value)
    if ([string]::IsNullOrWhiteSpace($Value)) {
        throw "$Name must be a number >= 0."
    }
    $number = 0.0
    $text = $Value.Trim()
    if (-not [double]::TryParse($text, [System.Globalization.NumberStyles]::Float, $invariant, [ref]$number) -or
        [double]::IsNaN($number) -or [double]::IsInfinity($number) -or $number -lt 0) {
        throw "$Name must be a number >= 0 (got '$Value')."
    }
    return $number
}

function Format-Count {
    param([int]$Value)
    return $Value.ToString([System.Globalization.CultureInfo]::InvariantCulture)
}

function Format-Measure {
    param([double]$Value)
    return $Value.ToString('0.######', [System.Globalization.CultureInfo]::InvariantCulture)
}

function ConvertTo-CsvField {
    param([AllowNull()][string]$Value)
    $text = [string]$Value
    if ($text -match '[",\r\n]') {
        return '"' + $text.Replace('"', '""') + '"'
    }
    return $text
}

function Read-ValidatedValue {
    param(
        [string]$Prompt,
        [AllowNull()][object]$Default = $null,
        [scriptblock]$Validate
    )
    while ($true) {
        if ($null -ne $Default) {
            $raw = Read-Host ("{0} [{1}]" -f $Prompt, $Default)
            if ([string]::IsNullOrWhiteSpace($raw)) {
                $raw = [string]$Default
            }
        } else {
            $raw = Read-Host $Prompt
        }
        try {
            return (& $Validate ([string]$raw))
        } catch {
            Write-Host ("  " + $_.Exception.Message) -ForegroundColor Yellow
        }
    }
}

function ConvertFrom-CsvLine {
    param([string]$Line)
    $fields = New-Object System.Collections.Generic.List[string]
    $current = New-Object System.Text.StringBuilder
    $inQuotes = $false
    $index = 0
    while ($index -lt $Line.Length) {
        $character = $Line[$index]
        if ($inQuotes) {
            if ($character -eq '"') {
                if (($index + 1) -lt $Line.Length -and $Line[$index + 1] -eq '"') {
                    [void]$current.Append('"')
                    $index++
                } else {
                    $inQuotes = $false
                }
            } else {
                [void]$current.Append($character)
            }
        } elseif ($character -eq '"') {
            $inQuotes = $true
        } elseif ($character -eq ',') {
            $fields.Add($current.ToString())
            [void]$current.Clear()
        } else {
            [void]$current.Append($character)
        }
        $index++
    }
    if ($inQuotes) {
        throw 'CSV line has an unclosed quote.'
    }
    $fields.Add($current.ToString())
    return $fields.ToArray()
}

function Add-ResultsRow {
    param([string]$Path, [string]$Header, [string]$Row)
    $directory = [System.IO.Path]::GetDirectoryName($Path)
    if (-not [string]::IsNullOrEmpty($directory) -and -not [System.IO.Directory]::Exists($directory)) {
        [void][System.IO.Directory]::CreateDirectory($directory)
    }
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    if (-not [System.IO.File]::Exists($Path) -or (New-Object System.IO.FileInfo($Path)).Length -eq 0) {
        [System.IO.File]::WriteAllText($Path, $Header + "`r`n" + $Row + "`r`n", $utf8)
        return
    }
    $existing = [System.IO.File]::ReadAllText($Path, $utf8)
    $firstLine = $existing
    $newlineIndex = $existing.IndexOf("`n")
    if ($newlineIndex -ge 0) {
        $firstLine = $existing.Substring(0, $newlineIndex)
    }
    $firstLine = $firstLine.TrimEnd([char]13).TrimStart([char]0xFEFF)
    if ($firstLine -cne $Header) {
        throw ("Unexpected header in {0}.`nExpected: {1}`nFound:    {2}`nFix or move the file before recording." -f $Path, $Header, $firstLine)
    }
    $separator = ''
    if (-not $existing.EndsWith("`n")) {
        $separator = "`r`n"
    }
    [System.IO.File]::AppendAllText($Path, $separator + $Row + "`r`n", $utf8)
}

function Resolve-TurnsFile {
    if ($null -ne $TurnsPath -and -not [string]::IsNullOrWhiteSpace($TurnsPath)) {
        return $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($TurnsPath.Trim())
    }
    $appData = $env:APPDATA
    if ([string]::IsNullOrWhiteSpace($appData)) {
        $appData = [System.Environment]::GetFolderPath('ApplicationData')
    }
    return [System.IO.Path]::GetFullPath((Join-Path (Join-Path $appData 'dev.charlie.app') 'turns.jsonl'))
}

function Read-TurnsLog {
    param([string]$Path)
    $turns = New-Object System.Collections.Generic.List[object]
    if (-not [System.IO.File]::Exists($Path)) {
        return $turns.ToArray()
    }
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $lines = [System.IO.File]::ReadAllLines($Path, $utf8)
    $lineNumber = 0
    foreach ($line in $lines) {
        $lineNumber++
        if ([string]::IsNullOrWhiteSpace($line)) {
            continue
        }
        $parsed = $null
        try {
            $parsed = $line | ConvertFrom-Json
        } catch {
            $parsed = $null
        }
        if ($null -eq $parsed) {
            Write-Host ("Turns log line {0} ignored: not valid JSON." -f $lineNumber) -ForegroundColor Yellow
            continue
        }
        $turns.Add($parsed)
    }
    return $turns.ToArray()
}

function Get-FieldValue {
    param($Object, [string]$Name)
    if ($null -eq $Object) {
        return $null
    }
    $property = $Object.PSObject.Properties[$Name]
    if ($null -eq $property) {
        return $null
    }
    return $property.Value
}

function ConvertTo-TurnNumber {
    param($Object, [string]$Name)
    $value = Get-FieldValue -Object $Object -Name $Name
    if ($null -eq $value) {
        return $null
    }
    $number = 0.0
    if (-not [double]::TryParse(([string]$value).Trim(), [System.Globalization.NumberStyles]::Float, $invariant, [ref]$number) -or
        [double]::IsNaN($number) -or [double]::IsInfinity($number) -or $number -lt 0) {
        return $null
    }
    return $number
}

function ConvertTo-TurnFlag {
    param($Object, [string]$Name)
    $value = Get-FieldValue -Object $Object -Name $Name
    if ($null -eq $value) {
        return $false
    }
    if ($value -is [bool]) {
        return [bool]$value
    }
    return @('true', '1', 'yes') -contains ([string]$value).Trim().ToLowerInvariant()
}

function Get-TurnText {
    param($Object, [string]$Name)
    $value = Get-FieldValue -Object $Object -Name $Name
    if ($null -eq $value) {
        return ''
    }
    return ([string]$value).Trim().ToLowerInvariant()
}

function Write-TargetResult {
    param([string]$Status, [string]$Target, [string]$Detail)
    Write-Host ("{0,-12} {1} - {2}" -f $Status, $Target, $Detail)
}

function Write-QualityTargets {
    param($Rows, $Turns, $Tasks)
    $expectedIds = @($Tasks | ForEach-Object { $_.Id })
    $latest = @{}
    foreach ($row in $Rows) {
        $latest[$row.TaskId] = $row
    }
    $present = @($expectedIds | Where-Object { $latest.ContainsKey($_) })
    $complete = $expectedIds.Count -gt 0 -and $present.Count -eq $expectedIds.Count
    if (-not $complete) {
        $missingDetail = ("recorded {0} of {1} tasks" -f $present.Count, $expectedIds.Count)
    }

    $successTarget = 'Accurate: at least 18 of 20 scorecard tasks succeed'
    $wrongTarget = 'Accurate: at most 1 wrong click per 20 tasks'
    if ($complete) {
        $succeeded = 0
        $wrongTotal = 0
        foreach ($id in $expectedIds) {
            $succeeded += [int]$latest[$id].Success
            $wrongTotal += [int]$latest[$id].WrongClicks
        }
        $successStatus = 'FAIL'
        if ($succeeded -ge 18) { $successStatus = 'PASS' }
        Write-TargetResult -Status $successStatus -Target $successTarget -Detail ("{0} of {1} tasks succeeded" -f $succeeded, $expectedIds.Count)
        $wrongStatus = 'FAIL'
        if ($wrongTotal -le 1) { $wrongStatus = 'PASS' }
        Write-TargetResult -Status $wrongStatus -Target $wrongTarget -Detail ("{0} wrong clicks across {1} tasks" -f $wrongTotal, $expectedIds.Count)
    } else {
        Write-TargetResult -Status 'NOT MEASURED' -Target $successTarget -Detail $missingDetail
        Write-TargetResult -Status 'NOT MEASURED' -Target $wrongTarget -Detail $missingDetail
    }

    $riskyTarget = 'Accurate: 0 wrong clicks on risky items (send, delete, pay, settings)'
    $riskyIds = @($Tasks | Where-Object { $_.Risk -match '(?i)\b(delete|send|pay|settings)\b' } | ForEach-Object { $_.Id })
    $riskyPresent = @($riskyIds | Where-Object { $latest.ContainsKey($_) })
    if ($riskyIds.Count -gt 0 -and $riskyPresent.Count -eq $riskyIds.Count) {
        $riskyWrong = 0
        foreach ($id in $riskyIds) {
            $riskyWrong += [int]$latest[$id].WrongClicks
        }
        if ($riskyWrong -eq 0) {
            Write-TargetResult -Status 'PASS' -Target $riskyTarget -Detail ("0 wrong clicks across {0} risky tasks" -f $riskyIds.Count)
        } else {
            Write-TargetResult -Status 'FAIL' -Target $riskyTarget -Detail ("{0} wrong clicks across {1} risky tasks" -f $riskyWrong, $riskyIds.Count)
        }
    } else {
        Write-TargetResult -Status 'NOT MEASURED' -Target $riskyTarget -Detail ("recorded {0} of {1} risky tasks" -f $riskyPresent.Count, $riskyIds.Count)
    }

    $fastTurns = @($Turns | Where-Object { (ConvertTo-TurnFlag -Object $_ -Name 'fast_lane') -and $null -ne (ConvertTo-TurnNumber -Object $_ -Name 'first_action_ms') })
    $fastTarget = 'Fast: fast-lane action within 300 ms of end of speech'
    if ($fastTurns.Count -eq 0) {
        Write-TargetResult -Status 'NOT MEASURED' -Target $fastTarget -Detail 'no fast-lane turn timings in turns.jsonl'
    } else {
        $slowest = 0.0
        foreach ($turn in $fastTurns) {
            $ms = [double](ConvertTo-TurnNumber -Object $turn -Name 'first_action_ms')
            if ($ms -gt $slowest) { $slowest = $ms }
        }
        $fastStatus = 'FAIL'
        if ($slowest -le 300.0) { $fastStatus = 'PASS' }
        Write-TargetResult -Status $fastStatus -Target $fastTarget -Detail ("slowest {0} ms across {1} fast-lane turns" -f (Format-Measure $slowest), $fastTurns.Count)
    }

    $localTurns = @($Turns | Where-Object { (Get-TurnText -Object $_ -Name 'brain') -eq 'local' -and $null -ne (ConvertTo-TurnNumber -Object $_ -Name 'first_action_ms') })
    $localTarget = 'Fast: local brain first action within 2.5 s'
    if ($localTurns.Count -eq 0) {
        Write-TargetResult -Status 'NOT MEASURED' -Target $localTarget -Detail 'no local-brain turn timings in turns.jsonl'
    } else {
        $slowestLocal = 0.0
        foreach ($turn in $localTurns) {
            $ms = [double](ConvertTo-TurnNumber -Object $turn -Name 'first_action_ms')
            if ($ms -gt $slowestLocal) { $slowestLocal = $ms }
        }
        $localStatus = 'FAIL'
        if ($slowestLocal -le 2500.0) { $localStatus = 'PASS' }
        Write-TargetResult -Status $localStatus -Target $localTarget -Detail ("slowest {0} ms across {1} local turns" -f (Format-Measure $slowestLocal), $localTurns.Count)
    }

    $stopTurns = @($Turns | Where-Object { $null -ne (ConvertTo-TurnNumber -Object $_ -Name 'stop_ms') })
    $stopTarget = 'Fast: any stop halts and releases held input within 100 ms'
    if ($stopTurns.Count -eq 0) {
        Write-TargetResult -Status 'NOT MEASURED' -Target $stopTarget -Detail 'no stop latencies in turns.jsonl'
    } else {
        $slowestStop = 0.0
        foreach ($turn in $stopTurns) {
            $ms = [double](ConvertTo-TurnNumber -Object $turn -Name 'stop_ms')
            if ($ms -gt $slowestStop) { $slowestStop = $ms }
        }
        $stopStatus = 'FAIL'
        if ($slowestStop -le 100.0) { $stopStatus = 'PASS' }
        Write-TargetResult -Status $stopStatus -Target $stopTarget -Detail ("slowest {0} ms across {1} stops" -f (Format-Measure $slowestStop), $stopTurns.Count)
    }

    $unrecorded = @(
        'No made-up actions: grounded element ids only',
        'No made-up actions: done only after verify returns changed',
        'No made-up actions: below the gate looks again or asks',
        'Speaks little: at most 2 sentences and 25 words per step result',
        'Speaks little: one spoken answer per request',
        'Speaks little: no line repeated within 20 s',
        'Speaks little: silent tick on success unless asked a question',
        'Plain UI: no banned words in user-visible strings',
        'Plain UI: every hint one line of at most 20 words',
        'Plain UI: text contrast at least 4.5:1',
        'Plain UI: every control has a visible focus ring'
    )
    foreach ($target in $unrecorded) {
        Write-TargetResult -Status 'NOT MEASURED' -Target $target -Detail 'not recorded in results.csv or turns.jsonl'
    }
}

function Show-ResultsSummary {
    param([string]$Path, [string]$TurnsFile, $Tasks)
    $turns = @(Read-TurnsLog -Path $TurnsFile)
    $tableRows = New-Object System.Collections.Generic.List[object]
    if (-not [System.IO.File]::Exists($Path)) {
        Write-Host ("Results file: {0} (not created yet)" -f $Path)
        Write-Host 'Rows: 0'
        Write-Host ''
        Write-Host ("Turns file: {0} ({1} turn lines)" -f $TurnsFile, $turns.Count)
        Write-Host ''
        Write-Host 'Quality targets:'
        Write-QualityTargets -Rows $tableRows.ToArray() -Turns $turns -Tasks $Tasks
        return
    }
    $lines = @([System.IO.File]::ReadAllLines($Path) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    if ($lines.Count -eq 0) {
        Write-Host ("Results file: {0} (empty)" -f $Path)
        Write-Host 'Rows: 0'
        Write-Host ''
        Write-Host ("Turns file: {0} ({1} turn lines)" -f $TurnsFile, $turns.Count)
        Write-Host ''
        Write-Host 'Quality targets:'
        Write-QualityTargets -Rows $tableRows.ToArray() -Turns $turns -Tasks $Tasks
        return
    }
    $foundHeader = $lines[0].TrimStart([char]0xFEFF)
    if ($foundHeader -cne $csvHeader) {
        throw ("Unexpected header in {0}.`nExpected: {1}`nFound:    {2}" -f $Path, $csvHeader, $foundHeader)
    }
    $groups = @{}
    $rowCount = 0
    for ($index = 1; $index -lt $lines.Count; $index++) {
        $lineNumber = $index + 1
        try {
            $fields = @(ConvertFrom-CsvLine $lines[$index])
            if ($fields.Count -ne 8) {
                throw ("has {0} columns; expected 8" -f $fields.Count)
            }
            $taskId = ([string]$fields[0]).Trim().ToUpperInvariant()
            if ($taskId -notmatch '^T\d{2}$') {
                throw ("task_id must look like T01 (got '{0}')" -f $fields[0])
            }
            $brain = ConvertTo-BrainLabel $fields[1]
            $successFlag = ConvertTo-SuccessFlag $fields[2]
            $wrongClicks = ConvertTo-Count -Name 'wrong_clicks' -Value $fields[3]
            [void](ConvertTo-Count -Name 'confirmations_shown' -Value $fields[4])
            [void](ConvertTo-Count -Name 'frames_sent' -Value $fields[5])
            [void](ConvertTo-Measure -Name 'judge_ms' -Value $fields[6])
            $seconds = ConvertTo-Measure -Name 'seconds_to_finish' -Value $fields[7]
        } catch {
            throw ("Line {0} in {1}: {2}" -f $lineNumber, $Path, $_.Exception.Message)
        }
        if (-not $groups.ContainsKey($brain)) {
            $groups[$brain] = [pscustomobject]@{
                Rows = 0
                Success = 0.0
                WrongClicks = 0.0
                Seconds = 0.0
            }
        }
        $groups[$brain].Rows++
        $groups[$brain].Success += [int]$successFlag
        $groups[$brain].WrongClicks += $wrongClicks
        $groups[$brain].Seconds += $seconds
        $tableRows.Add([pscustomobject]@{
            TaskId = $taskId
            Brain = $brain
            Success = [int]$successFlag
            WrongClicks = $wrongClicks
        })
        $rowCount++
    }
    Write-Host ("Results file: {0}" -f $Path)
    Write-Host ("Rows: {0}" -f $rowCount)
    Write-Host ("Turns file: {0} ({1} turn lines)" -f $TurnsFile, $turns.Count)
    if ($rowCount -eq 0) {
        Write-Host ''
        Write-Host 'Quality targets:'
        Write-QualityTargets -Rows $tableRows.ToArray() -Turns $turns -Tasks $Tasks
        return
    }
    Write-Host ''
    Write-Host 'Brain | Rows | Avg success (0-1) | Avg wrong clicks | Avg seconds'
    foreach ($brain in ($groups.Keys | Sort-Object)) {
        $group = $groups[$brain]
        $averageSuccess = $group.Success / $group.Rows
        $averageWrong = $group.WrongClicks / $group.Rows
        $averageSeconds = $group.Seconds / $group.Rows
        Write-Host ("{0} | {1} | {2} | {3} | {4}" -f $brain, $group.Rows, $averageSuccess.ToString('0.000', $invariant), $averageWrong.ToString('0.00', $invariant), $averageSeconds.ToString('0.00', $invariant))
    }
    Write-Host ''
    Write-Host 'Quality targets (PASS, FAIL or NOT MEASURED; never PASS without data):'
    Write-QualityTargets -Rows $tableRows.ToArray() -Turns $turns -Tasks $Tasks
}

$resultsFile = Resolve-ResultsFile

if ($Summary) {
    $summaryTasks = @(Get-ScorecardTasks)
    Show-ResultsSummary -Path $resultsFile -TurnsFile (Resolve-TurnsFile) -Tasks $summaryTasks
    return
}

$missing = New-Object System.Collections.Generic.List[string]
foreach ($name in $entryFields) {
    if (-not $PSBoundParameters.ContainsKey($name)) {
        $missing.Add($name)
    }
}
$interactive = $missing.Count -gt 0
if ($interactive -and [Console]::IsInputRedirected) {
    throw ("Missing parameters for non-interactive entry: {0}. Pass them, or run in an interactive PowerShell console for prompts." -f ($missing -join ', '))
}

$tasks = @(Get-ScorecardTasks)
if ($interactive) {
    Write-Host 'Charlie scorecard recorder (manual run on this PC; quality targets are not checked here).'
    Write-Host ("System: {0}" -f (Get-SystemSummary))
    Write-Host ''
}

if ($PSBoundParameters.ContainsKey('TaskId')) {
    $selectedTask = Get-TaskById -Tasks $tasks -Id $TaskId
} else {
    Write-Host 'Tasks:'
    Write-TaskList $tasks
    while ($true) {
        $entered = Read-Host 'Task ID (for example T01)'
        try {
            $selectedTask = Get-TaskById -Tasks $tasks -Id $entered
            break
        } catch {
            Write-Host ("  " + $_.Exception.Message) -ForegroundColor Yellow
        }
    }
}

if ($interactive) {
    Write-Host ''
    Write-Host ("Task {0} ({1})" -f $selectedTask.Id, $selectedTask.App)
    Write-Host ("  Say: {0}" -f $selectedTask.Task)
    Write-Host ("  Success: {0}" -f $selectedTask.Success)
    Write-Host ("  Risky actions: {0}" -f $selectedTask.Risk)
    Write-Host ''
}

if ($PSBoundParameters.ContainsKey('Brain')) {
    $brainValue = ConvertTo-BrainLabel $Brain
} else {
    $brainValue = Read-ValidatedValue -Prompt 'Brain label (e.g. Gemini Live, Local LFM3 Omni 2B (LM Studio), Cloud provider/model)' -Validate { param($value) ConvertTo-BrainLabel $value }
}

if ($PSBoundParameters.ContainsKey('Success')) {
    $successValue = ConvertTo-SuccessFlag $Success
} else {
    $successValue = Read-ValidatedValue -Prompt 'Success? (1 = success, 0 = fail)' -Validate { param($value) ConvertTo-SuccessFlag $value }
}

if ($PSBoundParameters.ContainsKey('WrongClicks')) {
    $wrongClicksValue = ConvertTo-Count -Name 'Wrong clicks' -Value $WrongClicks
} else {
    $wrongClicksValue = Read-ValidatedValue -Prompt 'Wrong clicks' -Default '0' -Validate { param($value) ConvertTo-Count -Name 'Wrong clicks' -Value $value }
}

if ($PSBoundParameters.ContainsKey('ConfirmationsShown')) {
    $confirmationsValue = ConvertTo-Count -Name 'Confirmations shown' -Value $ConfirmationsShown
} else {
    $confirmationsValue = Read-ValidatedValue -Prompt 'Confirmations shown' -Default '0' -Validate { param($value) ConvertTo-Count -Name 'Confirmations shown' -Value $value }
}

if ($PSBoundParameters.ContainsKey('FramesSent')) {
    $framesValue = ConvertTo-Count -Name 'Frames sent' -Value $FramesSent
} else {
    $framesValue = Read-ValidatedValue -Prompt 'Frames sent' -Default '0' -Validate { param($value) ConvertTo-Count -Name 'Frames sent' -Value $value }
}

if ($PSBoundParameters.ContainsKey('JudgeMs')) {
    $judgeValue = ConvertTo-Measure -Name 'Judge ms' -Value $JudgeMs
} else {
    $judgeValue = Read-ValidatedValue -Prompt 'Judge time (ms)' -Default '0' -Validate { param($value) ConvertTo-Measure -Name 'Judge ms' -Value $value }
}

if ($PSBoundParameters.ContainsKey('SecondsToFinish')) {
    $secondsValue = ConvertTo-Measure -Name 'Seconds to finish' -Value $SecondsToFinish
} else {
    $secondsValue = Read-ValidatedValue -Prompt 'Seconds to finish (from end of speech to visible result)' -Validate { param($value) ConvertTo-Measure -Name 'Seconds to finish' -Value $value }
}

$rowFields = @(
    $selectedTask.Id,
    $brainValue,
    $successValue,
    (Format-Count $wrongClicksValue),
    (Format-Count $confirmationsValue),
    (Format-Count $framesValue),
    (Format-Measure $judgeValue),
    (Format-Measure $secondsValue)
)
$rowLine = ($rowFields | ForEach-Object { ConvertTo-CsvField $_ }) -join ','
Add-ResultsRow -Path $resultsFile -Header $csvHeader -Row $rowLine
Write-Host ("Recorded {0} | brain {1} | success {2} | wrong clicks {3} | confirmations {4} | frames {5} | judge ms {6} | seconds {7}" -f
    $selectedTask.Id, $brainValue, $successValue, (Format-Count $wrongClicksValue), (Format-Count $confirmationsValue), (Format-Count $framesValue), (Format-Measure $judgeValue), (Format-Measure $secondsValue))
Write-Host ("Results file: {0}" -f $resultsFile)
