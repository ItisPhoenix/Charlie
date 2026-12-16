# Charlie — open-source cursor companion (design of record)

## Context
The owner wants a new, separate open-source product combining **HeyClicky** (a comet-style pointer beside your cursor: hold to talk, sees the screen, speaks and draws in time with the speech), **OpenAI Skydive / Freefall** (acts on the PC by voice, in real time) and the **best of Charlie Buddy** (UIA computer control, system control, continuous watching, island, Gemini Live, local voice, Hermes, Hindsight). Charlie Buddy stays untouched. The new product lives in its own repo and folder, MIT licensed, with zero telemetry, Windows first, and is portable to macOS and Linux later. Everything below ships together as **0.1**; later versions add polish and features.

Research inputs: `D:\dexter\heyclicky-charlie-buddy-complete.md` (HeyClicky Windows RE plus Charlie audit), Freefall README (planner + optional decision model, UI elements by `#N`, Live mode tools), and Charlie's uncommitted `upgrade/screen-drawing` work (DXGI capture, draw ops, fast lane, Laya, OCR, lessons, annotate painter).

## Decisions (from the grilling)
| Area | Decision |
|---|---|
| Location | New git repo at `D:\Charlie`; product name **Charlie**, identifier `dev.charlie.app` (distinct from Charlie Buddy's `ai.andruia.charliebuddy`, so data folders and single-instance locks never collide). Local only, no remote until the owner asks. |
| Stack | Tauri 2 + Rust + React/TS. Overlay = transparent click-through WebView2, with Canvas2D for ink and Three.js for 3D. If the measured frame budget fails (>4 ms paint or <60 fps), fall back to a native DComp painter behind the same op interface. |
| Platforms | Windows now. All OS calls go behind a `platform/` trait (capture, input, UIA, audio, overlay); a mac/linux impl is added later. |
| Companion | **Option E** (chosen from `design/comet-mockups.html`): rounded-corner cursor shape, gradient fill + glow + light trail, rides beside the cursor HeyClicky-style (soft spring lag, click-through), turns toward its motion, flies along a curve to targets. Listening ring ripple, thinking dot, done check. **Colour shifts to a random subtle pair from a curated palette on every phase and task step (450 ms blend); amber is reserved for hand-back.** Glass caption bubble. Works on **all monitors at once**. |
| Interaction | Hold Ctrl+Alt to talk · hold Ctrl+Alt + drag to circle a region and ask · Ctrl+Alt+Space opens a text bubble · hold Ctrl+Win to dictate into any field · **wake word "Charlie"** (hands-free, on-device; Charlie Buddy's `charlie_v3.onnx` + mel/embedding models, SHA-256 pinned, ported with the voice step; mic modes: muted / hold-to-talk / wake word). All rebindable. |
| Modes | **Realtime** = Gemini Live (model dropdown fetched from the API, AI Studio key); Live talks, draws and does short actions, and hands long tasks to the Brain or Hermes. **Classic** = STT → Brain → TTS, with drawing paced line by line; works offline with a local model. |
| Brain | Three cards + model dropdown: **ChatGPT** (drives the installed Codex CLI with its own login), **Claude** (drives Claude Code headless with its own login; terms-compliant), **OpenAI-compatible** (URL + key + `/models` list; presets for Ollama, LM Studio, OpenRouter and Gemini). |
| Decision model | One-click local download, optional: Charlie's **fast lane** (UIA → WinRT OCR → lexical → **Laya** ONNX reranker + **OmniParser** icon detector, SHA-pinned). Resolves simple commands locally in ≈100 ms; otherwise escalates to the Brain/Live. Risk = fixed rules, not a model. |
| Drawing | Typed, validated ops (point, circle, arrow, underline, highlight, label, step, frame, connect, figure3d{recipe}). No model-written code runs. Ops are released per spoken line. Marks are element-anchored (UIA re-resolve) and follow scrolling. Step-by-step tutorials and saved lessons included. |
| Acting | UIA elements by number, then fast lane, then pixel fallback; each action is verified after it runs. Single behaviour, no modes, **no approval cards or confirm pills**: when asked to do something (including send/delete), it just does it. The only on-screen element is a small non-blocking status pill showing what it is doing. **The user always wins**: never block input; a real mouse move or Esc pauses it (Resume/Stop pill). Hard stops (not cards, just hand-back): typing passwords, CAPTCHA, payments, UAC/elevated windows. It points at the field and says "your turn". |
| Voice (local) | One-click download of STT (Fluid Speech ONNX) and TTS (Supertonic), license shown first, SHA-pinned, auto-wired once installed. Nothing heavy is bundled. |
| Memory | Local SQLite in AppData (facts + recent chats + preferences; keyword + small local embeddings), viewable and editable in Settings. **When Hindsight is connected it becomes primary**: first connect syncs all local memory to the chosen bank; writes go to Hindsight, with a local queue if offline. When disconnected, local is used. |
| Hermes | App → Hermes, guided 3 steps (enable the API server on the Hermes box with the shown command → copy URL + key → paste and Test). Long tasks are delegated there. Reverse direction (MCP hands for Hermes) is deferred. |
| Island | One top-center pill merging HeyClicky's notch and Charlie's island: time/status at rest; hover shows music, timer/focus, tasks, calendar, clipboard, shelf, chat history, and a gear for Settings. Glow reacts to the voice. |
| Also in 0.1 | System control (volume per app/master, media, brightness, Wi-Fi, theme, lock, clipboard, open apps/sites), opt-in continuous watching (~1 fps, proactive pointers), 3D figures. |
| Settings | HeyClicky-like panel opened from the island or tray. Left rail: General · Voice & Model · Shortcuts · Memory · Connections (Hermes, Hindsight) · Downloads (local voice, decision model) · Privacy · About. Light and dark. |
| Onboarding | 4 steps, ~1 min: mode + key/brain → mic/screen check with a meter → "Hold Ctrl+Alt and ask" demo → optional extras. |
| Distribution | NSIS per-user installer + Tauri updater (signed manifest on GitHub Releases once the repo is public). |
| Dev rules | Copy Charlie's AGENTS.md/CLAUDE.md rulebook, `.agents/skills`, skills manifest + checker + session hooks, living-docs rule, test gates, no commit/push without the owner's OK. Docs reworded for the new product. |

## Repo layout (`D:\Charlie`)
```
AGENTS.md CLAUDE.md LICENSE(MIT) README.md .agents/ .claude/ scripts/(skills checker, verify-assets, rename)
docs/ ARCHITECTURE.md SETTINGS-MAP.md MEMORY.md CONNECTIONS.md
app/ package.json (pnpm@12.18.0) vite + 4 entries: overlay, island, settings, onboarding
  src/ companion/ (comet, bubble, trail) annotate/ (painter, releaser, scene3d) island/ settings/ onboarding/ runtime/bridge.ts state/
  src-tauri/src/
    platform/   win/ capture_dxgi, screen_capture, uia(desktop), input(SendInput), input_watch, ocr, monitors, overlay, keystore(DPAPI)
    voice/      mic, ptt hotkeys, local_asr, local_tts, downloads (SHA-pinned)
    live/       gemini_live session/run/tools (ported, Charlie-specific tools removed)
    brain/      provider trait + codex_cli, claude_cli, openai_compat; stream parser (say/draw/act)
    act/        fast_lane, laya, icon_detect, executor+verify, safety rules, take-back
    draw/       draw_ops, draw_delivery, highlight, lessons, scroll_follow
    memory/     local sqlite store, hindsight client + sync
    connect/    hermes client (+ chief run follower)
    system/     system_control
    lib.rs commands.rs settings.rs
```

## Porting rule (nothing breaks or gets worse)
- **Copy** modules from `D:\Charlie-Buddy\app` (working tree, including the uncommitted screen-drawing files) **together with their tests**. Rename identifiers and paths. Delete Charlie-only coupling (sprite, router classifier, gateway permits tied to the Charlie device identity, `tell_chief` naming → `delegate`). Charlie's repo is read-only for this work.
- Every ported module must pass its ported tests before any change; then refactor.
- Load-bearing invariants carried over as tests: PTT by polling `GetAsyncKeyState` (no LL hooks), single owner of click-through (`set_ignore_cursor_events`), Raw Input watcher never consumes input, DXGI rotation contract, op validation/clamping, SHA-pinned model loads fail closed, draw ACK reported honestly.
- Key sources: `desktop.rs`/`desktop_tests.rs`, `capture_dxgi.rs`, `screen_capture.rs`, `monitors.rs`, `cursor.rs`, `input_watch.rs`, `fast_lane.rs`, `laya.rs`, `icon_detect.rs`, `ocr.rs`, `draw_ops.rs`, `draw_delivery.rs`, `highlight.rs`, `lessons.rs`, `scroll_follow.rs`, `gemini_live/*`, `voice.rs` (split), `system_control.rs`, `hermes.rs`, `chief_chat.rs`, `shared_memory.rs`, `keystore.rs`, `endpoint.rs`; frontend `src/annotate/*`, `runtime/annotateController.ts`, `runtime/bridge.ts`.

## New code
- `brain/`: `trait Brain { async fn turn(&self, req: TurnRequest) -> Stream<BrainEvent> }` with `BrainEvent::{Say(line), Draw(Vec<DrawOp>), Act(Action), Delegate(task), Done}`. One system prompt + output grammar (line-tagged NDJSON) shared by all providers. Codex CLI driven via `codex exec --json`; Claude via `claude -p --output-format stream-json` (both spawned in a Job Object and kept warm where the CLI allows).
- Releaser: one pacing pipeline for both modes (Say → TTS duration → spread the line's ops; actions run after their line).
- Comet companion + island + Settings + onboarding UI (new design; HTML mockups of the comet and island shown to the owner before building).
- Local memory store (rusqlite + small ONNX embedder via existing `ort`), Hindsight sync with migration + offline queue.
- Dictation pipeline (STT → brain cleanup → UIA insert with clipboard restore).
- Downloads manager (one-click, license prompt, SHA pins, progress, auto-wire).

## Order of work (one 0.1 release; demo at each step)
1. Scaffold repo, rules, skills, hooks, CI scripts; empty Tauri app with the 4 windows; rename script.
2. Port platform layer + tests (capture, UIA, input, monitors, overlay click-through, keystore).
3. Comet companion over all monitors + hotkeys (PTT, circle, text) — **HTML mockups to the owner first**.
4. Classic mode end to end: OpenAI-compatible brain → say/draw/act stream → painter + releaser → TTS.
5. Acting: executor + verify + status pill + take-back + hard-stop hand-back; port the fast lane/Laya/OmniParser.
6. Realtime mode: port Gemini Live, model list, tools (draw/act/delegate), hand-off to Brain.
7. ChatGPT + Claude CLI providers.
8. Local voice + wake word "Charlie" + dictation + downloads manager (wake models offered as a one-click SHA-pinned download, like the other models).
9. Memory (local) + Hindsight sync; Hermes guided connect + delegation.
10. Island + system control + continuous watching + lessons/tutorials + 3D figures + scroll follow.
11. Settings + onboarding polish, light/dark, NSIS + updater, docs current, full verification.

## Verification
- Gates every step: `pnpm run build`, `pnpm test`, `pnpm run lint`, `cargo test --offline --locked --lib`, skills checker.
- Measured budgets (logged, not claimed): companion/paint ≤ 16 ms frame, paint ≤ 4 ms; hotkey → listening ≤ 50 ms; capture ≤ 80 ms prewarmed; local action dispatch ≤ 100 ms; fast-lane decision ≈ 100 ms; Gemini Live first audio reported as measured.
- Real-app smoke on this PC: run `pnpm run tauri:dev`; ask about the screen in Explorer/Brave/Word; circle-to-ask; "click Save" via fast lane; mouse-move take-back; send runs with no card; password field and elevated window handed back; 2-monitor drawing; offline Classic with Ollama; Hindsight first-connect sync; Hermes test.
- No commit until the owner confirms behaviour; no push until asked.

## Open (non-blocking)
- Reverse Hermes MCP, macOS/Linux implementations: later versions.

## Status
- Step 1 done: repo, rulebook, skills, four-window Tauri scaffold, rename script.
- Step 2 done (platform layer): `src/platform/{monitors, capture_dxgi, screen_capture, ocr, input_watch, keystore}` and `src/draw/draw_ops` ported with their 53 tests (51 unit + 2 live probes, all passing on Windows). Changes from Charlie Buddy: the active monitor is the one under the mouse cursor (no selected-monitor setting), the input-activity clock lives in `input_watch`, and `front_window`/`front_monitor_rect` live in `monitors`.
- Deferred by dependency: the overlay cursor thread (`cursor.rs`, single owner of click-through) moves with step 3; UIA control (`desktop.rs`) and SendInput primitives move with step 5.
