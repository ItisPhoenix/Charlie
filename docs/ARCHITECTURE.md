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
| Interaction | Hold Ctrl+Alt to talk · hold Ctrl+Alt + drag to circle a region and ask · Ctrl+Alt+Space opens a chat at the cursor · Ctrl+Alt+Z rewinds past answers · hold Ctrl+Win to dictate into any field · **wake word "Charlie"** (hands-free, on-device; Charlie Buddy's `charlie_v3.onnx` + mel/embedding models, SHA-256 pinned, ported with the voice step; mic modes: muted / hold-to-talk / wake word). All rebindable. |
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
app/ package.json (pnpm@12.18.0) vite + 3 entries: overlay, island (the notch, which also hosts Settings), onboarding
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

## Order of work (one 0.1 release; a demo after each item)
- Scaffold repo, rules, skills, hooks, CI scripts; empty Tauri app with the 4 windows; rename script.
- Port platform layer + tests (capture, UIA, input, monitors, overlay click-through, keystore).
- Comet companion over all monitors + hotkeys (PTT, circle, text) — **HTML mockups to the owner first**.
- Classic mode end to end: OpenAI-compatible brain → say/draw/act stream → painter + releaser → TTS.
- Acting: executor + verify + status pill + take-back + hard-stop hand-back; port the fast lane/Laya/OmniParser.
- Realtime mode: port Gemini Live, model list, tools (draw/act/delegate), hand-off to Brain.
- ChatGPT + Claude CLI providers.
- Local voice + wake word "Charlie" + dictation + downloads manager (wake models offered as a one-click SHA-pinned download, like the other models).
- Memory (local) + Hindsight sync; Hermes guided connect + delegation.
- Island + system control + continuous watching + lessons/tutorials + 3D figures + scroll follow.
- Settings + onboarding polish, light/dark, NSIS + updater, docs current, full verification.

## Verification
- Gates after every change: `pnpm run build`, `pnpm test`, `pnpm run lint`, `cargo test --offline --locked --lib`, skills checker.
- Measured budgets (logged, not claimed): companion/paint ≤ 16 ms frame, paint ≤ 4 ms; hotkey → listening ≤ 50 ms; capture ≤ 80 ms prewarmed; local action dispatch ≤ 100 ms; fast-lane decision ≈ 100 ms; Gemini Live first audio reported as measured.
- Real-app smoke on this PC: run `pnpm run tauri:dev`; ask about the screen in Explorer/Brave/Word; circle-to-ask; "click Save" via fast lane; mouse-move take-back; send runs with no card; password field and elevated window handed back; 2-monitor drawing; offline Classic with Ollama; Hindsight first-connect sync; Hermes test.
- No commit until the owner confirms behaviour; no push until asked.

## Open (non-blocking)
- Reverse Hermes MCP, macOS/Linux implementations: later versions.

## Status
Built:
- Repo, rulebook, skills, session hooks, four-window Tauri scaffold.
- Platform layer: `src/platform/{monitors, capture_dxgi, screen_capture, ocr, input_watch, keystore, foreground}` and `src/draw/draw_ops`, ported with their tests (51 unit + 2 live probes, passing on Windows). Changes from Charlie Buddy: the active monitor is the one under the mouse cursor (no selected-monitor setting), the input-activity clock lives in `input_watch`, `front_window`/`front_monitor_rect` live in `monitors`.
- Companion: `src-tauri/src/companion/` creates one overlay window per monitor at startup (labels `overlay-<n>`, shown without activation so launch never steals focus) and runs one `charlie-input` thread at ~120 Hz. It polls the cursor and keys (`GetAsyncKeyState`, no hooks), emits `companion://cursor` (per-overlay CSS pixels) and `companion://gesture` (`talk-start`, `talk-end`, `text-open`, `cancel`, sent only to the overlay under the cursor when the gesture began), and is the only caller of `set_ignore_cursor_events`, including the initial state: overlays capture the mouse only while talking (circle drag). The text box holds keyboard focus while staying click-through, so a click elsewhere reaches the app and closes the box. Gestures: bare Ctrl+Alt held 150 ms talks, Ctrl+Alt+Space opens the text box (focus via `platform/foreground`, handed back on close), Esc cancels and always leaves the text box, Ctrl+Alt+<other key> and AltGr (LCtrl+RAlt) are left to other apps. Focus moves run off the polling thread. The frontend (`src/companion/`) draws cursor E with the random palette, the circle lasso and the caption bubble; `companion_ask` maps a circled region to global physical pixels. Hidden static windows never take focus at creation. Each overlay stops one pixel short of its monitor's height: a topmost window covering a monitor exactly makes Windows report a full-screen app, which holds back tray flyouts, shell shortcuts such as Win+K, and notifications. `platform/topmost.rs` is the one owner of z-order: an out-of-context foreground WinEvent hook lifts the notch and overlays back to the top, without activating them, whenever an ordinary app comes to the foreground. While the taskbar, tray overflow, a flyout or a tray menu is in front they step just below the topmost band instead: the Windows 11 shell reads the pointer through its own input stack, and a transparent topmost window above it blocks hover and clicks there.
- Classic mode: holding Ctrl+Alt records the default mic (`companion/mic.rs`, cpal, mono 16-bit WAV at 16 kHz when the device rate allows); on release the overlay asks `companion_ask`, which sends the recording (or the typed text), a JPEG of the cursor's monitor (overlays excluded) and any circled area to the configured OpenAI-compatible endpoint in one streamed chat call (`brain/`). Audio goes as an `input_audio` part, so hold-to-talk needs a provider that accepts audio (Gemini does); the text box works with any vision model. The reply grammar is one JSON object per line, `{"say": sentence, "draw": [marks]}` on the 1280x720 canvas (`brain/prompt.md`); plain prose is spoken as-is, broken lines are dropped, and marks pass `draw_ops` validation. Each line streams to the asking overlay as `companion://say`, is spoken with the Windows voices (WebView2 `speechSynthesis`), and its marks are painted by the ported `annotate/painter` the moment the sentence starts. A new ask, a new talk or Esc drops the rest of the current reply. Settings → Brain holds the endpoint, key and model (see `SETTINGS-MAP.md`). The model list leaves out models the chat endpoint cannot run (Live, native audio, TTS, embeddings, image and video), and a saved one is refused with a message saying so; a failed ask is logged to stderr and shown at the cursor for 7 s. In the chat, a released Alt (which would open the window menu) is held back and focus that returns within 150 ms keeps the chat open.
- Notch: the `island` window hangs from the top centre of the primary monitor as a black pill (`notch.rs` places it and resizes the window to the shape; `src/notch/`). At rest it shows the time and date; while Charlie listens, looks or speaks it stays a pill with a voice wave or shimmer, and with captions set to the notch the sentence glides through it. The overlay that owns a turn sends `notch://state` with its label, and only that overlay can set the pill back to idle. The notch window never activates on a click (`focusable(false)`), so the island's buttons leave the keyboard where it was; only Settings takes it. Clicking the pill grows it into Settings (`src/settings/`); Esc hands the keyboard back to the app that had it, a click elsewhere folds it away. Trail and caption choices live in `ui.json` and are broadcast as `ui://prefs`.
- Island: at rest the notch is Charlie Buddy's island, ported with its tests (`src/island/`, backends in `src-tauri/src/system/`): a clock pill, a music pill while something plays, short popups for volume, brightness, audio device, caps lock, mic, battery and Wi-Fi (`island://system-change` from `system_watch`), and on hover the open island with Now (player, seek, volume), Dock, Shelf (files dropped on the notch), Clipboard (`island://clipboard-change`) and Tasks (CPU, GPU, memory, disk, network, top apps), plus a gear for Settings. The island sizes itself from the screen and the notch window follows its shape. Its commands accept only the `island` window. Charlie's own pill takes the notch back while it listens, looks or speaks and while Settings is open. No meeting line or mic mute yet (Charlie has no calendar or Live mic).
- Chat at cursor: Ctrl+Alt+Space opens a chat card beside the comet (or centred at the top of that screen, `ui.json` `chat`) that holds still while it is open. Each ask is its own generation, so a follow-up stops the answer still streaming. Each answer lands in the card as it is spoken and its marks are drawn; the next question carries the chat so far (`companion_ask` `history`, the latest 10 exchanges, each side clipped to 2000 characters). Esc or a click elsewhere closes it and hands the keyboard back.
- Rewind: each finished answer, its sentences, its validated marks and the overlay it was drawn on, is kept newest first in `rewind.json` (last 50, only while Settings → Cursor → Keep answers for Rewind is on; turning it off deletes the file). Ctrl+Alt+Z opens Rewind in the notch pill on the latest answer; each further Z with Ctrl+Alt held, or the wheel over the pill, steps back (wheel up steps forward). Each step redraws that answer's marks on the monitor they were drawn on (`companion://replay`, re-validated by `draw_ops`). A click on the pill reopens the answer as a chat at the cursor (`companion://reopen`); Esc with Ctrl+Alt held, 8 s without a step, or a new question closes it and clears the redrawn marks; a reopened answer keeps them. Steps and reopen address an answer by its time, so a history that changed meanwhile never shows the wrong one. The wheel over the island stays the volume, as in Charlie Buddy.

Measured on this PC (one monitor): overlay draw p50 0.1 ms, p95 0.1 ms, max 0.3 ms at ~74 fps while the cursor moves; idle frames are skipped. Verified live: click-through ex-style, a 600 ms hold sends one ask, a 60 ms tap sends none, the text box takes focus and Esc returns it. Not yet verified: two monitors / mixed DPI, a hand-drawn circle. Hotkey → listening is 150 ms by design (the hold that tells talking from other Ctrl+Alt shortcuts); the ≤50 ms budget applies from that point, and the mic can pre-open at press and drop on a tap.


Not yet built: local speech-to-text and voices (the Windows voices speak until then), and UIA control (`desktop.rs`) and SendInput primitives which arrive with acting.
