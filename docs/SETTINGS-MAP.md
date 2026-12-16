# Settings map

Every user-facing setting, where it is shown, and where it is stored. Stored files live in the app data folder (`%APPDATA%\dev.charlie.app`).

| Setting | Shown in | Stored in | Notes |
|---|---|---|---|
| Brain endpoint | Settings → Brain | `brain.json` (`base_url`) | OpenAI-compatible base URL. HTTPS anywhere; plain HTTP only on this PC or the local network. Presets: Gemini, OpenRouter, Ollama, LM Studio. |
| Brain model | Settings → Brain | `brain.json` (`model`) | Picked from the endpoint's `/models` list. |
| Brain API key | Settings → Brain | `brain.key` | DPAPI-protected, file ACL restricted to the user; written only when a new key is entered and never sent back to the page. |
