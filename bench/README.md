# Charlie bench

Manual scorecard for the quality targets on the owner's PC. Run it by hand from PowerShell; never in CI. Nothing here makes network calls.

## Files

- `scorecard.md` - the 20 tasks, setup, success definitions, scoring notes and quality targets.
- `run.ps1` - interactive or prefilled recorder for `results.csv`, plus `-Summary`.
- `results.csv` - local run output written by `run.ps1`. It is not part of the scorecard and should not be committed.

## Run

From PowerShell on the test PC:

```powershell
powershell -ExecutionPolicy Bypass -File bench\run.ps1
```

The script shows the system details (OS, machine, video, PowerShell version) and the task list, then walks through one row. Read the chosen task in `scorecard.md`, run it in Charlie, and answer the prompts. Use the same `-Brain` label for every row of one run so `-Summary` groups them.

Record one row non-interactively by passing every field:

```powershell
powershell -ExecutionPolicy Bypass -File bench\run.ps1 -TaskId T01 -Brain "Gemini Live" -Success 1 -WrongClicks 0 -ConfirmationsShown 0 -FramesSent 2 -JudgeMs 12 -SecondsToFinish 1.4
```

Show row count and averages per brain:

```powershell
powershell -ExecutionPolicy Bypass -File bench\run.ps1 -Summary
```

`-Summary` averages only. It does not evaluate quality targets and never claims a target is met. Evaluating targets from `results.csv` and `%APPDATA%\dev.charlie.app\turns.jsonl` belongs to the later quality-gate work; `run.ps1` does not read the timing log yet.

`-ResultsPath <path>` reads or writes a different CSV file. The script creates the header when the file is missing or empty and appends one CRLF-terminated row per recording. It refuses to append to a file with a different header or to run when `CI` is set.

## Columns in `bench/results.csv`

Header: `task_id,brain,success,wrong_clicks,confirmations_shown,frames_sent,judge_ms,seconds_to_finish`

- `task_id` - scorecard id (`T01` to `T20`).
- `brain` - brain and model label for the run; identical labels group in `-Summary`.
- `success` - `1` when the task met its success condition, `0` otherwise. Interactive entry also accepts yes/no and true/false for convenience; the CSV always stores `1` or `0`.
- `wrong_clicks` - whole number of clicks on unintended controls.
- `confirmations_shown` - whole number of confirmation pills shown for the task.
- `frames_sent` - whole number of screen frames sent for the task, from Charlie's logs or diagnostics.
- `judge_ms` - click-check time for the task in milliseconds (0 when no check ran).
- `seconds_to_finish` - seconds from the end of the request to the visible result, look-again or question.

Numbers are whole decimals or dot-decimal numbers in invariant form, and text fields are CSV-escaped when needed.
