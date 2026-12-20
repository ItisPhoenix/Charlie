# Charlie 0.1.0 vs. adjacent open-source projects

Charlie is a Windows desktop cursor companion, not a coding agent, a provider router, or a messaging gateway. This page compares it only where there is real overlap and names the gaps.

## Evidence split

- **Repo-grounded Charlie facts** come from `README.md`, `RELEASE_NOTES.md`, `docs/ARCHITECTURE.md`, `docs/SETTINGS-MAP.md`, and the current source tree for Charlie 0.1.0 / this working tree.
- **External peer notes** are a December 2026 reading of public project docs and general knowledge. They are not pinned or tested by this repository, and projects move quickly: re-verify at each peer repo and its docs before relying on them. No star counts, user counts, pricing, or peer benchmark numbers are used here.
- **OpenAI Skydive is closed source.** It is included because it is Charlie's named real-time reference, not as an open-source peer.
- **"Open Skydive" is not one project.** Several unrelated repositories use that name or close variants. The Open Skydive row below uses Valen-Team/open-skydive as one verifiable Apache-2.0 example; confirm which project you mean.

## Charlie 0.1.0 at a glance (repo-grounded)

| Area | Charlie 0.1.0 |
|---|---|
| License, stack, platform | MIT. Native Tauri 2 desktop app (Rust backend, React/TS, WebView2) for Windows 10/11 x64. |
| Core interaction | Cursor companion ("comet") with hold `Ctrl+Alt` talk, circle-to-ask, cursor chat, `Ctrl+Win` dictation and `Ctrl+Alt+Z` Rewind. |
| Modes | **Realtime:** one warm Gemini Live session, hands-free server VAD, changed screen frames, input transcription, Pause/Resume and Stop controls. **Classic:** local STT → brain → local TTS, with a 26-provider OpenAI-compatible catalog, ChatGPT through the installed Codex CLI, or Claude through Claude Code. |
| Screen understanding | Numbered **Windows UI Automation controls + WinRT OCR lines**, window-tagged and relevance-ranked, with a reserved OCR budget; marks and actions resolve against the same item IDs. |
| Acting and safety | Two control modes: **Hands on** (`drive`, default; real mouse/keyboard with take-back) and **Background** (UI Automation-only actions with Charlie's overlay cursor; real pointer untouched). A saved legacy Guide or dry-run value loads as Hands on. No confirmations, a fixed block list (close/quit keys, system keys, sign-out/shut-down, destructive shell); hard stops for password fields, CAPTCHA, card typing, and UAC/elevated windows; mouse-move or Esc take-back; Resume continues remaining steps; actions verified after running. |
| Fast local lane | Lexical gate (0.85 confidence and unambiguous margin), optional SHA-256-pinned Laya reranker and OmniParser-style icon detector. Handles explicit single-step `click` / `tap` / `press` / `open` only, Drive mode only; risky or ambiguous targets escalate. Wired into Classic typed/spoken input before screen capture/Brain and into the Realtime mid-utterance early lane. |
| Output | Validated 2D marks (including element-anchored marks that follow scroll/window movement) and Three.js 3D figures; sandboxed lesson scripts; arbitrary model-written code never runs. |
| Local data and privacy | Local SQLite memory (keyword + deterministic embeddings), Rewind (last 50 answers; 2D marks, not 3D scenes), zero telemetry, DPAPI-protected secrets; optional Hindsight and Hermes connections. |
| Optional local models | One-click downloads for STT (Fluid Speech Pro, Parakeet TDT v2), TTS (Supertonic 3/2, Kokoro 82M, Piper Amy) and screen helpers. Every file is SHA-256 pinned and fails closed; license shown before download; nothing heavy bundled. |
| Maturity and process | Version 0.1.0. **Current working tree (not a 0.1.0 release guarantee): 806 Rust tests (20 ignored live/heavy probes) and 233 frontend tests.** A Windows CI workflow is included in the repository; no public CI run history yet; software is unsigned; no signed update manifest is published or verified end-to-end yet. |

## 1. Voice and desktop-control peers (external, re-verify)

| Project | Form and focus | Overlap | Trade-offs vs. Charlie |
|---|---|---|---|
| **OpenAI Skydive** (closed-source reference) | ChatGPT desktop app on macOS 26+; streams live screen video and microphone audio; starts clicking, typing and scrolling while you speak; shows text, drawings and annotations; lets you steer and take over. | Hands-free, screen-aware acting with live speech, on-screen ink, and interruption. Charlie's docs call Realtime "Skydive-style". | macOS and OpenAI models only; closed source; different platform and local-integration stack (no Windows UIA/OCR, local speech pickers, bring-your-own-provider catalog or 3D figures). Charlie's Realtime is still Gemini Live server-VAD turn-based, not Skydive's raw-audio full-duplex stream. |
| **Freefall** (MIT) | Python "brain" + native macOS app, with Windows/Linux preview releases; voice/screen agent with direct provider adapters, planner commands executed as they stream, a fast decision backend, instant no-model command grammar, four modes, 30-second confirm pill, MCP server, CI and public benchmarks; opt-in full-duplex Live preview. | A close open-source voice/screen peer: shared Background and Drive mode vocabulary, take-back/Esc stop, and bring-your-own-model choice; Freefall adds Guide and Dry-run modes and a 30-second confirm pill. | macOS-first; own planner/decision-model architecture; Background is the app default and handles more than clicks via macOS Accessibility; broader native protocol adapters; full-duplex Live preview and MCP tooling. Charlie is Windows-native with UIA + WinRT OCR item IDs, 2D/3D overlay, local SQLite memory/Rewind, local TTS engines, DPAPI storage and a 26-provider UI. |
| **Open Skydive** (name collision; example: Valen-Team/open-skydive, Apache-2.0) | Electron app for macOS/Windows/Linux; local streaming ASR (English/Mandarin) + local OCR; vision-model loop (DeepSeek, OpenAI or custom endpoint); per-click approval; Guide-only toggle; practice canvas; MCP integrations. Its README says desktop control is experimental on macOS/Windows, Linux control needs X11, and the Windows installer is unsigned. | Voice/text desktop steering with pointing/annotation and per-step human approval. | Cross-platform Electron and click-approval-first; Dual mode shares workspace screenshots and transcripts with Valen, so local ASR does not make it local-only. Charlie is Windows-native UIA/OCR with anchor-following marks, 3D figures, local TTS, SQLite memory, Rewind and hard-stop gates. Other repos with the same name may differ substantially. |

## 2. Terminal, coding, and IDE agents (external, re-verify)

| Project | Form and focus | Overlap | Trade-offs vs. Charlie |
|---|---|---|---|
| **Open Interpreter** (Apache-2.0) | Current line is a terminal coding agent (Rust fork of Codex) focused on low-cost models: sandboxed commands, `/harness` emulation, ACP, MCP, skills/hooks/permissions, and a QA computer-use skill via browser/native automation. Interpreter Workstation is its broader client; the original Python project persists as a community fork. | Model-driven tool use, code execution, and "computer use" through automation. | Developer/terminal workflow, not a desktop cursor companion; voice-first overlay, UIA/OCR numbered grounding, 2D/3D drawing and consumer confirm/hard-stop gates are outside its focus. |
| **OpenHands** (MIT core) | Self-hosted developer control center and coding-agent platform; runs OpenHands or third-party coding agents and automations for software work, typically in managed/sandboxed workspaces. | Agent orchestration, tools, sandboxing and delegation. | Software-engineering surface, not general desktop or voice control; OS-wide cursor overlay, UIA/OCR grounding and Charlie's safety/3D layer are outside its focus. |
| **Aider** (Apache-2.0) | Terminal AI pair programmer for git repositories: edits files, builds a repo map, commits changes, works with many models. | Model-backed assistant embedded in a local workflow. | Coding-only terminal; desktop perception, voice, overlay, 3D figures and OS automation are outside its focus. |
| **Continue** (Apache-2.0) | CLI, VS Code extension and JetBrains plugin coding agent. Its README says the repository is read-only and no longer actively maintained after the final 2.0.0 release. | Bring-your-own-model coding assistance. | IDE/CLI coding, not desktop control; not an actively maintained peer now. |
| **Cline** (Apache-2.0) | Coding agent as IDE extension, CLI and SDK: edits files, runs commands, uses a browser and asks for approval. | Tool-using agent with human-in-the-loop approval checkpoints. | Workspace/coding focus, not an OS-wide cursor companion; Charlie's native UIA/OCR overlay, local speech/memory and 3D figures are not part of it. |

## 3. Provider and model catalog maturity (external, re-verify)

Charlie's Classic provider layer is a curated picker, not a provider platform. The table puts that beside CLI agents and gateways that invest heavily in auth and model metadata.

| Tool | Catalog and auth | Metadata, adapters and routing |
|---|---|---|
| **Charlie 0.1.0** (repo-grounded) | 26 curated OpenAI-compatible endpoints (20 cloud, 6 loopback-local) with static endpoint metadata, including OpenCode Go with its required `x-opencode-session` header; model picker refreshes from each endpoint's `/models`; ChatGPT via installed Codex CLI and Claude via Claude Code; separate DPAPI model-key slots for Classic and Realtime; CLI credentials stay in the CLIs. | One OpenAI-compatible chat protocol for Classic endpoint providers (Codex/Claude CLIs run as subprocesses); Gemini Live for Realtime. **No in-app OAuth device/PKCE flows, no models.dev-style cost/context/capability database, no per-provider key vault, rotation or failover, and no native Anthropic/Bedrock/Vertex/Azure protocol adapters.** |
| **opencode** (MIT) | `models.dev` provider/model catalog; `/connect` account setup; OAuth/device flows include ChatGPT, GitHub Copilot device flow, Google AI Ultra, Claude Agent via Claude Code, Azure Entra/CLI, and AWS/GCP credentials. | Per-model cost, context/output limits, capabilities and reasoning variants; native provider packages (OpenAI, Anthropic, Google, Vertex, Azure, Bedrock, OpenRouter, xAI and more); custom providers with typed compatibility, model discovery and gateway inventories. |
| **omp** (oh-my-pi, MIT) | Bundled model catalog with 60+ providers (per its README); OAuth, subscription-plan and local auth modes; custom providers and models in `models.yml`. | Role-based routing (default, smol, slow, plan, vision, task, advisor and others), fallback chains, path-scoped model sets, round-robin credentials; protocol adapters include Anthropic Messages, Bedrock Converse, Google Generative AI/Vertex, OpenAI Responses/Completions, Azure Responses and judge APIs. |
| **pi** (MIT) | Subscription OAuth via `/login` (ChatGPT/Codex, Claude Pro/Max, GitHub Copilot) plus API keys in `auth.json`/environment; model list ships with each release. | Built-in providers across Anthropic, OpenAI, Gemini, Azure OpenAI, Amazon Bedrock, Google Vertex, Cloudflare gateways/Workers AI, xAI, DeepSeek, Mistral, Groq, Cerebras, OpenRouter and others; OAuth auto-refresh; custom providers via `models.json`/extensions; shell-command and environment credential sources. |
| **OpenClaw** (MIT) | Self-hosted gateway with bundled provider plugins and a large provider directory; OAuth/CLI runtimes; provider keys managed through onboarding/Control UI. | Multiple API keys with priority and rotation, failover chains, custom providers and local runtimes (Ollama, LM Studio, vLLM, llama.cpp and others), provider plugins, and per-agent provider/model routing. |
| **Hermes Agent** (MIT) | Broad first-class provider list plus custom OpenAI-compatible endpoints; OAuth/device/PKCE flows (Nous Portal, ChatGPT/Codex device or browser PKCE, Anthropic OAuth, OpenRouter PKCE, MiniMax/xAI OAuth, Google AI Ultra) and API-key providers. | Credential pool (`auth.json`), live model catalogs, main/auxiliary/subagent routing and fallback configuration; native paths include Anthropic Messages-native/compatible endpoints, Bedrock Converse via boto3, Vertex OAuth2 and OpenAI Responses. |

**What Charlie's catalog fits:** low-friction desktop setup — pick a provider or custom endpoint, fetch `/models`, seal the key with DPAPI, use keyless local servers, and optionally reuse an existing Codex or Claude Code login without Charlie ever holding those CLI credentials.

**Catalog limits:** opencode, omp, pi, OpenClaw and Hermes are full provider runtimes: OAuth/device/PKCE flows, multiple accounts or keys with rotation/failover, model roles and fallback chains, native protocol adapters, and/or live model metadata for cost, context and capabilities. Charlie's static metadata and two DPAPI model-key slots are enough for a focused Windows companion, but they are not a catalog/platform competitor.

## Charlie strengths (repo-grounded)

- **Windows-native grounding:** UI Automation + WinRT OCR numbered items give marks and actions one shared item-ID space; anchored marks re-resolve as controls scroll or move; actions are verified after running, and the fast lane re-resolves its target first.
- **Layered safety gates (no approval cards):** two control modes, a fixed block list instead of confirmations, hard stops for password/CAPTCHA/card/UAC, amber "Your turn" hand-back, take-back and Resume, one acting lock, and input is never swallowed.
- **Fast local lane:** lexical + optional Laya/icon matching executes explicit single-step commands in Drive mode in Classic (typed or spoken, before the Brain) and mid-utterance in Realtime; risky or ambiguous cases escalate to the confirm/hard-stop gate or the big model.
- **On-screen explanation:** typed, validated 2D marks and Three.js 3D figures paced with speech; saved lessons run through a sandboxed helper interpreter rather than arbitrary generated code.
- **Local privacy and speech:** optional local STT/TTS downloads with SHA-256 pinning and fail-closed loads, local SQLite memory, zero telemetry, DPAPI-protected secrets, and optional Hindsight/Hermes connections.
- **Classic provider choice:** 26 OpenAI-compatible endpoints (cloud and local) plus ChatGPT via Codex CLI and Claude via Claude Code, with Classic and Realtime settings stored separately.
- **Tests (current working tree):** 806 Rust tests (20 ignored live/heavy probes) and 233 frontend tests — a working-tree count, not a 0.1.0 release guarantee.

## Charlie gaps and limitations (0.1.0)

- **Platform:** Windows 10/11 x64 only. macOS and Linux are not implemented yet; OS calls sit behind `platform/` for later ports. Wake word and additional UI languages are deferred.
- **Realtime is not raw full duplex:** Gemini Live is server-VAD turn-based. On speakers an echo gate holds the microphone while Charlie speaks, with WebRTC AEC3 on the continuous microphone; earphones allow voice barge-in. It is not OpenAI Skydive's raw-audio full-duplex stream, and Realtime does not use local STT/TTS.
- **Big-model dependency:** general planning and acting still wait for Gemini Live or the Classic Brain. The fast lane only handles explicit `click` / `tap` / `press` / `open` in Drive mode; everything else escalates.
- **Background mode is click-only:** it invokes controls through UI Automation with Charlie's overlay cursor, but has no typing, key presses, scrolling or dragging. Those require Drive mode.
- **Verification is incomplete in live conditions:** live room-microphone use, human listening review of local voices, two-monitor hardware/mixed DPI (unit-tested only), live Hindsight/Hermes servers, end-to-end update from a published signed manifest, and Background's overlay cursor against a live third-party window are not fully verified. Measurements so far are from one monitor.
- **Distribution and process:** 0.1.0 software is unsigned; a Windows CI workflow is included but has no public run history yet; no signed update manifest published yet, though Ed25519 verification and the signing script exist.
- **Rewind scope:** it keeps the last 50 answers and redraws validated 2D marks; it does not store or replay 3D scenes.
- **Local model dependency:** optional local ONNX models require a user-supplied `onnxruntime.dll`; nothing heavy is bundled, by design.
- **Catalog maturity:** static curated OpenAI-compatible metadata + DPAPI key slots + Codex/Claude CLI sign-ins; no OAuth device flows, no models.dev-style metadata/cost/context database, no per-provider key vault/rotation/failover, no native Anthropic/Bedrock/Vertex/Azure adapters.
- **Extensibility:** no MCP server or provider/plugin SDK; only optional Hindsight/Hermes clients, with reverse Hermes MCP deferred beyond 0.1.

## Where each fits

- **Charlie:** native Windows cursor companion with voice, UIA/OCR-grounded action, 2D/3D on-screen explanation, layered safety controls, local speech and local memory.
- **OpenAI Skydive:** closed-source macOS reference for continuous full-duplex voice/screen computer use; not an OSS alternative to install.
- **Freefall:** macOS-first open-source voice/screen operator with planner + decision-model architecture, full-duplex Live preview, MCP, CI and benchmarks; Windows/Linux are previews.
- **Open Skydive (Valen-Team example):** cross-platform Electron desktop agent with local ASR/OCR and click-approval review; verify which same-named repo you mean.
- **Open Interpreter, OpenHands, Aider, Continue, Cline:** terminal/IDE/coding agents that share tool use or model choice, not desktop cursor companionship.
- **opencode, omp, pi, OpenClaw, Hermes Agent:** CLI/agent/gateway harnesses with much broader provider/auth catalogs; pick them for provider breadth, coding, messaging channels or server-side agents.

## Peer sources to re-verify (December 2026)

OpenAI Skydive: <https://openai.com/index/meet-skydive> and <https://developers.openai.com/codex/features/skydive> · Freefall: <https://github.com/walidboulanouar/freefall> · Open Skydive (Valen Team): <https://github.com/Valen-Team/open-skydive> · Open Interpreter: <https://github.com/openinterpreter/openinterpreter> · OpenHands: <https://github.com/OpenHands/OpenHands> · Aider: <https://github.com/Aider-AI/aider> · Continue: <https://github.com/continuedev/continue> · Cline: <https://github.com/cline/cline> · opencode: <https://opencode.ai/docs/providers/> · omp: <https://github.com/can1357/oh-my-pi> · pi: <https://github.com/badlogic/pi-mono> · OpenClaw: <https://docs.openclaw.ai/> · Hermes Agent: <https://github.com/NousResearch/hermes-agent>
