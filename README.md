# Charlie

An open-source cursor companion for Windows: a comet that rides beside your pointer, sees your screen, talks, draws and animates 3D figures in time with its voice, and operates the PC under your control. Realtime mode listens hands-free with pause/stop controls in the notch; Classic mode works with any OpenAI-compatible brain or the ChatGPT/Claude CLIs. Local memory is always on; local speech-to-text and voice models are optional one-click downloads.

- **License:** MIT
- **Version:** 0.1.0
- **Platform:** Windows 10/11 (x64), WebView2 runtime
- **Privacy:** zero telemetry, DPAPI-protected secrets on this device, local SQLite memory

## Install

1. Download `Charlie_0.1.0_x64-setup.exe` from Releases and run it (per-user install, no admin needed).
2. Check the download if you like:
   ```powershell
   Get-FileHash .\Charlie_0.1.0_x64-setup.exe -Algorithm SHA256
   ```
   Compare with the published `SHA256SUMS.txt`.
3. Launch Charlie. The four-page welcome opens once: pick a mode and brain, check your microphone and screen, try holding `Ctrl+Alt`, and choose extras.
4. Open Settings from the notch pill or tray to add your model key (saved with Windows DPAPI, never shown again).

### Bring your own brain

Settings → Brain:

- **Realtime** — Gemini Live (`gemini-4-live` by default). Realtime is **hands-free**: one warm session listens continuously through server voice detection, receives changed screen frames every 500 ms, refreshes numbered items locally without sending them as user turns, streams input transcription, answers in one short sentence only when addressed, and calls drawing, 3D and acting tools itself rather than telling you to click. Explicit short commands (`click Save`, `open Notepad`) can be acted on by the guarded local fast lane while you are still speaking. The notch pill shows **Pause/Resume** (microphone) and **Stop** (speech and acting) while listening. Pressing `Ctrl+Alt` still focuses the next reply at the screen under your cursor; `Esc` stops a reply or acting run. Uses Gemini Live's native voice and hearing; local STT/TTS models are not used in Realtime. Requires its own Gemini key.
- **Classic** - local speech-to-text -> Brain -> local voice. Pick an OpenAI-compatible endpoint from the built-in **26-provider catalog** (OpenAI, Google Gemini, OpenRouter, Groq, DeepSeek, xAI, Mistral, Together, Fireworks, Cerebras, DeepInfra, Hugging Face, NVIDIA NIM, Z.AI, Moonshot, MiniMax, OpenCode Zen, OpenCode Go, Vercel AI Gateway, DashScope, plus local LM Studio, Ollama, llama.cpp, vLLM, Jan and GPT4All) or Custom; or connect **ChatGPT** through the installed Codex CLI or **Claude** through Claude Code. The provider dropdown fills a known base URL, shows an environment-variable hint (keys are still stored encrypted in Charlie), keeps the URL editable, and falls back to a typed model ID when `/models` is unavailable. Voice questions are transcribed locally for every Classic provider, so local vision models that reject raw audio (for example LM Studio `lfm3-omni-2b`, `lfm3-vl-2b`, `google/gemma-4-e2b/e4b`) work as the Classic brain; a local voice download speaks answers, otherwise Windows voices. Classic endpoint/model/key and Realtime's Gemini key/Live model are stored separately and switching modes never overwrites either side; Settings -> Voice shows the local speech pickers only in Classic mode.

## Hotkeys and gestures

| Gesture | Action |
|---|---|
| Hold `Ctrl+Alt` | Talk (push-to-talk; in Realtime hands-free it focuses that screen for the next reply) |
| Hold `Ctrl+Alt` + drag | Circle an area and ask about it |
| `Ctrl+Alt+Space` | Open the chat box at the cursor |
| `Ctrl+Alt+Z` | Rewind through recent answers (repeat or wheel to step) |
| Hold `Ctrl+Win` | Dictate into the focused field (local STT) |
| `Esc` | Stop the current reply, close the chat, pause acting, or dismiss the current run |

Keys are polled with `GetAsyncKeyState`; Charlie installs no low-level hooks and never swallows your input. Moving the mouse more than 4 pixels during Drive acting pauses it. In Background mode Charlie uses its own overlay cursor and UI Automation, so your real pointer is never moved.

## What it does

- **See and ask** — every question gets a ranked, window-tagged list of UI Automation controls and OCR lines (at least a third of the budget kept for text), with exact item ids so marks and clicks land on the real control. Marks follow items when the page scrolls or the window moves.
- **Draw and explain in 3D** — validated 2D marks (circle, arrow, underline, frame, label, target, connect, check, cross, path, write) and Three.js 3D scenes (box, sphere, cylinder, cone, torus, lathe, extrude, tube) with animated build-in, spin, float, labels and fade-out.
- **Operate the PC safely** — four control modes in Settings → Control: Dry-run (report only), Background (UI Automation invoke shown by Charlie's own overlay cursor, never moving your mouse), Drive (default; real mouse and keyboard), Guide (instructions only). Irreversible actions (send, delete, pay, credential-adjacent, risky shell, close/quit) show a 30-second Cancel/Now pill; close/quit and credential actions always ask. Password fields, CAPTCHA, card typing and UAC/elevated windows hand control back with an amber "Your turn" mark on the field. After a take-back, a Resume pill continues the remaining steps.
- **Type by voice** — hold `Ctrl+Win`: local STT, field-aware cleanup, custom dictionary, learned single-word corrections, UI Automation insertion with clipboard restore, and in-place revisions ("change that to…", "scratch that").
- **Remember locally** — SQLite memory of facts, preferences and recent chats with keyword plus small deterministic embeddings.
- **Calm top-centre island** — one flat graphite or light surface for the clock, music, system popups, Charlie's listening/speaking/acting states and Settings, with curved shoulders and no outer borders or drop shadows. The notch re-asserts topmost after foreground changes and on a slow tick, so other apps (including topmost/fullscreen windows) no longer cover it, while still stepping under taskbar/tray flyouts so they stay clickable. Click the closed notch to expand it (hover never opens it); it stays open until you press the cross at the top right. The gear opens Settings, where the sidebar keeps only the working sections: **Brain, Voice, Control, Island, Downloads, Shortcuts, About**. Theme, minimized pill, expanded media player, captions, chat placement, comet trail, Rewind and dock apps live under **Island**; mode, provider/key/model and what Charlie listens to live under **Brain**. Tasks graphs update in place with smooth animation and held auto-scale ceilings instead of rebuilding every poll. Both themes extend to onboarding and the cursor chat.

## Optional model downloads

Settings → Downloads groups models under **Speech-to-text**, **Text-to-speech** and **Screen helpers**. Each card shows the license before downloading; every file is SHA-256 pinned and fails closed; nothing heavy is bundled. Downloads run in the background without blocking the app. Local ONNX models need the ONNX Runtime DLL: place `onnxruntime.dll` next to Charlie or in `%APPDATA%\dev.charlie.app\models\`, or set `CHARLIE_ORT_DLL`.

Pick the active model and voice in Settings → Voice once downloaded; those pickers are used in Classic mode (STT also powers Ctrl+Win dictation), while Realtime uses Gemini Live's native audio.

| Model | Kind | License | Size | Repository |
|---|---|---|---|---|
| Fluid Speech Pro — 25 European languages (int8 + Clean graph) | STT | CC-BY-4.0 | ~765 MB | FluidVoice-Labs/fluid-speech-pro-onnx |
| Parakeet TDT v2 — English | STT | CC-BY-4.0 | ~631 MB | istupakov/parakeet-tdt-0.6b-v2-onnx |
| Supertonic 3 — 31 languages (10 voices) | TTS | OpenRAIL-M | ~383 MB | Supertone/supertonic-3 |
| Supertonic 2 — compact (10 voices) | TTS | OpenRAIL-M | ~255 MB | Supertone/supertonic-2 |
| Kokoro 82M — English (11 voices, OpenPhonemizer dictionary) | TTS | Apache-2.0 + BSD-3-Clause-Clear | ~104 MB | onnx-community/Kokoro-82M-v1.0-ONNX |
| Piper English — Amy (OpenPhonemizer dictionary) | TTS | See voice model card | ~70 MB | rhasspy/piper-voices |
| Quick-decision reranker (Laya ONNX) | Icon reranker | Apache-2.0 | ~811 MB | onnx-community/laya-ONNX |
| Icon detector (OmniParser style) | Icon detector | AGPL-3.0 | ~12 MB | onnx-community/OmniParser-icon_detect |

The icon detector weights are **AGPL-3.0** (fine-tuned from YOLOv8 per Microsoft's OmniParser v2 model card). The download is optional and everything works without it using UI Automation + OCR only.

See `THIRD-PARTY-NOTICES.md` for details.

## Honest comparison

Charlie is not a Skydive clone and does not lead every category. It is a native Windows desktop companion with Windows UI Automation + OCR targeting, verified and safety-gated PC control, on-screen 2D/3D drawing, optional SHA-256-pinned local speech models, local memory and zero telemetry. Compared with Open Interpreter, OpenHands, Aider, Continue, Cline, Freefall, Open Skydive and CLI agents such as opencode, oh-my-pi, pi, OpenClaw and Hermes, Charlie is earlier and narrower: Windows-only 0.1, Gemini Live server-VAD turns rather than raw-audio full duplex, a curated OpenAI-compatible provider catalog rather than models.dev or OAuth/device flows, and Background mode supports UI Automation clicks only. Read the full balanced comparison in [`docs/COMPARISON.md`](docs/COMPARISON.md).

## Native app, not a web page

Charlie ships as a signed-ready Tauri 2 Windows desktop installer (NSIS, per-user) with Rust system integration and a bundled React UI. There is no hosted web app or server component; all data stays in `%APPDATA%\dev.charlie.app` and no telemetry is sent.

## Build from source

Requirements: Windows 10/11 x64, Node.js 20+ with `pnpm@12.18.0`, Rust 1.92+, WebView2 runtime, MSVC build tools.

```powershell
cd app
pnpm install
pnpm run build
pnpm test
pnpm run lint
cd src-tauri
cargo test --locked --lib
```

Run in development: `cd app; pnpm run tauri:dev`.
Build the installer: `cd app; pnpm run tauri:build --bundles nsis` (output in `app/src-tauri/target/release/bundle/nsis/`).


## Documentation

- `docs/ARCHITECTURE.md` — design, behaviour and measured numbers
- `docs/SETTINGS-MAP.md` — every setting, where it lives, where it is stored
- `docs/MEMORY.md` — local memory and Hindsight
- `docs/CONNECTIONS.md` — Hermes and Hindsight
- `RELEASE_NOTES.md` — what is in 0.1.0 and what a GitHub release contains
- `THIRD-PARTY-NOTICES.md` — optional models and licenses
- `docs/COMPARISON.md` - honest comparison with open-source peers and the boundaries of 0.1.0
- `SECURITY.md`, `CONTRIBUTING.md` - vulnerability reporting and development workflow

## Known limitations (0.1.0)

- Two-monitor hardware and mixed DPI are covered by unit tests with a negative-origin monitor but were measured live on one monitor only.
- Local STT and TTS engines were exercised with live Rust probes (Fluid standard, Fluid Clean and Parakeet v2 transcribed the SAPI WAV; Supertonic 3, Supertonic 2, Kokoro and Piper synthesized audio at their expected rates); human listening review of each voice is still recommended.
- Live Hindsight/Hermes servers and an end-to-end update from a published signed manifest are not exercised on a live environment.
- Hands-free Realtime sends microphone audio and changed screen frames to Gemini Live while Realtime mode is selected; switch to Classic or pause the notch pill to stop listening.
- Drive mode moves the real mouse/keyboard; use Background mode for UI Automation clicks with Charlie's own cursor and an untouched real pointer. Background mode does not type, press keys, scroll or drag yet.
- Realtime uses Gemini Live server voice detection and pauses microphone upload while Charlie speaks to avoid speaker echo; it is not raw-audio full duplex, and general planning still uses the large model. The local early lane acts mid-utterance only on explicit click/tap/press/open commands.
- Graphics verified: 2D marks and 3D scenes are covered by unit tests plus a headless Chromium/SwiftShader WebGL probe (marks render, 3D renders, expired scenes clear without ghost pixels). A live GPU/speaker run on the owner's desktop is still recommended.
- Provider catalog entries are curated static OpenAI-compatible defaults; keys are entered manually and stored encrypted in Charlie (no OAuth device flows, no silent env-var reads, no per-provider key vault yet).
- Wake word and additional UI languages are deferred beyond 0.1.

## License

MIT — see `LICENSE`.
