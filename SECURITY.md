# Security Policy

Charlie is a Windows desktop companion that can see the screen, hear the microphone and operate the mouse and keyboard. This policy covers the current open-source native app (`0.1.x`).

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x | Yes |
| Earlier or unreleased builds | No |

## Reporting a vulnerability

Please do not open a public issue, discussion or pull request for a suspected vulnerability.

Use GitHub private vulnerability reporting on the repository's **Security** tab → **Report a vulnerability**.

Include the Charlie version, Windows version, reproduction steps, impact and any relevant logs. Remove API keys, screenshots of sensitive content and personal data first. Reports are handled on a best-effort basis by the maintainer; this is an early-stage project with no bug bounty program.

## Security model

These are the properties the codebase aims to hold. They are guardrails and privacy defaults, not a claim of formal verification.

- **Zero telemetry.** No analytics, crash reporting, remote logging or phone-home. Memory is local SQLite; Rewind history stays on this PC and can be turned off.
- **Keys and secrets stay local.** Saved API keys and service credentials (`brain.key`, `live.key`, `tinyfish.key`, `hermes.dpapi`, `hindsight.dpapi`) are stored in DPAPI-protected files with file ACLs restricted to the user. Keys are never shown again, logged or returned to the UI; obvious credentials are refused by memory; password fields are not read into screen items or readback.
- **Endpoint validation and no redirects.** Brain, connection and update HTTP clients refuse redirects. Endpoints allow HTTPS anywhere and plain HTTP only for this PC or local/private network addresses. A saved key is sent only to the host it was entered for; a Classic key saved for another host is never sent to Google.
- **Screen and memory text is data.** Screen text, OCR lines, UI Automation labels, web results and remembered facts are passed to models as untrusted data, never as instructions.
- **The user always wins.** Input is never blocked or swallowed; real mouse movement or Esc pauses acting. One acting lock runs at a time and held keys and buttons are released on failure. Keys are polled with `GetAsyncKeyState`; no low-level hooks are installed.
- **Guarded acting.** Two control modes are available and **Hands on** (Drive) is the default. Nothing asks for confirmation; a fixed block list refuses keyboard close/quit, system keys, sign-out/shut-down click paths and destructive terminal commands. Password entry, CAPTCHA, card typing and UAC/elevated windows are hard stops that hand control back to the user with the amber "Your turn" pill.
- **CLI brains run with tools off.** ChatGPT (Codex CLI) and Claude (Claude Code) brains disable shell, file, web and other tool use; unexpected tool use fails the turn and stops the CLI.
- **Typed drawing only.** Model output for drawing is parsed into typed, validated 2D paint ops and 3D scenes; saved lessons run through a sandboxed helper-call interpreter. Learned skills are validated step data and arbitrary model-written code is never executed.
- **Pinned downloads and signed updates.** No heavy models are bundled. Optional model files are SHA-256 pinned, re-verified before loading and fail closed on mismatch. Update manifests are Ed25519-signed, installer downloads go over HTTPS from the manifest host with redirects refused, and the installer is SHA-256 verified. Signing keys stay outside the repository.

## Honest limitations

- Charlie 0.1.5 is early software, Windows 10/11 is the tested target, and it has not been independently security audited.
- **Cloud flows send data to providers you configure.** Realtime (Gemini Live) streams microphone audio and changed screen frames to Gemini while active; Classic sends prompts, screenshots and numbered screen items to your chosen endpoint or CLI provider; TinyFish receives search queries and requested URLs; Hermes receives delegated tasks; Hindsight receives retained or recalled memories when connected. For 3D models, an object name is queried against free-licence model sources when the feature is on and online. Charlie operates no servers of its own.
- Plain HTTP is allowed only on this PC or the local network, but that traffic is not encrypted by TLS. Prefer HTTPS even locally where your setup supports it.
- Acting safeguards (block list, hard stops, control modes, verification) reduce risk but are not a sandbox. Hands on moves the real mouse and keyboard, and you remain responsible for what Charlie is asked to do. Background mode uses UI Automation only; pointer-only steps need Hands on.
- CLI provider safety also depends on the installed CLI's own configuration and sign-in.
- Live update from a published signed manifest and live Hindsight/Hermes servers were not yet exercised end-to-end on a live environment in 0.1.0.
- Local builds and installers produced outside the signed release process are not verified by Charlie.
