# Charlie bench

Manual scorecard for the quality targets on the owner's PC. Run it by hand from PowerShell; never in CI. Nothing here makes network calls.

## Files

- `scorecard.md` - the 20 tasks, setup, success definitions, scoring notes and quality targets.
- `run.ps1` - interactive or prefilled recorder for `results.csv`, plus `-Summary` with averages and per-target PASS, FAIL or NOT MEASURED results.
- `results.csv` - local run output written by `run.ps1`. It is not part of the scorecard and should not be committed.
- `%APPDATA%\dev.charlie.app\turns.jsonl` - local timing log read by `-Summary` for the speed targets. It holds stage timings only, never screenshots or typed text.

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

Show row count, averages per brain and the quality targets:

```powershell
powershell -ExecutionPolicy Bypass -File bench\run.ps1 -Summary
```

`-Summary` reads `results.csv` and `%APPDATA%\dev.charlie.app\turns.jsonl` (or `-TurnsPath <path>`) and prints PASS, FAIL or NOT MEASURED for each quality target. A target with no data is never reported as PASS. Targets that the two files do not record stay NOT MEASURED and are covered by the unit tests instead. The full 18-of-20, wrong-click and risky-item targets are only evaluated when all 20 scorecard tasks are recorded.

`-ResultsPath <path>` reads or writes a different CSV file; `-TurnsPath <path>` reads a different timing log. The script creates the header when the CSV is missing or empty and appends one CRLF-terminated row per recording. It refuses to append to a file with a different header or to run when `CI` is set.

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

## Turn timings read by `-Summary`

Each line in `%APPDATA%\dev.charlie.app\turns.jsonl` is one JSON object for one turn. The timing fields used by the target table are:

- `brain` - `gemini_live`, `cloud`, `local` or `cli`.
- `listen` - `hold`, `wake` or `always`.
- `fast_lane` - `true` when a local fast-lane command handled the turn.
- `first_action_ms` - milliseconds from the end of speech to the first action.
- `snapshot_ms`, `brain_ms`, `judge_ms`, `act_ms`, `verify_ms` - stage timings in milliseconds.
- `stop_ms` - milliseconds from a stop to acting halting and held input being released.

The log never contains screenshots, typed text or spoken text. Missing fields or missing files leave the related targets NOT MEASURED.
