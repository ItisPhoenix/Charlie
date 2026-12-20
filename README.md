# Charlie

An open-source cursor companion for Windows: a comet that rides beside the pointer, sees the screen, talks, draws in time with its speech, and operates the PC under your control. One Charlie loop works with four brain kinds (**On this PC**, **Online**, **Gemini Live**, or the **Codex/Claude Code CLI** under Advanced), three listening styles (**Hold key only**, **Wake word**, **Always listening**), two control modes (**Hands on** and **Background**), local speech models, and local memory. Zero telemetry. Optional model downloads are SHA-256 pinned and stay under their own licences; no model weights are bundled.

- **License:** MIT
- **Version:** 0.1.0
- **Platform:** Windows 10/11 (x64), WebView2 runtime; Linux backend compiled and unit-tested (WSL), VM runtime testing still needed; macOS left for later
- **Privacy:** zero telemetry, DPAPI-protected secrets on this PC, local SQLite memory

## Install

1. Download `Charlie_0.1.0_x64-setup.exe` from Releases and run it (per-user install, no admin needed).
2. Check the download if you like:
   ```powershell
   Get-FileHash .\Charlie_0.1.0_x64-setup.exe -Algorithm SHA256
   ```
   Compare with the published `SHA256SUMS.txt`.
3. Launch Charlie. The four-page welcome picks a brain, checks your microphone and screen, tries `Ctrl+Alt`, and sets extras.
4. Open Settings from the notch gear or tray to choose the listening style, add a model or key (keys are saved with Windows DPAPI and never shown again), and add optional models in **Voice** or **Downloads**.

### Bring your own brain

Settings → Brain picks the one brain that thinks and answers. Every brain shares the same loop: stable numbered screen items, fast lane, local decision judge, frame gate, safety gates and verified steps. The brain only chooses the next step.

- **On this PC** (`local`) — a local OpenAI-compatible server on this PC or your local network: **LM Studio**, **Ollama**, or **Other** (address). Local servers get a JSON-schema reply grammar when they support `response_format`, falling back to the line grammar when refused. Uses local speech models: local speech-to-text for voice questions and a local voice for answers.
- **Online** (`cloud`) — a hosted OpenAI-compatible endpoint from the built-in catalog of 26 services (OpenAI, Google Gemini, OpenRouter, Groq, DeepSeek, xAI, Mistral, Together, Fireworks, Cerebras, DeepInfra, Hugging Face, NVIDIA NIM, Z.AI, Moonshot, MiniMax, OpenCode Zen, OpenCode Go, Vercel AI Gateway, DashScope and more) or **Custom**. Plain HTTP is allowed only for local or private-network hosts. Text brains send text, the screenshot and numbered items; the key is DPAPI-encrypted and tied to its host.
- **Gemini Live** (`gemini_live`) — Gemini Live's own hearing and voice. Needs a Gemini key and a Live model. In hands-free listening it keeps one warm session, hears you, sees changed screen frames, and calls its draw, 3D, act and check tools itself. Local speech models are used for Ctrl+Win dictation and the backup brain, not by Gemini Live itself.
- **Codex / Claude Code** (`cli`) — under **Advanced → Coding apps** (currently under Brain's Advanced details). Connect a signed-in ChatGPT (Codex CLI) or Claude Code account; no API key is stored. The CLIs run with their tools off in a job object, and replies use the same line grammar, marks and verified act rounds. Uses local speech models.

`brain.key` (text brain) and `live.key` (Gemini Live) are stored separately with DPAPI, so switching brains never overwrites either. A legacy saved mode migrates on load to the matching brain kind.

**Backup brain.** For Gemini Live, choose a configured text brain (`local`, `cloud`, `cli`, or none). When Gemini Live is not connected or ready, the backup answers and says once "Gemini Live isn't connected; answering with <brain>." Gemini Live's reconnect countdown stays in the notch.

**Shared prompt core.** The rules shared by every brain (numbered item ids, the 1280x720 canvas, safety, short tasks, graphics only on request) live in one prompt core, so the adapters cannot drift.

### Listening styles

Settings → Voice → Listening style works for every brain:

- **Hold key only** (`hold`) — push-to-talk with `Ctrl+Alt`. The default when no wake model is installed.
- **Wake word** (`wake`) — say **"Hey Charlie"** from the owner-trained Charlie V3 wake model (openWakeWord-style ONNX pipeline). The default when the wake model is installed. The wake word opens the microphone; Silero VAD ends text-brain turns, while Gemini Live ends turns with its server voice detection. Audio only leaves the PC after the wake word.
- **Always listening** (`always`) — hands-free with VAD-cut turns. A saved hands-free Gemini Live install keeps this style. Text brains decide whether speech is addressed to Charlie (or heard the wake word); Gemini Live keeps its continuous session.

Holding `Ctrl+Alt` talks in all three styles. Starting a hold or hearing the wake word begins the screen-snapshot read early so items are ready when speech ends. **Say "stop", "wait" or "cancel"** to stop Charlie locally in every style without asking the brain; **say "go on"** to resume. Moving the mouse in Hands on pauses acting.

**Local voices.** Text brains, the Gemini Live backup and Ctrl+Win dictation use the chosen local speech-to-text and voice engines (Windows voices are the fallback when no local voice is installed). Speech models come from two sources only: **Built-in** (the pinned catalogue) or **Model you add** (your own files for a supported family). Voices are read from the voice model's own files, never a fixed list, and the chosen voice is remembered per model. The defaults are Fluid Speech Pro for speech-to-text and Supertonic 3 for voice when installed.

## Hotkeys and gestures

| Gesture | Action |
|---|---|
| Hold `Ctrl+Alt` | Talk (push-to-talk in every listening style; in hands-free Gemini Live it stops Charlie's speech and points the next reply at that screen) |
| Hold `Ctrl+Alt` + drag | Circle an area and ask about it |
| `Ctrl+Alt+Space` | Open the chat bubble at the cursor (or at the top of the screen) |
| `Ctrl+Alt+Z` | Rewind through recent answers (press again or use the wheel to step) |
| Hold `Ctrl+Win` | Dictate into the focused field with local speech-to-text |
| `Esc` | Stop speech and acting, close the chat, dismiss hand-back or paused states |
| Say "Hey Charlie" (Wake word style) | Open the microphone after the local wake word starts a turn |
| Say "stop", "wait" or "cancel" | Stop Charlie locally in every listening style without asking the brain |
| Say "go on" | Resume after a mouse pause, or continue the work left by a capped turn |
| Move the mouse (Hands on) | Pause acting (more than 4 px); say "go on" to resume |

Keys are polled with `GetAsyncKeyState`; Charlie installs no low-level hooks and never swallows your input. The Raw Input watcher only notes input activity and never consumes input. In Background mode Charlie uses its own overlay cursor and UI Automation, so your real pointer is never moved.

## What it does

- **See the screen with a frame gate** — every snapshot has a generation and numbered items with id, source (UI Automation, OCR or detected icon), role, name, value, rectangle, root window, UIA RuntimeId when available, enabled and offscreen flags. Icons get position labels such as `icon right of #39 Search`. Items are ranked near the cursor, the circled area and the last target, capped at 160 items and 9,000 characters; a `look` step can fetch the next page. A frame is sent only when pixels change (32x18 average-luma cells past the configurable threshold) or items change. An unchanged screen sends the text "Screen unchanged since your last look (generation N)" and no image; an item-only change sends a diff; every fifth detected change or a request sends the full list. Decisions are counted in `frames.jsonl` and shown in Diagnostics. There is no periodic frame while the screen is still.
- **Click by name, grounded id, or point** — clicks, double-clicks, right-clicks, drags and typing take a numbered item id **together with its visible name** (an id alone is refused), an exact visible name, **`name` + `x, y` together** (checked clicks that verify what's under the point, snap to a matching element within 160 px or a unique exact match, and refuse once naming what is actually there), or **`x, y` alone** as a free 0 to 1000 point (clicks that exact point, for unlabeled icons or areas). Coordinates are validated **before** mapping on the 0 to 1000 desktop scale so out-of-range coordinates fail loudly instead of clamping into edges. A stale snapshot is re-read: the item is re-matched by UIA RuntimeId, else by role, name and rectangle overlap (IoU 0.5 or more), else the step fails as `target_lost` instead of clicking nearby. The resolved target is cached once per step so `perform` does not re-read UIA twice. Native `snap` moves/resizes windows directly (`left`, `right`, `maximize`, `minimize`, `restore`), and `wait` supports local `appear`/`disappear` text conditions. Safety checks run on the real root window under the target point, not just the foreground window, and hard stops are checked again after any click that changes focus. Nothing asks for confirmation; closing apps by keyboard, locking or signing out, shutting down and destructive terminal commands are blocked outright. Password, CAPTCHA, card-typing and elevated/UAC windows hand control back with the amber "Your turn" pill and a mark on the field; passwords are never read into items or logs. For apps that expose almost no elements (fewer than 3 usable UI Automation items and no matching OCR/icon item), Charlie falls back to the picture: it crops the target window, lays a numbered 8×6 grid over it, asks the configured Online or On this PC vision brain to pick one cell, repeats once on a finer grid inside that cell, and adds the result as a fresh snapshot item with source `ground` and its own id so it still clicks/types through the grounded target path by sending its name with its id. Verification requires the frame change to fall inside that item's box. The optional separate grounding model was skipped (no extra download).
- **Check every click locally** — the local decision judge runs heuristics, then the optional Laya reranker, then the configured brain's structured JSON provider (never a CLI; Gemini Live uses only a configured local backup brain and never sends judge calls to a cloud, and with no local backup only heuristics and Laya run; Live click picks use heuristics only and return numbered choices when unsure). Rules decide risk first and the judge may only raise risk, never lower it and never add an action. Default gates: pick only when the top score is at least 0.85 with a 0.05 margin over the runner-up including "none"; `absent` of 0.5 or more means not on screen; `done` at 0.8. All thresholds live in `behavior.json`. Step questions are batched, risk runs alongside grounding, and picks are cached per window, generation and goal. Every decision is logged to `judge.jsonl` with question kind, backend, scores and timing, never goals, typed text or screenshots. **Advanced → Click check** turns the optional backends on or off.
- **Verify every step and handle failure** — one verification path checks UI Automation events and states (Invoke, focus, structure, selection/toggle, scroll percent), focused-value read-back, and whether the frame gate's changed cells overlap the target's box; a change only elsewhere is `changed_elsewhere` and counts as not changed. Charlie says "done" only after verification returns `changed`; the fast lane reports "nothing changed" instead of claiming a click worked. On failure: `target_lost` re-reads once; absent targets scroll the container up to three times or expand a named menu, then ask; no change in Hands on retries once through UI Automation Invoke when supported, while Background asks whether to do this step Hands on (never switches by itself); the same step failing twice stops and asks. If an item advertises a shortcut (`Save Ctrl+S` or `&Save`), a key chord can be offered instead of clicking. Short tasks stop after 6 brain rounds and 10 steps per act, say what was done and what is left in one line, and keep that line for `go on`. A stop halts the act loop and releases held keys and buttons. Any click or typing by id must send the item's name with it; below the pick gate Charlie looks again or asks instead of acting; a verified changed step with no question gets a quiet non-speech tick and notch pulse rather than speech; a spoken step result is at most 2 sentences and 25 words (longer text goes to captions/chat), one spoken answer per request, and near-duplicate lines are dropped within 20 seconds. Per-turn stage timings (end of speech to first action, snapshot, brain, judge, act, verify, stop) are logged to `turns.jsonl` with no screenshots or text.
- **Hands on and Background** — **Hands on** is the default (`mode: drive` in `behavior.json`): real mouse and keyboard, take-back when you move the mouse or press `Esc`. **Background** resolves targets by snapshot id to RuntimeId inside the target root window, refuses duplicate names as ambiguous instead of picking one, activates controls through UI Automation Invoke, types through `ValuePattern.SetValue` (refusing password fields), scrolls through `ScrollPattern`, and shows the press with Charlie's own overlay cursor and click ring without moving your pointer; pointer-only steps need Hands on. A saved Guide setting loads as Hands on.
- **Graphics only when asked** — no rings, marks or highlights appear for clicks (only the amber hand-back frame; Background's own cursor and click ring show what it pressed). "Show me", "where is" or "how do I" requests are answered with pointing or drawing and a short explanation, never an action. A `point` op takes an item id or canvas x,y plus a monitor index, and the comet flies a lifted quadratic Bezier with ease in/out and a slight scale-up. 3D scenes can anchor to an item or a screen region and Three.js loads lazily on the first 3D scene. "Show what Charlie sees" in Diagnostics draws every snapshot item box coloured by source with its id (off by default). Marks re-anchor on input activity or scroll, not on an idle timer, and reduced motion turns flights and 3D spin into a short fade.
- **Speech engines you choose** — speech-to-text and text-to-speech are plug-ins with two sources, **Built-in** and **Model you add**. Supported families are Parakeet-style and Whisper for speech-to-text, and Supertonic, Kokoro and Piper for voices; unknown families are refused, and hashes supplied for a model you add fail closed. A model you add is labelled "Added by you, not checked by Charlie." Built-in rows show licence, size, speed and quality before download, then Download, Stop, Use, Remove and Details/Play sample as available. The model state API tracks `not_downloaded`, `downloading`, `downloaded` and `in_use`; needed models (Silero VAD, wake word, Laya) have no remove button, and the model in use cannot be removed. Voices are discovered from the model files (Supertonic F1–F5/M1–M5, Kokoro voices grouped by language and gender, Piper's single voice), the picker hides when a model has one voice, and the choice is remembered per model.
- **Gemini Live without repeats or loops** — in hands-free modes Gemini Live keeps one session with configurable end-of-speech silence (350/700/1000 ms, default 700) and hearing sensitivity (Normal/Sensitive), optional voice and language, and screen sharing set to **When it changes**, **Only when I ask** or **Never**. The notch pill shows Listening with mic pause, screen pause and Stop; **To Gemini** marks audio leaving the PC. Guards allow one spoken answer per request, mute an unprompted model turn, drop near-duplicate sentences within 20 seconds, and pause screen frames while Charlie speaks or acts. `act` returns one short result per step and a successful result asks the model to stay silent; the `check` tool answers `done` and `stale`; `delegate` (with required `needs_screen`) sends screen work to the configured Long tasks and backup brain and off-PC work to Hermes when enabled and connected, else the backup brain; Hermes approval/clarify questions are relayed to Live and answered with `delegate_reply` (block-list and hard-stop requests never pass). An echo gate keeps the mic closed from the first model audio until `turnComplete`, playback drained and the echo tail; output detection reads the Windows default endpoint form factor (earphones/headset vs speakers) and the notch shows which one is in use. With speakers the continuous microphone runs through WebRTC AEC3 against the exact played audio so barge-in stays available after the gate opens; earphones already keep the output gate open. A failed session shows "Gemini Live: reconnecting in N s" with backoff and uses the backup brain when configured. Tool-call ids stay idempotent across reconnects, and session cleanup runs even if a task panics.
- **Remember locally** — local SQLite memory always on: facts, preferences and recent chats with keyword plus small deterministic local embeddings. Hindsight can become the primary memory when connected (with a first-connect sync and offline queue); Hermes is an optional backend connector for long tasks. Jobs, routines, lessons and learned notes are kept locally. Keys and service settings are DPAPI-protected; nothing is sent for telemetry.
- **Ink notch, island and Settings** — exact Ink tokens in `src/ui/ink-tokens.css`, bundled Geist and Geist Mono fonts (SIL OFL 1.1, served locally, no network fonts), a 176x36 closed notch, 900x620 hanging Settings panel that stays open when it loses focus (Esc, the X or the fold button closes it), island tabs Now/Dock/Shelf/Clipboard/Tasks with heights 272/280/340/340/448, idle clock/pill/line forms, level popups (236x40) and info popups (316x48), 9 status pills (including the amber hand-back frame, paused-by-mouse and reconnect countdown), the Ink Rewind card and cursor chat bubble. The ten Ink Settings pages are Brain, Voice, Control, Island, Downloads, Shortcuts, Connections, Advanced, Diagnostics, About; they save on change with a Saved tick and share one Brain form with the four-page Ink Welcome card. Model lists use the model state API, the voice picker reads the model's own voice files, Connections holds web search, Hermes and Hindsight memory, and Advanced holds routines, the coding-app brains and the click check. An automated Playwright + pixelmatch check renders 23 screens at 1280 px in the Vite dev build with mocked Tauri calls and compares them with `docs/design/ink/reference` (all within the 2% differing-pixel threshold; missing references are never passed).
- **Dictate, Rewind and the rest** — hold `Ctrl+Win` to dictate with local speech-to-text, field-aware cleanup, custom dictionary and learned single-word corrections, inserting with UI Automation and refusing password fields. Rewind keeps the last 50 answers locally (and clears them when turned off) and replays their marks on the right screen. The island also carries media controls, a Dock of up to eight pinned apps, a Shelf for dropped files, clipboard history, live task graphs, and system popups for volume, brightness, audio device, Caps Lock, microphone, battery and Wi-Fi.

## Optional model downloads

Nothing heavy is bundled with Charlie. Every model is a user download shown with its licence first; every pinned file is SHA-256 checked and a mismatch fails closed. Speech models live in **Voice** (Source: Built-in or Model you add) in the Ink layout; **Downloads** lists Listening and Clicking models. Downloads run in the background with progress events; downloaded models stay until removed, needed models cannot be removed, and a model in use cannot be removed.

- **Built-in** models come from the catalogue below and are downloaded from their upstream host.
- **Model you add** lets you choose a model file or folder for a family Charlie already loads (Parakeet-style or Whisper speech-to-text; Supertonic, Kokoro or Piper voices). An unknown family is refused; optional hashes you supply fail closed on mismatch. The row says "Added by you, not checked by Charlie." and points at your folder.
- Local ONNX models need the ONNX Runtime DLL: place `onnxruntime.dll` next to Charlie or in `%APPDATA%\dev.charlie.app\models\`, or set `CHARLIE_ORT_DLL`. Whisper runs through `sherpa-onnx`.
- **GPU acceleration (DirectML-first on Windows):** local ONNX sessions try the DirectML execution provider by default on Windows and fall back to CPU automatically (set `CHARLIE_ORT_DIRECTML=0` / `false` / `off` / `no` to force CPU). It needs an ONNX Runtime DLL built with DirectML plus a compatible GPU and driver; if registration or session creation fails, Charlie logs a short note to stderr and continues on CPU.

| Model | Kind | Licence | Approx size | Upstream |
|---|---|---|---|---|
| Fluid Speech Pro — 25 European languages (int8 + Clean graphs) | Speech to text | CC-BY-4.0 | ~765 MB | FluidVoice-Labs/fluid-speech-pro-onnx |
| Parakeet TDT v2 — English | Speech to text | CC-BY-4.0 | ~631 MB | istupakov/parakeet-tdt-0.6b-v2-onnx |
| Whisper Large v3 Turbo — 99 languages (int8 ONNX via sherpa-onnx) | Speech to text | MIT (OpenAI weights; int8 export by k2-fsa/sherpa-onnx) | ~989 MB | csukuangfj/sherpa-onnx-whisper-turbo |
| Supertonic 3 — 31 languages, 10 voices | Voice | OpenRAIL-M | ~383 MB | Supertone/supertonic-3 |
| Supertonic 2 — compact, 10 voices | Voice | OpenRAIL-M | ~255 MB | Supertone/supertonic-2 |
| Kokoro 82M — English, 11 voices (OpenPhonemizer dictionary BSD-3-Clause-Clear) | Voice | Apache-2.0 | ~94 MB | onnx-community/Kokoro-82M-v1.0-ONNX |
| Piper English — Amy, single voice (OpenPhonemizer dictionary) | Voice | See voice model card (Piper is MIT) | ~60 MB | rhasspy/piper-voices |
| Silero VAD — voice activity detection | Listening | MIT | ~2 MB | onnx-community/silero-vad |
| Wake word — "Hey Charlie" (Charlie V3, owner-trained, openWakeWord-style ONNX pipeline) | Listening | Custom model trained by the owner | ~3 MB | local model files (installed from a local source folder) |
| Laya decision reranker | Click check | Apache-2.0 | ~811 MB | onnx-community/laya-ONNX |
| Icon detector (OmniParser style) | Clicking | AGPL-3.0 (fine-tuned from YOLOv8 per Microsoft's OmniParser v2 model card) | ~12 MB | onnx-community/OmniParser-icon_detect |

The icon detector download is optional: everything keeps working without it using UI Automation and OCR only. The wake word model is installed from the owner's local folder (`CHARLIE_WAKE_SOURCE`) and is not fetched from a public host. Charlie's own code is MIT and ships no weights. See `THIRD-PARTY-NOTICES.md` for upstream repositories and notes.

## Honest comparison

Charlie is not a Skydive clone and does not lead every category. It is a native Windows desktop companion with UI Automation plus OCR targeting, verified and safety-gated PC control, on-screen 2D/3D drawing only on request, optional SHA-256-pinned local speech models and voices, local memory, and zero telemetry. Compared with Open Interpreter, OpenHands, Aider, Continue, Cline, Freefall, Open Skydive and CLI agents such as opencode, oh-my-pi, pi, OpenClaw and Hermes, Charlie is earlier and narrower: Windows-first 0.1 with a Linux backend that passes unit tests in WSL but still needs VM runtime testing, and no macOS backend yet. Read the full balanced comparison in [`docs/COMPARISON.md`](docs/COMPARISON.md).

## Native app, not a web page

Charlie ships as a Tauri 2 Windows desktop installer (NSIS, per-user) with Rust system integration and a bundled React UI. There is no hosted web app or server component; all data stays in `%APPDATA%\dev.charlie.app` and no telemetry is sent. The model-weight licences are separate from Charlie's MIT code licence.

## Build from source

Requirements: Windows 10/11 x64, Node.js 20+ with `pnpm@12.18.0`, Rust 1.92+, WebView2 runtime, MSVC build tools.

```powershell
cd app
pnpm install
pnpm run build
pnpm test
pnpm run lint
cd src-tauri
cargo test --offline --locked --lib
```

Run in development: `cd app; pnpm run tauri:dev`.
Build the installer: `cd app; pnpm run tauri:build --bundles nsis` (output in `app/src-tauri/target/release/bundle/nsis/`).

CI (`.github/workflows/ci.yml`) has a Windows job for `pnpm run build`, `pnpm test`, `pnpm run lint` and `cargo audit`, plus a Rust unit-test matrix on windows-latest, ubuntu-latest and macos-latest with stub non-native backends; nothing in CI sends real input. The scorecard bench (`bench/scorecard.md`, `bench/run.ps1`) is manual on the owner's PC only and refuses to run in CI.

## Documentation

- `docs/ARCHITECTURE.md` — design, current behaviour, earlier measurements and unmeasured quality targets
- `docs/SETTINGS-MAP.md` — every setting, its Ink location, storage file/key and behaviour
- `bench/scorecard.md` / `bench/run.ps1` — manual 20-task Windows scorecard and summary
- `docs/MEMORY.md` — local memory and Hindsight
- `docs/CONNECTIONS.md` — Hermes and Hindsight
- `RELEASE_NOTES.md` — what is in 0.1.0 and what a GitHub release contains
- `THIRD-PARTY-NOTICES.md` — optional models and licences
- `docs/COMPARISON.md` — honest comparison with open-source peers
- `SECURITY.md`, `CONTRIBUTING.md` — vulnerability reporting and development workflow

## Known limitations

- **Windows is the fully tested target; Linux needs VM runtime testing; macOS is left out for now.** Windows 10/11 x64 is complete. The Linux backend (AT-SPI2 seeing, X11/PipeWire portal capture with overlay hiding, XTest/portal input, GlobalShortcuts/X11 hotkeys, Secret Service secrets, pure role/overlay tests) compiles and passes the full unit-test suite in WSL Ubuntu 24.04, but has not yet been run in a GNOME Wayland or X11 session in a VM; some Wayland paths (pointer/keyboard, draining portal shortcut signals, AT-SPI text values) are still skeletal and return clear errors. macOS has no backend yet (stub only; its unit tests are not implemented).
- **Mixed DPI and rotated screens are unit-tested, not verified live.** Multi-monitor and mixed-DPI mapping have stub and unit coverage, including a negative-origin monitor, but live testing was on one monitor; real mixed-DPI and rotated-screen hardware still needs a hands-on check.
- **Wake word and VAD microphone accuracy is not measured in real rooms.** The "Hey Charlie" wake model (custom owner-trained) and Silero VAD run locally with pinned ONNX files and are unit-tested, but real-microphone false-trigger/accuracy and echo behaviour have not been measured on this PC. The wake model is not bundled and must be installed from its local source folder.
- **Gemini Live newer session paths are unit-tested, not yet verified end-to-end.** Per-step `act` results, the `check` tool, screen sharing on ask/never, voice stop words over Live, backup brain switching, near-duplicate and unprompted-turn guards, the echo gate and output detection are covered by unit tests/stubs; they have not been exercised against the live Gemini service. Earlier live probes (warm-session streaming, hands-free server VAD, transcripts and timing) were measured earlier and are recorded in `docs/ARCHITECTURE.md`.
- **Speaker echo cancellation is unit-tested, not yet measured live.** On speakers the continuous microphone runs through WebRTC AEC3 (`sonora`, BSD-3-Clause) against the exact played audio while the echo gate keeps the mic closed until turn completion, drained playback and the configured echo tail; earphones already keep the output gate open. Real headset/speaker switching and AEC quality with live audio are not measured.
- **Speech models.** Earlier live probes verified Fluid Speech Pro, Fluid Clean, Parakeet TDT v2 transcription and Supertonic 3/2, Kokoro and Piper synthesis. Whisper Large v3 Turbo loads through `sherpa-onnx` and is unit-tested, but live transcription with its downloaded files is not measured yet. Human listening review of the voices is still recommended. Models you add are not checked by Charlie beyond family validation and any hashes you provide.
- **Hindsight, Hermes and updates.** Live Hindsight/Hermes servers and an end-to-end update from a published Ed25519-signed manifest and SHA-256-verified installer are not exercised on a live environment. Hindsight/Hermes connection commands exist in the backend; web search, Hermes and Hindsight memory live under Connections and routines/jobs under Advanced.
- **Optional grounding model was skipped.** The built-in picture-grid fallback uses your configured Online or On this PC vision brain (with no extra model download; CLI and Gemini Live fail closed for picture picks). No separate GUI grounding model is included.
- **GPU acceleration.** Local ONNX sessions try DirectML first on Windows with automatic CPU fallback (`CHARLIE_ORT_DIRECTML=0`/`false`/`off`/`no` forces CPU). The ONNX Runtime DLL currently installed on this PC is CPU-only, so DirectML falls back to CPU here.
- **Graphics.** 2D marks and 3D scenes are covered by unit tests and were checked earlier in a headless Chromium/SwiftShader WebGL probe; a live GPU desktop run is still recommended.
- **Background mode is UI Automation only.** It activates controls, types through `ValuePattern.SetValue` (never passwords) and scrolls through `ScrollPattern`; pointer-only steps and real mouse/keyboard behaviour need Hands on.
- **Voice sample preview is wired but not listened to live.** Play a sample calls `voice_preview`, which synthesizes with that downloaded model and its remembered/default voice without changing the active model; human listening review of each voice is still recommended.
- **Live visual check of the rebuilt screens is still recommended.** The automated Playwright check renders the Vite dev build with mocked Tauri calls at 1280 px and passes all 23 reference screens at the 2% threshold, but a fresh signed release build was not re-checked on this PC.
- **Provider catalog** entries are curated static OpenAI-compatible defaults; keys are entered manually (no OAuth/device flows, no silent env-var reads). Codex still reads the user's global `~/.codex/AGENTS.md`, which has no switch.

## License

MIT — see `LICENSE`. Bundled Geist fonts are SIL OFL 1.1 (`app/src/ui/fonts/OFL.txt`); optional models keep their own licences.
