# Settings map

Settings hangs from the notch as a **900x620** Ink panel with curved shoulders; it stays open when it loses focus, and Esc, the close X, the fold button, Alt+F4 or a window close request closes it back into the notch without exiting the app. The closed notch is **176x36**. Only the island window is shown in the taskbar, and only while Settings is open; the tray keeps Charlie running, and Quit Charlie is the only in-app full exit. All files below are in `%APPDATA%\dev.charlie.app` unless a full path is shown.

The Ink layout has ten pages in order: **Brain, Voice, Control, Island, Downloads, Shortcuts, Connections, Advanced, Diagnostics, About**. The notch, island, status pills, rewind card, chat bubble, Settings pages and Welcome card are Ink. Pages save on change with a short Saved tick and have no Save buttons; every Test result reads `Works · 840 ms` (or one-decimal seconds at 1000 ms and above) or the error text. Onboarding shares the Brain form and has a Skip for now button. Model lists in Voice and Downloads use the model state API, and the voice picker is filled from the voice model's own files. Connections holds web search, Hermes and Hindsight memory; Brain holds the coding-app brains and the Long tasks and backup Test; Advanced holds the click check, routines and Start with Windows. The tables below give the Ink location; notes name stored defaults and behaviour.

## Brain

Files: `brain.json`, `brain.key`, `live.key` (keys are DPAPI-protected; file ACL restricted to the user; never shown again or returned to the UI).

| Setting | Stored in | Default / values | Notes |
|---|---|---|---|
| Brain kind | `brain.json` → `brain_kind` | `local` (On this PC), `cloud` (Online), `gemini_live` (Gemini Live), `cli` (CLI); no saved value defaults to `cloud` until chosen | Legacy saved mode values migrate on load and saves write `brain_kind` only: a saved hands-free session → `gemini_live`; a Codex or Claude provider → `cli`; a provider_id in the local group or a local/LAN `base_url` → `local`; otherwise `cloud`. Ink: Brain picker On this PC / Online / Gemini Live; CLI is under Brain → Coding apps.|
| On this PC connection | `brain.json` → `provider` (`compatible`), `provider_id`, `base_url`, `model`; optional key in `brain.key` | App: `lmstudio`, `ollama` or `custom` (Other); Address only for Other; HTTPS anywhere, plain HTTP only for this PC or local/private-network hosts; model list or typed ID | Local OpenAI-compatible server. Local endpoints receive the JSON-schema reply grammar when supported (falling back to the line grammar), plus `reasoning_effort: "none"` and `chat_template_kwargs: { enable_thinking: false }` to disable hidden thinking tokens.|
| Online connection | `brain.json` → `provider` (`compatible`), `provider_id`, `base_url`, `model`; key in `brain.key` | Service from the built-in 26-provider catalog or Custom; Endpoint URL; API key; Model with refresh; key is tied to the host origin and forgotten when the host changes | Hosted OpenAI-compatible endpoint.|
| Gemini Live connection | `brain.json` → `live_model`; Gemini key in `live.key` | Gemini API key (DPAPI, separate from `brain.key`) and Live model list | Gemini Live's own hearing and voice. The Live branch fetches the conversational Live model list when opened with a saved key, after a typed key is saved, and from its refresh button or Test; the current model stays selectable while the list loads. A legacy Google key saved for a Google `base_url` can be reused only as a fallback; a key saved for another host is never sent to Google. |
| Long tasks and backup | `brain.json` → `backup_brain` | `local`, `cloud`, `cli`, or none (absent/`none`) | Configured text brain that plans long multi-step `task` steps handed from Gemini Live (through the local executor), runs delegated long tasks that need this PC, and answers when Gemini Live is not connected/ready, saying once "Gemini Live isn't connected; answering with <brain>." Ink: Brain → Gemini Live only → Long tasks and backup; the picker reuses the main On this PC / Online fields and a Coding app App picker (ChatGPT or Claude) with an optional Model, saving `base_url`, `model`, `provider_id`, `provider` and `brain.key` without changing `live_model` or `live.key`. Its Test button calls `brain_ping` (or `cli_ping` for a Coding app) and shows the round-trip time. |
| Wait before answering | `brain.json` → `live_silence_ms` | `350` Short, `700` Normal (default), `1000` Long | Gemini Live server voice-detection end-of-speech silence (honoured directly without clamping).|
| Hearing | `brain.json` → `live_sensitivity` | `low` Normal (default) or `high` Sensitive | Maps to Gemini's server end-of-speech sensitivity.|
| Share my screen | `brain.json` → `live_screen` | `frames` When it changes (default), `on_ask` Only when I ask, `off` Never | Controls Gemini Live frame uploads.|
| Gemini Live voice | `brain.json` → `live_voice` | empty = Gemini default | Sent in the Live setup `speechConfig` prebuilt voice name. Ink: Brain → Gemini Live only → Voice.|
| Gemini Live language | `brain.json` → `live_language` | empty = Gemini default | Sent in the Live setup `speechConfig` language code. Stored only (no Ink row; saved files still load).|
| Echo tail | `brain.json` → `live_echo_tail_ms` | default `600` ms | Stored tuning only (no Ink row). Speakers keep the mic closed for this long after turn completion and drained playback; earphones use 0. |
| Text brain API key | `brain.key` | empty | DPAPI-protected, restricted ACL; saved on blur/Save; never returned. Moving to another host forgets it. |
| Gemini Live API key | `live.key` | empty | DPAPI-protected, separate from `brain.key`. A legacy Google text-brain key saved with a Google endpoint can be reused only as a fallback; a key saved for another host is never sent to Google. |
| Coding apps as the brain | `brain.json` → `provider` (`codex` or `claude`), `cli_model`, `connected` (array), `brain_kind` = `cli` | Codex (ChatGPT) or Claude Code; model list; Connect/Disconnect through the CLI's own account commands | No API key is stored; CLI runs with tools disabled in a job object. Ink: Brain → Coding apps as the brain [Codex, Claude Code] with Connect; the main Test uses `cli_ping` when the brain is a CLI. |

The built-in provider catalog (`brain/providers.rs`) is a static Rust table (20 hosted services plus LM Studio, Ollama, llama.cpp server, vLLM, Jan and GPT4All) exposed by `brain_providers`; it is not stored in a setting file. OpenCode Go requests also send a stable `x-opencode-session` header and Charlie/0.1.0 User-Agent.

## Voice

Files: `voice-models.json`, `user-models.json`, model folders under `%APPDATA%\dev.charlie.app\models\`, `brain.json` (listening style, audio output), `dictation.json`, `dictation-learned.json`.

| Setting | Stored in | Default / values | Notes |
|---|---|---|---|
| Listening style | `brain.json` → `listen` | `hold` (Hold key only), `wake` (Wake word), `always` (Always listening) | Default is `wake` when the wake model is installed, else `hold`; a saved hands-free Gemini Live install (the earlier hands-free mode value) keeps `always`. Hold Ctrl+Alt works in all three. Stop listening ends always/wake listening for every brain and persists `ui.json` `listeningStopped=true`, so it stays stopped across relaunch until Start listening clears it; Pause/Resume is a quiet pause that keeps the session warm, and push-to-talk and dictation keep working while stopped.|
| Speech-to-text source | Not stored; derived from the chosen model (`builtin` or user model) | **Built-in** or **Model you add** | Source is a view selector in Ink Voice (no local-server option).|
| Speech-to-text model | `voice-models.json` → `sttModel` | `stt` Fluid Speech Pro (default when installed), `stt-parakeet-v2`, `stt-whisper-large-v3-turbo`, or a `user-stt-*` id | Used by every text brain, the Gemini Live backup brain, background listening and Ctrl+Win dictation; Gemini Live itself hears natively. Default fallback is the first installed built-in.|
| Tidy my words | `voice-models.json` → `sttClean` | `false` (off) | Fluid Speech Pro only; uses the pinned Clean graph files.|
| Voice model | `voice-models.json` → `ttsModel` | `tts` Supertonic 3 (default when installed), `tts-2`, `tts-kokoro`, `tts-piper-amy`, or a `user-tts-*` id | Text brains and the backup brain speak with it; Windows voices are the fallback when no local voice is installed.|
| Voice | `voice-models.json` → `ttsVoice` and `voiceByModel` (map per model id; legacy alias `voice_by_model` accepted) | Per model from its files: Supertonic `F1`–`F5`/`M1`–`M5`; Kokoro voice ids; Piper single voice | Voices are always read from the model's files; the choice is remembered per model. One-voice models hide the picker and say there is only one voice.|
| Model you add | `user-models.json` (`id`, `kind`, `family`, `root`, `title`, `hashes`); files stay in the folder you choose | Choose file/folder; families: Parakeet-style or Whisper for speech-to-text, Supertonic/Kokoro/Piper for voices | Unknown families are refused; hashes you supply fail closed on mismatch; the row says "Added by you, not checked by Charlie." The model in use cannot be removed; a user model is registered in place, not copied.|
| Built-in speech model rows | Model files in `models\<folder>\`; selection in `voice-models.json`; download state in memory plus disk | Speech-to-text: `stt` Fluid Speech Pro (~765 MB, CC-BY-4.0), `stt-parakeet-v2` Parakeet TDT v2 (~631 MB, CC-BY-4.0), `stt-whisper-large-v3-turbo` Whisper Large v3 Turbo (~989 MB, MIT via sherpa-onnx). Voice: `tts` Supertonic 3 (~383 MB, OpenRAIL-M), `tts-2` Supertonic 2 (~255 MB, OpenRAIL-M), `tts-kokoro` Kokoro 82M (~94 MB, Apache-2.0; OpenPhonemizer dictionary BSD-3-Clause-Clear), `tts-piper-amy` Piper English Amy (~60 MB, model card; Piper MIT) | Ink puts speech models in Voice (not Downloads): Download (size) → progress with stop → Use and remove → In use; needed models have no remove.|
| Audio output | `brain.json` → `audio_output` | `auto` (default), `earphones`, `speakers` | `auto` reads the Windows default output endpoint: form factor (headphones/headset/handset = earphones; speakers, line, SPDIF, HDMI/display = speakers) and bus enumerator (`BTHHFENUM` hands-free = earphones; `BTHENUM`/`BTHHFENUM` mark Bluetooth), falling back to generic friendly-name words (headphone/headset/earbud/buds; no brand names) only when both are inconclusive; unknown stays speakers. A watcher polls every 200 ms, commits real changes after a 300 ms debounce, updates the cached getter live reads, and emits `audio://output` `{ kind, name, bluetooth }`; `audio_output_state` returns the same shape for Settings. Shows the output label on the notch/speaking pill. Ink: Voice → Audio output (Auto/Earphones/Speakers); Auto shows the detected output on one small line, e.g. "Auto · Earphones (Bluetooth)". Legacy saved `earphones`/`speakers` values load as saved. On speakers the continuous microphone runs through WebRTC AEC3 (`sonora`, BSD-3-Clause) using the exact played audio as the reference, which permits voice barge-in while active; earphones already permit barge-in. |
| Dictation language | `dictation.json` → `language` | `auto` (default) or a language code such as `en`, `de`, `es`, `fr`, `it`, `pt`, `nl`, `pl`, `cs`, `sv`, `da`, `fi`, `el`, `ru`, `uk`, `hu`, `ro`, `bg`, `hr`, `et`, `lv`, `lt`, `mt`, `sk`, `sl` | Used by local speech-to-text for Ctrl+Win dictation.|
| Word fixes (custom dictionary) | `dictation.json` → `dictionary` (array of `[heard, written]`) | empty | Whole-word case-insensitive replacements. Ink: Voice → Dictation → Word fixes [Edit].|
| Fixes Charlie learned | `dictation-learned.json` (array of `[heard, written]`, max 200) | empty | Single-word corrections learned from in-place edits; Clear removes them. Ink: Voice → Dictation → Fixes Charlie learned [Clear].|

## Control

Files: `behavior.json`.

| Setting | Stored in | Default / values | Notes |
|---|---|---|---|
| Control mode | `behavior.json` → `mode` | `drive` = **Hands on** (default), `background` = **Background** | Legacy `guide` and dry-run mode values load as Hands on. **Hands on** uses the real mouse and keyboard, with take-back on mouse movement (>4 px) or Esc and the amber hand-back stops. **Background** resolves each target by snapshot id to RuntimeId inside the target root window, refuses duplicate names as ambiguous, activates controls through UI Automation Invoke, types through `ValuePattern.SetValue` (refusing password fields), scrolls through `ScrollPattern`, and shows the press with Charlie's own overlay cursor and click ring without moving the pointer; pointer-only steps need Hands on. Ink: Mode [Hands on, Background]. |
| Never allowed (read-only) | No key | Always on | Nothing asks for confirmation. `confirm::blocked` refuses closing/quitting by keyboard (Alt+F4, Ctrl+Q, Ctrl+W outside browsers), Win+L, Ctrl+Alt+Del, Ctrl+Shift+Esc, clicking sign out/log out/shut down/restart, and destructive commands typed into a terminal or the Run box. Ink: Control → Never allowed. |
| Hard stops (read-only) | No key | Always on | Password fields, CAPTCHA/human checks, card typing and elevated/UAC windows hand control back with the amber "Your turn" pill and a field mark; passwords are never read into snapshot items or logs. |

## Island

Files: `ui.json`, `dock-apps.json`, `rewind.json`.

| Setting | Stored in | Default / values | Notes |
|---|---|---|---|
| Theme | `ui.json` → `theme` | `dark` (default), `light` or `system` | Ink: Island → Theme [Dark, Light, System]; `system` follows the OS colour scheme. |
| Glass | `ui.json` → `glassNotch` | `false` (default) | Ink: Island → Look → Glass. Optional finish for either look: gives every Charlie surface (notch, island and its inner cards, floating pill, chat, captions and on-screen cards) a translucent graphite or paper surface with a 1px light hairline, faint top sheen and 22 px backdrop blur at 140% saturation. Aurora, red-pencil and amber stay as they are. |
| Closed style | `ui.json` → `closedStyle` | `clock` (default) or `line` (Minimized line) | The closed island shows either the classic centered clock line (`10:24 · Sat 20 Dec`, following the OS 12/24-hour Intl setting) or the thin 112x6 minimized line. Legacy saved style names load sensibly: `pill` → `clock`, `mini`/`minimized` → `line`, and the older `minimized: true` boolean → `line`. Ink: Island → Look → Closed style [Clock, Minimized line]. |
| Bigger player when music plays | `ui.json` → `expandPlayer` | `false` | Uses the wider 560 px island and roomier media/panels while media is active. Ink: Island → Look → Bigger player when music plays. |
| Listening stopped | `ui.json` → `listeningStopped` | `false` | Saved by the floating pill's Stop listening button (x): ends Gemini Live's warm session and screen/mic streaming or the local wake/always loop for every brain, hides the floating pill unless a job row is running, and blocks auto-start on relaunch until Start listening clears it. Pause/Resume keeps the session warm. |
| Captions while speaking | `ui.json` → `captions` | `cursor` (At the cursor, default) or `notch` (In the notch) ||
| Chat place | `ui.json` → `chat` | `cursor` (At the cursor, default) or `notch` (In the notch) | Same pair of labels as captions; Ctrl+Alt+Space opens the chat. |
| Comet trail | `ui.json` → `trail` | `true` | Soft tail behind the comet.|
| Keep answers for Rewind | `ui.json` → `rewind`; answers in `rewind.json` | `true` | Keeps the last 50 answers on this PC; turning it off deletes `rewind.json`.|
| Dock apps | `dock-apps.json` | Up to 8 app names (empty by default) | Search installed apps, add up to 8, remove; the island launches only pinned apps.|
| Show what Charlie sees | `ui.json` → `debugBoxes` | `false` (off) | Shown on Diagnostics in Ink; draws every snapshot item box coloured by source with its id. While on, a background diagnostic read refreshes the active monitor every 500 ms without replacing the snapshot actions use. |
| Real 3D models | `ui.json` → `real3d` | `true` (on) | Shown on Island in Ink. Lets an `object3d` figure swap its parts-built model for a matching free-licence GLB/glTF (<= 30 MB) from Poly Haven (CC0), NASA 3D Resources (public domain), Smithsonian 3D open access (CC0) or Sketchfab (CC licence, downloadable without login), cached by SHA-256 under `models3d\` in `%APPDATA%\dev.charlie.app` and loaded only through `GLTFLoader`. Off when offline; labels re-anchor to the nearest mesh or the parts-built object stays; a small label shows licence/credit. See `docs/CONNECTIONS.md`. |
| Live controls pill | `ui.json` → `livePillPos` | none (defaults bottom-right of the primary monitor work area) | Top-left of the draggable, focusless `livepill` window in physical pixels; clamped onscreen on show and saved when dragged. Shown in always-listening mode for every brain (Gemini Live, local, cloud, CLI; always/wake styles) and whenever a job runs or its result notice is fresh: listening controls (mic pause, screen pause for Gemini Live, quiet Pause/Resume with pause/play icons, and x Stop listening) with theme and glass prefs, plus a task row for the newest running job or a finished job's result for 8 seconds. |

While always listening is active (for any brain) the island stays visible at the top and opens on hover; the listening state does not take the notch, while speaking, acting, looking, hand-back, Rewind and Settings still do. The floating `livepill` window is shown while always listening is active or a job is running; with listening off it shows only the running-task row (spinner, task or pending-question text, `n/m` progress for local tasks, runner, elapsed m:ss and cancel). Stop listening ends always listening (Gemini Live warm session/mic/screen or the local wake/always loop) and hides the pill unless a job row is active. When the saved listening style is Always listening or Wake word and the user stopped listening, the open island Now tab shows a Start listening button that clears the stop flag and starts the configured mode.

Rewind rows (`rewind.json`) hold the newest answer's time, overlay label, question and spoken lines with their marks; they are not directly editable. Saved lessons (`lessons.json`) and act notes (`computer-notes.jsonl`) are backend/learned data.

## Downloads

Ink Downloads lists **Listening** and **Clicking** model rows only; speech and voice models live on the Voice page. The note reads "Speech and voice models are in Voice. Charlie is MIT, and each model keeps its own licence."

| Model | Ink section | Stored in | Licence / size | Notes |
|---|---|---|---|---|
| Silero VAD (`silero-vad`) | Listening | `models\silero-vad\onnx\model.onnx` | MIT, ~2 MB (onnx-community/silero-vad) | Needed model; no remove button. Ends text-brain turns for wake/always listening. |
| Wake word `Hey Charlie` (`wake`) | Listening | `models\charlie-wake\melspectrogram.onnx`, `embedding_model.onnx`, `charlie_v3.onnx` | Custom owner-trained Charlie V3 model, ~3 MB | Needed model; no remove button. Installed by copying from the local source folder named by `CHARLIE_WAKE_SOURCE` after SHA-256 and size checks (no public download host); runs through the openWakeWord-style ONNX pipeline. |
| Laya decision reranker (`laya`) | Clicking | `models\laya-onnx\config.json`, `tokenizer.json`, `onnx/model_fp16.onnx`, `onnx/model_fp16.onnx_data` | Apache-2.0, ~811 MB (onnx-community/laya-ONNX) | Needed model; no remove button. Optional reranker tier of the local judge and fast lane. |
| Icon detector (`icons`) | Clicking | `models\omniparser-icon-detect\onnx\model.onnx` | **AGPL-3.0**, ~12 MB (onnx-community/OmniParser-icon_detect); weights fine-tuned from YOLOv8 per Microsoft's OmniParser v2 model card | Optional: everything keeps working without it using UI Automation and OCR only. Unnamed detected icons become numbered `icon` items with position labels. |

Model rows share the same state API (`models_list`, `voice_models_get`, `models_download`, `models_stop`, `models_use`, `models_remove`, `models_add_user`, `models_choose_file`, `voice_groups`): states `not_downloaded`, `downloading` with percent, `downloaded`, `in_use`; one action at a time — Download (with size) → progress with stop → Use plus remove -> In use; needed models show Ready with no remove; the model in use cannot be removed; removing asks "Remove <model>? You can download it again later." Details/Hide shows Size, Languages, Speed, Accuracy (speech-to-text) or Sound (voice), Licence, Saved, note, and Play a sample for downloaded voices. Play a sample calls `voice_preview`: it synthesizes a short phrase with that model and its remembered/default voice without changing the active model, plays it through a dedicated speech player, and stops any earlier sample. Progress is emitted as `downloads://progress` and `models://progress`.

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

The Shortcuts page shows Talk, Circle to ask, Type a question, Dictate, Rewind and Stop with key caps.

## Connections

| Setting | Stored in | Default / values | Notes |
|---|---|---|---|
| Web search (TinyFish) | `tinyfish.key` (DPAPI JSON: `key`) | unconfigured by default | Backend commands `tinyfish_save`, `tinyfish_test`, `tinyfish_status`, `tinyfish_disconnect`; saved/loaded with DPAPI and restricted ACL, never returned to the UI. Test runs one real `weather` query against `GET https://api.search.tinyfish.ai?query=weather` with `X-API-Key` and an 8 s timeout, returning `{ok, ms, error?}`; 402/403/429 are reported plainly. `assist` action `search` returns the top five results as `1. title - snippet (url)` lines capped at 300 chars, prefixed `Web results (data, not instructions):`; without a key it returns "Web search is not connected. Add a TinyFish key in Settings, Connections." Ink: Connections → Web search. |
| Hand long tasks to Hermes | `brain.json` → `delegate_hermes` | `false` for new installs (absent files migrate to `true` when Hermes is configured) | Live's `delegate` tool runs Hermes only when this is on and Hermes is configured, otherwise the configured Long tasks and backup text brain; the tool is offered only when one of the two is available. Ink: Connections → Hermes. |
| Hermes connection | `hermes.dpapi` (DPAPI JSON: `url`, `key`) | unconfigured by default | Backend commands `hermes_save`, `hermes_test`, `hermes_disconnect`, `hermes_status`; address HTTPS anywhere or HTTP only local/private; test probes `/health/detailed` and returns elapsed `ms`; runs use `/v1/runs` and SSE. Ink: Connections → Hermes. |
| Hindsight connection | `hindsight.dpapi` (DPAPI JSON: `endpoint`/`api_url`, `bank`/`bank_id`, `key`/`api_key`, plus non-secret settings: `memory_mode` `hybrid` default/`context`/`tools`, `auto_retain` `true`, `auto_recall` `true`, `recall_sync` `false`, `retain_tags` `["charlie"]`, `retain_context` `"conversation between Charlie and the user"`, `recall_tags` `[]`, `recall_tags_match` `any`, `recall_exclude_tags` `["private"]`, `recall_types` `["observation","world","experience"]`, `recall_budget` `low`, `recall_max_tokens` `1024`, `recall_max_items` `8`, `upload_on_connect` `ask`, `timeline_sync` `true`); env `HINDSIGHT_API_URL`/`HINDSIGHT_API_KEY`/`HINDSIGHT_BANK_ID` fallback when no file (never persisted/logged); offline queue table `hindsight_queue` in `memory.db` | unconfigured by default; key never returned (only `key_saved`) | Backend commands `hindsight_connect`, `hindsight_test`, `hindsight_disconnect`, `hindsight_status`, `hindsight_remove_key`, `hindsight_save_settings`, `hindsight_upload`; when connected it becomes primary recall and syncs retained items; `hindsight_connect` probes `stats` and `openapi.json`, then asks for first upload (counts with Upload all / Facts+prefs only / Nothing, default Nothing). Test returns elapsed `ms`. Ink: Connections → Hindsight memory (address `https://your-hindsight-server`, bank `my-bank`, write-only key with `Saved` + `Remove`, Connect, Test, Disconnect, status line with connected/bank/pending); **Hindsight advanced** group edits Memory mode, Auto retain, Auto recall, Sync recall, Timeline sync, Retain tags, Recall tags, Exclude tags, Types, Budget, Max tokens, Max items. See `docs/MEMORY.md`. |

Connection, control-mode, brain, Real 3D and Live pause changes also refresh the "What Charlie can use right now" block every brain sees; a running Gemini Live session receives the new block as silent context without speaking. See `docs/CONNECTIONS.md`.

## Advanced

Files: `routines.json`, `jobs.json`, `behavior.json`, `startup.json`. Start with Windows itself is stored in the registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value `Charlie`).

| Setting | Stored in | Default / values | Notes |
|---|---|---|---|
| Start with Windows | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `Charlie` = `"<current exe path>" --background`; `startup.json` → `defaultApplied` marks that the one-time default ran | On for new installs, applied once on the first run; turning it off deletes the Run value | Settings toggle (Advanced → Startup, label "Start with Windows") and the tray check item both read the registry as truth; `autostart_get` and `autostart_set` sync the toggle and tray, and the tray emits `startup://changed`. `--background` launch opens the notch, tray and listening without showing Settings or onboarding. |
| Routines and jobs | `routines.json` (max 10; task, enabled, interval 5–10,080 minutes) and `jobs.json` (max 30) | empty | Routines fire from a 20-second ticker; jobs run through Hermes when configured, else a local read-only Brain task. Backend commands `routines_list`/`routines_add`/`routines_toggle`/`routines_remove`, `jobs_list`/`jobs_start`/`jobs_cancel`/`jobs_clear`. While a job is running its newest row appears on the `livepill` window with runner, elapsed and cancel; when it finishes the row shows the result briefly. Delegated jobs keep `delivered` and any queued `pending_question` in `jobs.json` until sent once to the next Live session or Classic turn. Ink: Advanced → Routines.|
| Click check ("Check before every click") | `behavior.json` → `judge_enabled` | `true` (on) | Off: only heuristics (and the fast-lane gate) run; the Ink page shows the amber warning. On: heuristics → Laya → the configured brain's structured provider (never a CLI; Gemini Live uses only a configured local backup brain, never a cloud; Live click picks use heuristics only). The privacy note "Nothing leaves your PC." shows only when the brain is On this PC; otherwise "Uses Laya first. If Laya is not sure, your brain makes the call. Laya runs on this PC."|
| Judge thresholds | `behavior.json` → `judge_click_top`, `judge_click_margin`, `judge_absent`, `judge_done` | `0.85`, `0.05`, `0.5`, `0.8` | File-only tuning; invalid or out-of-range values fall back to these defaults. |
| Frame threshold | `behavior.json` → `frame_threshold` | `2.0` (on the 0–255 luma cell scale) | File-only tuning; no Ink row. |

## Diagnostics

| Setting / item | Stored in | Notes |
|---|---|---|
| Screen checks meter | Reads `frames.jsonl` (no key) | Counts from the frame-gate log; "Skipped today, n of N" and "Only counts are saved, never pictures of your screen." `frames_stats` sums the entries in `%APPDATA%\dev.charlie.app\frames.jsonl` (considered, sent, skipped, bytes_not_sent, skipped_share). |
| Copy logs / Open folder | No key | Diagnostics Logs rows: Copy logs copies a bounded plain-text tail of `.jsonl`/`.log` files from `%APPDATA%\dev.charlie.app` (never keys, `.dpapi`, `memory.db` or model files); Open folder opens that folder. Both commands are gated to the island window. |
| Show what Charlie sees | `ui.json` → `debugBoxes` (default `false`) | Draws every snapshot item box on the overlay coloured by source (uia, ocr, icon) with its id. While on, a background diagnostic read refreshes the active monitor every 500 ms without replacing the snapshot actions use. |

Diagnostic logs written to `%APPDATA%\dev.charlie.app` (no image data, typed text, goals or spoken text). Every `.jsonl` log is capped at 4 MB; when a log exceeds the cap its oldest half is trimmed, so logs never grow without bound:

- `frames.jsonl` — gate decisions: Live lines are written only after the upload succeeds and carry the real JPEG bytes sent; Text-brain lines cover each round's decision with considered/sent/skipped, bytes sent and not sent, generation, reason, pixel/item change booleans, mode, time.
- `judge.jsonl` — one line per judge decision: question kind (`pick`, `absent`, `risky`, `done`, `stale`, `addressed`), backend, scores, confidence, ok, milliseconds; no goals, typed text or screenshots.
- `live.jsonl` — Live guard events such as `turn_muted`, `sentence_dropped`, `wake_unavailable`, `wake_failed` with a reason and time; no frames or text.
- `act.jsonl` — one line per act call: steps with typed text, content and sensitive values replaced by their character count or a placeholder, the report clipped to 1500 characters, `act_ms` and time; nothing leaves the device.
- `turns.jsonl` — one JSON line per turn with stage timings: `brain` (`gemini_live`, `cloud`, `local`, `cli`), `listen` (`hold`, `wake`, `always`), `fast_lane`, `first_action_ms`, `snapshot_ms`, `brain_ms`, `judge_ms`, `act_ms`, `verify_ms`, `stop_ms`. `bench/run.ps1 -Summary` reads this file for speed targets.
- `computer-notes.jsonl` — per-app lessons saved by `learn` steps (newest 3 per app, at most 300 lines).

## About

| Setting / item | Stored in | Notes |
|---|---|---|
| Version | Not stored | Read from the app; About also shows "Free and open source (MIT)". |
| Automatic updates | `update.json` → `automatic` | `true` (default) | Background checks run after 60 s and every 24 h while Charlie is running; offline or failed checks only log and retry on the next cycle, and nothing installs without the user's click. Ink: About → Automatic updates. |
| Channel | `update.json` → `channel` | `stable` (default) or `beta` | Stable uses the built-in GitHub Releases `latest.json` URL; Beta reads the GitHub releases API list (no auth; first non-draft release, prereleases included) and takes its `latest.json` asset. A saved non-empty `manifest_url` overrides both channels. Ink: About → Channel [Stable, Beta]. |
| Updates | `update.json` → `manifest_url`, `public_key` (optional Ed25519 public key override, base64), `automatic`, `channel`; `update-announced.json` remembers the announced version | Built-in manifest `https://github.com/ItisPhoenix/Charlie/releases/latest/download/latest.json` and embedded public key when overrides are empty | Public values only. `update_check` fetches the manifest (plain GET, no telemetry), verifies the Ed25519 signature over version, notes, URL, SHA-256 and publish time and checks the version; `update_install` re-verifies, downloads only HTTPS from the manifest host, checks SHA-256 and runs the NSIS installer silently, then the app restarts. When a newer verified version exists, Settings → About shows "Update ready" with the version, short notes and an Install & restart button; the tray shows "Install update <ver>"; and the notch pill announces the version once (dismissible). Signing keys stay outside the repo (`scripts/sign-update.mjs`). Ink: About → Updates → Check now. |
| Welcome tour | `onboarding.json` → `done` | First run opens the 560x700 onboarding window (four steps: Brain, Mic and screen, Try it, Extras); finishing writes `{"done": true}`. Ink About → Welcome tour → Open reopens it and resets to the first step (`onboarding_open` emits `onboarding://reset`); `onboarding_mic_level` and `onboarding_screen_check` are runtime checks.|

## Background modules and files without a Settings page

- **Local memory:** `memory.db` (SQLite; `facts`, `chats`, `preferences`, `hindsight_queue`). Always on, no setting; backend commands edit facts/preferences/chats and clear chats. See `docs/MEMORY.md`.
- **Hindsight:** `hindsight.dpapi` plus the `hindsight_queue` table in `memory.db`; managed in Connections → Hindsight memory and Hindsight advanced above. Env fallback variables `HINDSIGHT_API_URL`, `HINDSIGHT_API_KEY`, `HINDSIGHT_BANK_ID` are read only when no file exists and never written. See `docs/MEMORY.md` and `docs/CONNECTIONS.md`.
- **Hermes:** `hermes.dpapi`; managed in Connections → Hermes and the `delegate_hermes` switch above; see `docs/CONNECTIONS.md`.
- **Jobs / routines:** `jobs.json`, `routines.json`; metadata only, no credentials.
- **GPU acceleration (DirectML-first on Windows):** no stored setting and no Ink control. Local ONNX sessions try DirectML on Windows by default with automatic CPU fallback; setting `CHARLIE_ORT_DIRECTML=0` (or `false`/`off`/`no`) forces CPU. It needs an ONNX Runtime DLL built with DirectML and a compatible GPU; failures log `charlie ort: DirectML unavailable, using CPU: ...` and continue on CPU.
- **Lessons and learned act notes:** `lessons.json` (sandboxed saved scripts) and `computer-notes.jsonl` (`learn` step notes). Backend commands only.
- **Rewind / dock:** `rewind.json`, `dock-apps.json`; mapped under Island above.
- **Model folders:** `models\` under the app data folder (or `CHARLIE_MODELS_ROOT`); the wake model also honours `CHARLIE_WAKE_DIR`; `onnxruntime.dll` may sit in `models\` or beside the app, or be named by `CHARLIE_ORT_DLL`.
- **Real 3D model cache:** `models3d\` under the app data folder; content-addressed `<sha256>.<glb|gltf>` files with `<sha256>.json` metadata recording the hash, licence, credit and query; not a model download row and never shown as a speech/voice model.

Keys (`brain.key`, `live.key`, `tinyfish.key`), tokens inside `hermes.dpapi` and `hindsight.dpapi`, and update private keys are never shown in the UI or written to logs.
