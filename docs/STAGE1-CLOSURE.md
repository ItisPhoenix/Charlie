# Stage 1 closure

Stage 1 is CLOSED. All three workstreams were implemented, verified and promoted to `main`.

## Security

All 39 original Dependabot alerts were resolved by upgrading 13 direct and transitive
dependencies, including every `tar` advisory. No alert was dismissed and no advisory was
suppressed. GitHub reports zero open alerts; all 39 original alert IDs are `fixed`.

Evidence: `pnpm audit` reports zero vulnerabilities, the lockfile was checked against every
advisory range, repository checks and type checks pass, and all builds succeed. The full
Vitest run is environment-dependent and hangs in a Playwright processes test on this host;
the same 18 files that failed in the patched tree were run against clean HEAD and produced
identical failure sets, so the dependency changes introduced no regressions.

## Recovery

Production updates now take a verified backup first, record the previously running image IDs
and configuration, and roll back the application images automatically if health checks fail.
A recovery CLI verifies checksums and dump readability and restores a backup into a scratch
PostgreSQL container before comparing table and row counts with the source. An explicit,
owner-confirmed command is required for any production database restore; no automatic
database rollback overwrites newer user data.

A real backup was verified and restored into an isolated database with matching table and row
counts. A simulated failed deployment restored the previous application images.

Backups are locally stored with owner-only permissions and retention. Encryption is optional
and depends on the operator configuring age recipients; this host has none configured.

## Ubuntu-native upstream updates

A local pipeline detects stable upstream releases, prepares a candidate without deploying,
restores Charlie-owned paths, records conflicts, runs audits/checks/builds/tests, and requires
an explicit, candidate-bound, expiring owner approval before apply. Apply refuses a dirty or
mismatched checkout and rolls back the previous revision when deployment fails. Systemd unit
files and an explicit root-only installer are included; neither enables an automatic deploy.
The complete pipeline was exercised against a simulated upstream release in an isolated
environment, including approval denial and rollback.

The units were validated with `systemd-analyze verify` but were not installed system-wide on
this host because the operator account has no passwordless sudo. Installing them and enabling
the detection timer remains an operator action.

## Production

The exact verified `main` commit was built and deployed. All application containers are
healthy, the API reports its revision as that commit, the worker is connected, PostgreSQL is
reachable, and the web service answers through both the LAN address and the Tailscale name.
The deploy status file records the healthy revision.

## Handoff

Stage 2, Charlie Hybrid Memory, has not been started. All Stage 1 artifacts and status files
remain on the host for the operator.
