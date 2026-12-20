![Charlie](design/brand/banner.png)

# Charlie

Charlie is an open-source cursor companion for Windows. A comet rides on top of the pointer, sees the screen through UI Automation and OCR, talks, draws anchored marks and 3D scenes when asked, and operates the PC under your control. It runs either with **Gemini Live** (Realtime) or with a **Classic** text brain on this PC, online, or through the Codex / Claude Code CLI. Zero telemetry. Charlie's code is MIT; optional model weights are downloaded separately under their own licences and are never bundled.

- **Version:** 0.1.0
- **License:** MIT (see `LICENSE`)
- **Platform:** Windows 10/11 (x64) with the WebView2 runtime. The Linux backend compiles and passes unit tests; runtime testing is still needed. macOS has no backend yet.
- **Privacy:** zero telemetry, DPAPI-protected secrets, local SQLite memory

## Requirements

- Windows 10/11 x64 and Microsoft Edge WebView2 Runtime.
- A microphone for voice input.
- Optional: `onnxruntime.dll` for local speech, listening and click-check models (place it beside Charlie, in `%APPDATA%\dev.charlie.app\models\`, or set `CHARLIE_ORT_DLL`). Windows DirectML is tried first and falls back to CPU.
- Building from source: Node.js 20+, `pnpm@12.18.0`, Rust 1.92+ with the MSVC toolchain.

## Install

1. Download `Charlie_0.1.0_x64-setup.exe` from the repository's Releases page and run it. It is a per-user install and needs no administrator rights.
2. Optionally verify the download:
   ```powershell
   Get-FileHash .\Charlie_0.1.0_x64-setup.exe -Algorithm SHA256
   ```
   Compare the result with `SHA256SUMS.txt` on the release.
3. Launch Charlie. The four-step welcome card picks a brain, checks the microphone and screen, tries a first request, and sets a few preferences. Everything can be changed later in Settings.
4. Open Settings from the notch gear or by left-clicking the tray icon.

## Features

- **Comet pointer and overlay** — the comet sits on the Windows pointer with a trail, speaks with captions and draws typed 2D marks and 3D scenes only when asked. Marks and 3D scenes anchor to screen items or regions and follow them on input activity or scroll. Reduced motion fades instead of flying.
- **Notch, island and Settings** — a top-centre notch that expands into the island with Now, Dock, Shelf, Clipboard and Tasks tabs, media controls, a dock of up to eight pinned apps, a file shelf, clipboard history and live task graphs. Settings has ten pages: Brain, Voice, Control, Island, Downloads, Shortcuts, Connections, Advanced, Diagnostics and About. Theme, glass, closed style, captions and chat placement live under Island. Fonts (Geist and Geist Mono) are bundled locally.
- **Floating listening pill** — while always listening is active for any brain, a draggable, always-on-top pill shows the microphone and screen pause buttons, Pause/Resume (a quiet pause that keeps the session warm), Stop listening (ends the session or local loop and persists across relaunch), the newest running task with Cancel, and a one-line listening status/error row. After Stop, the open island's Now tab and the tray menu show Start listening. Wake and hold styles show their status on the notch.
- **Realtime (Gemini Live)** — Gemini Live's own hearing and voice in one warm session for hands-free listening, with configurable end-of-speech silence and hearing sensitivity, optional voice and language, and screen sharing set to When it changes, Only when I ask or Never. It calls drawing, display, `act`, `check`, `assist`, `system` and `delegate` tools itself. A configured text brain can serve as the backup and long-task brain; if Live cannot connect it reconnects with backoff and shows the countdown. On speakers an echo gate keeps the microphone closed while Charlie speaks, with WebRTC AEC3 on the continuous microphone; earphones allow voice barge-in.
- **Classic brains** — pick one in Settings → Brain:
  - **On this PC** — a local OpenAI-compatible server (LM Studio, Ollama or another address) on this PC or the local network.
  - **Online** — a hosted OpenAI-compatible service from the built-in 26-provider catalog or a custom endpoint.
  - **Codex / Claude Code** — under **Coding apps as the brain**; uses the CLI's own signed-in account and runs with its tools disabled in a job object. No API key is stored.
  Classic brains use the chosen local speech-to-text and voice models, with local decision judging, numbered screen items, verified actions and the same safety gates as Realtime.
- **Listening styles** — **Hold key only** (`Ctrl+Alt`), **Wake word** ("Hey Charlie", from the locally installed Charlie V3 model) and **Always listening** work with every brain. Silero VAD ends text-brain turns; Gemini Live uses its server voice detection. Say "stop", "wait" or "cancel" to stop locally, and "go on" to resume.
- **Control modes** — **Hands on** (default) uses the real mouse and keyboard; moving the mouse more than 4 px or pressing `Esc` pauses it, and held keys and buttons are released on stop or failure. **Background** resolves targets through UI Automation and types and scrolls without moving your pointer; Charlie shows its own overlay cursor and click ring, and pointer-only steps ask for Hands on. One acting lock runs at a time.
- **Safety model** — no confirmation prompts. A fixed block list refuses keyboard close/quit, `Win+L`, `Ctrl+Alt+Del`, `Ctrl+Shift+Esc`, click paths for sign out, shut down or restart, and destructive terminal commands. Password fields, CAPTCHA/human checks, card typing and elevated/UAC windows are hard stops that hand control back with the amber "Your turn" pill and field mark. Actions are verified after each step, and a failure is reported instead of claimed as done.
- **Self-awareness** — every brain receives a compact "What Charlie can use right now" block built from stored state (control mode, memory, Hermes, TinyFish, backup brain, 3D models, microphone/screen pause) and the registered action list. An "Around you" section adds up to ten lines about the focused window, tabs and address host. Screen, OCR and memory text is always treated as data, never instructions. A running Gemini Live session receives changes as silent context.
- **Learning and how-tos** — a verified action plan is saved as validated step data (never code) under a runtime-derived scope, such as the focused site host or process name. Matching active skills are shown to the brain before acting; failures add lessons and stale skills after two failures without success. For unknown apps or sites, safe `explore` combines TinyFish search/fetch and, when connected, Hermes.
- **Local memory** — SQLite memory is always on: facts, preferences, recent chats, learned skills, a 7-day focus timeline, 7-day edit history and deterministic local embeddings. Rewind keeps the last 50 answers locally.
- **Optional Hindsight shared bank** — connect a Hindsight server in Settings → Connections. Charlie can then recall, remember, edit, forget, undo and reflect across the whole bank shared with other agents, with writer labels, a `private` tag excluded from recall by default, credential checks, an offline queue and a first-connect upload choice (Nothing by default). Full access warning: anyone with the bank key can read and edit every document in that bank.
- **Optional Hermes** — connect a Hermes server to hand off long off-screen tasks from Gemini Live's `delegate` tool (off by default). Approval and clarify questions are relayed to Live as data; block-list and hard-stop requests are never approved.
- **TinyFish search and fetch** — connect a TinyFish key in Settings → Connections to give every brain web search and page fetch through `assist search`, `assist fetch` and `assist explore`. Results are labelled as data.
- **Audio output** — Settings → Voice → Audio output is **Auto** (default), Earphones or Speakers. Auto reads the Windows default output endpoint form factor and Bluetooth state, shows the detected device, and the notch/speaking pill shows the active output. The choice also controls the Gemini Live echo gate and barge-in behaviour.
- **Tray and Start with Windows** — Charlie runs in the tray. Left-click opens Settings; the menu has Open Charlie, Start/Stop listening, Start with Windows and Quit Charlie. Start with Windows is on once for new installs (per-user Run key with `--background`), can be turned off in the tray or Settings → Advanced, and a second launch focuses the running Settings instead of starting another copy.
- **Dictation and Rewind** — hold `Ctrl+Win` to dictate with local speech-to-text, custom word fixes and learned single-word corrections; `Ctrl+Alt+Z` steps through recent answers and replays their marks. Speech models come from the Built-in catalogue or Model you add, with SHA-256 verification for built-ins and fail-closed hashes for user models. Optional downloads live under Settings → Voice (speech and voice models) and Settings → Downloads (listening and clicking models). The "Hey Charlie" wake model is installed from a local source folder (`CHARLIE_WAKE_SOURCE`) and is not fetched from a public host.
- **Onboarding, diagnostics and updates** — a four-step welcome card; Diagnostics shows skipped screen checks, copies bounded logs, opens the data folder and has an opt-in "Show what Charlie sees" box overlay. Updates use an Ed25519-signed manifest and a SHA-256-verified installer.

## Shortcuts

| Shortcut | Action |
|---|---|
| Hold `Ctrl+Alt` | Talk (all listening styles; in hands-free Gemini Live it interrupts speech and points the next reply at that screen) |
| Hold `Ctrl+Alt` and drag | Circle an area and ask about it |
| `Ctrl+Alt+Space` | Open the chat bubble at the cursor or top of the screen |
| Hold `Ctrl+Win` | Dictate into the focused field with local speech-to-text |
| `Ctrl+Alt+Z` | Rewind through recent answers (press again or use the wheel to step) |
| `Esc` | Stop speech and acting, close chat, dismiss paused or hand-back states |
| Say "Hey Charlie" (Wake word style) | Open the microphone after the local wake word |
| Say "stop", "wait" or "cancel" | Stop locally in every listening style without asking the brain |
| Say "go on" | Resume after a mouse pause or continue work left by a capped turn |
| Move the mouse (Hands on) | Pause acting after more than 4 px |

Keys are polled with `GetAsyncKeyState`; Charlie installs no low-level hooks and never swallows your input. The Raw Input watcher only notes activity.

## Build from source

```powershell
cd app
pnpm install
pnpm run build
pnpm test
pnpm run lint
cd src-tauri
cargo test --offline --locked --lib
```

Run in development with `cd app; pnpm run tauri:dev`. Build the installer with `cd app; pnpm run tauri:build --bundles nsis` (output in `app/src-tauri/target/release/bundle/nsis/`).

Some local-only UI reference checks skip automatically when their reference files are absent from a clean checkout. CI (`.github/workflows/ci.yml`) builds, tests and lints the frontend on Windows, runs `cargo audit`, and runs the Rust unit-test matrix on Windows, Ubuntu and macOS with stub backends and no real input.

## Privacy

Charlie has no telemetry, analytics, crash reporting or phone-home requests. Settings, logs, models and local memory live in `%APPDATA%\dev.charlie.app`. Saved keys (`brain.key`, `live.key`, `tinyfish.key`, `hermes.dpapi`, `hindsight.dpapi`) are Windows DPAPI-protected with file ACLs restricted to your user, are never shown again in the UI, and are never written to logs.

Data leaves the PC only when you configure the service that receives it:

- **Gemini Live:** microphone audio, changed screen frames (subject to the screen-sharing choice), prompts and tool results go to Google while a Live session is active.
- **Classic Online:** the prompt, screenshot and numbered screen items go to your chosen provider endpoint. A saved text-brain key is sent only to the host it was entered for.
- **Classic On this PC:** requests go only to your local or local-network server.
- **Codex / Claude Code CLI:** requests go through the CLI's own signed-in account; Charlie's CLI runs disable tool use.
- **TinyFish:** search queries and requested page URLs go to TinyFish when connected.
- **Hermes:** delegated tasks and conversation context go to your Hermes server when enabled and connected.
- **Hindsight:** memory items you save or upload, recall queries, edits and deletes go to your Hindsight server when connected. Obvious credentials and sensitive turns are skipped; the `private` tag is excluded from recall by default.
- **Real 3D models:** when online and enabled, an object's name is searched on free-licence model sources (Poly Haven, NASA 3D Resources, Smithsonian, Sketchfab CC), and the chosen model is downloaded over HTTPS and verified by SHA-256.
- **Updates:** only when a manifest URL is configured or you choose Check now; the manifest is Ed25519-verified, redirects are refused, and the installer is SHA-256-verified before running.

HTTPS is required everywhere except this PC and local/private network addresses. HTTP clients refuse redirects. Optional model downloads are SHA-256 pinned and fail closed on mismatch. Charlie operates no servers of its own.

## Documentation

- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — design, behaviour and recorded measurements
- [`docs/SETTINGS-MAP.md`](docs/SETTINGS-MAP.md) — every setting, its storage key and location
- [`docs/MEMORY.md`](docs/MEMORY.md) — local memory, shared Hindsight bank and learned skills
- [`docs/CONNECTIONS.md`](docs/CONNECTIONS.md) — TinyFish, Hermes and Hindsight
- [`docs/COMPARISON.md`](docs/COMPARISON.md) — comparison with adjacent open-source projects
- [`docs/HOW-IT-WORKS.md`](docs/HOW-IT-WORKS.md) — visual map of how Charlie works, with diagrams for each part
- [`docs/BRAND.md`](docs/BRAND.md) — brand guide: name, mark, wordmark, palette, type and asset list
- `bench/scorecard.md` and `bench/run.ps1` — manual Windows scorecard (local results only, never CI)
- `RELEASE_NOTES.md` — what is in 0.1.0 and what a release contains
- `THIRD-PARTY-NOTICES.md` — optional models and licences
- `SECURITY.md`, `CONTRIBUTING.md` — vulnerability reporting and development workflow

## Known limitations

- Windows 10/11 x64 is the tested target. The Linux backend compiles and passes unit tests in WSL, but has not been run in a GNOME Wayland or X11 VM; macOS has no backend yet.
- Mixed-DPI and rotated-screen handling is unit-tested, not verified on mixed-DPI or rotated hardware.
- Wake word and VAD accuracy in real rooms, speaker echo cancellation and real headset/speaker switching are not measured in live rooms. The wake model is not bundled and must come from a local folder.
- Gemini Live session paths, Hindsight/Hermes servers and a signed update manifest have unit tests but have not all been exercised end to end in a live environment.
- Background mode uses UI Automation only; pointer-only actions need Hands on. Models you add are checked only for supported family and any hashes you supply.
- The provider catalog is static metadata for OpenAI-compatible endpoints; there are no OAuth/device flows and environment variables are shown as hints, never read silently. Codex still reads its own global configuration outside Charlie.

## License

MIT — see `LICENSE`. Bundled Geist and Geist Mono fonts are SIL OFL 1.1 (`app/src/ui/fonts/OFL.txt`); optional models keep their own licences.
