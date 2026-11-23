#!/usr/bin/env bash
# Focused regression check for the Order 3 post-deployment identity checks.
# Guards against setting CHIEF_BOT_ID on the host `docker exec` process instead
# of forwarding it into the container with `docker exec -e`.
set -Eeuo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
DEPLOY="$SCRIPT_DIR/ubuntu-order3-deploy.sh"
[[ -f "$DEPLOY" ]] || { echo "missing $DEPLOY" >&2; exit 1; }

fail() { echo "REGRESSION CHECK FAILED: $*" >&2; exit 1; }

# Both post-deploy identity checks must use Docker's -e forwarding.
forwarded="$(grep -Fc 'docker exec -e CHIEF_BOT_ID="$CHIEF_BOT_ID"' "$DEPLOY" || true)"
[[ "$forwarded" == "2" ]] || fail "expected 2 container-forwarded Chief checks, found $forwarded"

# The old host-only env prefix must never come back.
if grep -Eq '^[[:space:]]*CHIEF_BOT_ID="\$CHIEF_BOT_ID"[[:space:]]+docker exec' "$DEPLOY"; then
  fail "host-only CHIEF_BOT_ID env prefix found"
fi

# Both checks must independently reject empty/mismatched identities and verify flags.
actual_reads="$(grep -Fc 'const actual = process.env.CHARLIE_OWNER_CHIEF_BOT_ID || "";' "$DEPLOY" || true)"
[[ "$actual_reads" == "2" ]] || fail "expected 2 in-container identity reads, found $actual_reads"
guards="$(grep -Fc 'if (!/^[A-Za-z0-9_-]+$/.test(expected) || !actual || actual !== expected)' "$DEPLOY" || true)"
[[ "$guards" == "2" ]] || fail "expected 2 empty/mismatch identity guards, found $guards"
grep -Fq 'process.env.CHARLIE_GOALS_DRAFT_ENABLED !== "true"' "$DEPLOY" || fail "API draft flag not checked"
[[ "$(grep -Fc 'process.env.CHARLIE_GOALS_DISPATCH_ENABLED !== "true"' "$DEPLOY" || true)" == "2" ]] \
  || fail "dispatch flag not checked in both services"

bash -n "$DEPLOY" || fail "deployment script syntax"
echo "ORDER3_DEPLOY_IDENTITY_CHECK=PASS"
