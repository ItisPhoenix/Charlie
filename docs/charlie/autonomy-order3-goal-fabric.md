# Charlie Autonomy — Order 3: Goal Fabric bound to the configured Chief identity

**Date:** 2026-11-23 IST
**Status:** Implementation complete; live owner acceptance still required
**Base:** latest `origin/main` `0f1a07668f60ac398e7402848a20b9405dfa6646`
**Branch:** `charlie/order3-chief-goal-fabric-20261123`
**Previously deployed source:** `ad3265fc6ce8d48081de7203a660f3d85b9378b3`

## Objective

Connect the real executive bot (Chief, production bot id `cmw3ywv1tzoy9jfd9ymff4uri`, supplied only through deployment configuration) to the existing durable Goal Fabric, with one shared authorization resolver and no fabricated goal-tracking claims. This order builds on the existing Goal Fabric; it does not replace it.

## Root cause fixed

The divergent Order 3 candidate (`charlie/autonomy-order3-goal-fabric-20261123`, commit `ad3265fc`) authorized Goal Fabric by mutable bot names:

- `run-tool-selection.ts` offered goal tools when `botName === "charlie"`.
- `run-tools-goals.ts` compared the configured `CHARLIE_OWNER_CHIEF_BOT_ID` but fell back to the name `"charlie"` whenever the variable was unset.

Because `CHARLIE_OWNER_CHIEF_BOT_ID` is unset in both production containers, both paths actually fell back to the name. Combined with the production bot being named `Chief` (not `Charlie`), authorization was inconsistent: tool selection and handler authorization did not agree, and any bot that could be named `Charlie` could appear executive.

Fix: a single shared resolver in `packages/adapters/src/charlie-executive-identity.ts` requires all of: configured `CHARLIE_OWNER_CHIEF_BOT_ID` equals `bot.id`; the authenticated `run.userId` equals `bot.userId`; the run is genuinely owner-started; and there is no group or messaging-channel context. It fails closed when any identity field is absent or blank, never uses bot names, and contains no hardcoded production id. The trigger-derived `ownerStartedRun` boolean is a hint only and is never treated as proof of ownership. Both tool selection and every goal handler call the same `isGoalFabricExecutiveRun` predicate, so bypassing model tool selection cannot bypass handler authorization.

Independent review correction: the deploy script's Chief validation now feeds SQL over stdin with `docker exec -i` and a quoted heredoc, because psql does not interpolate `-v` variables inside a `-c` string. The query counts distinct bot ids and requires an active bot named `Chief`, its direct thread with `thread.userId = bot.userId`, and no group or external-conversation thread.

## What already existed at the production base

- PostgreSQL-backed `charlie_goals`, `charlie_goal_nodes`, `charlie_goal_edges` and append-only `charlie_goal_events`.
- Owner + Space scoped access, RLS, deterministic plan validation and digests.
- Leader-elected Worker reconciliation, bounded concurrency, idempotent per-node Run nonces, duplicate-dispatch handling and durable Run recovery.
- Owner pause, resume, cancellation and evidence-review transitions.
- API endpoints already existed behind independent deployment gates.

## Order 3 changes

1. Strict model-facing `GoalCreateToolInputSchema`: the model supplies only objective, concurrency, task keys/prompts/dependencies, optional teammate ids and observable verification criteria. Owner/Space identity, request key, origin Run, activation permission and verification mode are server-derived.
2. Registers all seven tools — `goal_create`, `goal_activate`, `goal_list`, `goal_get`, `goal_pause`, `goal_resume`, `goal_cancel` — in contracts, builtin schemas, the executor's exposed tools and the handler map.
3. Registers the shared executive identity resolver and uses it in both tool selection and every handler. Only a direct, genuinely owner-started chat of the configured Chief id, run by that bot's actual owner, is allowed; other Space members, groups, messaging channels, routines and other bots are excluded.
4. Derives owner/Space from the authenticated Run context and the idempotency key from the Run id, preserving existing scoping and retry idempotency.
5. Creates and activates in one server-side operation; a failed activation leaves an inert persisted draft that can be explicitly retried with `goal_activate`. No dispatch is claimed before activation.
6. Defaults nodes to owner verification; Chief cannot self-attest.
7. Hides create/activate/resume while dispatch is disabled; keeps list/get/pause/cancel for honest inspection and stopping.
8. Strengthens executive instructions so Chief never invents a goal id, reports tracking only after a genuine successful tool result, reports `active` only when the returned status is `active`, reports failures honestly, never claims durable tracking when tools are unavailable, never represents conversational delegation as Goal Fabric execution, and keeps completed work distinct from independently verified work.
9. Adds focused tool-selection, handler-authorization, goal-behavior and contract tests using synthetic ids.

## Deployment preparation

`deployment/ubuntu-order3-deploy.sh` is adapted to the latest-main branch. Run it on the Ubuntu server (deployment is NOT executed by this commit):

```bash
cd <repo checkout on Ubuntu>
git checkout charlie/order3-chief-goal-fabric-20261123
bash deployment/ubuntu-order3-deploy.sh --chief-bot-id cmw3ywv1tzoy9jfd9ymff4uri
```

It validates that the supplied id belongs to exactly one active bot named `Chief` with a direct chat in PostgreSQL, configures `CHARLIE_OWNER_CHIEF_BOT_ID` in both API and Worker (`.env` plus explicit Compose overrides), preserves the Goal Fabric flags, renders and verifies the final Compose configuration, backs up the database and existing deployment configuration, builds the image locally, deploys only API and Worker, verifies image ids/source SHA/flags/readiness, and automatically rolls back on any failed check. Unrelated services are never restarted.

Manual rollback: `bash deployment/ubuntu-order3-deploy.sh --rollback <backup-directory>`.

### Migration safety

Order 3 itself introduces no Prisma schema change and no migration. However, latest `main` contains the separate Phase 54 global-revocation migration (`20261213120000_phase54_global_revocation`), which the previously deployed candidate source does not contain. The deploy script compares source migrations against migrations actually applied in production and refuses to roll out with `DATABASE_MIGRATION_REQUIRED=true` if any are pending. That base migration must be applied in a separate, owner-approved step before this rollout; it is deliberately outside Order 3 scope.

## Infrastructure boundaries

No GitHub Actions, hosted runners, GitHub artifacts/Packages/GHCR, release assets or hosted build storage. Local Ubuntu build only. No Honcho integration or migration; Mem0 remains the memory backend. PostgreSQL, Mem0, Guardian, Web and unrelated services are not restarted. No production changes are made by this commit.

## Production acceptance still required

After the rollout script passes, the owner must send Chief a real read-only multi-step objective. Acceptance requires evidence that Chief receives the Goal Fabric tools, creates exactly one durable goal whose id exists in PostgreSQL, the elected Worker dispatches real specialist Runs, execution results and evidence persist, completed work is not falsely marked verified, recovery does not duplicate execution, and pause/cancellation remain truthful.
