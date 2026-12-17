# Memory

Charlie keeps memory on this PC in SQLite at `%APPDATA%\dev.charlie.app\memory.db`. Local memory is always on; Hindsight is optional and becomes primary when connected.

## Local store
| Table | Holds | Limits |
|---|---|---|
| `facts` | Editable facts, source tag, `created_at` / `updated_at`, 64-dimension embedding blob | Newest 2000 facts kept; `memory_view` returns the newest 200 |
| `chats` | Finished questions and spoken replies (`ask`, `reply`, `at_ms`) | Newest 200 kept; `memory_view` returns the newest 50 |
| `preferences` | Key/value preferences with `updated_at` | Key up to 80 characters, value up to 2000 characters |
| `hindsight_queue` | Hindsight retain request bodies waiting to sync (`operation`, `payload`, `created_at`) | Sent in order; a failed head stops the flush |

Search combines keyword matching (exact phrase or shared terms) with cosine similarity over a deterministic local 64-dimension hashed embedding of words and character trigrams stored with each fact; preferences are scored the same way when searched. No model download is needed.

`memory_view` returns facts, chats, preferences, queue count and Hindsight status. `memory_add_fact`, `memory_update_fact`, `memory_delete_fact`, `memory_set_preference`, `memory_delete_preference`, `memory_clear_chats` edit the local store; `memory_search` returns `{source, text, score}` hits (Hindsight first when connected and online, local otherwise).

## Prompt use
Each Classic turn (the endpoint, ChatGPT and Claude brains, and Live's `delegate` Brain fallback) asks `recall_context`:
- When Hindsight is connected, `POST {endpoint}/v1/default/banks/{bank}/memories/recall` runs with the question text and a 5 s timeout; up to 8 recalled texts are used when any come back.
- Otherwise, or when Hindsight is offline or returns nothing, up to 8 local preferences and facts are used.
- The context is appended under "What Charlie remembers (use only when relevant)" in the system prompt.

Each finished answer is added to `chats` from `companion_ask`; when Hindsight is connected the same text is sent as a retain request in the background (3 s timeout) and queued locally if it cannot be sent.

## Hindsight (optional, primary when connected)
Configuration lives in `%APPDATA%\dev.charlie.app\hindsight.dpapi` (DPAPI-protected JSON: endpoint, bank, key). The key is never returned to the UI, logged or stored in plaintext.

Backend connection commands (the simplified Settings sidebar no longer exposes a Connections page; see `SETTINGS-MAP.md`): enter the Hindsight HTTPS address, bank name and bank key, then **Connect**.
- `hindsight_connect` validates the endpoint, bank name and key, probes `GET /v1/default/banks/{bank}/stats` (8 s timeout), then sends every local fact, chat and preference to `POST /v1/default/banks/{bank}/memories` in batches of 20 items with `async: true` and stable `document_id`s (`charlie-fact-{id}`, `charlie-chat-{id}`, `charlie-pref-{key}`). Only after that sync succeeds is the configuration saved; a failed sync leaves Hindsight disconnected and local memory untouched.
- Writes made while connected are mirrored immediately; if the request fails within 3 s the exact request body is added to `hindsight_queue`.
- `hindsight_test` probes `stats` and flushes the queue; a failed queued write keeps the queue entry and reports the error.
- `hindsight_disconnect` removes the DPAPI file and clears the queue; local memory remains.
- `hindsight_status` returns connected flag, endpoint, bank and pending queue count.

## Settings
Backend memory commands expose the active memory source, fact/chat counts, pending queue, fact add/edit/delete, preference add/delete, search and clear chats. The simplified Settings sidebar keeps only Brain, Voice, Control, Island, Downloads, Shortcuts and About; local memory remains always on and is managed through the backend commands and `memory.db` (see `SETTINGS-MAP.md`).
