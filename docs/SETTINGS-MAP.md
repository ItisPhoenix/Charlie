# Settings map

Settings hangs from the notch as a **900x620** Ink panel with curved shoulders; it stays open when it loses focus, and Esc, the close X or the fold button closes it. The closed notch is **176x36**. All files below are in `%APPDATA%\dev.charlie.app` unless a full path is shown.

The Ink layout has nine pages in order: **Brain, Voice, Control, Island, Downloads, Shortcuts, Advanced, Diagnostics, About**. The notch, island, status pills, rewind card, chat bubble and Settings shell are Ink. The page-content rebuild of `app/src/settings/Settings.tsx` is the next UI task, so the current panel still shows the earlier eight-section sidebar (Brain, Voice, Control, Island, Downloads, Shortcuts, Diagnostics, About; no separate Advanced page, and CLI brains sit under Brain → Advanced details). The tables below give the intended Ink location; the Notes column says where the control is today when it differs. Pages save automatically once rebuilt with a short Saved tick (no Save buttons); the current panel still has its own Save controls on some pages.

## Brain

Files: `brain.json`, `brain.key`, `live.key` (keys are DPAPI-protected; file ACL restricted to the user; never shown again or returned to the UI).

| Setting | Stored in | Default / values | Notes / current panel |
|---|---|---|---|
| Brain kind | `brain.json` → `brain_kind` | `local` (On this PC), `cloud` (Online), `gemini_live` (Gemini Live), `cli` (CLI); no saved value defaults to `cloud` until chosen | Legacy saved mode values migrate on load and saves write `brain_kind` only: a saved hands-free session → `gemini_live`; a Codex or Claude provider → `cli`; a provider_id in the local group or a local/LAN `base_url` → `local`; otherwise `cloud`. Ink: Brain picker On this PC / Online / Gemini Live; CLI is under Advanced → Coding apps. Current panel: Brain picker shows On this PC / Online / Gemini Live; CLI is under Brain → Advanced details. |
| On this PC connection | `brain.json` → `provider` (`compatible`), `provider_id`, `base_url`, `model`; optional key in `brain.key` | App: `lmstudio`, `ollama` or `custom` (Other); Address only for Other; HTTPS anywhere, plain HTTP only for this PC or local/private-network hosts; model list or typed ID | Local OpenAI-compatible server. Local servers receive the JSON-schema reply grammar when supported and fall back to the line grammar. Current panel: Provider, Endpoint URL, API key, Model with refresh. |
| Online connection | `brain.json` → `provider` (`compatible`), `provider_id`, `base_url`, `model`; key in `brain.key` | Service from the built-in 26-provider catalog or Custom; Endpoint URL; API key; Model with refresh; key is tied to the host origin and forgotten when the host changes | Hosted OpenAI-compatible endpoint. Current panel: Provider, Endpoint URL, API key, Model with refresh. |
| Gemini Live connection | `brain.json` → `live_model`; Gemini key in `live.key` | Gemini API key (DPAPI, separate from `brain.key`) and Live model list | Gemini Live's own hearing and voice. A legacy Google key saved for a Google `base_url` can be reused only as a fallback; a key saved for another host is never sent to Google. Current panel: Gemini Live section with key and model. |
| Backup brain | `brain.json` → `backup_brain` | `local`, `cloud`, `cli`, or none (absent/`none`) | Configured text brain that answers when Gemini Live is not connected/ready and says once "Gemini Live isn't connected; answering with <brain>." Ink: Brain → Gemini Live only → Backup brain. Current panel: not yet shown; stored and active. |
| Wait before answering | `brain.json` → `live_silence_ms` | `350` Short, `700` Normal (default), `1000` Long | Gemini Live server voice-detection end-of-speech silence. Current panel: select exists with Short/Normal/Long. |
| Hearing | `brain.json` → `live_sensitivity` | `low` Normal (default) or `high` Sensitive | Maps to Gemini's server end-of-speech sensitivity. Current panel: select exists with Normal/Sensitive. |
| Share my screen | `brain.json` → `live_screen` | `frames` When it changes (default), `on_ask` Only when I ask, `off` Never | Controls Gemini Live frame uploads. Current panel: select exists with When it changes / Only when I ask / Never. |
| Gemini Live voice | `brain.json` → `live_voice` | empty = Gemini default | Sent in the Live setup `speechConfig` prebuilt voice name. Ink: Brain → Gemini Live only → Voice. Current panel: not yet shown; stored and active. |
| Gemini Live language | `brain.json` → `live_language` | empty = Gemini default | Sent in the Live setup `speechConfig` language code. Ink: Brain → Gemini Live only → Language. Current panel: not yet shown; stored and active. |
| Echo tail | `brain.json` → `live_echo_tail_ms` | default `600` ms | Stored tuning only (no Ink row). Speakers keep the mic closed for this long after turn completion and drained playback; earphones use 0. |
| Text brain API key | `brain.key` | empty | DPAPI-protected, restricted ACL; saved on blur/Save; never returned. Moving to another host forgets it. |
| Gemini Live API key | `live.key` | empty | DPAPI-protected, separate from `brain.key`. A legacy Google text-brain key saved with a Google endpoint can be reused only as a fallback; a key saved for another host is never sent to Google. |

The built-in provider catalog (`brain/providers.rs`) is a static Rust table (20 hosted services plus LM Studio, Ollama, llama.cpp server, vLLM, Jan and GPT4All) exposed by `brain_providers`; it is not stored in a setting file. OpenCode Go requests also send a stable `x-opencode-session` header and Charlie/0.1.0 User-Agent.

## Voice

Files: `voice-models.json`, `user-models.json`, model folders under `%APPDATA%\dev.charlie.app\models\`, `brain.json` (listening style, audio output), `dictation.json`, `dictation-learned.json`.

| Setting | Stored in | Default / values | Notes / current panel |
|---|---|---|---|
| Listening style | `brain.json` → `listen` | `hold` (Hold key only), `wake` (Wake word), `always` (Always listening) | Default is `wake` when the wake model is installed, else `hold`; a saved hands-free Gemini Live install (the earlier hands-free mode value) keeps `always`. Hold Ctrl+Alt works in all three. Current panel: Voice → Listening style select exists. |
| Speech-to-text source | Not stored; derived from the chosen model (`builtin` or user model) | **Built-in** or **Model you add** | Source is a view selector in Ink Voice (no local-server option). Current panel: no source selector yet; built-in models are selected in Voice and listed in Downloads. |
| Speech-to-text model | `voice-models.json` → `sttModel` | `stt` Fluid Speech Pro (default when installed), `stt-parakeet-v2`, `stt-whisper-large-v3-turbo`, or a `user-stt-*` id | Used by every text brain, the Gemini Live backup brain, background listening and Ctrl+Win dictation; Gemini Live itself hears natively. Default fallback is the first installed built-in. Current panel: Voice → Speech-to-text select among installed models. |
| Tidy my words | `voice-models.json` → `sttClean` | `false` (off) | Fluid Speech Pro only; uses the pinned Clean graph files. Current panel: Voice → Clean mode toggle. |
| Voice model | `voice-models.json` → `ttsModel` | `tts` Supertonic 3 (default when installed), `tts-2`, `tts-kokoro`, `tts-piper-amy`, or a `user-tts-*` id | Text brains and the backup brain speak with it; Windows voices are the fallback when no local voice is installed. Current panel: Voice → Local voice select. |
| Voice | `voice-models.json` → `ttsVoice` and `voiceByModel` (map per model id; legacy alias `voice_by_model` accepted) | Per model from its files: Supertonic `F1`–`F5`/`M1`–`M5`; Kokoro voice ids; Piper single voice | Voices are always read from the model's files; the choice is remembered per model. One-voice models hide the picker and say there is only one voice. Current panel: Voice select with a fixed label list (per-model voice picker is part of the Ink rebuild). |
| Model you add | `user-models.json` (`id`, `kind`, `family`, `root`, `title`, `hashes`); files stay in the folder you choose | Choose file/folder; families: Parakeet-style or Whisper for speech-to-text, Supertonic/Kokoro/Piper for voices | Unknown families are refused; hashes you supply fail closed on mismatch; the row says "Added by you, not checked by Charlie." The model in use cannot be removed; a user model is registered in place, not copied. Current panel: not yet shown. |
| Built-in speech model rows | Model files in `models\<folder>\`; selection in `voice-models.json`; download state in memory plus disk | Speech-to-text: `stt` Fluid Speech Pro (~765 MB, CC-BY-4.0), `stt-parakeet-v2` Parakeet TDT v2 (~631 MB, CC-BY-4.0), `stt-whisper-large-v3-turbo` Whisper Large v3 Turbo (~989 MB, MIT via sherpa-onnx). Voice: `tts` Supertonic 3 (~383 MB, OpenRAIL-M), `tts-2` Supertonic 2 (~255 MB, OpenRAIL-M), `tts-kokoro` Kokoro 82M (~94 MB, Apache-2.0; OpenPhonemizer dictionary BSD-3-Clause-Clear), `tts-piper-amy` Piper English Amy (~60 MB, model card; Piper MIT) | Ink puts speech models in Voice (not Downloads): Download (size) → progress with stop → Use and remove → In use; needed models have no remove. Current panel: speech models are still listed in Downloads with Download/Installed, and the active one is selected in Voice. |
| Audio output | `brain.json` → `audio_output` | `auto` (default), `earphones`, `speakers` | `auto` reads the Windows default output endpoint form factor (headphones/headset = earphones; speakers, line, unknown = speakers) and re-checks on output-device change. Shows the output label on the notch/speaking pill. Ink: Voice → Audio output (Auto/Earphones/Speakers). Current panel: not yet shown; stored and active. |
| Dictation language | `dictation.json` → `language` | `auto` (default) or a language code such as `en`, `de`, `es`, `fr`, `it`, `pt`, `nl`, `pl`, `cs`, `sv`, `da`, `fi`, `el`, `ru`, `uk`, `hu`, `ro`, `bg`, `hr`, `et`, `lv`, `lt`, `mt`, `sk`, `sl` | Used by local speech-to-text for Ctrl+Win dictation. Current panel: Voice → Dictation language. |
| Word fixes (custom dictionary) | `dictation.json` → `dictionary` (array of `[heard, written]`) | empty | Whole-word case-insensitive replacements. Ink: Voice → Dictation → Word fixes [Edit]. Current panel: Voice → Custom dictionary textarea. |
| Fixes Charlie learned | `dictation-learned.json` (array of `[heard, written]`, max 200) | empty | Single-word corrections learned from in-place edits; Clear removes them. Ink: Voice → Dictation → Fixes Charlie learned [Clear]. Current panel: Voice → Learned corrections Clear. |

## Control

Files: `behavior.json`.

| Setting | Stored in | Default / values | Notes / current panel |
|---|---|---|---|
| Control mode | `behavior.json` → `mode` | `drive` = **Hands on** (default), `background` = **Background** | Legacy `guide` loads as Hands on; the old dry-run mode value also loads as Hands on with the dry-run switch described below. **Hands on** uses the real mouse and keyboard, with take-back on mouse movement (>4 px) or Esc and the amber hand-back stops. **Background** resolves each target by snapshot id to RuntimeId inside the target root window, refuses duplicate names as ambiguous, activates controls through UI Automation Invoke, types through `ValuePattern.SetValue` (refusing password fields), scrolls through `ScrollPattern`, and shows the press with Charlie's own overlay cursor and click ring without moving the pointer; pointer-only steps need Hands on. Ink: Mode [Hands on, Background]. Current panel still lists the earlier mode names until its rebuild/two-mode update. |
| Show the plan first | `behavior.json` → `dry_run` | `false` (off) | A switch on top of either mode. When on — or when you say "just show me what you'd do" — Charlie builds the plan, judges each step, shows a numbered plan card in the notch with "Asks you first" on risky steps and point graphics on the targets, and touches nothing. Saying "go" re-snapshots the screen and runs the same plan from the beginning. Ink: Control → Show the plan first. Current panel: not yet shown; stored/active with the two-mode work. |
| Confirm before sending | `behavior.json` → `confirm_send` | `true` | Send/post actions show the 30-second Cancel/Now pill; text names the element, window and for a send the message text and recipient. Ink: Ask me first → Sending messages. Current panel: Confirm before sending. |
| Confirm before deleting | `behavior.json` → `confirm_delete` | `true` | Ink: Ask me first → Deleting files. Current panel: Confirm before deleting. |
| Confirm before paying | `behavior.json` → `confirm_pay` | `true` | Ink: Ask me first → Paying for things. Current panel: Confirm before paying. |
| Confirm before commands | `behavior.json` → `confirm_shell` | `true` | Risky shell commands and typing/keys in a terminal window. Ink: Ask me first → Changing PC settings. Current panel: Confirm before commands. |
| Always confirm (read-only) | No key | Always on | Closing/quitting and credential-related actions cannot be relaxed; the pill always asks, and its countdown cancels on timeout. The Ink note reads "Charlie waits 30 seconds for your OK, then cancels." The note "Charlie always asks before closing apps, and never types your passwords." is shown with the Ask me first group. |
| Hard stops (read-only) | No key | Always on | Password fields, CAPTCHA/human checks, card typing and elevated/UAC windows hand control back with the amber "Your turn" pill and a field mark; passwords are never read into snapshot items or logs. |

## Island

Files: `ui.json`, `dock-apps.json`, `rewind.json`.

| Setting | Stored in | Default / values | Notes / current panel |
|---|---|---|---|
| Theme | `ui.json` → `theme` | `dark` (default) or `light` | The Ink design adds a System option; current storage accepts `dark`/`light`. Current panel: Theme select Dark/Light. |
| Minimized | `ui.json` → `minimized` | `false` | Keeps the closed island as the quiet 112x6 line instead of the 176x36 clock. Current panel: Minimized toggle. |
| Expanded media player | `ui.json` → `expandPlayer` | `false` | Uses the wider 560 px island and roomier media/panels while media is active. Current panel: Expanded media player toggle. |
| Captions while speaking | `ui.json` → `captions` | `cursor` (At the cursor, default) or `notch` (In the notch) | Current panel: Captions while speaking select with At the cursor / In the notch. |
| Chat place | `ui.json` → `chat` | `cursor` (At the cursor, default) or `notch` (In the notch) | Ink uses the same pair as captions; current panel labels it Beside the cursor / Top of the screen. Ctrl+Alt+Space opens the chat. |
| Comet trail | `ui.json` → `trail` | `true` | Soft tail behind the comet. Current panel: Comet trail toggle. |
| Keep answers for Rewind | `ui.json` → `rewind`; answers in `rewind.json` | `true` | Keeps the last 50 answers on this PC; turning it off deletes `rewind.json`. Current panel: Keep answers for Rewind toggle. |
| Dock apps | `dock-apps.json` | Up to 8 app names (empty by default) | Search installed apps, add up to 8, remove; the island launches only pinned apps. Current panel: Add to the dock search with Add/Remove; Ink uses an x to remove. |
| Show what Charlie sees | `ui.json` → `debugBoxes` | `false` (off) | Shown on Diagnostics in Ink; draws every snapshot item box coloured by source with its id. Current panel: Diagnostics toggle exists. |

Rewind rows (`rewind.json`) hold the newest answer's time, overlay label, question and spoken lines with their marks; they are not directly editable. Saved lessons (`lessons.json`) and act notes (`computer-notes.jsonl`) are backend/learned data.

## Downloads

Ink Downloads lists **Listening** and **Clicking** model rows only; speech and voice models live on the Voice page. The note reads "Speech and voice models are in Voice. Charlie is MIT, and each model keeps its own licence."

| Model | Ink section | Stored in | Licence / size | Notes |
|---|---|---|---|---|
| Silero VAD (`silero-vad`) | Listening | `models\silero-vad\onnx\model.onnx` | MIT, ~2 MB (onnx-community/silero-vad) | Needed model; no remove button. Ends text-brain turns for wake/always listening. |
| Wake word `Hey Charlie` (`wake`) | Listening | `models\charlie-wake\melspectrogram.onnx`, `embedding_model.onnx`, `charlie_v3.onnx` | Custom owner-trained Charlie V3 model, ~3 MB | Needed model; no remove button. Installed by copying from the local source folder named by `CHARLIE_WAKE_SOURCE` after SHA-256 and size checks (no public download host); runs through the openWakeWord-style ONNX pipeline. |
| Laya decision reranker (`laya`) | Clicking | `models\laya-onnx\config.json`, `tokenizer.json`, `onnx/model_fp16.onnx`, `onnx/model_fp16.onnx_data` | Apache-2.0, ~811 MB (onnx-community/laya-ONNX) | Needed model; no remove button. Optional reranker tier of the local judge and fast lane. |
| Icon detector (`icons`) | Clicking | `models\omniparser-icon-detect\onnx\model.onnx` | **AGPL-3.0**, ~12 MB (onnx-community/OmniParser-icon_detect); weights fine-tuned from YOLOv8 per Microsoft's OmniParser v2 model card | Optional: everything keeps working without it using UI Automation and OCR only. Unnamed detected icons become numbered `icon` items with position labels. |

Model rows share the same state API (`models_list`, `voice_models_get`, `models_download`, `models_stop`, `models_use`, `models_remove`, `models_add_user`, `models_choose_file`, `voice_groups`): states `not_downloaded`, `downloading` with percent, `downloaded`, `in_use`; one action at a time — Download (with size) → progress with stop → Use plus remove -> In use; needed models show Ready with no remove; the model in use cannot be removed; removing asks "Remove <model>? You can download it again later." Details/Hide shows Size, Languages, Speed, Accuracy (speech-to-text) or Sound (voice), Licence, Saved, note, and Play a sample for downloaded voices. Progress is emitted as `downloads://progress` and `models://progress`. Current panel: Downloads still groups Speech-to-text, Text-to-speech and Screen helpers with Download/Installed rows; the Ink page and model-row rebuild is the next UI task.

## Shortcuts

No stored setting; the Shortcuts page is a read-only reference card. Keys are polled with `GetAsyncKeyState`, no low-level hooks; the Raw Input watcher never consumes input.

| Shortcut | Action |
|---|---|
| Hold `Ctrl+Alt` | Talk (all listening styles; in hands-free Gemini Live, interrupts and points the next reply at that screen) |
| Hold `Ctrl+Alt` + drag | Circle an area and ask about it |
| `Ctrl+Alt+Space` | Open the chat bubble at the cursor or top of the screen |
| Hold `Ctrl+Win` | Dictate with local speech-to-text |
| `Ctrl+Alt+Z` | Rewind through recent answers (press again or wheel to step) |
| `Esc` | Stop speech and acting, close chat, dismiss paused/hand-back |
| Say "stop", "wait" or "cancel" | Stop locally in every listening style without asking the brain (no stored setting) |
| Say "go on" | Resume after a mouse pause or continue work left by a capped turn (no stored setting) |
| Move the mouse (Hands on) | Pause acting after more than 4 px; "go on" resumes (no stored setting) |
| Say "just show me what you'd do" | Show the numbered judged plan with point graphics and touch nothing; "go" runs it from the start after a fresh snapshot (no stored setting) |

Current panel: Shortcuts shows Talk, Circle to ask, Type a question, Dictate and Stop; the Ink page adds the Rewind row and key caps.

## Advanced

| Setting | Stored in | Default / values | Notes / current panel |
|---|---|---|---|
| Coding apps as the brain | `brain.json` → `provider` (`codex` or `claude`), `cli_model`, `connected` (array), `brain_kind` = `cli` | Codex (ChatGPT) or Claude Code; model list; Connect/Disconnect through the CLI's own account commands | No API key is stored; CLI runs with tools disabled in a job object. Ink: Advanced → Coding apps [Codex, Claude Code] with Connect. Current panel: Brain → Advanced details. |
| Hand long tasks to Hermes | `brain.json` → `delegate_hermes` | `false` for new installs (absent files migrate to `true` when Hermes is configured) | Registers Live's `delegate` tool only when on; without it Charlie stays on short tasks. Ink: Advanced → Hand long tasks to Hermes. Current panel: not yet shown; stored and active. |
| Hermes connection | `hermes.dpapi` (DPAPI JSON: `url`, `key`) | unconfigured by default | Backend commands `hermes_save`, `hermes_test`, `hermes_disconnect`, `hermes_status`; address HTTPS anywhere or HTTP only local/private; test probes `/health/detailed`; runs use `/v1/runs` and SSE. Ink: Advanced. Current panel: not exposed (no Connections page). |
| Routines and jobs | `routines.json` (max 10; task, enabled, interval 5–10,080 minutes) and `jobs.json` (max 30) | empty | Routines fire from a 20-second ticker; jobs run through Hermes when configured, else a local read-only Brain task. Backend commands `routines_list`/`routines_add`/`routines_toggle`/`routines_remove`, `jobs_list`/`jobs_start`/`jobs_cancel`/`jobs_clear`. Ink: Advanced → Routines. Current panel: not exposed. |
| Click check ("Check before every click") | `behavior.json` → `judge_enabled` | `true` (on) | Off: only heuristics (and the fast-lane gate) run; the Ink page shows the amber warning. On: heuristics → Laya → the configured brain's structured provider (never a CLI; Gemini Live uses only a configured local backup brain, never a cloud). The privacy note "Nothing leaves your PC." shows only when the brain is On this PC; otherwise "Uses Laya first. If Laya is not sure, your brain makes the call. Laya runs on this PC." Current panel: not yet shown; stored and active. |
| Judge thresholds | `behavior.json` → `judge_click_top`, `judge_click_margin`, `judge_absent`, `judge_done` | `0.85`, `0.05`, `0.5`, `0.8` | File-only tuning; invalid or out-of-range values fall back to these defaults. |
| Frame threshold | `behavior.json` → `frame_threshold` | `2.0` (on the 0–255 luma cell scale) | File-only tuning; no Ink row. |
| Hindsight connection | `hindsight.dpapi` (DPAPI JSON: endpoint, bank, key); offline queue table `hindsight_queue` in `memory.db` | unconfigured by default | Backend commands `hindsight_connect`, `hindsight_test`, `hindsight_disconnect`, `hindsight_status`; when connected it becomes primary recall/store and syncs local memory. No Ink page in the nine-page layout; see `docs/MEMORY.md`. |

## Diagnostics

| Setting / item | Stored in | Notes / current panel |
|---|---|---|
| Screen checks meter | Reads `frames.jsonl` (no key) | Counts from the frame-gate log; Ink text "Only counts are saved, never pictures of your screen." Target meter shows skipped today out of considered; `frames_stats` sums the entries in `%APPDATA%\dev.charlie.app\frames.jsonl` (considered, sent, skipped, bytes_not_sent, skipped_share). Current panel shows skipped of considered and the share. |
| Copy logs / Open folder | No key | Intended Ink Diagnostics Logs rows that copy or open `%APPDATA%\dev.charlie.app`; not on the current panel yet. |
| Show what Charlie sees | `ui.json` → `debugBoxes` (default `false`) | Draws every snapshot item box on the overlay coloured by source (uia, ocr, icon) with its id. Current panel: toggle exists on Diagnostics. |

Diagnostic logs written to `%APPDATA%\dev.charlie.app` (no image data, typed text, goals or spoken text):

- `frames.jsonl` — one JSON line per frame-gate decision: considered/sent/skipped, bytes sent and not sent, generation, reason, pixel/item change booleans, mode, time.
- `judge.jsonl` — one line per judge decision: question kind (`pick`, `absent`, `risky`, `done`, `stale`, `addressed`), backend, scores, confidence, ok, milliseconds; no goals, typed text or screenshots.
- `live.jsonl` — Live guard events such as `turn_muted`, `sentence_dropped`, `wake_unavailable`, `wake_failed` with a reason and time; no frames or text.
- `turns.jsonl` — one JSON line per turn with stage timings: `brain` (`gemini_live`, `cloud`, `local`, `cli`), `listen` (`hold`, `wake`, `always`), `fast_lane`, `first_action_ms`, `snapshot_ms`, `brain_ms`, `judge_ms`, `act_ms`, `verify_ms`, `stop_ms`. `bench/run.ps1 -Summary` reads this file for speed targets.

## About

| Setting / item | Stored in | Notes / current panel |
|---|---|---|
| Version | Not stored | Read from the app (0.1.0); Ink also shows "Free and open source (MIT)". Current panel shows a hard-coded sidebar version and About text until rebuilt. |
| Updates | `update.json` → `manifest_url`, `public_key` (Ed25519 public key, base64) | Public values only. `update_check` verifies the manifest signature over version, notes, URL, SHA-256 and publish time and checks the version; `update_install` re-verifies, downloads only HTTPS from the manifest host, checks SHA-256 and runs the NSIS installer. Signing keys stay outside the repo (`scripts/sign-update.mjs`). Ink About: Updates → Check now. Current panel: Manifest address, Public key, Save update settings, Check for updates, Install. |
| Welcome tour | `onboarding.json` → `done` | First run opens the 560x700 onboarding window (four steps: Brain, Mic and screen, Try it, Extras); finishing writes `{"done": true}`. Ink About → Welcome tour → Open reopens it and resets to the first step (`onboarding_open` emits `onboarding://reset`); `onboarding_mic_level` and `onboarding_screen_check` are runtime checks, and the ask counter is in memory only. Current panel: Welcome tour Open exists (earlier four-step content until the Ink rebuild). |

## Background modules and files without a Settings page

- **Local memory:** `memory.db` (SQLite; `facts`, `chats`, `preferences`, `hindsight_queue`). Always on, no setting; backend commands edit facts/preferences/chats and clear chats. See `docs/MEMORY.md`.
- **Hindsight:** `hindsight.dpapi` plus the `hindsight_queue` table in `memory.db`; backend connection commands only (no Ink page). See `docs/MEMORY.md` and `docs/CONNECTIONS.md`.
- **Hermes:** `hermes.dpapi`; connection commands and the Advanced `delegate_hermes` switch above; see `docs/CONNECTIONS.md`.
- **Jobs / routines:** `jobs.json`, `routines.json`; metadata only, no credentials.
- **Lessons and learned act notes:** `lessons.json` (sandboxed saved scripts) and `computer-notes.jsonl` (`learn` step notes). Backend commands only.
- **Rewind / dock:** `rewind.json`, `dock-apps.json`; mapped under Island above.
- **Model folders:** `models\` under the app data folder (or `CHARLIE_MODELS_ROOT`); the wake model also honours `CHARLIE_WAKE_DIR`; `onnxruntime.dll` may sit in `models\` or beside the app, or be named by `CHARLIE_ORT_DLL`.

Keys (`brain.key`, `live.key`), tokens inside `hermes.dpapi` and `hindsight.dpapi`, and update private keys are never shown in the UI or written to logs.
