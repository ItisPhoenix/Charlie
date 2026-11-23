#!/usr/bin/env bash
# Order 3 (latest-main based): validate and roll out the durable Goal Fabric bound
# to the configured Chief bot id on the existing Ubuntu stack.
#
#   bash deployment/ubuntu-order3-deploy.sh --chief-bot-id <id>
#   bash deployment/ubuntu-order3-deploy.sh --rollback <backup-directory>
#
# No GitHub Actions, hosted runners, GitHub artifacts/Packages/GHCR, hosted build
# storage, no database migration introduced by this order, and no restart of
# PostgreSQL, Mem0, Guardian, Web or any other unrelated service.
set -Eeuo pipefail
umask 077
unset CHARLIE_GOALS_DISPATCH_ENABLED CHARLIE_GOALS_DRAFT_ENABLED

EXPECTED_BRANCH="charlie/order3-chief-goal-fabric-20261123"
MAIN_BASE_SHA="0f1a07668f60ac398e7402848a20b9405dfa6646"
EXPECTED_DEPLOYED_SHA="ad3265fc6ce8d48081de7203a660f3d85b9378b3"
BACKUP_ROOT="${HOME}/charlie-order3-backups"
DEPLOY_MUTATED=0
BACKUP_DIR=""
PROJECT=""
COMPOSE_WORKDIR=""
ENV_FILE=""
CHIEF_BOT_ID=""
COMPOSE_ARGS=()

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(git -C "$SCRIPT_DIR" rev-parse --show-toplevel)"

compose() {
  docker compose --project-name "$PROJECT" --project-directory "$COMPOSE_WORKDIR" --env-file "$ENV_FILE" "${COMPOSE_ARGS[@]}" "$@"
}

load_backup() {
  BACKUP_DIR="$1"
  [[ -d "$BACKUP_DIR" ]] || { echo "Backup directory not found: $BACKUP_DIR" >&2; return 1; }
  PROJECT="$(cat "$BACKUP_DIR/project.txt")"
  COMPOSE_WORKDIR="$(cat "$BACKUP_DIR/compose-workdir.txt")"
  ENV_FILE="$(cat "$BACKUP_DIR/env-file-path.txt")"
  CHIEF_BOT_ID="$(cat "$BACKUP_DIR/chief-bot-id.txt")"
  [[ -n "$PROJECT" && -d "$COMPOSE_WORKDIR" ]] || {
    echo "Saved Compose project or environment path is unavailable." >&2
    return 1
  }
  COMPOSE_ARGS=()
  while IFS= read -r file || [[ -n "$file" ]]; do
    [[ -f "$file" ]] || { echo "Compose file is missing: $file" >&2; return 1; }
    COMPOSE_ARGS+=(-f "$file")
  done < "$BACKUP_DIR/compose-files.txt"
  (( ${#COMPOSE_ARGS[@]} > 0 )) || { echo "No saved Compose files." >&2; return 1; }
}

wait_for_services() {
  local api_id worker_id api_health worker_health attempt
  for attempt in $(seq 1 60); do
    api_id="$(compose ps -q api | head -n1)"
    worker_id="$(compose ps -q worker | head -n1)"
    if [[ -n "$api_id" && -n "$worker_id" ]]; then
      api_health="$(docker inspect -f '{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "$api_id" 2>/dev/null || true)"
      worker_health="$(docker inspect -f '{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "$worker_id" 2>/dev/null || true)"
      if [[ "$api_health" == "running healthy" && "$worker_health" == "running healthy" ]]; then
        printf 'API=%s\nWORKER=%s\n' "$api_health" "$worker_health"
        return 0
      fi
    fi
    sleep 5
  done
  echo "API/Worker did not both become healthy." >&2
  compose ps --all
  return 1
}

rollback_from_backup() {
  local api_id worker_id
  load_backup "$1"
  [[ -f "$BACKUP_DIR/env.backup" && -f "$BACKUP_DIR/rollback-images.yml" ]] || {
    echo "Rollback inputs are incomplete in $BACKUP_DIR" >&2
    return 1
  }
  echo "Restoring the exact previous .env and API/Worker images..."
  cp -a "$BACKUP_DIR/env.backup" "$ENV_FILE"
  compose -f "$BACKUP_DIR/rollback-images.yml" up -d --no-deps --no-build --force-recreate api worker
  wait_for_services
  api_id="$(compose ps -q api | head -n1)"
  worker_id="$(compose ps -q worker | head -n1)"
  [[ "$(docker inspect -f '{{.Image}}' "$api_id")" == "$(cat "$BACKUP_DIR/previous-api-image-id.txt")" ]]
  [[ "$(docker inspect -f '{{.Image}}' "$worker_id")" == "$(cat "$BACKUP_DIR/previous-worker-image-id.txt")" ]]
  echo "ROLLBACK_VERIFIED=true"
  echo "BACKUP_DIR=$BACKUP_DIR"
}

on_error() {
  local status="$1"
  trap - ERR
  if [[ "$DEPLOY_MUTATED" == "1" && -n "$BACKUP_DIR" ]]; then
    echo "Order 3 deployment failed; attempting automatic rollback." >&2
    rollback_from_backup "$BACKUP_DIR" || {
      echo "AUTOMATIC_ROLLBACK_FAILED. Preserve backup: $BACKUP_DIR" >&2
      echo "Manual command: bash deployment/ubuntu-order3-deploy.sh --rollback '$BACKUP_DIR'" >&2
    }
  fi
  exit "$status"
}

rollback_dir=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --chief-bot-id)
      CHIEF_BOT_ID="${2:?Usage: $0 --chief-bot-id <id>}"
      shift 2
      ;;
    --rollback)
      rollback_dir="${2:?Usage: $0 --rollback <backup-directory>}"
      shift 2
      ;;
    *)
      echo "Unknown argument: $1" >&2
      echo "Usage: $0 --chief-bot-id <id> | --rollback <backup-directory>" >&2
      exit 1
      ;;
  esac
done

if [[ -n "$rollback_dir" ]]; then
  rollback_from_backup "$rollback_dir"
  exit 0
fi

[[ -n "$CHIEF_BOT_ID" ]] || {
  echo "--chief-bot-id is required (the verified active bot named Chief)." >&2
  exit 1
}
[[ "$CHIEF_BOT_ID" =~ ^[A-Za-z0-9_-]+$ ]] || {
  echo "--chief-bot-id must be a bot id (letters, digits, underscore, hyphen only)." >&2
  exit 1
}

trap 'on_error "$?"' ERR

cd "$REPO_ROOT"
[[ "$(git branch --show-current)" == "$EXPECTED_BRANCH" ]] || {
  echo "Checkout $EXPECTED_BRANCH before deploying." >&2
  exit 1
}
[[ -z "$(git status --porcelain)" ]] || {
  echo "Working tree must be clean. No local changes will be overwritten." >&2
  exit 1
}
SOURCE_SHA="$(git rev-parse HEAD)"
git merge-base --is-ancestor "$MAIN_BASE_SHA" "$SOURCE_SHA" || {
  echo "Source does not descend from the latest inspected main ($MAIN_BASE_SHA)." >&2
  exit 1
}
command -v docker >/dev/null
command -v corepack >/dev/null
command -v git >/dev/null

git diff --check "$MAIN_BASE_SHA" HEAD
bash -n deployment/ubuntu-order3-deploy.sh

echo "========== ORDER 3 PREFLIGHT =========="
echo "SOURCE_SHA=$SOURCE_SHA"
echo "BRANCH=$EXPECTED_BRANCH"
echo "MAIN_BASE=$MAIN_BASE_SHA"
echo "EXPECTED_DEPLOYED_SHA=$EXPECTED_DEPLOYED_SHA"
echo "CHIEF_BOT_ID=$CHIEF_BOT_ID"
echo "GITHUB_ACTIONS=NOT_USED"
echo "GITHUB_STORAGE=NOT_USED"

API_ID="$(docker inspect -f '{{.Id}}' rakazo-api-1)"
WORKER_ID="$(docker inspect -f '{{.Id}}' rakazo-worker-1)"
for container in "$API_ID" "$WORKER_ID"; do
  state="$(docker inspect -f '{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "$container")"
  [[ "$state" == "running healthy" ]] || { echo "Production container is not healthy: $state" >&2; exit 1; }
  deployed_sha="$(docker exec "$container" printenv GIT_SHA)"
  [[ "$deployed_sha" == "$EXPECTED_DEPLOYED_SHA" ]] || {
    echo "Production source drift: expected $EXPECTED_DEPLOYED_SHA, found $deployed_sha" >&2
    exit 1
  }
done

PROJECT="$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project"}}' "$API_ID")"
COMPOSE_WORKDIR="$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project.working_dir"}}' "$API_ID")"
COMPOSE_RAW="$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project.config_files"}}' "$API_ID")"
[[ -n "$PROJECT" && -d "$COMPOSE_WORKDIR" && -n "$COMPOSE_RAW" ]] || {
  echo "Could not resolve the live Compose project from container labels." >&2
  exit 1
}
ENV_FILE="$COMPOSE_WORKDIR/.env"
[[ -f "$ENV_FILE" && -w "$ENV_FILE" && -w "$COMPOSE_WORKDIR" ]] || {
  echo "The live Compose .env must exist and be writable by the deploy user: $ENV_FILE" >&2
  exit 1
}
COMPOSE_ARGS=()
IFS=',' read -r -a COMPOSE_FILES <<< "$COMPOSE_RAW"
for file in "${COMPOSE_FILES[@]}"; do
  [[ -f "$file" ]] || { echo "Live Compose file is missing: $file" >&2; exit 1; }
  COMPOSE_ARGS+=(-f "$file")
done
(( ${#COMPOSE_ARGS[@]} > 0 )) || { echo "No live Compose files were resolved." >&2; exit 1; }

services="$(compose config --services)"
grep -qx api <<< "$services"
grep -qx worker <<< "$services"
DB_ID="$(docker inspect -f '{{.Id}}' rakazo-postgres-1)"
DB_SERVICE="$(docker inspect -f '{{index .Config.Labels "com.docker.compose.service"}}' "$DB_ID")"
DB_PROJECT="$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project"}}' "$DB_ID")"
[[ "$DB_PROJECT" == "$PROJECT" && -n "$DB_SERVICE" ]] || {
  echo "The PostgreSQL container is not part of the inspected live Compose project." >&2
  exit 1
}
grep -qx "$DB_SERVICE" <<< "$services"
DB_USER="$(docker exec "$DB_ID" printenv POSTGRES_USER)"
DB_NAME="$(docker exec "$DB_ID" printenv POSTGRES_DB)"
DB_VERSION="$(docker exec "$DB_ID" psql -XAt -U "$DB_USER" -d "$DB_NAME" -c 'SHOW server_version;')"
[[ "$DB_VERSION" == 16.15* ]] || {
  echo "Expected the inspected PostgreSQL 16.15 production database, found $DB_VERSION." >&2
  exit 1
}

echo "========== CHIEF IDENTITY VALIDATION =========="
# psql does not interpolate -v variables inside a -c command string, so feed the
# SQL over stdin. The quoted heredoc stops the shell from expanding anything;
# :'chief_id' is interpolated by psql as a safely quoted string literal.
CHIEF_MATCH_COUNT="$(docker exec -i "$DB_ID" psql -XAt -U "$DB_USER" -d "$DB_NAME" -v chief_id="$CHIEF_BOT_ID" <<'SQL'
SELECT count(DISTINCT b.id)
FROM public.bots b
JOIN public.threads t
  ON t."botId" = b.id
 AND t."userId" = b."userId"
 AND t."groupId" IS NULL
 AND t."externalConversationId" IS NULL
WHERE b.id = :'chief_id'
  AND b.name = 'Chief'
  AND b."archivedAt" IS NULL;
SQL
)"
[[ "$CHIEF_MATCH_COUNT" == "1" ]] || {
  echo "The supplied --chief-bot-id does not identify exactly one active bot named 'Chief' with a direct chat in PostgreSQL (matches: $CHIEF_MATCH_COUNT)." >&2
  echo "No deployment configuration was changed." >&2
  exit 1
}
echo "CHIEF_IDENTITY=VERIFIED"

echo "========== DATABASE MIGRATION SAFETY =========="
# Migration names are compared byte-for-byte: locale-aware sorting or comm can
# order identifiers differently and silently hide a pending migration.
SOURCE_MIGRATIONS="$(
  git ls-tree -r --name-only HEAD -- packages/db/prisma/migrations \
    | sed -n 's#^packages/db/prisma/migrations/\(.*\)/migration.sql$#\1#p' \
    | sed '/^$/d' | LC_ALL=C sort -u
)"
APPLIED_MIGRATIONS="$(
  docker exec "$DB_ID" psql -XAt -U "$DB_USER" -d "$DB_NAME" -c \
    "SELECT migration_name FROM public._prisma_migrations WHERE finished_at IS NOT NULL AND rolled_back_at IS NULL ORDER BY 1;" \
    | sed '/^$/d' | LC_ALL=C sort -u
)"
PENDING_SOURCE_MIGRATIONS="$(
  LC_ALL=C comm -13 \
    <(printf '%s\n' "$APPLIED_MIGRATIONS" | sed '/^$/d' | LC_ALL=C sort -u) \
    <(printf '%s\n' "$SOURCE_MIGRATIONS" | sed '/^$/d' | LC_ALL=C sort -u)
)"
if [[ -n "$PENDING_SOURCE_MIGRATIONS" ]]; then
  echo "DATABASE_MIGRATION_REQUIRED=true" >&2
  echo "The source contains migrations not applied to production:" >&2
  echo "$PENDING_SOURCE_MIGRATIONS" >&2
  echo "Order 3 introduces no migration. Apply any required base migration in a separate," >&2
  echo "owner-approved step before this rollout. No deployment configuration was changed." >&2
  exit 1
fi
echo "DATABASE_MIGRATIONS=NONE"

DB_STATE="$(docker exec "$DB_ID" psql -XAt -F '|' -U "$DB_USER" -d "$DB_NAME" -c "
  SELECT
    (SELECT count(*) FROM public._prisma_migrations WHERE finished_at IS NULL AND rolled_back_at IS NULL),
    (SELECT count(*) FROM public.charlie_goals WHERE status = 'active'),
    CASE WHEN to_regclass('public.charlie_goals') IS NOT NULL
           AND to_regclass('public.charlie_goal_nodes') IS NOT NULL
           AND to_regclass('public.charlie_goal_edges') IS NOT NULL
           AND to_regclass('public.charlie_goal_events') IS NOT NULL
         THEN 'present' ELSE 'missing' END;
")"
IFS='|' read -r PENDING_MIGRATIONS ACTIVE_GOALS GOAL_TABLES <<< "$DB_STATE"
[[ "$PENDING_MIGRATIONS" == "0" && "$ACTIVE_GOALS" == "0" && "$GOAL_TABLES" == "present" ]] || {
  echo "Production database drift or active goal found: $DB_STATE" >&2
  echo "No deployment or dispatch activation was performed." >&2
  exit 1
}

FREE_GB="$(df -Pk "$REPO_ROOT" | awk 'NR == 2 { print int($4 / 1048576) }')"
(( FREE_GB >= 8 )) || {
  echo "At least 8 GiB free disk space is required; found ${FREE_GB} GiB." >&2
  exit 1
}

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BACKUP_DIR="$BACKUP_ROOT/$STAMP"
mkdir -p -m 700 "$BACKUP_DIR"
cp -a "$ENV_FILE" "$BACKUP_DIR/env.backup"
printf '%s\n' "$PROJECT" > "$BACKUP_DIR/project.txt"
printf '%s\n' "$COMPOSE_WORKDIR" > "$BACKUP_DIR/compose-workdir.txt"
printf '%s\n' "$ENV_FILE" > "$BACKUP_DIR/env-file-path.txt"
printf '%s\n' "$CHIEF_BOT_ID" > "$BACKUP_DIR/chief-bot-id.txt"
printf '%s\n' "${COMPOSE_FILES[@]}" > "$BACKUP_DIR/compose-files.txt"
compose config > "$BACKUP_DIR/rendered-before.yml"
printf '%s\n' "$(docker inspect -f '{{.Image}}' "$API_ID")" > "$BACKUP_DIR/previous-api-image-id.txt"
printf '%s\n' "$(docker inspect -f '{{.Image}}' "$WORKER_ID")" > "$BACKUP_DIR/previous-worker-image-id.txt"

ROLLBACK_API_TAG="charlie/order3-rollback-api:$STAMP"
ROLLBACK_WORKER_TAG="charlie/order3-rollback-worker:$STAMP"
docker image tag "$(cat "$BACKUP_DIR/previous-api-image-id.txt")" "$ROLLBACK_API_TAG"
docker image tag "$(cat "$BACKUP_DIR/previous-worker-image-id.txt")" "$ROLLBACK_WORKER_TAG"
cat > "$BACKUP_DIR/rollback-images.yml" <<EOF
services:
  api:
    image: $ROLLBACK_API_TAG
  worker:
    image: $ROLLBACK_WORKER_TAG
EOF

echo "========== DATABASE BACKUP =========="
docker exec "$DB_ID" pg_dump --format=custom --no-owner --no-privileges -U "$DB_USER" "$DB_NAME" > "$BACKUP_DIR/production.dump"
[[ -s "$BACKUP_DIR/production.dump" ]]
docker exec -i "$DB_ID" pg_restore --list < "$BACKUP_DIR/production.dump" >/dev/null
sha256sum "$BACKUP_DIR/production.dump" > "$BACKUP_DIR/production.dump.sha256"
chmod 600 "$BACKUP_DIR/production.dump" "$BACKUP_DIR/production.dump.sha256" "$BACKUP_DIR/env.backup" "$BACKUP_DIR/rendered-before.yml" "$BACKUP_DIR/chief-bot-id.txt"

echo "========== LOCAL CHECKS =========="
corepack pnpm install --frozen-lockfile
corepack pnpm --filter @rakazo/db generate
corepack pnpm --filter @rakazo/contracts check
corepack pnpm --filter @rakazo/db check
corepack pnpm --filter @rakazo/adapters check
corepack pnpm --filter @rakazo/api check
corepack pnpm --filter @rakazo/worker check
corepack pnpm exec biome lint \
  packages/contracts/src/builtin-tools.ts \
  packages/contracts/src/charlie-goals.ts \
  packages/contracts/src/charlie-goals.test.ts \
  packages/adapters/src/charlie-executive-identity.ts \
  packages/adapters/src/builtin-tools.ts \
  packages/adapters/src/run-tools.ts \
  packages/adapters/src/run-tool-selection.ts \
  packages/adapters/src/run-tool-selection.test.ts \
  packages/adapters/src/run-tools-goals.ts \
  packages/adapters/src/run-tools-goals.test.ts \
  packages/adapters/src/executor.ts \
  packages/adapters/src/run-instructions.ts
[[ -z "$(git status --porcelain)" ]] || {
  echo "Checks or formatting changed the source tree. Refusing deployment." >&2
  exit 1
}
corepack pnpm exec vitest run --config vitest.config.ts \
  packages/contracts/src/charlie-goals.test.ts \
  packages/db/src/charlie-goals.test.ts \
  packages/adapters/src/run-tools-goals.test.ts \
  packages/adapters/src/run-tool-selection.test.ts
[[ -z "$(git status --porcelain)" ]] || {
  echo "Tests changed the source tree. Refusing deployment." >&2
  exit 1
}

SHORT_SHA="${SOURCE_SHA:0:12}"
IMAGE_TAG="charlie/order3-goal-fabric:$SHORT_SHA"
echo "========== LOCAL DOCKER BUILD =========="
docker build -f infra/compose/Dockerfile --build-arg "GIT_SHA=$SOURCE_SHA" \
  --label "charlie.order=3" \
  --label "charlie.source.sha=$SOURCE_SHA" \
  -t "$IMAGE_TAG" "$REPO_ROOT"
IMAGE_ID="$(docker image inspect -f '{{.Id}}' "$IMAGE_TAG")"
printf '%s\n' "$IMAGE_ID" > "$BACKUP_DIR/new-image-id.txt"
cat > "$BACKUP_DIR/new-images.yml" <<EOF
services:
  api:
    image: $IMAGE_TAG
  worker:
    image: $IMAGE_TAG
EOF

# Explicitly map every consumed variable into both services that use it. Values
# that only exist in .env do not automatically reach a container that does not
# interpolate them, so both the Goal Fabric flags and the Chief identity are
# injected into both API and Worker here.
cat > "$BACKUP_DIR/goal-flags.yml" <<EOF
services:
  api:
    environment:
      CHARLIE_GOALS_DRAFT_ENABLED: "true"
      CHARLIE_GOALS_DISPATCH_ENABLED: "true"
      CHARLIE_OWNER_CHIEF_BOT_ID: "$CHIEF_BOT_ID"
  worker:
    environment:
      CHARLIE_GOALS_DISPATCH_ENABLED: "true"
      CHARLIE_OWNER_CHIEF_BOT_ID: "$CHIEF_BOT_ID"
EOF

set_env_value() {
  local key="$1" value="$2" tmp
  tmp="$(mktemp "${ENV_FILE}.order3.XXXXXX")"
  awk -v key="$key" -v value="$value" '
    BEGIN { found = 0; pattern = "^[[:space:]]*(export[[:space:]]+)?" key "[[:space:]]*=" }
    $0 ~ pattern {
      if (!found) print key "=" value
      found = 1
      next
    }
    { print }
    END { if (!found) print key "=" value }
  ' "$ENV_FILE" > "$tmp"
  chmod --reference="$ENV_FILE" "$tmp"
  chown --reference="$ENV_FILE" "$tmp" 2>/dev/null || true
  mv -f "$tmp" "$ENV_FILE"
}

echo "========== CONFIGURE GOAL FABRIC + CHIEF IDENTITY =========="
DEPLOY_MUTATED=1
set_env_value CHARLIE_GOALS_DISPATCH_ENABLED true
set_env_value CHARLIE_GOALS_DRAFT_ENABLED true
set_env_value CHARLIE_OWNER_CHIEF_BOT_ID "$CHIEF_BOT_ID"
compose -f "$BACKUP_DIR/new-images.yml" -f "$BACKUP_DIR/goal-flags.yml" config > "$BACKUP_DIR/rendered-after.yml"
compose -f "$BACKUP_DIR/new-images.yml" -f "$BACKUP_DIR/goal-flags.yml" config --format json | CHIEF_BOT_ID="$CHIEF_BOT_ID" node -e '
  let text = "";
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", (chunk) => { text += chunk; });
  process.stdin.on("end", () => {
    const config = JSON.parse(text);
    const chief = process.env.CHIEF_BOT_ID || "";
    if (!/^[A-Za-z0-9_-]+$/.test(chief)) {
      throw new Error("CHIEF_BOT_ID was not forwarded to the validation process");
    }
    for (const [service, expected] of [
      ["api", {
        CHARLIE_GOALS_DRAFT_ENABLED: "true",
        CHARLIE_GOALS_DISPATCH_ENABLED: "true",
        CHARLIE_OWNER_CHIEF_BOT_ID: chief,
      }],
      ["worker", {
        CHARLIE_GOALS_DISPATCH_ENABLED: "true",
        CHARLIE_OWNER_CHIEF_BOT_ID: chief,
      }],
    ]) {
      if (!config.services?.[service]) throw new Error("Missing service: " + service);
      for (const [key, value] of Object.entries(expected)) {
        if (config.services[service].environment?.[key] !== value) {
          throw new Error("Variable " + key + " not mapped correctly into " + service);
        }
      }
    }
    console.log("COMPOSE_GOAL_AND_CHIEF_CONFIG=VERIFIED");
  });
'
grep -Fq "image: $IMAGE_TAG" "$BACKUP_DIR/rendered-after.yml"

echo "========== ROLL OUT API + WORKER ONLY =========="
compose -f "$BACKUP_DIR/new-images.yml" -f "$BACKUP_DIR/goal-flags.yml" up -d --no-deps --no-build --force-recreate api worker
wait_for_services

NEW_API_ID="$(compose ps -q api | head -n1)"
NEW_WORKER_ID="$(compose ps -q worker | head -n1)"
[[ "$(docker inspect -f '{{.Image}}' "$NEW_API_ID")" == "$IMAGE_ID" ]]
[[ "$(docker inspect -f '{{.Image}}' "$NEW_WORKER_ID")" == "$IMAGE_ID" ]]
[[ "$(docker exec "$NEW_API_ID" printenv GIT_SHA)" == "$SOURCE_SHA" ]]
[[ "$(docker exec "$NEW_WORKER_ID" printenv GIT_SHA)" == "$SOURCE_SHA" ]]
# -e forwards the verified id INTO the container; a host-side env prefix would
# only set it for docker itself and would let an empty/mismatched container
# identity pass unnoticed.
docker exec -e CHIEF_BOT_ID="$CHIEF_BOT_ID" "$NEW_API_ID" node -e '
  const expected = process.env.CHIEF_BOT_ID || "";
  const actual = process.env.CHARLIE_OWNER_CHIEF_BOT_ID || "";
  if (!/^[A-Za-z0-9_-]+$/.test(expected) || !actual || actual !== expected) {
    console.error("API Chief identity check failed");
    process.exit(1);
  }
  if (process.env.CHARLIE_GOALS_DRAFT_ENABLED !== "true" ||
      process.env.CHARLIE_GOALS_DISPATCH_ENABLED !== "true") {
    console.error("API Goal Fabric flags check failed");
    process.exit(1);
  }
  console.log("API_GOAL_FLAGS_AND_CHIEF=enabled");
'
docker exec -e CHIEF_BOT_ID="$CHIEF_BOT_ID" "$NEW_WORKER_ID" node -e '
  const expected = process.env.CHIEF_BOT_ID || "";
  const actual = process.env.CHARLIE_OWNER_CHIEF_BOT_ID || "";
  if (!/^[A-Za-z0-9_-]+$/.test(expected) || !actual || actual !== expected) {
    console.error("Worker Chief identity check failed");
    process.exit(1);
  }
  if (process.env.CHARLIE_GOALS_DISPATCH_ENABLED !== "true") {
    console.error("Worker Goal Fabric dispatch flag check failed");
    process.exit(1);
  }
  console.log("WORKER_GOAL_DISPATCH_AND_CHIEF=enabled");
'
docker exec "$NEW_API_ID" node --input-type=module -e '
  const port = Number(process.env.API_PORT || 3100);
  for (const path of ["/health", "/ready"]) {
    const response = await fetch("http://127.0.0.1:" + port + path, { signal: AbortSignal.timeout(5000) });
    if (!response.ok) throw new Error(path + " returned " + response.status);
    console.log(path + "=" + response.status);
  }
'

POST_STATE="$(docker exec "$DB_ID" psql -XAt -F '|' -U "$DB_USER" -d "$DB_NAME" -c "
  SELECT
    (SELECT count(*) FROM public._prisma_migrations WHERE finished_at IS NULL AND rolled_back_at IS NULL),
    (SELECT count(*) FROM public.charlie_goals WHERE status = 'active');
")"
[[ "$POST_STATE" == "0|0" ]] || {
  echo "Unexpected post-deploy database state: $POST_STATE" >&2
  exit 1
}

cat > "$BACKUP_DIR/DEPLOYMENT.txt" <<EOF
ORDER=3
BRANCH=$EXPECTED_BRANCH
SOURCE_SHA=$SOURCE_SHA
IMAGE_TAG=$IMAGE_TAG
IMAGE_ID=$IMAGE_ID
CHIEF_BOT_ID=$CHIEF_BOT_ID
PREVIOUS_API_IMAGE_ID=$(cat "$BACKUP_DIR/previous-api-image-id.txt")
PREVIOUS_WORKER_IMAGE_ID=$(cat "$BACKUP_DIR/previous-worker-image-id.txt")
POSTGRES_VERSION=$DB_VERSION
DATABASE_MIGRATIONS_APPLIED_BY_ORDER3=0
GOAL_DISPATCH_ENABLED=true
API_DRAFT_GATE_ENABLED=true
CHIEF_IDENTITY_CONFIGURED_API_AND_WORKER=true
UNRELATED_SERVICES_RESTARTED=0
DATABASE_BACKUP=$BACKUP_DIR/production.dump
EOF
chmod 600 "$BACKUP_DIR/DEPLOYMENT.txt"
DEPLOY_MUTATED=0

echo "========== ORDER 3 RUNTIME ROLLOUT PASSED =========="
echo "SOURCE_SHA=$SOURCE_SHA"
echo "IMAGE_ID=$IMAGE_ID"
echo "API_HEALTH=healthy"
echo "WORKER_HEALTH=healthy"
echo "API_GOAL_DRAFT_GATE=true"
echo "API_GOAL_DISPATCH=true"
echo "WORKER_GOAL_DISPATCH=true"
echo "CHIEF_BOT_ID=$CHIEF_BOT_ID"
echo "DATABASE_MIGRATIONS=NONE"
echo "POSTGRES_PENDING_MIGRATIONS=$POST_STATE"
echo "DATABASE_BACKUP=$BACKUP_DIR/production.dump"
echo "ROLLBACK_COMMAND=bash deployment/ubuntu-order3-deploy.sh --rollback '$BACKUP_DIR'"
echo "OWNER_FACING_GOAL_ACCEPTANCE=STILL_REQUIRED"
