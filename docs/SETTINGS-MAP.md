# Settings map

Every user-facing setting, where it is shown, and where it is stored. Settings opens inside the notch: click the notch pill, use the tray's Settings, or launch Charlie again. Stored files live in the app data folder (`%APPDATA%\dev.charlie.app`).

| Setting | Shown in | Stored in | Notes |
|---|---|---|---|
| Brain endpoint | Settings → Brain | `brain.json` (`base_url`) | OpenAI-compatible base URL. HTTPS anywhere; plain HTTP only on this PC or the local network. Presets: Gemini, OpenRouter, Ollama, LM Studio. |
| Brain model | Settings → Brain | `brain.json` (`model`) | Picked from the endpoint's `/models` list. |
| Brain API key | Settings → Brain | `brain.key` | DPAPI-protected, file ACL restricted to the user; written only when a new key is entered and never sent back to the page. |
| Mode | Settings → Brain | `brain.json` (`mode`: `classic` or `realtime`) | Classic sends the question to the brain endpoint and speaks its text with the Windows voices; Realtime asks Gemini Live and plays its own voice. Realtime needs the Gemini provider and its key. |
| Brain | Settings → Brain | `brain.json` (`provider`: `compatible`, `codex` or `claude`) | Which brain Classic asks: the endpoint below, ChatGPT through the installed Codex CLI, or Claude through the installed Claude Code, each with its own sign-in. The CLIs run with their tools off and cannot hear audio yet, so voice questions need the endpoint or Realtime. |
| Account | Settings → Brain (ChatGPT or Claude) | the CLI's own sign-in (`~/.codex`, `~/.claude`); `brain.json` (`connected`) lists the brains connected to Charlie | Starts Not connected even when the CLI is already signed in. Connect and Switch account run `codex login` or `claude auth login --claudeai`, which always open the provider's own sign-in page in the browser and wait up to 10 minutes; on success the brain is marked connected. Disconnect only unmarks it, leaving the CLI signed in for its own use. Shows Connected with the plan and email (Claude) or sign-in method (Codex), or that the CLI needs installing. Save, the model list and asking need a connected brain. |
| CLI model | Settings → Brain (ChatGPT or Claude) | `brain.json` (`cli_model`) | Listed by name with a short note. Codex: the image-capable models its own model cache lists for the account, in its order, the first preselected. Claude: Sonnet 5.5 (preselected), Opus 5.5, Haiku 5.5 and Fable 5.2 (needs usage credits), passed as full model ids. |
| Live model | Settings → Brain (Realtime) | `brain.json` (`live_model`) | Picked from the Gemini models that support Live, without transcription, translation and robotics models. |
| Comet trail | Settings → Cursor | `ui.json` (`trail`) | On by default. Broadcast to every window as `ui://prefs` when changed. |
| Captions while speaking | Settings → Cursor | `ui.json` (`captions`: `cursor` or `notch`) | `cursor` shows each sentence beside the comet; `notch` scrolls it through the notch pill, which widens to 360 px while speaking. |
| Chat | Settings → Cursor | `ui.json` (`chat`: `cursor` or `notch`) | Where Ctrl+Alt+Space opens the chat card: beside the comet or centred at the top of the screen it opens on. |
| Keep answers for Rewind | Settings → Cursor | `ui.json` (`rewind`), `rewind.json` | On by default. Keeps the last 50 answers on this PC; turning it off deletes `rewind.json`. |
| Dock apps | Settings → Island | `dock-apps.json` | Up to eight of the apps installed on this PC; the island launches only pinned apps. |
