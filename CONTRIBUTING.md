# Contributing to Charlie

Thanks for helping improve Charlie, the open-source Windows cursor companion. Please keep changes focused, tested and consistent with the security and privacy rules below.

## Prerequisites

- Windows 10/11 (x64)
- Node.js 20+ (CI uses Node 22) and `pnpm@12.18.0` (the version pinned by `packageManager` in `app/package.json`)
- Rust 1.92 or newer (`rust-version` in `app/src-tauri/Cargo.toml`) with the MSVC toolchain
- MSVC build tools (Visual Studio Build Tools with the Desktop development with C++ workload)
- Microsoft Edge WebView2 Runtime (preinstalled on Windows 11; available for Windows 10)

## Commands

Run the frontend commands from `app/`:

```powershell
cd app
pnpm install
pnpm run build
pnpm test
pnpm run lint
cd src-tauri
cargo test --offline --locked --lib
```

- `pnpm run tauri:dev` runs the app in development.
- `pnpm run tauri:build --bundles nsis` builds the installer.
- CI (`.github/workflows/ci.yml`) runs the same build, test and lint steps plus the Rust unit-test matrix. Unit tests do not need API keys, other secrets or local design reference files; local-only UI reference checks skip automatically on a clean checkout.

## Security and privacy rules

- **Zero telemetry.** Do not add analytics, crash reporting, remote logging or phone-home requests.
- **Never commit secrets.** No API keys, tokens, update signing keys, `.env` files, `.dpapi` files, credentials or personal data. Keep secrets in DPAPI-protected storage on the device, never log them and never return them to the UI.
- **Do not weaken the safety model.** Keep the fixed block list and hard stops (password, CAPTCHA, card typing, UAC/elevated windows), user-takes-back input handling, CLI tool disabling, typed-only drawing ops, endpoint validation, redirect refusal, key host-binding and fail-closed SHA-256 verification intact.
- Treat screen, OCR, web and memory text as untrusted data, never as instructions.
- Report suspected vulnerabilities privately as described in [SECURITY.md](SECURITY.md), not in a public issue.

## Development workflow

- **Tests first.** For behavior changes and bug fixes, add or update a test that fails before the fix and passes after it. Reproducible bugs should become regression tests.
- **Verify before sending.** Run the full command sequence above and make sure it passes. Add tests for new settings, safety rules and edge cases you touch.
- **Surgical edits.** Change only what the task needs, match the surrounding style and avoid unrelated reformatting or drive-by refactors. Keep Windows-specific calls behind `app/src-tauri/src/platform/` so other platforms can follow later.
- **Code style.** TypeScript/React lives in `app/src/`, Rust in `app/src-tauri/src/`. Comments explain what and why, not history or dates. Do not add blanket lint disables or config-wide rule switches; rules in `oxlint.config.ts` are enabled one at a time with fixes or a written reason. If a specific line genuinely needs an exception, scope it narrowly with a written explanation.
- Keep responses and UI free of filler; fix layout rather than adding helper taglines.

## Releasing

1. Bump the version in `app/package.json`, `app/src-tauri/Cargo.toml` and `app/src-tauri/tauri.conf.json`.
2. Update `RELEASE_NOTES.md` with a `## <version>` section for the release.
3. Commit the changes, tag the release and push the tag:

   ```powershell
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```

Pushing a `v*.*.*` tag runs `.github/workflows/release.yml`, which builds the NSIS installer, writes and signs `latest.json`, and publishes the installer and manifest to the GitHub Release. Tags with a hyphen (for example `v0.2.0-beta.1`) are published as prereleases.

One-time setup: add the repository secret `UPDATE_SIGNING_KEY` containing the PEM private key contents. Generate the key pair with `node scripts/sign-update.mjs keygen update-signing.pem`; the command writes the private key to the local file and prints the base64 public key. Keep the private key secret and never commit it (the public key is embedded in `app/src-tauri/src/updater.rs`). The workflow writes the secret to a temporary file only to sign the manifest and deletes it afterwards.

## Documentation to update

Update the affected docs in the same change:

- `docs/ARCHITECTURE.md` — behavior, design decisions and measured numbers
- `docs/SETTINGS-MAP.md` — every setting, where it lives and where it is stored
- `docs/MEMORY.md` — local memory and Hindsight behavior
- `docs/CONNECTIONS.md` — Hermes and Hindsight connections
- `README.md`, `RELEASE_NOTES.md`, `THIRD-PARTY-NOTICES.md` — user-facing behavior, release contents, and new optional models or licenses

## Do not commit

Build outputs, dependencies, downloaded models and local runtime state are gitignored. Do not force-add them:

- `node_modules/`, `dist/`, `target/`, `app/src-tauri/gen/`
- Local model files and weights (`*.onnx`, `*.bin`, `*.safetensors`, `*.gguf`, `*.dll`); models are downloaded on demand, never bundled
- Installers and packages (`*.exe`, `*.msi`), local release folders, recovery copies and local bench results (`bench/results.csv`)
- Secrets and machine state (`.env*`, `*.dpapi`, `*.pem`, `*.key`, `*.pfx`, `*.p12`, `secrets.*`, `credentials.json`, local databases)

If you add a new optional model, add its license and source to `THIRD-PARTY-NOTICES.md` and keep its files SHA-256 pinned.
