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

# Compose JSON validation: the verified id must be forwarded to the Node
# consumer of the pipeline, not to the `compose` producer.
if grep -Eq '^[[:space:]]*CHIEF_BOT_ID="\$CHIEF_BOT_ID"[[:space:]]+compose .*\|[[:space:]]*node' "$DEPLOY"; then
  fail "Chief id is set on compose instead of the Node validation process"
fi
grep -Fq 'config --format json | CHIEF_BOT_ID="$CHIEF_BOT_ID" node -e' "$DEPLOY" \
  || fail "Chief id not forwarded to Compose validation Node process"
grep -Fq 'CHIEF_BOT_ID was not forwarded to the validation process' "$DEPLOY" \
  || fail "missing guard for unset Chief id in Compose validation"

# Behavioural check of the actual pipeline snippet, including the case where
# CHIEF_BOT_ID is initially absent from the Node environment (the production bug).
tmp_js="$(mktemp "${TMPDIR:-/tmp}/order3-compose-check.XXXXXX.js")"
trap 'rm -f "$tmp_js"' EXIT
awk -v quote="'" '
  /config --format json \| CHIEF_BOT_ID=/ { grab = 1; next }
  grab && $0 == quote { exit }
  grab { print }
' "$DEPLOY" > "$tmp_js"
[[ -s "$tmp_js" ]] || fail "could not extract Compose validation snippet"

CHIEF="chief-synthetic-id-000000000001"
compose_json() {
  printf '{"services":{"api":{"environment":{"CHARLIE_GOALS_DRAFT_ENABLED":"%s","CHARLIE_GOALS_DISPATCH_ENABLED":"%s","CHARLIE_OWNER_CHIEF_BOT_ID":"%s"}},"worker":{"environment":{"CHARLIE_GOALS_DISPATCH_ENABLED":"%s","CHARLIE_OWNER_CHIEF_BOT_ID":"%s"}}}}' \
    "$2" "$3" "$1" "$3" "$1"
}

set +e
env -u CHIEF_BOT_ID bash -c 'printf "%s" "$1" | node "$2"' _ \
  "$(compose_json "$CHIEF" true true)" "$tmp_js" >/dev/null 2>&1
unset_status=$?
set -e
[[ "$unset_status" -ne 0 ]] || fail "Compose validation passed with CHIEF_BOT_ID unset"

printf '%s' "$(compose_json "$CHIEF" true true)" | CHIEF_BOT_ID="$CHIEF" node "$tmp_js" \
  | grep -Fq 'COMPOSE_GOAL_AND_CHIEF_CONFIG=VERIFIED' || fail "correct Compose config rejected"

if printf '%s' "$(compose_json wrong-synthetic-id true true)" | CHIEF_BOT_ID="$CHIEF" node "$tmp_js" >/dev/null 2>&1; then
  fail "mismatched Chief identity accepted by Compose validation"
fi
if printf '%s' "$(compose_json "$CHIEF" false true)" | CHIEF_BOT_ID="$CHIEF" node "$tmp_js" >/dev/null 2>&1; then
  fail "disabled API draft flag accepted by Compose validation"
fi
if printf '%s' "$(compose_json "$CHIEF" true false)" | CHIEF_BOT_ID="$CHIEF" node "$tmp_js" >/dev/null 2>&1; then
  fail "disabled dispatch flag accepted by Compose validation"
fi

bash -n "$DEPLOY" || fail "deployment script syntax"
echo "ORDER3_DEPLOY_IDENTITY_CHECK=PASS"
