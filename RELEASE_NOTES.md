# Release notes

## 0.1.0

First release of Charlie, an open-source MIT cursor companion for Windows.

**Platforms:** tested and shipped for Windows 10/11 x64 only. Linux code compiles and passes unit tests but has not been run as an app; macOS is not supported yet.

### Highlights

- **Cursor companion:** comet pointer on top of the Windows cursor, screen reading through UI Automation and OCR (optional icon detector), spoken answers, typed 2D marks and 3D scenes drawn only when requested, and PC control with verified steps.
- **Notch, island and floating pill:** Ink notch and expandable island (Now, Dock, Shelf, Clipboard, Tasks), ten-page Settings, four-step Welcome card, floating always-listening pill with mic/screen pause, Pause/Resume, Stop listening and running-task row; Start listening in the open island and tray menu.
- **Two brain paths:** Realtime uses Gemini Live for speech-to-speech with screen sharing controls, backup/long-task brain and live tool calls. Classic uses On this PC (LM Studio, Ollama or other local server), Online (26-provider OpenAI-compatible catalog) or Codex / Claude Code CLI with tools disabled. Hold key, Wake word and Always listening styles work with every brain.
- **Control:** Hands on (real mouse and keyboard with take-back on movement or Esc) and Background (UI Automation without moving the pointer). No confirmation prompts; fixed block list and hard stops for passwords, CAPTCHA, card typing and UAC/elevated windows. One acting lock; held input released on stop or failure.
- **Self-awareness and learning:** capabilities and "Around you" context for every brain, live refresh in Gemini Live sessions, and learned how-tos stored as validated step data per runtime scope. TinyFish search/fetch powers lookup and safe exploration; Hermes is optional for long tasks.
- **Memory and connections:** local SQLite memory always on (facts, preferences, chats, skills, timeline, edit history), optional shared Hindsight bank with offline queue and first-connect upload choice, optional Hermes, and TinyFish search/fetch. Keys are DPAPI-protected.
- **Voice, audio and listening:** local speech-to-text and voice models with SHA-256-pinned built-in downloads or user-added models; Silero VAD; optional "Hey Charlie" wake model from a local folder; Audio output Auto/Earphones/Speakers with echo gating and WebRTC AEC3 on speakers.
- **Desktop integration:** tray app with Open Charlie, Start/Stop listening, Start with Windows (per-user Run key, default on for new installs) and Quit Charlie; single-instance behavior; Rewind; Ctrl+Win dictation; bounded diagnostic logs; Ed25519-signed update manifest checks and SHA-256 installer verification.
- **Privacy:** zero telemetry. Data is sent only to services you configure (Gemini, your chosen endpoint or CLI, TinyFish, Hermes, Hindsight, optional 3D model sources, update manifest). HTTPS is required except on this PC or local/private networks; redirects are refused.

### Release assets

- `Charlie_0.1.0_x64-setup.exe` — NSIS per-user installer for Windows x64.
- `SHA256SUMS.txt` — SHA-256 checksums for the installer and release files.
- `update-manifest.json` — Ed25519-signed update descriptor (when published with the release).

### Requirements

Windows 10/11 x64 with the WebView2 runtime. Optional `onnxruntime.dll` for local ONNX models (CPU or DirectML). No model weights are bundled; downloads are user-initiated and SHA-256 pinned.

### Known limitations

- Windows is the tested target; the Linux backend passes unit tests but needs VM runtime testing, and macOS has no backend yet.
- Mixed-DPI and rotated displays, live speaker echo cancellation, and real-room wake word/VAD accuracy are not fully verified.
- Live Hindsight/Hermes servers and an end-to-end signed update from a published manifest have not all been exercised end to end.
- Background mode is UI Automation only; pointer-only steps need Hands on.
- The provider catalog is static metadata for OpenAI-compatible endpoints; there are no OAuth/device flows.
