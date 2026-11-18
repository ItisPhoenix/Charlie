# Windows device gateway source

This directory holds the Windows execution endpoint for Charlie. It is an
execution endpoint only: it authenticates with the paired UserDevices token,
checks local consent, runs native operations and reports verified outcomes.
There is no assistant Brain, planner or second agent here.

## Scope

- `charlie/device_gateway.py` — authenticated WSS request loop, method allowlist,
  consent gate, cancellation, reconnect/dedupe, LAN-first connection selection and
  truthful result frames.
- `charlie/native_executor.py` — native Win32/UIA/browser execution behind one dispatcher.
- `charlie/app_control.py` — deterministic app discover/launch/focus/verify over the
  existing app resolver. Labels are bare names; paths and shell text are refused.
- `charlie/desktop/`, `charlie/browser/`, `charlie/computer/` — native primitives.
- `charlie/consent_policy.py`, `charlie/secret_store.py`, `charlie/rakazo.py`,
  `charlie/single_instance.py` — owner consent, DPAPI-protected state and process identity.
- `run.py` — canonical launcher (`--device-gateway` starts only the gateway).
- `tests/` — isolated protocol, consent and connection regressions.

`charlie/__init__.py`, `charlie/capabilities.py`, `charlie/tools.py` and
`charlie/computer/__init__.py` are gateway-scoped shims. They exist so a clean
standalone gateway can be built without the assistant Brain and tool registry.
They are **not** a replacement for the full modules in an existing installation.

## Protocol compatibility

Compatible with canonical Charlie commit `01607b3b` (merged app-control PR).
Both sides use `appDiscover`, `appLaunch`, `appFocus`, `appVerify`, the same
app-label shape, structured results (`ok`, `name`, `state`, `focus_verified`,
`candidates`, `error`), explicit device routing, abort propagation and
revocation-aware device selection. The server validator is slightly stricter
than the gateway (it does not allow `_` in a label); that cannot cause a rejected
request to reach the gateway.

## LAN-first connection (optional)

The gateway prefers a configured LAN dial target and falls back to the paired
address when LAN is unavailable. Configuration contains only a host and port:

- `CHARLIE_LAN_ENDPOINT=lan.example.test:8443` environment variable, or
- `%LOCALAPPDATA%\Charlie\lan-endpoint.json` with `{"host":"lan.example.test","port":8443}`.

The paired URL still supplies the Host header, SNI and certificate identity; only
the dial address is mapped to the LAN target. TLS verification is never disabled.
Authentication failures stop the gateway and never trigger fallback.

## Safe upgrade of an existing installation

Do not replace the whole installed package. Backup first, then replace only the
gateway-owned files that changed (`charlie/device_gateway.py`,
`charlie/native_executor.py`, `charlie/consent_policy.py`), add missing tests, and
leave all other installed modules untouched. In particular, do not overwrite
full modules with the gateway-scoped shims, and do not replace owner-modified
configuration, voice, push-to-talk, notch, browser or launcher files.

1. Back up the exact files to be replaced to a timestamped directory outside the
   repository and record their hashes.
2. Install the pinned requirements into the existing project interpreter.
3. Copy only the scoped files listed above to their matching relative paths.
4. Compile-check the changed modules and run the targeted tests.
5. Stop and start the gateway with the existing repository launcher, then confirm
   the status file reports `connected` on the intended device.
6. Run one owner-originated request and verify the foreground window independently.

## Rollback

Stop the gateway with the existing launcher, restore every backed-up file to its
original path, remove files that were newly added, restart the gateway, and
confirm `connected` on the original device. Rollback does not change the database,
pairing, consent or browser profiles.

## Verification status

Isolated protocol, consent and connection regressions pass. A real Windows
launch/focus/refocus probe and an owner-originated Calculator request were
verified on a configured installation. Natural-language end-to-end success always
depends on the server release being deployed and an authenticated owner request.
