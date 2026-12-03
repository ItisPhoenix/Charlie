#!/usr/bin/env bash
set -Eeuo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
ENV_FILE="$(printenv CHARLIE_ENV_FILE || printf '%s' "$ROOT/.env")"
test -f "$ENV_FILE" || { echo "Missing $ENV_FILE; configure infra/compose/charlie.env.example first." >&2; exit 1; }

APPROVED_BY_OWNER=false
if [[ $# -gt 0 ]]; then
  if [[ "$1" == "--approved-by-owner" && "$#" == 2 && "$2" == "$(git rev-parse HEAD)" ]]; then APPROVED_BY_OWNER=true; fi
fi
if [[ "$APPROVED_BY_OWNER" != true ]]; then
  echo "This builds and replaces the running Charlie services."
  read -r -p "Type DEPLOY CHARLIE to authorize this deployment: " approval
  [[ "$approval" == "DEPLOY CHARLIE" ]] || { echo "Deployment cancelled."; exit 1; }
fi

branch="$(git branch --show-current)"
[[ "$branch" == "main" ]] || { echo "Refusing deployment outside main (current: $branch)." >&2; exit 1; }
if [[ -n "$(git status --porcelain)" ]]; then
  echo "Refusing deployment: source checkout is not clean." >&2
  exit 1
fi

GIT_SHA="$(git rev-parse HEAD)"
export GIT_SHA
compose() { docker compose --env-file "$ENV_FILE" -p charlie -f infra/compose/docker-compose.prod.yml -f infra/compose/docker-compose.prod.docker.yml -f infra/compose/docker-compose.charlie-host-caddy.yml "$@"; }

STATE_DIR="${CHARLIE_DEPLOY_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/charlie/deploy}"
install -d -m 700 "$STATE_DIR"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
STATE_FILE="${STATE_DIR}/${STAMP}.json"
LOG_FILE="${STATE_DIR}/deploy.log"
BACKUP_COMMAND="${CHARLIE_BACKUP_COMMAND:-$ROOT/scripts/charlie-recovery.sh}"

log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >>"$LOG_FILE"; printf '%s\n' "$*"; }
status() {
  printf '{"status":"%s","revision":"%s","state":"%s","message":"%s","at":"%s"}\n' \
    "$1" "$GIT_SHA" "$STATE_FILE" "$2" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >"$STATE_DIR/status.json"
}

health_check() {
  compose exec -T api node -e '
  (async () => {
    const base = "http://127.0.0.1:3100";
    for (const path of ["/health", "/ready", "/internal/health"]) {
      const response = await fetch(base + path);
      const body = await response.json().catch(() => ({}));
      console.log(path + " HTTP " + response.status);
      if (!response.ok || body.ok !== true) throw new Error("API readiness failed at " + path);
      if (path === "/internal/health" && body.revision !== process.env.GIT_SHA) {
        throw new Error("API source revision does not match deployed commit");
      }
    }
  })().catch((error) => { console.error(error.message); process.exit(1); });
  '
  for service in api worker web supervisor; do
    container="$(compose ps -q "$service")"
    revision="$(docker inspect --format '{{ index .Config.Labels "org.opencontainers.image.revision" }}' "$container")"
    test "$revision" = "$GIT_SHA"
  done
  curl --fail --silent --show-error --max-time 10 http://127.0.0.1:5173/ >/dev/null
}

# Record what is running now so a failed deploy can restore the exact previous images.
record_previous() {
  local previous_revision="$GIT_SHA" previous='' service container image tag
  for service in api worker web supervisor; do
    container="$(compose ps -q "$service" || true)"
    [[ -n "$container" ]] || continue
    image="$(docker inspect --format '{{.Image}}' "$container")"
    tags_json="$(docker image inspect --format '{{json .RepoTags}}' "$image")"
    tag="$(printf '%s' "$tags_json" | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{const tags=JSON.parse(s||"[]");process.stdout.write(tags[0]||"")})')"
    previous+="${service}|${image}|${tag}"$'\n'
    if [[ "$service" == api ]]; then
      previous_revision="$(docker inspect --format '{{ index .Config.Labels "org.opencontainers.image.revision" }}' "$container")"
    fi
  done
  printf '{"candidate":"%s","previousRevision":"%s","previousImages":%s,"envFile":"%s","envSha256":"%s","at":"%s"}\n' \
    "$GIT_SHA" "${previous_revision:-$GIT_SHA}" \
    "$(printf '%s' "$previous" | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>console.log(JSON.stringify(s.split("\n").filter(Boolean).map(l=>{const [service,image,tag]=l.split("|");return {service,image,tag}}))))')" \
    "$ENV_FILE" "$(sha256sum "$ENV_FILE" | awk '{ print $1 }')" "$STAMP" >"$STATE_FILE"
}

ROLLBACK_OK=false
rollback() {
  log "Rolling back to the images recorded in $STATE_FILE"
  node -e '
  const fs = require("node:fs");
  const state = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
  for (const { image, tag } of state.previousImages) if (image && tag) console.log(image + "|" + tag);
  ' "$STATE_FILE" | while IFS='|' read -r image tag; do
    [[ -n "$image" && -n "$tag" ]] && docker tag "$image" "$tag"
  done
  if compose up -d --no-build --wait --wait-timeout 300; then
    ROLLBACK_OK=true
    log "Previous application images restarted; no database restore was attempted"
    status rolled-back "Deployment failed; previous application images restored"
  else
    status rollback-failed "Automatic application rollback failed; owner intervention required"
  fi
}

on_error() {
  local line="$1"
  log "Deployment failed at line $line"
  if [[ -f "$STATE_FILE" && -s "$STATE_FILE" ]]; then rollback || true; fi
  if [[ "$ROLLBACK_OK" != true ]]; then status failed "Deployment failed at line $line; see $LOG_FILE"; fi
  exit 1
}
trap 'on_error $LINENO' ERR

compose config --quiet
exec 9>"$ROOT/.git/charlie-deploy.lock"
flock -n 9

log "Starting deployment of $GIT_SHA"
log "Taking and verifying a pre-deployment backup"
"$BACKUP_COMMAND" backup
record_previous
status in-progress "Backup verified; building and starting $GIT_SHA"
compose build api computer
compose up -d --no-build --pull missing --wait --wait-timeout 300
compose ps
health_check
status healthy "Charlie deployment healthy at commit $GIT_SHA"
log "Charlie deployment healthy at commit $GIT_SHA"
trap - ERR
