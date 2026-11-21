#!/usr/bin/env bash
# Source-checkout backup. Deliberately never replaces an existing backup:
# a failed or interrupted attempt must not destroy a known-good snapshot.
set -euo pipefail
umask 077

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
STAMP="${1-$(date -u +%Y%m%dT%H%M%SZ)}"
case "$STAMP" in
  ""|.|..|.pending|*/*) echo "invalid or reserved backup stamp" >&2; exit 1 ;;
esac

BACKUPS="$ROOT/backups"
PENDING="$BACKUPS/.pending"
OUT="$BACKUPS/$STAMP"
SKIP_HOMES="${RAKAZO_BACKUP_SKIP_HOMES:-0}"

[[ "$SKIP_HOMES" == "0" || "$SKIP_HOMES" == "1" ]] ||
  { echo "RAKAZO_BACKUP_SKIP_HOMES must be 0 or 1" >&2; exit 1; }
[[ ! -L "$BACKUPS" && ! -L "$PENDING" && ! -L "$OUT" ]] ||
  { echo "backup directory must not be a symlink" >&2; exit 1; }
[[ ! -e "$OUT" ]] ||
  { echo "backup already exists; choose a new stamp: $STAMP" >&2; exit 1; }

# No silent empty backup when data/ unexpectedly disappears. Database-only
# backups are explicit and always have an intentionally empty homes archive.
if [[ "$SKIP_HOMES" != "1" ]]; then
  [[ ! -L "$ROOT/data" && -d "$ROOT/data" ]] ||
    { echo "data/ missing or not a directory; set RAKAZO_BACKUP_SKIP_HOMES=1 for database-only" >&2; exit 1; }
fi

compose=(docker compose -f "$ROOT/infra/compose/docker-compose.yml")
if [[ -f "$ROOT/.env" ]]; then
  compose=(docker compose --env-file "$ROOT/.env" -f "$ROOT/infra/compose/docker-compose.yml")
fi

mkdir -p -- "$BACKUPS" "$PENDING"
chmod 700 "$BACKUPS" "$PENDING"
STAGE="$PENDING/$STAMP"
mkdir -- "$STAGE" ||
  { echo "backup already running or interrupted at $STAGE" >&2; exit 1; }
chmod 700 "$STAGE"

cleanup() {
  local status=$?
  trap - EXIT
  trap '' HUP INT TERM
  # Only remove the two artifacts created by this invocation, not a previous
  # successful backup. Never recursively remove arbitrary backup contents.
  if [[ -d "$STAGE/new" && ! -L "$STAGE/new" ]]; then
    rm -f -- "$STAGE/new/rakazo.sql" "$STAGE/new/homes.tgz" || true
    rmdir -- "$STAGE/new" 2>/dev/null || true
  fi
  rmdir -- "$STAGE" 2>/dev/null || true
  exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir -- "$STAGE/new"
chmod 700 "$STAGE/new"

# Respect the actual database role/name in the running Compose postgres
# container rather than assuming credentials or database names.
"${compose[@]}" exec -T postgres sh -c \
  'exec pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB"' \
  > "$STAGE/new/rakazo.sql"
[[ -s "$STAGE/new/rakazo.sql" ]] ||
  { echo "empty database dump; refusing to publish backup" >&2; exit 1; }
chmod 600 "$STAGE/new/rakazo.sql"

if [[ "$SKIP_HOMES" == "1" ]]; then
  tar -czf "$STAGE/new/homes.tgz" --files-from /dev/null
else
  tar -czf "$STAGE/new/homes.tgz" -C "$ROOT" data
fi
chmod 600 "$STAGE/new/homes.tgz"
tar -tzf "$STAGE/new/homes.tgz" >/dev/null

# -n guarantees a concurrent external creator cannot be replaced. Verify the
# move happened: GNU mv -n may return zero even when skipping a collision.
[[ ! -e "$OUT" && ! -L "$OUT" ]] ||
  { echo "backup destination changed during creation" >&2; exit 1; }
mv -T -n -- "$STAGE/new" "$OUT"
[[ ! -e "$STAGE/new" && -f "$OUT/rakazo.sql" && -f "$OUT/homes.tgz" ]] ||
  { echo "backup publication conflict; original destination preserved" >&2; exit 1; }
echo "Backup written to $OUT"
