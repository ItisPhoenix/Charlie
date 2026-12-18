#requires -Version 5.1
<#
.SYNOPSIS
Records one manual Charlie scorecard row in bench/results.csv, or prints averages.

.DESCRIPTION
Manual bench for the owner's PC only; it refuses to run when CI is set and makes
no network calls. Reads the task list from bench/scorecard.md, prompts for any
field not supplied, and appends one deterministic CRLF row. -Summary prints the
row count and per-brain averages of success, wrong clicks and seconds; it does
not evaluate or claim the quality targets.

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

.PARAMETER Summary
Print row count and averages per brain without changing the CSV.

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

function Show-ResultsSummary {
    param([string]$Path)
    if (-not [System.IO.File]::Exists($Path)) {
        Write-Host ("Results file: {0} (not created yet)" -f $Path)
        Write-Host 'Rows: 0'
        Write-Host 'No rows to average. Quality targets are not evaluated here.'
        return
    }
    $lines = @([System.IO.File]::ReadAllLines($Path) | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
    if ($lines.Count -eq 0) {
        Write-Host ("Results file: {0} (empty)" -f $Path)
        Write-Host 'Rows: 0'
        Write-Host 'No rows to average. Quality targets are not evaluated here.'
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
        $rowCount++
    }
    Write-Host ("Results file: {0}" -f $Path)
    Write-Host ("Rows: {0}" -f $rowCount)
    if ($rowCount -eq 0) {
        Write-Host 'No rows to average. Quality targets are not evaluated here.'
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
    Write-Host 'Averages only. Quality targets are not evaluated or claimed by this mode.'
}

$resultsFile = Resolve-ResultsFile

if ($Summary) {
    Show-ResultsSummary $resultsFile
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
