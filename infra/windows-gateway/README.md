# Windows device gateway source

This directory holds the Windows execution endpoint for Charlie. It is an
execution endpoint only: it authenticates with the paired UserDevices token,
checks local consent, runs native operations and reports verified outcomes.
There is no assistant Brain, planner or second agent here.

## Scope

- `charlie/device_gateway.py` — authenticated WSS request loop, method allowlist,
  consent gate, cancellation, reconnect/dedupe and truthful result frames.
- `charlie/native_executor.py` — native Win32/UIA/browser execution behind one dispatcher.
- `charlie/app_control.py` — deterministic app discover/launch/focus/verify over the
  existing app resolver. Labels are bare names; paths and shell text are refused.
- `charlie/desktop/`, `charlie/browser/`, `charlie/computer/` — native primitives.
- `charlie/consent_policy.py`, `charlie/secret_store.py`, `charlie/rakazo.py`,
  `charlie/single_instance.py` — owner consent, DPAPI-protected state and process identity.
- `run.py` — canonical launcher (`--device-gateway` starts only the gateway).
- `tests/` — isolated protocol regressions.

`charlie/__init__.py`, `charlie/capabilities.py`, `charlie/tools.py` and
`charlie/computer/__init__.py` are gateway-scoped shims. They expose only the
symbols the gateway needs, so the assistant tool registry and Brain are not
bundled. The DPAPI helper in `charlie/rakazo.py` is the single encryption owner
for device state and consent.

## Protocol compatibility

Compatible with canonical Charlie commit `01607b3b` (merged app-control PR).
Both sides use `appDiscover`, `appLaunch`, `appFocus` and `appVerify`, the same
app-label shape, structured results (`ok`, `name`, `state`, `focus_verified`,
`candidates`, `error`), explicit `deviceId` routing, abort propagation and
revocation-aware device selection. The server validator is slightly stricter
than the gateway (it does not allow `_` in a label); that cannot cause a rejected
request to reach the gateway.

## Install / update

Do not stop or replace a running gateway without owner authorization.

1. Back up the installed gateway files and `run.py` to a timestamped directory
   outside the repository.
2. Install the pinned requirements into the existing project interpreter.
3. Copy this directory's `charlie/` package, `run.py` and `tests/` over the
   installed gateway source. Do not touch other application files.
4. Compile-check the copied modules and run the targeted tests.
5. Use the existing launcher to stop, then start, the gateway:
   `python -m charlie.companion_launcher stop gateway` followed by
   `python -m charlie.companion_launcher start gateway`.
6. Confirm the status file reports `connected` on the intended device, then run
   one owner-originated request and verify the foreground window independently.

## Rollback

Stop the gateway with the existing launcher, restore every backed-up file to its
original location, restart the gateway, and confirm `connected` on the original
device. Rollback does not change the database, pairing, consent or policy files.

## Verification status

Isolated protocol tests pass, and real Windows launch/focus/refocus probes for
Calculator and Notepad pass. A natural-language end-to-end request is not
verified until the server-side release is deployed and an owner-origin request
reaches this gateway.
