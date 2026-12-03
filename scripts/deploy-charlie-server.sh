#!/usr/bin/env bash
set -euo pipefail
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

export GIT_SHA
GIT_SHA="$(git rev-parse HEAD)"
compose() { docker compose --env-file "$ENV_FILE" -p charlie -f infra/compose/docker-compose.prod.yml -f infra/compose/docker-compose.prod.docker.yml -f infra/compose/docker-compose.charlie-host-caddy.yml "$@"; }
compose config --quiet
exec 9>"$ROOT/.git/charlie-deploy.lock"
flock -n 9
compose build api computer
compose up -d --no-build --pull missing --wait --wait-timeout 300
compose ps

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
})().catch((error) => {
  console.error(error.message);
  process.exit(1);
});
'
for service in api worker web supervisor; do
  container="$(compose ps -q "$service")"
  revision="$(docker inspect --format '{{ index .Config.Labels "org.opencontainers.image.revision" }}' "$container")"
  test "$revision" = "$GIT_SHA"
done
curl --fail --silent --show-error --max-time 10 http://127.0.0.1:5173/ >/dev/null
echo "Charlie deployment healthy at commit $GIT_SHA"
