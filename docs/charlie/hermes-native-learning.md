# Charlie — native Hermes-derived learning and skill evolution

Status: **isolated candidate, not deployed**. Validate and test before rollout.

## Scope and upstream

- Original project: [NousResearch/hermes-agent](https://github.com/NousResearch/hermes-agent)
- Source revision inspected: `a3479306bb7ba183841d95e06b7e79288d5f3a54`
- Copyright (c) 2025 Nous Research; MIT notice in `third_party/hermes-agent-LICENSE`.
- This is a **TypeScript adaptation** of selected learning subsystems, not a verbatim Python runtime and not all of Hermes Agent.

Charlie keeps its existing executive/agent coordination, Docker deployment, Pi model runtime, Android/web UI, Mem0 integration, tool infrastructure, authorization, database, and host administration. No Hermes daemon, gateway, container or connector is added.

## Native mapping

| Hermes source | Charlie-native implementation |
|---|---|
| `agent/background_review.py` review behavior and lesson-layer policy | `hermes-native-learning.ts`, `post-task-learning.ts` |
| `tools/skill_manager_tool.py` procedural skill management and read-before-write | Existing `skill-tools.ts` plus unattended guard in `run-tools-tasks.ts` |
| `tools/skill_provenance.py` background write-origin | Existing `metadata/learning.json` provenance; curator restricts edits to it |
| `agent/curator.py` idle-triggered curation and recoverability principles | `hermes-native-curator.ts`, worker reconciler; no automated deletes/archives |
| `agent/learning_graph.py` relationship/overlap signals | Bounded, non-destructive overlap candidate detection in `hermes-native-learning.ts` |
| `agent/memory_manager.py` | **Not replaced**: existing Charlie/Mem0 memory remains authoritative |

## Behavioral flow

1. Charlie completes a normal task. Tool-using runs, substantive user turns and explicit corrections can generate a durable post-task review. No recursive review.
2. Review sees bounded goal/result evidence, prior skill usage, and a ranked existing-skill catalog, all marked as untrusted evidence.
3. Hermes-derived policy prioritizes **update an existing applicable skill, then create a class-level skill only when needed**. Read current content before updating; preserve verified commands and how-to checks. Never present failed attempts as successful knowledge.
4. Background review is limited to local skill and memory tools. No external tool or computer privilege. Outcome is recorded only as a small decision code with tool-step count, not model reasoning.
5. Weekly, only after at least two hours of owner inactivity, a durable curator run may inspect agent-generated candidates. It can read or update only those provenance-tagged skills, after a fresh read in the same run. No delete/archive, user-authored edits or unrelated actions.
6. All existing storage, versions/rollback content, approval and tenant boundaries remain in Charlie.

## Deliberate differences and limitations

- Hermes' original Python conversation fork, provider wiring, file-backed skill management, CLI and memory providers are **not copied verbatim**: they are incompatible with Charlie's running TypeScript architecture and would duplicate existing components.
- Curation performs *conservative in-place maintenance*; Hermes' full archiving, skill-ledger metrics, plugin lifecycle and a persistently materialized learning graph are not included in this integration.
- No automated edits to executable Charlie source code; "self-evolution" means reusable procedures/skills are improved from verified results.
- A completed review does **not** prove skill creation or reuse. Acceptance requires a real task, observed skill mutation (if appropriate), a later automatic skill consultation, and verified task outcome.
- Long result evidence still uses the established 4,800-character bounded head/tail policy; it does not replace a complete structured tool trace.
- The idle curator operates inside the existing worker, not a separate service. It scans a bounded window of existing skill records and queues a maximum of three scoped review runs per reconciliation pass.

## Acceptance before deployment

- Validate Biome, targeted Vitest tests, TypeScript for adapters, contracts, API and worker; inspect the exact diff against the stable production source revision.
- Build isolated candidate image with embedded commit SHA; verify that both API and worker bundles contain the Hermes-native learning code.
- Roll out API and worker only with backups and automatic rollback on failed readiness. Leave Web, Mem0, Nextcloud, AdGuard, Tailscale and other services untouched.
- Conduct ordinary-user tasks (no requests to create skills), then inspect the private learning decision, actual skill events and persisted `metadata/learning.json` provenance.
- On a later related task, verify the skill was loaded and the resulting outcome independently checked.
