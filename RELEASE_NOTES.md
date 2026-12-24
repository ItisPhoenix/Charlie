# Release notes

## 0.1.5

- **Calls you by your name:** the new welcome opens in the notch, asks what Charlie should call you and ends with a real try. To see it again, choose Welcome tour in Settings → About.
- **Files are safe while typing:** when Charlie cleared a field before typing while a list of files was in front, it could delete the files in it. It now clears only a text field.
- **Fewer wrong clicks:** Charlie looks for things by their exact name, also in long lists and open menus, waits for a menu to open, and presses nothing when something else is in that spot.
- **No double presses:** it presses once and checks. After three tries that change nothing it takes another way.
- **Files:** it can select several items with Ctrl or Shift and drag them together.
- **Asks when it matters:** what you ask for still runs at once. Charlie asks only before paying, deleting for good, or sending or deleting something you did not ask for. One switch in Settings → Control turns it off.
- **Shows up when needed:** the comet appears while you talk or Charlie works, then leaves.
- **Quiet in games and films:** in full screen Charlie answers only to its name or Ctrl+Alt, and hides its pill.
- **Goes on where it stopped:** cut in while it talks, say "continue", and it carries on from the same word.
- **Small mouse bumps no longer stop the work.** A real move or Esc still does.
- **Does instead of only saying:** when Charlie says it did something, or cannot do it, without having tried, it is told to try.
- **Learns from mistakes:** it remembers what failed for a task, and your newest correction counts at once.
- **Long jobs use fewer tokens**, and long waits end as soon as the screen is ready.
- **Hermes:** answers to long tasks arrive even after Charlie was restarted.
- **One personality** in every mode.

## 0.1.4

- **Sees the screen as it is now:** in Realtime mode Charlie could answer from an old picture of the screen. It now gets a new one each time you talk, and again when the screen changes while you talk.
- **Checks its own work:** Charlie now sees a picture of what each action did, so it no longer guesses what is on the page.
- **Typing:** long text goes in at once, is checked after it is written, and is only written into the field that was clicked. A field that cannot be read is never cleared.
- **Scrolling:** Charlie notices when a page does not move any more instead of scrolling on.
- **Does what it says:** when Charlie says it is doing something but has not started it, it now starts. Complaining about what it is doing stops the work.
- **Browser:** web addresses open in your default browser, and the close button of a tab is no longer mistaken for the one of a dialog.
- **Show Charlie in recordings:** the switch only makes Charlie visible in recordings. Open chats and Settings stay hidden.
- **To-do list:** it keeps in step with the work.

## 0.1.3

- **Clicks:** Charlie looks again at what is under the pointer just before it clicks, so a page or tab strip that moved in the meantime no longer takes the click.
- **Stuck tasks:** a task that keeps failing now stops instead of going in circles.
- **Pointing:** Charlie can rest the pointer on something to bring out hidden controls, such as those of a video player.
- **Notch:** the volume and Caps Lock pop-ups are no longer cut off on the right.

## 0.1.2

- **Start with Windows:** a developer build of Charlie no longer sets itself to start with Windows, which opened an error page at sign-in. An installed Charlie now repairs that entry by itself.

## 0.1.1

- **Talks and works at the same time:** in Realtime mode one Gemini Live session listens and answers while a second one does the screen work.
- **Open-ended goals:** "keep playing until you reach 512" goes on round after round; side requests run in between, and "go back to it" carries on from where the work stands.
- **To-do list:** finished items stay ticked until the whole list is done, stopped work leaves the list, and Pause holds the work until Resume.
- **Your clicks always land:** the drawing layer steps aside the moment the pointer is on the taskbar, a window preview or a menu.
- **Drag, move and resize windows**, a soft screen glow while Charlie has control, and a "Show Charlie in recordings" switch (off by default).
- **Fewer wrong actions:** browser autocomplete no longer changes a typed address, and one-off clicks are no longer learned as how-tos.
- **Lighter on Gemini's limits:** only what changed on the screen is sent again, and old turns are dropped early.

## 0.1.0

First release of Charlie, an open-source MIT cursor companion for Windows.

**Platforms:** tested and shipped for Windows 10/11 x64 only. Linux code compiles and passes unit tests but has not been run as an app; macOS is not supported yet.

### Highlights

- **Cursor companion:** comet pointer on top of the Windows cursor, screen reading through UI Automation and OCR (optional icon detector), spoken answers and PC control with verified steps.
- **Notch, island and floating pill:** Ink notch and expandable island (Now, Dock, Shelf, Clipboard, Tasks), ten-page Settings, four-step Welcome card, floating always-listening pill with mic/screen pause, Pause/Resume, Stop listening and running-task row; Start listening in the open island and tray menu.
- **Two brain paths:** Realtime uses Gemini Live for speech-to-speech with screen sharing controls, backup/long-task brain and live tool calls. Classic uses On this PC (LM Studio, Ollama or other local server), Online (26-provider OpenAI-compatible catalog) or Codex / Claude Code CLI with tools disabled. Hold key, Wake word and Always listening styles work with every brain.
- **Control:** Hands on (real mouse and keyboard with take-back on movement or Esc) and Background (UI Automation without moving the pointer). No confirmation prompts; fixed block list and hard stops for passwords, CAPTCHA, card typing and UAC/elevated windows. One acting lock; held input released on stop or failure.
- **Self-awareness and learning:** capabilities and "Around you" context for every brain, live refresh in Gemini Live sessions, and learned how-tos stored as validated step data per runtime scope. TinyFish search/fetch powers lookup and safe exploration; Hermes is optional for long tasks.
- **Memory and connections:** local SQLite memory always on (facts, preferences, chats, skills, timeline, edit history), optional shared Hindsight bank with offline queue and first-connect upload choice, optional Hermes, and TinyFish search/fetch. Keys are DPAPI-protected.
- **Voice, audio and listening:** local speech-to-text and voice models with SHA-256-pinned built-in downloads or user-added models; Silero VAD; optional "Hey Charlie" wake model from a local folder; Audio output Auto/Earphones/Speakers with echo gating and WebRTC AEC3 on speakers.
- **Desktop integration:** tray app with Open Charlie, Start/Stop listening, Start with Windows (per-user Run key, default on for new installs) and Quit Charlie; single-instance behavior; Rewind; Ctrl+Win dictation; bounded diagnostic logs; Ed25519-signed update manifest checks and SHA-256 installer verification.
- **Privacy:** zero telemetry. Data is sent only to services you configure (Gemini, your chosen endpoint or CLI, TinyFish, Hermes, Hindsight, update manifest). HTTPS is required except on this PC or local/private networks; redirects are refused.

### Release assets

- `Charlie_0.1.0_x64-setup.exe` — NSIS per-user installer for Windows x64.
- `SHA256SUMS.txt` — SHA-256 checksums for the installer and release files.
- `latest.json` — Ed25519-signed update descriptor.

### Requirements

Windows 10/11 x64 with the WebView2 runtime. Optional `onnxruntime.dll` for local ONNX models (CPU or DirectML). No model weights are bundled; downloads are user-initiated and SHA-256 pinned.

### Known limitations

- Windows is the tested target; the Linux backend passes unit tests but needs VM runtime testing, and macOS has no backend yet.
- Mixed-DPI and rotated displays, live speaker echo cancellation, and real-room wake word/VAD accuracy are not fully verified.
- Live Hindsight/Hermes servers and an end-to-end signed update from a published manifest have not all been exercised end to end.
- Background mode is UI Automation only; pointer-only steps need Hands on.
- The provider catalog is static metadata for OpenAI-compatible endpoints; there are no OAuth/device flows.
