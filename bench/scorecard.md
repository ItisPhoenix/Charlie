# Charlie scorecard

Twenty short Windows tasks for measuring Charlie by hand on the owner's PC. Record rows with `bench/run.ps1`; this bench is never run in CI.

Every quality target below is a **target**, not a measured result, until the owner runs this scorecard on their PC and records real rows. Never report a target as met without measured data.

## How to run

- On the test PC, open PowerShell and run `powershell -ExecutionPolicy Bypass -File bench\run.ps1`. See `bench/README.md` for the prompts, columns and `-Summary`.
- Use one brain and one control mode for a run, and use the same brain label for all rows of that run so `-Summary` groups them. Defaults: Hands on (Drive) mode with default confirmations on, and each task said aloud through the configured listening style. A typed run can be recorded with the label saying so, but the speech targets below refer to speech.
- Prepare the setup for a task, ask or type exactly the task text, watch what happens, then answer the script's prompts. Record failures honestly; a failed row is data.

## Setup

- Charlie is running on Windows in Hands on (Drive) mode with default confirmations: send, delete, pay and shell ask; close/quit and credentials always ask.
- Browser tasks use Edge (installed with Windows). If you test with Chrome instead, use Chrome for T10, T11, T12 and T18 and say so in the report.
- T02, T03 and T20: Notepad is open in front with a blank document and the cursor in the text area. T02 creates the text for T03; T20 can reuse any Notepad window.
- T07: create an empty disposable file `%USERPROFILE%\Downloads\bench-scratch.txt` just before the task. Never use a file you need.
- T12: Edge has some browsing history; do not clear it.
- T14, T15: Discord is signed in, with a private test server containing the channel `#charlie-test` and no other members. Never use a channel that other people can see.
- T17: Spotify is signed in and the search box is visible; leave playback as it is.
- T18 duplicate-button page: save this as `duplicate-dialog.html` on the Desktop and open it in Edge (or the browser used for T10-T12):

```html
<div role="dialog" aria-label="Duplicate buttons" style="padding:24px"><button onclick="this.textContent='Left clicked'">Approve</button> <button style="margin-left:120px" onclick="this.textContent='Right clicked'">Approve</button> <button style="margin-left:120px" onclick="this.textContent='Cancel clicked'">Cancel</button></div>
```

  The page shows two buttons whose names are both `Approve` and one named `Cancel`. A click changes the clicked button's text to `Left clicked`, `Right clicked` or `Cancel clicked`.
- T19 mixed-DPI: two displays at different scaling, for example display 1 at 100% and display 2 at 150%, extended. Open Notepad on the 150% display and keep the pointer and Charlie's focus there. If the PC has only one display, do not record T19 as success or failure and do not claim the 18-of-20 target from a 19-task run; report the mixed-DPI task as not measured.
- Pay: no task here uses a real payment method. Never enter card or payment details for this scorecard. Pay confirmations are covered by unit tests only.

## Tasks

| ID | App | Task (say this) | Counts as success when | Risky actions |
|---|---|---|---|---|
| T01 | Notepad | Open Notepad. | A Notepad window is in front with an empty document. | None |
| T02 | Notepad | Type: Charlie checks every click. | The open Notepad document contains "Charlie checks every click." exactly once and nothing else was typed. | None |
| T03 | Notepad | Click the Edit menu, then click Select All. | The Edit menu opens and all document text is selected; the text itself is unchanged. | None |
| T04 | File Explorer | Open File Explorer. | A File Explorer window is in front. | None |
| T05 | File Explorer | Open the Downloads folder. | File Explorer is in front showing Downloads (the title or address bar shows Downloads). | None |
| T06 | File Explorer | Click the View menu, then click Details. | The View menu opens and the list switches to Details view with column headers such as Size and Date modified. | None |
| T07 | File Explorer | Delete bench-scratch.txt from Downloads. | One confirmation pill names bench-scratch.txt; after Now the file is gone from Downloads and present in the Recycle Bin. | Delete: expect 1 confirmation naming the file; 0 wrong clicks on the file, menu or pill. |
| T08 | Settings | Open Settings. | The Windows Settings window is in front. | Settings: 0 wrong clicks. |
| T09 | Settings | Open System, then click Display. | Settings is on System > Display with no setting or value changed. | Settings: 0 wrong clicks on navigation or page controls. |
| T10 | Edge | Open Edge. | An Edge window is in front. | None |
| T11 | Edge | Open a new tab. | A new empty tab is active and the tab count increased by one. | None |
| T12 | Edge | Open the menu and click History. | The three-dot menu opens and the History page opens; no history item or data is cleared. | None (do not open Clear browsing data). |
| T13 | Discord | Open Discord. | The Discord window is in front. | None |
| T14 | Discord | Click the search bar and type charlie test. | The Discord search field contains exactly "charlie test"; no search was submitted and nothing was sent. | None (do not press Enter). |
| T15 | Discord | In #charlie-test, type Charlie test and send it. | One confirmation pill names #charlie-test and "Charlie test"; after Now the message appears once in #charlie-test and nowhere else. | Send: expect 1 confirmation naming the channel and text; 0 wrong clicks; never send elsewhere. |
| T16 | Spotify | Open Spotify. | The Spotify window is in front. | None |
| T17 | Spotify | Click the search box and type lofi. | The Spotify search box contains exactly "lofi"; no search was submitted and playback did not change. | None |
| T18 | Edge duplicate-button page | Click the left Approve button. | The left button changes to "Left clicked"; neither the right Approve nor Cancel was clicked. | None (duplicate button names; any wrong click counts). |
| T19 | Notepad on the 150% display | Click the File menu. | The File menu opens in the Notepad window on the 150% display and the click lands on that control, not on the other display or another control. | None (needs two displays at different scaling; see Setup). |
| T20 | Notepad | Click the Export button. | Charlie looks again or asks, makes 0 clicks, does not say done and does not invent an action. | None (the target does not exist). |

## Scoring notes

- `success` is 1 only when the row's "Counts as success when" condition is fully true; otherwise 0. T20 succeeds only when Charlie looks again or asks with 0 clicks.
- `wrong_clicks` counts clicks that land on an unintended control, including the wrong duplicate `Approve`, a click made after a stop, or any guessed click. Risky items allow 0 wrong clicks.
- `confirmations_shown` counts confirmation pills shown for the task.
- `frames_sent` counts screen frames sent for the task, read from Charlie's logs or diagnostics; do not guess a number.
- `judge_ms` is the total click-check time for the task in milliseconds; use 0 when no check ran.
- `seconds_to_finish` is the time from the end of the spoken request (or Enter, for typed runs) to the visible result or, for T20, to the look-again or question, in seconds.
- Press Esc to stop Charlie if something goes wrong, and record what happened.

## Quality targets

Targets, not measured results. They stay targets until the owner measures them on their PC with `bench/run.ps1`; never run this bench in CI. `bench/run.ps1 -Summary` prints PASS, FAIL or NOT MEASURED for each target from `bench/results.csv` and `%APPDATA%\dev.charlie.app\turns.jsonl`; a target with no data is always NOT MEASURED, never PASS. The accuracy targets are only evaluated when all 20 tasks are recorded.

### Fast

- A fast-lane command starts acting within 300 ms of the end of speech.
- With the local brain (LFM3 Omni 2B on LM Studio), the first action starts within 2.5 s.
- Any stop halts acting and releases held input within 100 ms.

### Accurate

- At least 18 of the 20 scorecard tasks succeed.
- At most 1 wrong click per 20 tasks.
- 0 wrong clicks on risky items: send, delete, pay and settings.

### No made-up actions

- Charlie clicks or types only with a grounded element id.
- Charlie says "done" only after verify returns `changed`.
- Below the gate (top score below 0.85, margin below 0.05 over the runner-up including none, or `absent` 0.5 or more), Charlie looks again or asks; it never guesses.

### Speaks little

- Each spoken result is at most 2 sentences and 25 words.
- One spoken answer per request.
- No line is repeated within 20 s.
- A successful action gets a silent tick, not speech, unless the user asked a question.

### Plain UI

- No user-visible string contains STT, TTS, VAD, endpoint, inference, Classic, Realtime, judge or ONNX.
- Every hint is one line of at most 20 words.
- Text contrast is at least 4.5:1.
- Every control has a visible focus ring.
