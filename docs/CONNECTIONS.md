# Connections

Optional services Charlie can talk to. Both are optional backend connections (the simplified Settings sidebar no longer exposes a Connections page; see `SETTINGS-MAP.md`) and keep their URL and key in a DPAPI-protected file in `%APPDATA%\dev.charlie.app`. Keys are never returned to the UI, logged or sent to another host.

## Hermes
Long tasks handed to Charlie through Live's `delegate` tool go to Hermes when it is configured; otherwise they run through the Classic Brain.

### Server side
Hermes needs its API server enabled in `~/.hermes/.env`:

```
API_SERVER_ENABLED=true
API_SERVER_HOST=127.0.0.1
API_SERVER_PORT=8642
API_SERVER_KEY=<64 random hex characters>
```

Create a key with `openssl rand -hex 32`, then restart Hermes: `systemctl --user restart hermes-gateway`. Publish `/v1/*` and `/health*` on an HTTPS address you can reach; leave the rest of the gateway to its dashboard. `/health/detailed` answers 200 and `/v1/runs` answers 401 without the key.

### Charlie side
The backend connection commands follow three steps: 1 → server settings, 2 → address and key, 3 → test:
- **Save** (`hermes_save`) validates the URL (HTTPS anywhere, plain HTTP only on this PC or the local network) and the key, and writes `hermes.dpapi` (DPAPI-protected JSON: `url`, `key`).
- **Test** (`hermes_test`) sends `GET {url}/health/detailed` with `Authorization: Bearer <key>` and `x-hermes-session-key: charlie` (30 s timeout, redirects refused). Failures report a rejected key, an unreachable server or the HTTP status without printing the key.
- **Disconnect** (`hermes_disconnect`) removes `hermes.dpapi`.

`hermes_status` returns `{configured, url, state, message}`; `state` is `unconfigured`, `unverified`, `connected`, `rejected` or `unreachable`.

### Delegated runs
`hermes::run_task` starts a run with `POST {url}/v1/runs` (`input`, `session_id: charlie`, an idempotency key) and follows `GET {url}/v1/runs/{run_id}/events` (SSE). `message.delta` is ignored, `run.completed` returns its output, `run.failed` and `run.cancelled` return an error. Approval or clarify requests are not auto-approved: the delegate result reports that Hermes needs input.

## Hindsight
Hindsight is the optional shared-memory service; when connected it becomes primary for recall and receives all local memory on first connect, with an offline write queue in SQLite. The fields, endpoints, sync and queue behaviour are documented in `docs/MEMORY.md`.
