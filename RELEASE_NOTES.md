# Charlie 0.1.0 release notes

**A cursor companion that sees, speaks, draws and acts — hands-free in Realtime.**

## Highlights

- **Built-in model provider catalog** - Classic -> Brain -> Endpoint now has a 26-provider catalog (20 cloud OpenAI-compatible services including OpenAI, Google Gemini, OpenRouter, Groq, DeepSeek, xAI, Mistral, Together, Fireworks, Cerebras, DeepInfra, Hugging Face, NVIDIA NIM, Z.AI, Moonshot, MiniMax, OpenCode Zen, OpenCode Go, Vercel AI Gateway and DashScope, plus local LM Studio, Ollama, llama.cpp, vLLM, Jan and GPT4All, and Custom). Entries come from one Rust catalog (`brain/providers.rs`), show key/environment hints without silently reading env vars, fill an editable base URL, and fall back to a typed model ID when `/models` listing is unavailable. Classic and Realtime settings remain separate, and keys remain DPAPI-sealed and host-bound.
- **Realtime/Classic graphics audit fixes** - draw-only Classic lines are no longer dropped; partial mark validation keeps good marks when one op is malformed; Realtime tool schemas expose `path`/`connect`/`write`/`clear` marks and 3D `ttl_ms`/`spin_y`/`clear`; invalid draw calls report an error instead of "shown"; held captions/graphics keep monotonic playback order; tool-call ids survive reconnect; early tool-call targets are kept when speech starts; graphics clear on interrupt/stop/session end; expired 3D scenes no longer leave ghost pixels; follow updates cannot resurrect expired marks and prune after 130 s. Graphics verified with unit tests plus a headless Chromium/SwiftShader WebGL probe (2D marks rendered, 3D box/cylinder scene rendered, expired scene region cleared to 0 non-black pixels while an active scene rendered).
- **Fast lane wired into the acting hot loop** - explicit single-step commands (`click`, `tap`, `press`, `open`) run locally before the big model in Classic (typed, or spoken after local STT, before screen capture) and mid-utterance in Realtime from the streamed input transcription: once the partial phrase settles for 320 ms, the guarded fast lane acts and sends a system note so Live does not repeat it. The lexical gate (0.85 confidence, unambiguous margin), optional Laya rerank and optional icon boxes pick the target; only Drive mode acts, blocked or risky targets escalate to the risk/hard-stop gate, and the target is re-resolved and verified after the click. Debug probes on this PC: local decision median 2.37 ms with 5/5 auto-matches after ~300 ms capture + ~218 ms items; Laya warm choice 431 ms (p=0.99).
- **Classic and Realtime keep separate connection settings; local voice is Classic-only** - Realtime has its own DPAPI-sealed `live.key`; switching to Realtime no longer overwrites the Classic endpoint or model, and switching back no longer breaks local setups. Classic voice questions are now transcribed locally for every provider (CLI and OpenAI-compatible; raw `input_audio` is no longer sent), so local vision LLMs such as LM Studio `lfm3-omni-2b` work for voice and screen; verified with a synthetic screenshot returning a valid JSON line in 4.9 s. Settings -> Voice shows the local STT/TTS pickers only in Classic mode (Ctrl+Win dictation still uses local STT); Realtime uses Gemini Live's own voice and hearing.
- **Notch stays on top** - the island is bound last in the topmost owner (above Charlie's overlays and ordinary/topmost/fullscreen apps), re-asserted on foreground changes and checked by a 700 ms tick; it still steps under taskbar/tray/flyout shell surfaces so those remain clickable.
- **Smooth Tasks graphs** - task samples now update numbers, details, top apps and graph geometry in place; the graph slides with a requestAnimationFrame transform matched to the real poll cadence, and disk/network ceilings hold through spikes and decay slowly instead of rescaling every poll (no more DOM rebuild/restart jitter).
- **Hands-free Realtime (Skydive-style)** — selecting Realtime mode starts one persistent Gemini Live session automatically: server voice detection on a continuous 16 kHz mic stream, change-gated screen frames, spoken answers with captions, marks and 3D figures, and tool calls (`draw`, `draw3d`, `act`, `delegate`) that run while the conversation continues. The notch pill now carries visible **Pause/Resume** and **Stop** controls while Realtime is listening or replying (`live_set_paused` / `live_stop_now`); Ctrl+Alt interrupts and Esc stops speech/acting. The prompt demands brevity (one short sentence), silence on noise/unrelated speech, and acting through the `act`/`delegate` tools instead of telling the user to click things. Cursor captions and suggestion pills auto-hide after about 2.6–3 seconds.
- **One-click local speech models that actually run** — Settings → Downloads is grouped into Speech-to-text, Text-to-speech and Screen helpers, with pinned hashes and fail-closed verification:
  - **STT:** Fluid Speech Pro int8 (25 European languages, plus Clean mode that strips fillers/repeats) and Parakeet TDT 0.6B v2 English.
  - **TTS:** Supertonic 3 (31 languages, 10 voices), Supertonic 2 compact (10 voices), Kokoro 82M English (11 voices with the OpenPhonemizer dictionary), and Piper English Amy (with OpenPhonemizer).
  - Settings → Voice chooses the installed STT model, Clean toggle, TTS model and voice; the choice is stored in `voice-models.json` and used by Classic answers and CLI voice questions. The STT 404 was fixed by removing the phantom `model-manifest.json` requirement and verifying real pinned files directly.
- **Animated 3D and polished 2D** — 3D scenes build in with staggered overshoot, spin and float gently, keep their labels upright and readable, fade out on TTL and use improved lighting/tone mapping. 2D labels pop in with the same motion language; marks keep their glow and hand-drawn reveal.
- **Local fast lane and verified control** — numbered UI Automation + OCR items with window tags and a reserved OCR share; typed `click`/`open` commands resolve locally and risky targets escalate to the risk/hard-stop gate; acting runs under one lock with take-back, Resume and held-key release.
- **Safety and independent Background control** — two control modes (default Hands on), no approvals of any kind (every action runs at once; a fixed block list refuses close/quit keys, system keys, sign-out/shut-down and destructive terminal commands), amber "Your turn" hard stops for password, CAPTCHA, card typing and UAC. Background mode activates controls through UI Automation without touching your mouse or keyboard: Charlie's own glowing cursor glides from the top notch to the control, outlines it, and shows the click and ripple while your real pointer stays free; hard stops are still checked before invoking.
- **Calm, unified UI** — one flat graphite/light token set across the hanging top-centre notch, island, Settings, onboarding, cursor chat/caption/suggestion pills and overlay. Outer borders and drop shadows were removed from the notch/island; it expands only on click (never hover), stays open until closed with the top-right cross, and has curved shoulders that morph from the same window. Settings has ten working Ink pages (Brain, Voice, Control, Island, Downloads, Shortcuts, Connections, Advanced, Diagnostics, About): Theme and appearance/cursor choices live under Island, mode/listening/model setup under Brain; Jobs, Lessons and Memory stay backend-only. Settings save automatically where appropriate, refreshing model lists no longer resets a saved selection, and the Control save bug was fixed. The old anime petals and Sakuga VFX were removed.
- **Finishing** — four-page onboarding, light/dark theme, signed-manifest updater with Ed25519 verification, two-monitor negative-coordinate tests, measurements table.

## Measured on this PC (debug builds unless noted)

| Measure | Result |
|---|---|
| Realtime first audio after release (warm session, streamed 40 ms chunks) | median 101 ms (5 runs: 101, 93, 101, 85, 470); re-checked 88, 82, 82 ms |
| Hands-free first audio after end of speech (server VAD, silence 350 ms) | debug 819, 865, 716 ms; release 759, 759, 759 ms (3 runs each, includes the voice-activity silence window) |
| Local decision scoring (lexical, 160 items) | debug median 4.22 ms (3.62–5.72 ms); release median 0.36 ms (0.34–0.49 ms) |
| Local typed click path | debug ≈ 491 ms median; release warm ≈ 147 ms median (capture 21 ms, items 126 ms, decide 0.36 ms; first run cold ≈ 307 ms) |
| Paint | p50 0.1 ms, p95 0.1 ms, max 0.3 ms at ~74 fps |
| Local STT probes (SAPI WAV "What is on my screen?") | Fluid int8: exact text in 17.3 s cold; Fluid Clean: exact text in 17.6 s cold; Parakeet v2: exact text in 28.0 s cold |
| Local TTS probes ("Hello, I'm Charlie. This is a voice test.") | Supertonic 3 F2: 191,107 samples @ 44.1 kHz (10.1 s incl. first load); S3 M1: 195,524 @ 44.1 kHz; Supertonic 2 F2: 190,804 @ 44.1 kHz (6.0 s); Kokoro af_heart: 90,600 @ 24 kHz (4.0 s); Piper Amy: 59,904 @ 22.05 kHz (2.6 s) |
| Local pipeline probe (debug) | capture median 300 ms (299-533), numbered items median 218 ms (214-579), decide median 2.37 ms, auto-match 5/5 |
| Laya decision probe | load+run 17.6 s cold, warm choice 431 ms, Save p=0.99 |
| Tests | 693 Rust tests passing (20 ignored live/heavy probes), 210 frontend tests passing |

## What the GitHub release should contain

Assets uploaded to the release (nothing is committed, pushed or published by the build itself):

1. `Charlie_0.1.0_x64-setup.exe` — NSIS per-user installer built with `pnpm run tauri:build --bundles nsis`.
2. `SHA256SUMS.txt` — SHA-256 of the installer and manifest, e.g. `certutil -hashfile Charlie_0.1.0_x64-setup.exe SHA256`.
3. `update-manifest.json` — Ed25519-signed update descriptor:
   ```json
   {
     "version": "0.1.0",
     "notes": "Highlights of the release in a few short lines.",
     "url": "https://github.com/<owner>/<repo>/releases/download/v0.1.0/Charlie_0.1.0_x64-setup.exe",
     "sha256": "<installer sha256 hex>",
     "published_at": "2026-12-18",
     "signature": "<base64 Ed25519 signature>"
   }
   ```
   Sign with `node scripts/sign-update.mjs sign <private-key.pem> manifest.json > update-manifest.json`. The matching public key goes into Settings → About → Update public key. Keep the private key offline and outside the repo.
4. `README.md`, `LICENSE`, `RELEASE_NOTES.md`, `THIRD-PARTY-NOTICES.md`, `SECURITY.md`, `CONTRIBUTING.md`, `docs/` (`ARCHITECTURE.md`, `COMPARISON.md`, `SETTINGS-MAP.md`, `MEMORY.md`, `CONNECTIONS.md`).
5. Optional: `Charlie_0.1.0_source.zip` (the repository archive; the interactive HTML explainer is local-only and not committed).

Release checklist for the owner (all gated on your explicit OK):

- [ ] Build the installer and run the test probes on the candidate commit.
- [ ] Push the repository and tag `v0.1.0`.
- [ ] Create the GitHub release, upload the installer, `SHA256SUMS.txt`, signed `update-manifest.json` and notes.
- [ ] Set the update manifest URL and public key in Settings → About and verify `Check for updates` on a clean install.
- [ ] Announce with the system requirements (Windows 10/11 x64, WebView2; optional ONNX Runtime DLL for local models).

## Known limitations / not yet verified live

- Two-monitor hardware and mixed DPI (negative-origin mapping, marks, item placement and SendInput normalization are unit-tested).
- Local TTS audio was generated and measured through the Rust ONNX probes for every engine; human listening review of each voice and live in-app speaker playback remains recommended.
- Live Hindsight and Hermes servers; an end-to-end update from a published signed manifest.
- Hand-drawn circle, live microphone dictation and fresh one-click downloads in the new UI are not exercised end to end; hands-free live conversation was verified with a SAPI WAV probe and in-app session startup, not by speaking into the room.
- Background mode's own overlay cursor is covered by unit tests for glide/click/fade and never moves the real mouse; it was not exercised end to end against a live third-party window during this build, and typing/keys/scroll/drag still require Drive mode.
- Hands-free Realtime streams microphone audio and changed screen frames to Gemini Live while enabled; switch to Classic or pause from the notch pill to stop listening.
- Realtime is still Gemini Live server-VAD turn-based with microphone upload paused during Charlie's playback to avoid speaker echo; it is not OpenAI Skydive's raw-audio full-duplex stream. Short explicit click/open commands can act mid-utterance through the local early lane, while general planning/acting still waits for Live or the Classic Brain.
- The fast lane acts only in Drive mode and only for explicit single-step click/tap/press/open commands without blocked/hard-stop targets; other phrasing and multi-step tasks go to the Brain/Live.
- Graphics are covered by unit tests and a headless Chromium/SwiftShader probe from this build, but not yet by a human watching a live GPU overlay across both modes; live room-mic conversation and end-to-end UI download clicks also remain manual checks.
- The provider catalog is curated static metadata for OpenAI-compatible endpoints; there are no OAuth device flows, no models.dev cost/context database and no per-provider key vault yet.
- Wake word and additional UI languages are deferred.
