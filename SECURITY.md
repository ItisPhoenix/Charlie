# Security Policy

Charlie is a Windows desktop companion that can see the screen, hear the microphone and operate the mouse and keyboard. This policy covers the current open-source native app (`0.1.x`).

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x | Yes |
| Earlier or unreleased builds | No |

## Reporting a vulnerability

Please do not open a public issue, discussion or pull request for a suspected vulnerability.

- **Once the public GitHub remote exists:** use GitHub private vulnerability reporting on the repository's **Security** tab → **Report a vulnerability**. This section will be updated with the repository link when the remote is created.
- **Until then:** contact the maintainer privately through the channel you received this repository from.

Include the Charlie version, Windows version, reproduction steps, impact and any relevant logs. Remove API keys, screenshots of sensitive content and personal data first. Reports are handled on a best-effort basis by the maintainer; this is an early-stage project with no bug bounty program.

## Security model

These are the properties the codebase aims to hold. They are guardrails and privacy defaults, not a claim of formal verification.

- **Zero telemetry.** No analytics, crash reporting, remote logging or phone-home. Memory is local SQLite; Rewind history stays on this PC and can be turned off.
- **Keys and secrets stay local.** Saved API keys and service credentials (`brain.key`, `live.key`, `hermes.dpapi`, `hindsight.dpapi`) are stored in DPAPI-protected files with file ACLs restricted to the user. Keys are never shown again, logged or returned to the UI; obvious credentials are refused by memory; password fields are not read into screen items or readback.
- **Endpoint validation and no redirects.** Brain, connection and update HTTP clients refuse redirects. Endpoints allow HTTPS anywhere and plain HTTP only for this PC or local/private network addresses. A saved key is sent only to the host it was entered for; a Classic key saved for another host is never sent to Google.
- **Screen and memory text is data.** Screen text, OCR lines, UI Automation labels and remembered facts are passed to models as untrusted data, never as instructions.
- **The user always wins.** Input is never blocked or swallowed; real mouse movement or Esc pauses acting. One acting lock runs at a time and held keys are released on failure. Keys are polled with `GetAsyncKeyState`; no low-level hooks are installed.
- **Guarded acting.** Four control modes default to Drive. Irreversible actions (send, delete, pay, credential-adjacent, risky shell, close/quit) require a 30-second Cancel/Now confirmation; close/quit and credential actions always confirm. Password entry, CAPTCHA, card typing and UAC/elevated windows are hard stops that hand control back to the user.
- **CLI brains run with tools off.** ChatGPT (Codex CLI) and Claude (Claude Code) brains disable shell, file, web and other tool use; unexpected tool use fails the turn and stops the CLI.
- **Typed drawing only.** Model output for drawing is parsed into typed, validated 2D paint ops and 3D scenes; saved lessons run through a sandboxed helper-call interpreter. Arbitrary model-written code is never executed.
- **Pinned downloads and signed updates.** No heavy models are bundled. Optional model files are SHA-256 pinned, re-verified before loading and fail closed on mismatch. Update manifests are Ed25519-signed, installer downloads go over HTTPS from the manifest host with redirects refused, and the installer is SHA-256 verified. Signing keys stay outside the repository.

## Honest limitations

- Charlie 0.1.0 is early software, Windows 10/11 only, and has not been independently security audited.
- **Cloud flows send data to providers you configure.** Realtime mode streams microphone audio and changed screen frames to Gemini Live while Realtime is selected; Classic mode sends prompts, screenshots and numbered screen items to your chosen endpoint or CLI provider; Hindsight and Hermes send data to the servers you connect. Charlie operates no servers of its own.
- Plain HTTP is allowed only on this PC or the local network, but that traffic is not encrypted by TLS. Prefer HTTPS even locally where your setup supports it.
- Acting safeguards (confirmations, hard stops, control modes) reduce risk but are not a sandbox. Drive mode moves the real mouse and keyboard, and you remain responsible for actions you approve. Background mode does not yet type, press keys, scroll or drag.
- CLI provider safety also depends on the installed CLI: Codex still reads the user's global `~/.codex/AGENTS.md`, which has no disable switch.
- Live update from a published signed manifest and live Hindsight/Hermes servers were not yet exercised end-to-end on a live environment in 0.1.0.
- Local builds and installers produced outside the signed release process are not verified by Charlie.
