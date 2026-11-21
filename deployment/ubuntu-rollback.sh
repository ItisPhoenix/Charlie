#!/usr/bin/env bash
# Rollback Ubuntu api/worker images. Usage: ubuntu-rollback.sh /path/to/backup-dir
set -euo pipefail
BACKUP_DIR="${1:?usage: ubuntu-rollback.sh <backup-dir>}"
if [ "$BACKUP_DIR" = "--check" ]; then
  BACKUP_DIR="${2:?usage: ubuntu-rollback.sh --check <backup-dir>}"
  test -f "$BACKUP_DIR/compose-files.txt"
  test -f "$BACKUP_DIR/previous-image-id.txt"
  echo "DRY RUN OK: rollback inputs present in $BACKUP_DIR; no docker action"
  exit 0
fi
test -f "$BACKUP_DIR/compose-files.txt"
test -f "$BACKUP_DIR/previous-image-id.txt"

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

# Existing tag used by production before deployment.
cat > "$BACKUP_DIR/rollback-image.yml" <<'EOF'
services:
  api:
    image: charlie/phase5-production:1ee593eeb517
  worker:
    image: charlie/phase5-production:1ee593eeb517
EOF

cd /home/phoenix/rakazo
docker compose -p rakazo "${COMPOSE_ARGS[@]}" -f "$BACKUP_DIR/rollback-image.yml" config > "$BACKUP_DIR/rendered-rollback.yml"
# Rollback rendering must match the original rendered config exactly.
diff -u "$BACKUP_DIR/rendered-before.yml" "$BACKUP_DIR/rendered-rollback.yml"

docker compose -p rakazo "${COMPOSE_ARGS[@]}" -f "$BACKUP_DIR/rollback-image.yml" \
  up -d --no-deps --force-recreate api worker
for i in $(seq 1 24); do
  states=$(docker ps --filter name=rakazo-api-1 --filter name=rakazo-worker-1 --format '{{.Status}}')
  if [ "$(echo "$states" | grep -c 'healthy')" -eq 2 ]; then break; fi
  sleep 5
done
docker ps --filter name=rakazo-api-1 --filter name=rakazo-worker-1 --format '{{.Names}} {{.Status}}'
for c in rakazo-api-1 rakazo-worker-1; do
  test "$(docker inspect "$c" --format '{{.State.Health.Status}}')" = "healthy"
  docker exec "$c" sh -c 'test "$(env | grep ^GIT_SHA=)" = "GIT_SHA=1ee593eeb5170416a2d3b348029d3267844df4de"'
  # Provenance: the patched deployment label must be absent after rollback.
  test "$(docker inspect "$c" --format '{{index .Config.Labels "charlie.deployment.kind"}}')" != "phase53-appclose"
  test "$(docker inspect "$c" --format '{{index .Config.Labels "charlie.patch.sha256"}}')" != "0de2cb5f7037a1055ff34396f69c6df27f7badf1283a73084ed72fbc61fc3f93"
  # The exact original image ID must be restored, not merely an equivalent tag.
  test "$(docker inspect "$c" --format '{{.Image}}')" = "$(cat "$BACKUP_DIR/previous-image-id.txt")"
done
echo "Ubuntu rollback verified"
