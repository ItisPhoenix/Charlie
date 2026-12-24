<p align="center">
  <img src="docs/img/charlie-hero.webp" alt="Thousands of cursors burst into the word Charlie, then form an eye, a voice wave and a pointer" width="100%">
</p>

<h3 align="center">A cursor companion for Windows that sees your screen, talks with you and uses your PC.</h3>

<p align="center">
  <img alt="Version 0.1.5" src="https://img.shields.io/badge/version-0.1.5-7F77DD?style=flat-square">
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4?style=flat-square&logo=windows&logoColor=white">
  <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2-24C8DB?style=flat-square&logo=tauri&logoColor=white">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-1.92+-000000?style=flat-square&logo=rust&logoColor=white">
  <img alt="React and TypeScript" src="https://img.shields.io/badge/React-TypeScript-3178C6?style=flat-square&logo=typescript&logoColor=white">
  <img alt="MIT licence" src="https://img.shields.io/badge/licence-MIT-1D9E75?style=flat-square">
  <img alt="Zero telemetry" src="https://img.shields.io/badge/telemetry-none-1D9E75?style=flat-square">
</p>

<p align="center">
  <a href="https://github.com/ItisPhoenix/Charlie/releases/latest"><img alt="Download for Windows" src="https://img.shields.io/badge/Download_for_Windows-7F77DD?style=for-the-badge"></a>
  <a href="https://itisphoenix.github.io/Charlie/"><img alt="Visit the website" src="https://img.shields.io/badge/Website-1D9E75?style=for-the-badge"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#what-it-does">What it does</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="docs/HOW-IT-WORKS.md">How it works</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="#contribute">Contribute</a>
</p>

---

Charlie is an open-source AI companion that lives on your mouse pointer. A comet comes to the Windows cursor when you talk to it, reads the screen through UI Automation and OCR, answers out loud, and clicks, types and scrolls for you while you stay in control. Talk to it hands-free with **Gemini Live**, or run a **Classic** brain on your own PC (LM Studio, Ollama), an online provider, or the Codex / Claude Code CLI.

## See it work

> "Hey Charlie. Find my favourite artist, and play the second video."

<p align="center">
  <img src="docs/img/charlie-demo.webp" alt="Charlie opens the browser, searches for the artist and plays the second video, ticking off a to-do list on its pill" width="100%">
</p>

Charlie splits the request into a to-do list on its floating pill and crosses each step off as it goes.

<sub>Animated from the launch video: simulated screen, shortened.</sub>

### Real runs

<table>
  <tr>
    <td width="33%" valign="top"><a href="https://itisphoenix.github.io/Charlie/#demo"><img src="https://itisphoenix.github.io/Charlie/media/reaction.webp" alt="Reaction test clip" width="100%"></a><br><b>Reaction test</b><br>37 ms average. Human median: 273 ms.</td>
    <td width="33%" valign="top"><a href="https://itisphoenix.github.io/Charlie/#demo"><img src="https://itisphoenix.github.io/Charlie/media/2048.webp" alt="2048 clip" width="100%"></a><br><b>2048</b><br>4,912 points in 344 moves, up to the 512 tile.</td>
    <td width="33%" valign="top"><a href="https://itisphoenix.github.io/Charlie/#demo"><img src="https://itisphoenix.github.io/Charlie/media/words.webp" alt="Word games clip" width="100%"></a><br><b>Word games</b><br>Krillion, then Chainle.</td>
  </tr>
</table>

Watch them on the [website](https://itisphoenix.github.io/Charlie/#demo).

<sub>Built from a real screen recording. Charlie hides from screen capture, so its cursor, pill and notch are redrawn on top.</sub>

## Highlights

| What you get | How it works |
|---|---|
| 🗣️ **Talk, don't type** | Always listening, wake word ("Hey Charlie") or hold `Ctrl+Alt`. Interrupt it any time with your voice or `Esc`. |
| 👀 **Sees what you see** | UI Automation, OCR and screen frames, so it knows the window, the tabs and the button you mean. |
| 🖱️ **Uses your PC** | Hands on (real mouse and keyboard) or Background (no cursor movement). Every step is checked, and failures are reported, never claimed as done. |
| 🧠 **Any brain** | Gemini Live, a local model, 26 online providers, or Codex / Claude Code with their tools turned off. |
| 📝 **Learns from you** | Local memory is always on. Correct it once and it keeps the lesson. Optional shared memory through Hindsight. |
| 🔒 **Yours, privately** | Zero telemetry, keys protected with Windows DPAPI, and a fixed block list plus hard stops for passwords, CAPTCHAs, cards and admin prompts. |

## Install

1. Download `Charlie_0.1.5_x64-setup.exe` from [**Releases**](https://github.com/ItisPhoenix/Charlie/releases/latest) and run it. It installs for your user only, with no admin rights needed.
2. Optional: check the download.
   ```powershell
   Get-FileHash .\Charlie_0.1.5_x64-setup.exe -Algorithm SHA256
   ```
   Compare it with `SHA256SUMS.txt` on the release.
3. If Windows SmartScreen says "Windows protected your PC", that is because the installer isn't code-signed yet. Check the hash above, then choose **More info → Run anyway**.
4. Launch Charlie. The welcome asks what to call you, picks a brain, checks the microphone and screen, and tries a first request.
5. Settings open from the notch gear or a left-click on the tray icon.

Updates arrive by themselves: Charlie checks a signed manifest, installs silently and reopens.

**Needs:** Windows 10/11 x64 with the WebView2 runtime and a microphone. Optional: `onnxruntime.dll` for local speech, listening and click-check models (beside Charlie, in `%APPDATA%\dev.charlie.app\models\`, or set by `CHARLIE_ORT_DLL`). DirectML is tried first, with CPU as the fallback.

## What it does

<p align="center">
  <img src="docs/img/how-big-picture.svg" alt="How Charlie works" width="85%">
</p>

<details open>
<summary><b>Brains</b></summary>

- **Realtime (Gemini Live):** two warm sessions, one that talks and one that works on the screen, with Gemini's own hearing and voice, screen sharing (when it changes, only when asked, or never), and live tool calls for acting, checking, memory and delegation. A text brain can be the backup and long-task brain. On speakers an echo gate and WebRTC AEC3 keep Charlie from hearing itself; on earphones you can talk over it.
- **Classic:** local speech-to-text and voice with a text brain:
  - **On this PC:** LM Studio, Ollama or any local OpenAI-compatible server.
  - **Online:** a built-in 26-provider catalogue or your own endpoint.
  - **Codex / Claude Code:** uses the CLI's own sign-in, runs with its tools disabled, and stores no API key.
</details>

<details>
<summary><b>Control and safety</b></summary>

<p align="center">
  <img src="docs/img/charlie-your-turn.webp" alt="Charlie stops at a password field and shows the amber Your turn pill" width="85%">
</p>

- **Hands on** (default) uses the real mouse and keyboard. Moving the mouse more than 24 px or pressing `Esc` pauses it, and held keys and buttons are always released.
- **Background** works through UI Automation without moving your pointer, with its own overlay cursor.
- **What you ask for runs at once.** Charlie asks only before paying, deleting for good, or sending or deleting something you did not ask for. A fixed block list refuses keyboard close/quit, `Win+L`, `Ctrl+Alt+Del`, `Ctrl+Shift+Esc`, sign-out or shut-down clicks and destructive terminal commands.
- **Hard stops** hand control back with an amber "Your turn" pill on password fields, CAPTCHAs, card typing and UAC/elevated windows.
- One action runs at a time, and each step is verified.
</details>

<details>
<summary><b>On screen</b></summary>

- **Comet pointer** with a trail and captions.
- **Notch and island** at the top of the screen with Now, Dock, Shelf, Clipboard and Tasks.
- **Floating pill** while listening: microphone and screen pause, Pause/Resume, Stop listening, the running task with Cancel, and a to-do list for multi-step requests.
- Frosted glass and ambient themes, bundled Geist fonts, light and dark.
</details>

<details>
<summary><b>Memory and learning</b></summary>

- **Local memory** (SQLite) is always on: facts, preferences, recent chats, a 7-day focus timeline and edit history.
- **Lessons from corrections:** tell it how you want something done and it remembers.
- **Learned how-tos** are saved as validated step data, never code, per app or site.
- **Optional connections:** Hindsight (shared memory bank with an offline queue), Hermes (long off-screen tasks) and TinyFish (web search and page fetch).
</details>

<details>
<summary><b>Everyday tools</b></summary>

- Hold `Ctrl+Win` to dictate into any field with local speech-to-text.
- `Ctrl+Alt+Z` rewinds through recent answers.
- Tray app with Start with Windows, single-instance behaviour and Diagnostics with bounded logs.
- Speech models from a built-in catalogue (SHA-256 verified) or your own.
</details>

## Shortcuts

| Shortcut | Action |
|---|---|
| Hold `Ctrl+Alt` | Talk (interrupts speech in Gemini Live) |
| Hold `Ctrl+Alt` and drag | Circle an area and ask about it |
| `Ctrl+Alt+Space` | Open the chat bubble |
| Hold `Ctrl+Win` | Dictate into the focused field |
| `Ctrl+Alt+Z` | Rewind through recent answers |
| `Esc` | Stop speech and acting |
| "Hey Charlie" | Wake word (Wake word style) |
| "stop", "wait", "cancel" / "go on" | Stop locally / resume |
| Move the mouse | Pause acting (Hands on) |

Keys are read by polling `GetAsyncKeyState`. Charlie installs no low-level hooks and never swallows your input.

## Privacy

No telemetry, analytics, crash reporting or phone-home requests. Settings, logs, models and memory live in `%APPDATA%\dev.charlie.app`. Saved keys are DPAPI-protected, locked to your Windows user, never shown again and never logged.

Data leaves your PC only for services you set up:

| Service | What it receives |
|---|---|
| Gemini Live | Microphone audio, changed screen frames (per your sharing choice), prompts and tool results |
| Classic Online | The prompt, screenshot and numbered screen items |
| Classic On this PC | Nothing leaves your PC or local network |
| Codex / Claude Code | Requests through the CLI's own account |
| TinyFish | Search queries and page URLs |
| Hermes | Delegated tasks and their context |
| Hindsight | Memory you save or upload, recall queries and edits (credentials and `private` items are skipped) |
| Updates | A signed manifest check; the installer is SHA-256-verified before it runs |

HTTPS is required everywhere except your own PC and local network. Model downloads are SHA-256 pinned and fail closed. Charlie runs no servers of its own.

## Build from source

Needs Node.js 20+, `pnpm@12.18.0` and Rust 1.92+ with the MSVC toolchain.

```powershell
cd app
pnpm install
pnpm run build
pnpm test
pnpm run lint
cd src-tauri
cargo test --locked --lib
```

Run it with `pnpm run tauri:dev`, and build the installer with `pnpm run tauri:build --bundles nsis` (both from `app/`). CI runs on Windows: build, tests, lint, `cargo audit` and the Rust unit tests.

## Documentation

| Guide | What's in it |
|---|---|
| [How it works](docs/HOW-IT-WORKS.md) | Visual map of every part, with diagrams |
| [Memory](docs/MEMORY.md) | Local memory, Hindsight and learned skills |
| [Connections](docs/CONNECTIONS.md) | TinyFish, Hermes and Hindsight |

Also: [`RELEASE_NOTES.md`](RELEASE_NOTES.md), [`SECURITY.md`](SECURITY.md), [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md).

## Contribute

Charlie is at 0.1.5 and there is plenty to do. Good places to start:

- **Try it and report what breaks.** [Open an issue](https://github.com/ItisPhoenix/Charlie/issues/new) with what you asked for, what happened and your Windows version.
- **Bring it to macOS or Linux.** OS calls sit behind `app/src-tauri/src/platform/`. Linux has backend code that isn't built or tested right now; macOS has none yet.
- **Test it on real hardware.** Mixed-DPI and rotated screens, wake word and echo cancellation all need real-world checks.

Read [`CONTRIBUTING.md`](CONTRIBUTING.md) first, and report security problems privately as [`SECURITY.md`](SECURITY.md) describes.

## Support

Charlie is free. If it helps you, star the repo or [chip in by UPI](https://itisphoenix.github.io/Charlie/#support) for the next idea.

## Known limitations

- **Windows 10/11 x64 is the only tested platform.** Linux has backend code that isn't built or tested right now; macOS has none yet.
- Mixed-DPI and rotated screens are unit-tested, not verified on real hardware.
- Wake word, voice detection and echo cancellation aren't measured in real rooms. The wake model isn't bundled and comes from a local folder.
- Some Gemini Live, Hindsight and Hermes paths have unit tests but haven't all been run end to end.
- Background mode uses UI Automation only; pointer-only actions need Hands on.

## Licence

MIT, see [`LICENSE`](LICENSE). Bundled Geist and Geist Mono fonts are SIL OFL 1.1; optional models keep their own licences and are never bundled.
