#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

[[ "$(git branch --show-current)" == "main" ]] || {
  echo "Refusing update: checkout must be on main." >&2
  exit 1
}
origin_url="$(git remote get-url origin | tr '[:upper:]' '[:lower:]')"
case "$origin_url" in
  https://github.com/itisphoenix/charlie|https://github.com/itisphoenix/charlie.git|git@github.com:itisphoenix/charlie|git@github.com:itisphoenix/charlie.git|ssh://git@github.com/itisphoenix/charlie|ssh://git@github.com/itisphoenix/charlie.git) ;;
  *) echo "Refusing update: origin is not ItisPhoenix/Charlie." >&2; exit 1 ;;
esac
if [[ -n "$(git status --porcelain)" ]]; then
  echo "Refusing update: checkout has local changes." >&2
  exit 1
fi

git fetch --prune origin main
target="$(git rev-parse origin/main)"
git merge-base --is-ancestor HEAD "$target"
if [[ "$(git rev-parse HEAD)" == "$target" ]]; then
  echo "No new source revision; confirmation will rebuild or retry the current revision."
fi
echo "Available update:"
git log --oneline --decorate HEAD.."$target"
echo "Exact target: $target"
read -r -p "Type UPDATE CHARLIE to fetch, build and deploy this update: " approval
[[ "$approval" == "UPDATE CHARLIE" ]] || { echo "Update cancelled."; exit 1; }

git merge --ff-only "$target"
exec "$ROOT/scripts/deploy-charlie-server.sh" --approved-by-owner "$target"
