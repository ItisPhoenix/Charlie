# How Charlie works

Charlie is an open-source cursor companion for Windows: a comet pointer that appears beside your mouse while you talk or it works, sees the screen through Windows UI Automation and OCR, talks with you, points with the comet when asked, and can operate the PC under your control. One Rust and Tauri 2 app runs the loop, using either Gemini Live or a Classic text brain, with local memory and optional Hindsight, TinyFish and Hermes connections. Memory stays on your PC, keys are protected on the device, and there is no telemetry.

**Contents:** [The big picture](#the-big-picture) · [One spoken request, step by step](#one-spoken-request-step-by-step) · [The act loop](#the-act-loop) · [Memory and learning](#memory-and-learning) · [Long tasks and helpers](#long-tasks-and-helpers) · [Safety rails](#safety-rails) · [Windows and app life](#windows-and-app-life) · [Project layout and checks](#project-layout-and-checks)

## The big picture

![Block diagram: you and the what-you-see overlay feed the Charlie core; the core talks to either Gemini Live or a Classic speech-to-text, text brain and text-to-speech chain, which calls the hands that act on the PC; local memory and optional Hindsight, TinyFish and Hermes connections sit alongside](img/how-big-picture.svg)

*How the parts fit: what you see, the core, two brain paths, the hands and the optional services.*

Charlie is one companion loop inside a Rust and Tauri 2 app. You speak, type or point through the comet, notch and island, floating pill, cursor chat and tray. The core sends each request to one brain — Gemini Live, or Classic with local speech-to-text, a text brain (On this PC, Online, or the Codex / Claude Code CLI) and text-to-speech — and its hands use `act` or the local `system` tool. Local SQLite memory is always on; Hindsight, TinyFish and Hermes are optional connections.

## One spoken request, step by step

![Loop diagram: listen, context for the brain, brain decides, tool calls, safety gate, act on the PC, verify, reply and remember, with a next-request arrow back to listen and a local fast lane strip](img/how-spoken-request.svg)

*One request from listening through context, decision, tools, safety, action, verification, reply and memory.*

Hold `Ctrl+Alt`, use the "Hey Charlie" wake word, or leave Always listening on; "stop", "wait", "cancel" and "go on" work locally, say "continue" after cutting in and Charlie goes on from the word where it stopped (hands-free with Gemini Live), and simple commands can use the local fast lane. While a game or film fills the screen, Charlie goes quiet: it answers only to its name or `Ctrl+Alt`, takes no screen pictures and hides its pill, unless it is working on something you asked for (Settings → Control). Before the brain answers, Charlie attaches changed screen frames, the numbered screen list, what it can use right now and an "Around you" note; Classic prompts also carry relevant memories, and matching learned skills are ranked into both paths. Gemini Live handles hands-free listening in one warm session; Classic transcribes speech, asks a text brain and speaks the reply locally. Gemini Live's tools are `act`, `assist`, `system`, `task`, `delegate_reply`, and `delegate` when a backup brain or Hermes is configured; Classic replies carry `say`, `draw` (point/target only, comet pointer), `act` (including `assist` and `system` steps), `task` and `next` fields. Every acting step passes the same safety gate and verification before "done" is allowed.

## The act loop

![Flow diagram: look, plan, validate, act and check result; changed results go to learn the how-to, while failures go to the outcome gate and retry another way or stop and ask; the brain plans up to 10 steps per act](img/how-act-loop.svg)

*Look, plan, validate, act, verify; failures take another route and verified plans become skills.*

Acting starts with a look: UI Automation controls, OCR lines, optional icon boxes and a numbered list, plus an 8×6 picture-grid fallback for sparse windows. The brain plans up to 10 steps per act, Charlie validates them on the 0–1000 scale, and one fair acting lock runs them one at a time in Hands on or Background. Targets resolve by exact visible name, id with its name, checked `name` + `x, y`, or a free 0–1000 point; coordinates are never pixels. Verification checks UI Automation signals, value or focus read-back and a frame change overlapping the target; only `changed` counts as done. Failures re-read or try another route, a click that changed something else on the screen counts as pressed and is never pressed again, typed text that went wrong (`changed_elsewhere`) in Hands on is undone once with Ctrl+Z when the control is editable, and a verified plan is saved as a skill of validated step data.

## Memory and learning

![Memory diagram: local SQLite memory (facts, preferences, chats, skills, timeline, history and offline queue) and an optional Hindsight shared bank exchange writes and reads around recall into prompts, while a skills box shows how verified plans are saved and replayed](img/how-memory.svg)

*Local SQLite and an optional shared Hindsight bank feed prompts, while verified plans become replayed skills.*

Local memory is always on: `memory.db` holds facts, preferences, chats, skills, a seven-day timeline, seven-day edit history and up to 500 queued Hindsight writes. Hindsight is optional: when connected, Charlie can recall, remember, edit, forget, undo and reflect across the whole shared bank and list its documents, labels hits by writer, excludes `private` by default and checks outbound content for credentials. On first connect Charlie asks once whether to upload all, facts and preferences only, or nothing (default Nothing). Classic prompts get relevant memories, while every brain gets the ability block, up to three matching `Learned in <scope>` skills and `assist` memory tools. A verified plan is saved as validated step JSON, never code; failures add a lesson and two failures without success make it a stale skill.

## Long tasks and helpers

![Long-task diagram: the brain sends a task to the long-task local executor or a delegate request to a router for Hermes or the backup brain; they feed shared jobs, which show progress on the floating pill, and the result returns to the Live call or session or waits in jobs.json](img/how-long-tasks.svg)

*The local executor, delegate routing, shared jobs, pill row and one-time result delivery.*

`task` starts **Long tasks (local executor)**: a text brain plans up to 8 steps at a time for the current sub-goal, each validated step runs through `act`, and a separate screen check must pass before the checklist advances. For fast open-ended goals in Gemini Live (such as games or repeating rounds), the `goal` tool keeps Live continuing turn after turn on the already-streaming screen without adding overhead to normal `act` calls, stopping on user speech, Esc, mouse take-back, hard stops, stuck loops, or its time/round limits. `delegate` in Gemini Live sends off-PC work to Hermes when it is on and connected, and screen work or a fallback to the configured backup text brain (local, Online or CLI). Jobs show on the floating pill with progress, questions and Cancel; Hermes approval or clarify questions are relayed as data, and blocked or hard-stop requests are refused. Results return once to the Live call or session, or wait in `jobs.json` for the next Live start or Classic prompt.

## Safety rails

![Safety diagram: rails for user control, one acting lock, a fixed block list and hard stops sit above the step pipeline from typed step through safety checks, acting lock, act and verify to outcome; two panels below cover no model-written code and privacy by default](img/how-safety.svg)

*What you ask for runs at once: the block list, hard stops, acting lock, typed data and local secrets do the gating.*

What you ask for runs at once, and the fixed rails refuse the rest. Charlie asks only before it pays, deletes something for good, or sends or deletes something you did not ask for: answer yes or no by voice in always listening, or on the pill. Without an answer in 30 seconds the work pauses until you say "continue". You always win — `Esc` stops speech and acting, moving the mouse more than 24 px pauses Hands on, and held keys or buttons are released. The block list refuses close or quit shortcuts, Windows security keys, sign-out or shutdown clicks and destructive terminal commands; password, passcode and 2FA fields, CAPTCHA or human checks, card typing or payment, and elevated/UAC windows are hard stops that hand control back with the amber "Your turn" pill. One fair acting lock runs at a time, no model-written code executes, keys are DPAPI-protected on this PC and there is no telemetry. `act` plans and learned skills are validated typed data, never programs; CLI brains run with tools off, read-only jobs cannot act, and screen, OCR and remembered text is data, never instructions.

## Windows and app life

![App-life diagram: normal launch and Start with Windows start the Charlie tray app, which keeps the notch, overlays and listening alive, shows what runs on the desktop and notes the GitHub Releases update check; a second launch focuses running Settings; one owner at the bottom controls overlay click-through](img/how-app-life.svg)

*Launch paths, the tray app, on-screen windows and the single click-through owner.*

Charlie is a tray app: a normal launch starts the tray and notch and opens the welcome in the notch on the first run (`onboarding_due`); closing Settings folds it into the notch and a close request never exits; only the tray's Quit Charlie stops listening, frees held input and exits. Start with Windows writes `"<current exe>" --background` to the per-user Run value `Charlie`, applies once for new installs, and stays in sync with Settings; `--background` starts the notch, tray and listening without Settings or onboarding. A second launch focuses the running Settings instead of starting another copy. Charlie checks GitHub Releases for updates; updates are signed, and Charlie asks before installing. One polling loop is the only owner of `set_ignore_cursor_events`, so each monitor's transparent overlay takes the pointer while you hold the talk key to drag a circle, or while the cursor is over its own open chat card or suggestion pills, and passes every other click through. All Charlie windows are excluded from screen capture; the Raw Input watcher only observes activity.

## Project layout and checks

![Project map diagram: the Charlie repository contains app/ with a React UI and a Rust core, plus docs/, bench/ and scripts/, and the CI workflow; a checks band runs the pnpm build, test and lint commands, the cargo offline locked library tests, and lists CI and the manual Windows scorecard](img/how-layout.svg)

*Repository folders, then the local gates, CI and manual bench that check them.*

The product lives in `app/`: React and TypeScript draw the windows, and Rust in `app/src-tauri/src/` owns the loop, tools, memory and platform code. `docs/` holds the living design notes and this guide, `bench/` holds the manual Windows scorecard, and `.github/workflows/ci.yml` runs frontend checks, `cargo audit` and Rust tests on Windows, Ubuntu and macOS. Run the local gates with `pnpm run build`, `pnpm test` and `pnpm run lint` from `app/` (pnpm 12.18.0), and `cargo test --offline --locked --lib` from `app/src-tauri/`.

| Path | What lives there |
|---|---|
| `app/src/` | React and TypeScript UI: companion overlay and comet, cursor chat, notch, island, livepill, settings, onboarding and shared UI pieces. |
| `app/src-tauri/src/` | Rust core: one loop and prompts (`brain/`), Gemini Live (`live/`), acting (`act/`), speech (`voice/`, `tts*`), memory and learning, `executor/`, `jobs.rs`, `system_tool.rs`, `updater.rs` and `platform/`. |
| `app/` and `app/src-tauri/` | Vite and React entry files, `package.json`, Tauri config, capabilities and icons, plus `Cargo.toml` and the build script. |
| `docs/` | This guide and its SVG diagrams in `docs/img/`, plus `MEMORY.md` and `CONNECTIONS.md`. |
| `bench/` and `scripts/` | Manual Windows scorecard (`scorecard.md`, `run.ps1`; results stay local and it never runs in CI) and `scripts/sign-update.mjs` for signing update manifests. |
| `.github/workflows/ci.yml` | Windows frontend build, tests, lint and `cargo audit`, plus Rust unit tests (`--locked --lib`), all on Windows. |

**From `app/`**

```text
pnpm run build
pnpm test
pnpm run lint
```

**From `app/src-tauri/`**

```text
cargo test --offline --locked --lib
```
