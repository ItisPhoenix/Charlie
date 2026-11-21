#!/usr/bin/env bash
# Charlie Phase 5.3 Ubuntu appClose deployment. NOT EXECUTED during preflight.
set -euo pipefail

SOURCE_SHA=1ee593eeb5170416a2d3b348029d3267844df4de
BASE_SHA=bb8c7b8689f2da969819367505e16ce1d28eddc2
PATCH_SHA=0de2cb5f7037a1055ff34396f69c6df27f7badf1283a73084ed72fbc61fc3f93
TEST_SHA=16226491285e525213680278eeefc876e4d98b04528d87c2f9c189e750a2f7ea
AUTHORITY_SHA=170e6d5bd50174147c8c889b20114ddfcb219c919acde812385535eb1da7e731
# Verified production baseline; any drift refuses deployment.
EXPECTED_IMAGE_ID=sha256:5dfac919d812bf7edbff1283dc145cf3b4914b085357f6bb60669b0d4b6542b2
EXPECTED_IMAGE_TAG=charlie/phase5-production:1ee593eeb517
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
BACKUP_DIR=/home/phoenix/charlie-upgrade-backups/phase53-appclose-${STAMP}
SOURCE_TREE=/home/phoenix/charlie-worktrees/phase53-appclose-${STAMP}
# Transfer/deployment contract: these are the EXACT fixed paths used by scp-transfer.ps1.
PATCH=/tmp/phase53-appclose.patch
NEWTEST=/tmp/run-tools-user-computer-close.ts
AUTHORITY=/tmp/phase53-owner-authority.ts
IMAGE_TAG=charlie/phase5-production:appclose-${PATCH_SHA:0:8}

# Read-only dry run: verify both transferred artifacts and report resolved paths.
# No git/docker/worktree/build action is performed.
if [ "${1:-}" = "--check" ]; then
  echo "$PATCH_SHA  $PATCH" | sha256sum -c -
  echo "$TEST_SHA  $NEWTEST" | sha256sum -c -
  echo "$AUTHORITY_SHA  $AUTHORITY" | sha256sum -c -
  echo "DRY RUN OK: PATCH=$PATCH TEST=$NEWTEST AUTHORITY=$AUTHORITY IMAGE_TAG=$IMAGE_TAG"
  exit 0
fi

# Artifacts must already be transferred by scp-transfer.ps1. Verify BOTH SHA-256 hashes
# before creating any worktree or running any build.
echo "$PATCH_SHA  $PATCH" | sha256sum -c -
echo "$TEST_SHA  $NEWTEST" | sha256sum -c -
echo "$AUTHORITY_SHA  $AUTHORITY" | sha256sum -c -

# Refuse unexpected production drift: commit and image baseline must match.
for c in rakazo-api-1 rakazo-worker-1; do
  test "$(docker exec $c sh -c 'env | grep ^GIT_SHA=')" = "GIT_SHA=${SOURCE_SHA}" || { echo "GIT_SHA drift on $c" >&2; exit 1; }
  test "$(docker inspect $c --format '{{.Image}}')" = "$EXPECTED_IMAGE_ID" || { echo "image id drift on $c" >&2; exit 1; }
done

# Source provenance: Ubuntu production repo is /home/phoenix/Charlie; the exact
# deployed commit is present locally, while the nominal base bb8c7b8 is not.
# The patch was generated at bb8c7b8 and verified to apply cleanly to the
# deployed commit because all touched files are byte-identical at both commits.
git -C /home/phoenix/Charlie cat-file -e "${SOURCE_SHA}^{commit}"
if [ -e "$SOURCE_TREE" ]; then
  echo "Source tree already exists: $SOURCE_TREE" >&2
  exit 1
fi
git -C /home/phoenix/Charlie worktree add --detach "$SOURCE_TREE" "$SOURCE_SHA"
git -C "$SOURCE_TREE" apply --check "$PATCH"
git -C "$SOURCE_TREE" apply "$PATCH"
cp "$NEWTEST" "$SOURCE_TREE/packages/adapters/src/run-tools-user-computer-close.test.ts"
mkdir -p "$SOURCE_TREE/deployment"
cp "$AUTHORITY" "$SOURCE_TREE/deployment/owner-authority.ts"
echo "$AUTHORITY_SHA  $SOURCE_TREE/deployment/owner-authority.ts" | sha256sum -c -

mkdir -p "$BACKUP_DIR"
# Exact compose file list from the running production API container label.
docker inspect rakazo-api-1 --format '{{index .Config.Labels "com.docker.compose.project.config_files"}}' \
  | tr ',' '\n' > "$BACKUP_DIR/compose-files.txt"
COMPOSE_ARGS=()
COMPOSE_FILE_COUNT=0
while IFS= read -r f || [ -n "$f" ]; do
  test -n "$f"
  test -f "$f"
  COMPOSE_ARGS+=(-f "$f")
  COMPOSE_FILE_COUNT=$((COMPOSE_FILE_COUNT + 1))
done < "$BACKUP_DIR/compose-files.txt"
# Use the exact live config file list; do not assume a fixed count.
test "$COMPOSE_FILE_COUNT" -gt 0
test "${#COMPOSE_ARGS[@]}" -eq $((COMPOSE_FILE_COUNT * 2))
echo "COMPOSE_FILE_COUNT=$COMPOSE_FILE_COUNT COMPOSE_ARG_COUNT=${#COMPOSE_ARGS[@]}"

docker compose -p rakazo "${COMPOSE_ARGS[@]}" config > "$BACKUP_DIR/rendered-before.yml"
docker inspect rakazo-api-1 --format '{{.Image}}' > "$BACKUP_DIR/api-image-id.txt"
docker inspect rakazo-worker-1 --format '{{.Image}}' > "$BACKUP_DIR/worker-image-id.txt"
docker image inspect charlie/phase5-production:1ee593eeb517 --format '{{.Id}}' > "$BACKUP_DIR/previous-image-id.txt"

cd "$SOURCE_TREE"
corepack pnpm install --frozen-lockfile
corepack pnpm --filter @rakazo/db exec prisma generate
# Verify the installed activation CLI resolves and validates grants from this tree.
corepack pnpm exec tsx deployment/owner-authority.ts --check --capabilities computer_control --tools gmail_send
corepack pnpm exec vitest run --config vitest.config.ts \
  packages/adapters/src/host-computer-protocol.test.ts \
  packages/adapters/src/run-tools-user-computer-close.test.ts \
  packages/adapters/src/run-tools-user-computer-launch.test.ts \
  packages/adapters/src/run-tools-user-computer.test.ts \
  packages/adapters/src/pi-runtime-computer-mode.test.ts \
  packages/adapters/src/owner-workspace-authority.test.ts \
  packages/adapters/src/owner-authority-coverage.test.ts \
  packages/adapters/src/run-tools-user-computer-owner-mode.test.ts
corepack pnpm --filter @rakazo/adapters exec tsc --noEmit -p tsconfig.json

# Preserve the only build argument used by infra/compose/Dockerfile (ARG GIT_SHA).
# Separate image labels make the patched deployment distinguishable from the
# original production image without changing the Dockerfile.
docker build -f infra/compose/Dockerfile \
  --build-arg GIT_SHA="${SOURCE_SHA}" \
  --label "charlie.deployment.kind=phase53-appclose" \
  --label "charlie.patch.sha256=${PATCH_SHA}" \
  -t "$IMAGE_TAG" .

docker image inspect "$IMAGE_TAG" --format '{{.Id}}' > "$BACKUP_DIR/patched-image-id.txt"
# Provenance: GIT_SHA compatibility plus separately recorded patch SHA and image ID.
cat > "$BACKUP_DIR/provenance.json" <<EOF
{
  "deployment_kind": "phase53-appclose",
  "base_sha": "${BASE_SHA}",
  "source_sha": "${SOURCE_SHA}",
  "git_sha": "${SOURCE_SHA}",
  "patch_sha256": "${PATCH_SHA}",
  "test_sha256": "${TEST_SHA}",
  "image_tag": "${IMAGE_TAG}",
  "image_id": "$(cat "$BACKUP_DIR/patched-image-id.txt")",
  "previous_image_id": "$(cat "$BACKUP_DIR/previous-image-id.txt")"
}
EOF
test "$(docker image inspect "$IMAGE_TAG" --format '{{index .Config.Labels "charlie.deployment.kind"}}')" = "phase53-appclose"
test "$(docker image inspect "$IMAGE_TAG" --format '{{index .Config.Labels "charlie.patch.sha256"}}')" = "$PATCH_SHA"

cat > "$BACKUP_DIR/api-worker-image.yml" <<EOF
services:
  api:
    image: ${IMAGE_TAG}
  worker:
    image: ${IMAGE_TAG}
EOF

cd /home/phoenix/rakazo
docker compose -p rakazo "${COMPOSE_ARGS[@]}" -f "$BACKUP_DIR/api-worker-image.yml" config > "$BACKUP_DIR/rendered-after.yml"
# Only image lines may differ; all other rendered configuration must be identical.
diff -u \
  <(sed -E 's/^([[:space:]]*)image:.*/\1image: NORMALIZED/' "$BACKUP_DIR/rendered-before.yml") \
  <(sed -E 's/^([[:space:]]*)image:.*/\1image: NORMALIZED/' "$BACKUP_DIR/rendered-after.yml")

# DEPLOY STEP Ã¢â‚¬â€ requires explicit owner authorization:
# docker compose -p rakazo "${COMPOSE_ARGS[@]}" -f "$BACKUP_DIR/api-worker-image.yml" up -d --no-deps --force-recreate api worker
