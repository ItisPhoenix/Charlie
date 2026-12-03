#!/usr/bin/env bash
# Install the local Charlie upstream update pipeline and its systemd units.
# This never enables a timer, approves an update or deploys anything by itself.
set -euo pipefail

fail() {
  echo "install-charlie-upstream-update: $*" >&2
  exit 1
}

usage() {
  cat >&2 <<'EOF'
Usage: sudo bash install-charlie-upstream-update.sh --repo /path/to/charlie --confirm [--state-dir /var/lib/charlie-upstream] [--force-env]
  --repo        Local Charlie checkout containing scripts/charlie-upstream/.
  --confirm     Required: acknowledge that system files will be installed.
  --state-dir   Pipeline state directory (default /var/lib/charlie-upstream).
  --force-env   Replace an existing /etc/charlie/upstream.env.
EOF
  exit 2
}

[[ "${EUID}" == 0 ]] || fail "Run as root so /usr/local and /etc/systemd/system can be written."

repo=""
state_dir="/var/lib/charlie-upstream"
confirm=false
force_env=false
while (($# > 0)); do
  case "$1" in
    --repo)
      (($# >= 2)) || usage
      repo="$2"
      shift 2
      ;;
    --state-dir)
      (($# >= 2)) || usage
      state_dir="$2"
      shift 2
      ;;
    --confirm)
      confirm=true
      shift
      ;;
    --force-env)
      force_env=true
      shift
      ;;
    *) usage ;;
  esac
done
[[ "$confirm" == true ]] || usage
[[ -n "$repo" ]] || usage
[[ "$repo" != *[[:space:]]* && "$state_dir" != *[[:space:]]* ]] ||
  fail "Repository and state directory paths must not contain whitespace."

repo="$(cd "$repo" && pwd -P)"
pipeline="$repo/scripts/charlie-upstream/pipeline.sh"
overlay="$repo/scripts/charlie-upstream/charlie-overlay.txt"
units=(
  "infra/systemd/charlie-upstream-check.service"
  "infra/systemd/charlie-upstream-check.timer"
  "infra/systemd/charlie-upstream-apply.service"
)
for file in "$pipeline" "$overlay" "${units[@]/#/$repo/}"; do
  [[ -f "$file" ]] || fail "Missing $file; point --repo at a full Charlie checkout."
done

install -d -m 0700 "$state_dir"
install -m 0750 "$pipeline" /usr/local/sbin/charlie-upstream-pipeline
install -d -m 0755 /usr/local/lib/charlie-upstream
install -m 0644 "$overlay" /usr/local/lib/charlie-upstream/charlie-overlay.txt
for unit in "${units[@]}"; do
  install -m 0644 "$repo/$unit" "/etc/systemd/system/$(basename "$unit")"
done
if [[ "$state_dir" != "/var/lib/charlie-upstream" ]]; then
  dropin="/etc/systemd/system/charlie-upstream-check.service.d/state-dir.conf"
  install -d -m 0755 "$(dirname "$dropin")"
  printf '[Service]\nReadWritePaths=%s\n' "$state_dir" >"$dropin"
  chmod 0644 "$dropin"
fi

env_file="/etc/charlie/upstream.env"
if [[ -e "$env_file" && "$force_env" != true ]]; then
  echo "Keeping existing $env_file; check its paths before enabling the timer."
else
  install -d -m 0755 /etc/charlie
  env_tmp="$(mktemp /etc/charlie/upstream.env.XXXXXX)"
  printf '%s\n' \
    "CHARLIE_UPSTREAM_REPO=$repo" \
    "CHARLIE_UPSTREAM_STATE_DIR=$state_dir" \
    "CHARLIE_UPSTREAM_OVERLAY_FILE=/usr/local/lib/charlie-upstream/charlie-overlay.txt" \
    >"$env_tmp"
  chmod 0600 "$env_tmp"
  mv -f -- "$env_tmp" "$env_file"
fi

systemctl daemon-reload
echo "Installed. Detection is opt-in: systemctl enable --now charlie-upstream-check.timer"
echo "Apply is manual and needs an explicit owner approval; no deployment was started."
