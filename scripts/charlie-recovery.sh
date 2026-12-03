#!/usr/bin/env bash
# Charlie local recovery: verified backups, isolated restore drills and explicit restores.
set -euo pipefail
umask 077

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

STATE_DIR="${CHARLIE_RECOVERY_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/charlie/recovery}"
BACKUP_ROOT="${CHARLIE_BACKUP_ROOT:-$ROOT/backups}"
ENV_FILE="${CHARLIE_ENV_FILE:-$ROOT/.env}"
BACKUP_COMMAND="${CHARLIE_BACKUP_COMMAND:-$ROOT/infra/compose/backup-prod.sh}"
POSTGRES_IMAGE="${CHARLIE_POSTGRES_IMAGE:-postgres:18}"
COMPOSE_FILES="infra/compose/docker-compose.prod.yml:infra/compose/docker-compose.prod.docker.yml:infra/compose/docker-compose.charlie-host-caddy.yml"

install -d -m 700 "$STATE_DIR" "$BACKUP_ROOT"
LOG_FILE="$STATE_DIR/recovery.log"
STATUS_FILE="$STATE_DIR/status.json"

log() {
  printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >>"$LOG_FILE"
  printf '%s\n' "$*"
}

compose() {
  docker compose --env-file "$ENV_FILE" -p charlie \
    -f infra/compose/docker-compose.prod.yml \
    -f infra/compose/docker-compose.prod.docker.yml \
    -f infra/compose/docker-compose.charlie-host-caddy.yml "$@"
}

latest_snapshot() {
  local dir
  for dir in $(find "$BACKUP_ROOT" -mindepth 1 -maxdepth 1 -type d -regextype posix-extended \
    -regex '.*/[0-9]{8}T[0-9]{6}Z' -print | sort -r); do
    if [[ -f "$dir/SHA256SUMS" ]]; then printf '%s\n' "$dir"; return 0; fi
  done
  return 1
}

write_status() {
  # $1 status, $2 message, $3 snapshot (optional)
  local snapshot="${3:-}"
  printf '{"status":"%s","message":"%s","snapshot":"%s","updatedAt":"%s"}\n' \
    "$1" "$2" "$snapshot" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >"$STATUS_FILE"
}

verify_snapshot() {
  local snapshot="${1:-}"
  [[ -n "$snapshot" ]] || snapshot="$(latest_snapshot)" || {
    echo "No verified backup found in $BACKUP_ROOT" >&2; return 1;
  }
  [[ -f "$snapshot/SHA256SUMS" ]] || { echo "Missing SHA256SUMS in $snapshot" >&2; return 1; }
  (cd "$snapshot" && sha256sum --check --quiet SHA256SUMS) || {
    echo "Backup checksum verification failed" >&2; return 1;
  }
  local dump="$snapshot/rakazo.dump"
  if [[ -f "$snapshot/rakazo.dump.age" ]]; then
    echo "Encrypted snapshots need an age identity; use backup-drill.sh instead" >&2
    return 1
  fi
  tar -tzf "$snapshot/appdata.tgz" >/dev/null || { echo "Appdata archive is unreadable" >&2; return 1; }
  docker run --rm -i --network none "$POSTGRES_IMAGE" \
    sh -c 'pg_restore --list >/dev/null && cat >/dev/null' <"$dump" || {
    echo "Database dump failed pg_restore verification" >&2; return 1;
  }
  log "Verified backup $snapshot"
}

case "${1:-}" in
  backup)
    log "Starting pre-update backup"
    RAKAZO_DEPLOY_DIR="$ROOT" RAKAZO_BACKUP_ROOT="$BACKUP_ROOT" \
      RAKAZO_COMPOSE_FILE="$COMPOSE_FILES" "$BACKUP_COMMAND"
    snapshot="$(latest_snapshot)"
    verify_snapshot "$snapshot"
    checksum="$(cd "$snapshot" && sha256sum rakazo.dump | awk '{ print $1 }')"
    write_status backup-ok "Verified backup and checksum" "$snapshot"
    printf 'snapshot=%s\nsha256=%s\n' "$snapshot" "$checksum" >>"$LOG_FILE"
    log "Backup ready at $snapshot (sha256 $checksum)"
    ;;
  verify)
    verify_snapshot "${2:-}"
    write_status verified "Snapshot verified" "${2:-$(latest_snapshot)}"
    ;;
  restore-test)
    snapshot="${2:-}"
    [[ -n "$snapshot" ]] || snapshot="$(latest_snapshot)" || { echo "No verified backup found" >&2; exit 1; }
    verify_snapshot "$snapshot"
    tag="charlie_recovery_$(date -u +%Y%m%dT%H%M%SZ)_$$"
    network="${tag}_net"
    password="recovery-test-only"
    cleanup() {
      docker rm -f "$tag" >/dev/null 2>&1 || true
      docker network rm "$network" >/dev/null 2>&1 || true
    }
    trap cleanup EXIT
    docker network create --internal "$network" >/dev/null
    docker run -d --name "$tag" --network "$network" \
      -e POSTGRES_USER=rakazo_test -e POSTGRES_PASSWORD="$password" \
      -e POSTGRES_DB=charlie_test "$POSTGRES_IMAGE" >/dev/null
    # initdb starts a temporary server and restarts it; wait for the second ready line.
    ready=0
    for _ in $(seq 1 60); do
      ready_lines="$(docker logs "$tag" 2>&1 | grep -c 'database system is ready to accept connections' || true)"
      if [[ "${ready_lines:-0}" -ge 2 ]] && docker exec "$tag" pg_isready -U rakazo_test -d charlie_test >/dev/null 2>&1; then
        ready=1
        break
      fi
      sleep 1
    done
    [[ "$ready" == 1 ]] || { echo "Scratch database did not become ready" >&2; exit 1; }
    # The dump preserves RLS policies that name the application role; create it in the scratch DB.
    docker exec "$tag" psql -U rakazo_test -d charlie_test -c 'CREATE ROLE rakazo_app' >/dev/null
    docker exec -i "$tag" sh -c \
      'pg_restore --no-owner --no-privileges -U rakazo_test -d charlie_test' <"$snapshot/rakazo.dump"
    source_tables="$(compose exec -T postgres sh -c \
      'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -Atc "select count(*) from information_schema.tables where table_schema = '\''public'\''"')"
    restored_tables="$(docker exec "$tag" psql -U rakazo_test -d charlie_test -Atc \
      "select count(*) from information_schema.tables where table_schema = 'public'")"
    source_rows="$(compose exec -T postgres sh -c \
      'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -Atc "select coalesce(sum(n_live_tup), 0) from pg_stat_user_tables"')"
    restored_rows="$(docker exec "$tag" psql -U rakazo_test -d charlie_test -Atc \
      'select coalesce(sum(n_live_tup), 0) from pg_stat_user_tables')"
    [[ "$source_tables" =~ ^[0-9]+$ && "$restored_tables" =~ ^[0-9]+$ ]] || {
      echo "Could not compare table counts" >&2; exit 1;
    }
    [[ "$source_tables" == "$restored_tables" ]] || {
      echo "Restored table count $restored_tables differs from source $source_tables" >&2; exit 1;
    }
    printf 'source_tables=%s restored_tables=%s source_rows=%s restored_rows=%s\n' \
      "$source_tables" "$restored_tables" "$source_rows" "$restored_rows" >>"$LOG_FILE"
    write_status restore-tested "Restored into isolated database with matching table count" "$snapshot"
    log "Restore drill passed: $restored_tables tables restored from $snapshot"
    ;;
  restore)
    [[ "${CHARLIE_RECOVERY_CONFIRM:-}" == "RESTORE CHARLIE" ]] || {
      echo "Refusing production restore without CHARLIE_RECOVERY_CONFIRM='RESTORE CHARLIE'" >&2
      exit 1
    }
    snapshot="${2:-}"
    [[ -n "$snapshot" ]] || snapshot="$(latest_snapshot)" || { echo "No verified backup found" >&2; exit 1; }
    # Never overwrite newer data without first capturing the current state.
    log "Taking a fresh dump before explicit restore"
    RAKAZO_DEPLOY_DIR="$ROOT" RAKAZO_BACKUP_ROOT="$BACKUP_ROOT" \
      RAKAZO_COMPOSE_FILE="$COMPOSE_FILES" "$BACKUP_COMMAND"
    verify_snapshot "$snapshot"
    echo "Explicit production restore is a separate, owner-run operation; no automatic database rollback is performed." >&2
    write_status restore-pending "Fresh dump captured; owner must complete the restore explicitly" "$snapshot"
    ;;
  status)
    [[ -f "$STATUS_FILE" ]] && cat "$STATUS_FILE" || echo '{"status":"unknown"}'
    [[ -f "$LOG_FILE" ]] && tail -20 "$LOG_FILE" || true
    ;;
  *)
    echo "usage: $0 {backup|verify|restore-test|restore|status} [snapshot]" >&2
    exit 2
    ;;
esac
