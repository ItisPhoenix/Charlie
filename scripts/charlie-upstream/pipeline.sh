#!/usr/bin/env bash
# Ubuntu-native Charlie upstream update pipeline.
# Detection and preparation are read-only with respect to production; only `apply`
# deploys, and only after an explicit, candidate-bound owner approval.
set -euo pipefail
umask 077

ROOT="$(cd "$(dirname "$0")/.." && pwd -P)"
REPO="${CHARLIE_UPSTREAM_REPO:-$ROOT}"
STATE_DIR="${CHARLIE_UPSTREAM_STATE_DIR:-/var/lib/charlie-upstream}"
OVERLAY_FILE="${CHARLIE_UPSTREAM_OVERLAY_FILE:-$ROOT/scripts/charlie-upstream/charlie-overlay.txt}"
GIT_URL="${CHARLIE_UPSTREAM_GIT_URL:-$(git -C "$REPO" remote get-url upstream 2>/dev/null || printf '%s' 'https://github.com/elie222/rakazo.git')}"

mkdir -p "$STATE_DIR/logs" "$STATE_DIR/worktrees"
STATE_DIR="$(cd "$STATE_DIR" && pwd -P)"

STATUS_JSON="$STATE_DIR/status.json"
REPORT_JSON="$STATE_DIR/report.json"
REPORT_MD="$STATE_DIR/report.md"
CONFLICTS_JSON="$STATE_DIR/conflicts.json"
CANDIDATE_JSON="$STATE_DIR/candidate.json"
VALIDATION_JSON="$STATE_DIR/validation.json"
APPROVAL_FILE="${CHARLIE_UPSTREAM_APPROVAL_FILE:-$STATE_DIR/approval.json}"
MIRROR="$STATE_DIR/mirror.git"
WT_ROOT="$STATE_DIR/worktrees"

fail() {
  echo "charlie-upstream: $*" >&2
  exit 1
}

now_iso() {
  date -u +%Y-%m-%dT%H:%M:%SZ
}

iso_from_epoch() {
  node -e 'process.stdout.write(new Date(Number(process.argv[1]) * 1000).toISOString())' "$1"
}

assert_state_path() {
  case "$1" in
    "$STATE_DIR"/*) ;;
    *) fail "Refusing a path outside the state directory: $1" ;;
  esac
}

# JSON helpers use node with argv, never eval or shell string building of values.
json_get() {
  node -e '
const fs = require("fs");
const [file, key] = process.argv.slice(1);
const value = JSON.parse(fs.readFileSync(file, "utf8"))[key];
if (value !== undefined && value !== null) process.stdout.write(String(value));
' "$1" "$2"
}

json_write() {
  local file="$1"
  shift
  node -e '
const fs = require("fs");
const [file, ...pairs] = process.argv.slice(1);
if (pairs.length % 2 !== 0) process.exit(2);
const doc = {};
for (let i = 0; i < pairs.length; i += 2) doc[pairs[i]] = pairs[i + 1];
fs.writeFileSync(file, JSON.stringify(doc, null, 2) + "\n");
' "$file" "$@"
}

json_set() {
  node -e '
const fs = require("fs");
const [file, key, value] = process.argv.slice(1);
let doc = {};
try { doc = JSON.parse(fs.readFileSync(file, "utf8")); } catch {}
doc[key] = value;
fs.writeFileSync(file, JSON.stringify(doc, null, 2) + "\n");
' "$1" "$2" "$3"
}

append_step() {
  node -e '
const fs = require("fs");
const [file, name, status, detail] = process.argv.slice(1);
let doc = {};
try { doc = JSON.parse(fs.readFileSync(file, "utf8")); } catch {}
doc.schemaVersion = doc.schemaVersion || 1;
doc.steps = Array.isArray(doc.steps) ? doc.steps : [];
doc.steps.push({ name, status, detail, at: new Date().toISOString() });
doc.updatedAt = new Date().toISOString();
fs.writeFileSync(file, JSON.stringify(doc, null, 2) + "\n");
' "$REPORT_JSON" "$1" "$2" "$3"
}

render_report() {
  node -e '
const fs = require("fs");
const read = (file) => { try { return JSON.parse(fs.readFileSync(file, "utf8")); } catch { return {}; } };
const status = read(process.argv[1]);
const report = read(process.argv[2]);
const show = (object, key) => (object[key] === undefined || object[key] === null || object[key] === "" ? "-" : String(object[key]));
const lines = [
  "# Charlie upstream update",
  "",
  "- Status: " + show(status, "phase"),
  "- Last seen: " + show(status, "lastSeenTag"),
  "- Last applied: " + show(status, "lastAppliedTag"),
  "- Candidate: " + show(status, "candidateTag") + " at " + show(status, "candidate"),
  "- Validation: " + show(status, "validation"),
  "- Approval: " + show(status, "approvedBy") + " until " + show(status, "approvalExpiresAt"),
  "- Report result: " + show(report, "status"),
  "",
  "## Steps"
];
const steps = Array.isArray(report.steps) ? report.steps : [];
for (const step of steps) lines.push("- [" + step.status + "] " + step.name + ": " + step.detail);
if (steps.length === 0) lines.push("- No steps recorded yet.");
lines.push("");
fs.writeFileSync(process.argv[3], lines.join("\n"));
' "$STATUS_JSON" "$REPORT_JSON" "$REPORT_MD"
}

init_state() {
  if [[ ! -f "$STATUS_JSON" ]]; then
    json_write "$STATUS_JSON" \
      schemaVersion 1 phase idle lastSeenTag "" lastAppliedTag "" \
      candidate "" candidateTag "" validation "" approvedBy "" \
      approvalExpiresAt "" updatedAt "$(now_iso)"
  fi
  if [[ ! -f "$REPORT_JSON" ]]; then
    json_write "$REPORT_JSON" schemaVersion 1 status pending steps "" updatedAt "$(now_iso)"
  fi
  render_report
}

read_overlay() {
  OVERLAY_PATHS=()
  local line
  while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line%%#*}"
    line="$(printf '%s' "$line" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
    [[ -n "$line" ]] || continue
    line="${line%/}"
    case "$line" in
      /*|.|..|../*|*/..|*/../*|*'*'*|*'?'*|*'['*|*'\'*)
        fail "Invalid protected path in $OVERLAY_FILE: $line"
        ;;
    esac
    OVERLAY_PATHS+=("$line")
  done < "$OVERLAY_FILE"
  ((${#OVERLAY_PATHS[@]} > 0)) || fail "The protected path list is empty: $OVERLAY_FILE"
}

detect_tag() {
  local api="${CHARLIE_UPSTREAM_API_URL:-https://api.github.com/repos/elie222/rakazo/releases/latest}"
  local raw="$STATE_DIR/releases.json"
  if [[ -f "$api" ]]; then
    cp -- "$api" "$raw"
  elif [[ "$api" == file://* ]]; then
    cp -- "${api#file://}" "$raw"
  elif [[ "$api" == http://* || "$api" == https://* ]]; then
    curl --fail --silent --show-error --location --output "$raw" "$api" ||
      fail "Could not read the release feed"
  else
    fail "Unsupported release feed: use a local JSON file, file:// path or http(s) URL"
  fi
  DETECTED_TAG="$(node -e '
const fs = require("fs");
const data = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
const list = Array.isArray(data) ? data : [data];
const stable = list.filter((release) => release && release.draft !== true && release.prerelease !== true &&
  typeof release.tag_name === "string" && /^v[0-9]+\.[0-9]+\.[0-9]+$/.test(release.tag_name));
const parts = (tag) => tag.slice(1).split(".").map(Number);
stable.sort((a, b) => {
  const left = parts(a.tag_name);
  const right = parts(b.tag_name);
  for (let i = 0; i < 3; i += 1) if (left[i] !== right[i]) return right[i] - left[i];
  return 0;
});
if (stable.length > 0) process.stdout.write(stable[0].tag_name);
' "$raw")"
}

ensure_mirror() {
  if [[ ! -f "$MIRROR/HEAD" ]]; then
    git clone --quiet --bare --local "$REPO" "$MIRROR" ||
      fail "Could not mirror the Charlie repository into the state directory"
  else
    git -C "$MIRROR" fetch --quiet --no-tags "$REPO" "refs/heads/main:refs/heads/main" ||
      fail "Could not refresh main in the state-directory mirror"
  fi
}

# Returns 1 when the tag is not contained, 2 when it could not be fetched.
tag_contained() {
  git -C "$MIRROR" fetch --quiet --no-tags "$GIT_URL" "refs/tags/$1" || return 2
  TAG_COMMIT="$(git -C "$MIRROR" rev-parse -q --verify 'FETCH_HEAD^{commit}')" || return 2
  git -C "$MIRROR" merge-base --is-ancestor "$TAG_COMMIT" refs/heads/main
}

cmd_check() {
  init_state
  detect_tag
  if [[ -z "$DETECTED_TAG" ]]; then
    json_set "$STATUS_JSON" lastSeenTag ""
    json_set "$STATUS_JSON" phase no-stable-release
    append_step check ok "No stable vX.Y.Z release found"
    echo "No stable Rakazo release found."
    render_report
    return 0
  fi
  json_set "$STATUS_JSON" lastSeenTag "$DETECTED_TAG"
  ensure_mirror
  if tag_contained "$DETECTED_TAG"; then
    json_set "$STATUS_JSON" phase already-contained
    append_step check ok "$DETECTED_TAG is already contained in main"
    echo "$DETECTED_TAG is already contained in main."
  else
    local rc=$?
    ((rc == 1)) || fail "Could not fetch tag $DETECTED_TAG from $GIT_URL"
    json_set "$STATUS_JSON" phase detected
    append_step check ok "Detected stable release $DETECTED_TAG"
    echo "Detected stable release $DETECTED_TAG."
  fi
  render_report
}

prepare_worktree() {
  local sha="$1" worktree
  worktree="$(mktemp -d "$WT_ROOT/prepare.XXXXXX")"
  rmdir "$worktree"
  git -C "$MIRROR" worktree add --quiet --detach "$worktree" "$sha" ||
    fail "Could not create a temporary worktree at $sha"
  CANDIDATE_WORKTREE="$worktree"
}

cmd_prepare() {
  init_state
  ensure_mirror
  read_overlay
  detect_tag
  [[ -n "$DETECTED_TAG" ]] || { echo "No stable release to prepare."; return 0; }
  local tag="$DETECTED_TAG" base candidate branch upstream rc conflicts log
  if tag_contained "$tag"; then
    json_set "$STATUS_JSON" phase already-contained
    append_step prepare skipped "$tag is already contained in main"
    echo "$tag is already contained in main; nothing to prepare."
    render_report
    return 0
  else
    rc=$?
    ((rc == 1)) || fail "Could not fetch tag $tag from $GIT_URL"
  fi
  upstream="$TAG_COMMIT"
  branch="automation/upstream-$tag"

  if git -C "$MIRROR" show-ref --verify --quiet "refs/heads/$branch"; then
    candidate="$(git -C "$MIRROR" rev-parse "$branch")"
    CANDIDATE_WORKTREE="$(json_get "$CANDIDATE_JSON" worktree 2>/dev/null || true)"
    if [[ -z "$CANDIDATE_WORKTREE" || "$CANDIDATE_WORKTREE" != "$STATE_DIR"/* || ! -d "$CANDIDATE_WORKTREE" ]]; then
      prepare_worktree "$candidate"
      json_set "$CANDIDATE_JSON" worktree "$CANDIDATE_WORKTREE"
    fi
    json_set "$STATUS_JSON" candidate "$candidate"
    json_set "$STATUS_JSON" candidateTag "$tag"
    json_set "$STATUS_JSON" phase prepared
    append_step prepare ok "Reused candidate $candidate on $branch"
    echo "Candidate $candidate already prepared for $tag on $branch. No deployment."
    render_report
    return 0
  fi

  base="$(git -C "$MIRROR" rev-parse refs/heads/main)"
  log="$STATE_DIR/logs/prepare-$tag.log"
  : > "$log"
  prepare_worktree "$base"

  set +e
  git -C "$CANDIDATE_WORKTREE" -c user.name="Charlie upstream sync" \
    -c user.email="charlie-upstream@example.invalid" \
    merge --no-ff --no-commit "$upstream" >>"$log" 2>&1
  rc=$?
  set -e
  if ((rc != 0)) && ! git -C "$CANDIDATE_WORKTREE" rev-parse -q --verify MERGE_HEAD >/dev/null; then
    fail "Merge of $tag did not start; see $log"
  fi

  local path
  for path in "${OVERLAY_PATHS[@]}"; do
    if git -C "$CANDIDATE_WORKTREE" cat-file -e "$base:$path" 2>/dev/null; then
      git -C "$CANDIDATE_WORKTREE" restore --source="$base" --staged --worktree -- "$path" ||
        fail "Could not restore protected path $path"
    else
      git -C "$CANDIDATE_WORKTREE" rm -r -f --ignore-unmatch --cached -- "$path" >/dev/null 2>&1 || true
      if [[ -e "$CANDIDATE_WORKTREE/$path" ]]; then
        rm -rf -- "$CANDIDATE_WORKTREE/$path"
      fi
    fi
  done

  conflicts="$(git -C "$CANDIDATE_WORKTREE" diff --name-only --diff-filter=U)"
  if [[ -n "$conflicts" ]]; then
    json_write "$CONFLICTS_JSON" tag "$tag" base "$base" upstream "$upstream" conflicts "$conflicts" log "$log"
    json_set "$STATUS_JSON" phase conflict
    json_set "$REPORT_JSON" status fail
    append_step prepare failed "Unresolved conflicts for $tag; no candidate was committed"
    render_report
    {
      echo "Unresolved conflicts while merging $tag:"
      printf '%s\n' "$conflicts"
      echo "Protected paths were restored from $base. Details: $log"
    } >&2
    git -C "$MIRROR" worktree remove --force "$CANDIDATE_WORKTREE" >/dev/null 2>&1 || true
    exit 1
  fi

  git -C "$CANDIDATE_WORKTREE" -c user.name="Charlie upstream sync" \
    -c user.email="charlie-upstream@example.invalid" \
    commit -m "Merge upstream $tag for owner review" >>"$log" 2>&1 ||
    fail "Could not commit the candidate; see $log"
  candidate="$(git -C "$CANDIDATE_WORKTREE" rev-parse HEAD)"
  git -C "$CANDIDATE_WORKTREE" branch "$branch" "$candidate" ||
    fail "Could not create $branch"
  git -C "$CANDIDATE_WORKTREE" diff --exit-code "$base" "$candidate" -- "${OVERLAY_PATHS[@]}" >/dev/null ||
    fail "A protected Charlie path changed in the candidate"

  json_write "$CANDIDATE_JSON" \
    tag "$tag" base "$base" upstream "$upstream" candidate "$candidate" \
    branch "$branch" worktree "$CANDIDATE_WORKTREE" preparedAt "$(now_iso)"
  json_set "$STATUS_JSON" candidate "$candidate"
  json_set "$STATUS_JSON" candidateTag "$tag"
  json_set "$STATUS_JSON" phase prepared
  json_set "$REPORT_JSON" status pass
  append_step prepare ok "Committed candidate $candidate on $branch with protected paths preserved"
  render_report
  echo "Prepared candidate $candidate for $tag on $branch. No deployment."
  echo "After review: git -C $REPO fetch $MIRROR refs/heads/$branch && git -C $REPO merge --ff-only FETCH_HEAD"
}

run_validation_step() {
  local log="$1" name="$2"
  shift 2
  printf '\n== %s: %s ==\n' "$name" "$*" >>"$log"
  set +e
  (cd "$CANDIDATE_WORKTREE" && "$@") 2>&1 | tee -a "$log"
  local rc="${PIPESTATUS[0]}"
  set -e
  if ((rc == 0)); then
    append_step "validate:$name" ok "exit 0"
  else
    append_step "validate:$name" failed "exit $rc"
    VALIDATION_FAILED=1
  fi
}

run_if_ok() {
  local log="$1"
  shift
  if ((VALIDATION_FAILED == 0)); then
    run_validation_step "$log" "$@"
  fi
}

cmd_validate() {
  init_state
  local tag candidate worktree log final
  tag="$(json_get "$CANDIDATE_JSON" tag)" || fail "No prepared candidate to validate"
  candidate="$(json_get "$CANDIDATE_JSON" candidate)"
  worktree="$(json_get "$CANDIDATE_JSON" worktree)"
  assert_state_path "$worktree"
  [[ -d "$worktree" ]] || fail "Candidate worktree is missing; prepare the candidate again"
  CANDIDATE_WORKTREE="$worktree"
  log="$STATE_DIR/logs/validate-$tag.log"
  : > "$log"
  VALIDATION_FAILED=0

  if [[ -n "${CHARLIE_UPSTREAM_VALIDATE_COMMAND:-}" ]]; then
    local -a override=()
    read -r -a override <<< "$CHARLIE_UPSTREAM_VALIDATE_COMMAND"
    ((${#override[@]} > 0)) || fail "CHARLIE_UPSTREAM_VALIDATE_COMMAND is empty"
    run_validation_step "$log" override "${override[@]}"
  else
    local -a focused_tests=(
      apps/web/src/pages/auth/Auth.test.tsx
      packages/core/src/deployment/self-update.test.ts
    )
    run_if_ok "$log" install pnpm install --frozen-lockfile
    run_if_ok "$log" audit pnpm audit
    run_if_ok "$log" checks pnpm checks
    run_if_ok "$log" check pnpm check
    run_if_ok "$log" build pnpm build
    run_if_ok "$log" vitest pnpm exec vitest run "${focused_tests[@]}"
  fi

  if ((VALIDATION_FAILED == 0)); then final=pass; else final=fail; fi
  json_write "$VALIDATION_JSON" \
    status "$final" tag "$tag" candidate "$candidate" log "$log" updatedAt "$(now_iso)"
  json_set "$STATUS_JSON" validation "$final"
  append_step validate "$final" "Validation for $tag at $candidate finished with $final; log: $log"
  render_report
  [[ "$final" == pass ]] || { echo "Validation failed; see $log" >&2; exit 1; }
  echo "Validation passed for $tag at $candidate."
}

cmd_approve() {
  init_state
  local sha="${1:-}"
  (($# > 0)) && shift || true
  local approved_by=""
  while (($# > 0)); do
    case "$1" in
      --approved-by)
        (($# >= 2)) || fail "Usage: approve <candidate sha> [--approved-by LABEL]"
        approved_by="$2"
        shift 2
        ;;
      *) fail "Usage: approve <candidate sha> [--approved-by LABEL]" ;;
    esac
  done
  [[ "$sha" =~ ^[0-9a-f]{40}$ ]] || fail "Usage: approve <candidate sha> [--approved-by LABEL]"

  local candidate tag
  candidate="$(json_get "$CANDIDATE_JSON" candidate)" || fail "No prepared candidate to approve"
  tag="$(json_get "$CANDIDATE_JSON" tag)"
  [[ "$sha" == "$candidate" ]] || fail "Approval SHA does not match the prepared candidate"
  approved_by="${approved_by:-${CHARLIE_UPSTREAM_APPROVED_BY:-owner}}"
  [[ "$approved_by" =~ ^[A-Za-z0-9._-]+$ ]] || fail "Approved-by must be a short label without personal data"

  echo "Type: APPROVE UPDATE $sha"
  local phrase
  if ! IFS= read -r phrase; then
    fail "Approval cancelled"
  fi
  [[ "$phrase" == "APPROVE UPDATE $sha" ]] || fail "Approval phrase did not match the candidate"

  local ttl="${CHARLIE_UPSTREAM_APPROVAL_TTL_SECONDS:-1800}"
  [[ "$ttl" =~ ^[0-9]+$ ]] || fail "Approval lifetime must be a number of seconds"
  local now expires tmp
  now="$(date -u +%s)"
  expires=$((now + ttl))
  tmp="$APPROVAL_FILE.tmp.$$"
  json_write "$tmp" \
    candidate "$sha" tag "$tag" approvedBy "$approved_by" \
    approvedAt "$(iso_from_epoch "$now")" \
    expiresAt "$(iso_from_epoch "$expires")" expiresAtEpoch "$expires" ||
    { rm -f -- "$tmp"; fail "Could not write the approval"; }
  chmod 600 "$tmp"
  mv -f -- "$tmp" "$APPROVAL_FILE"
  chmod 600 "$APPROVAL_FILE"

  json_set "$STATUS_JSON" approvedBy "$approved_by"
  json_set "$STATUS_JSON" approvalExpiresAt "$(iso_from_epoch "$expires")"
  append_step approve ok "Owner approved candidate $sha for $tag"
  render_report
  echo "Approval recorded for $tag until $(iso_from_epoch "$expires"). No deployment."
}

require_main_at_candidate() {
  local wanted="$1"
  MAIN_DIR="${CHARLIE_UPSTREAM_MAIN_CHECKOUT:-$REPO}"
  if [[ -d "$MAIN_DIR/.git" || -f "$MAIN_DIR/.git" ]] &&
    [[ "$(git -C "$MAIN_DIR" rev-parse --is-bare-repository 2>/dev/null || printf '%s' true)" == false ]]; then
    [[ "$(git -C "$MAIN_DIR" branch --show-current)" == main ]] ||
      fail "Apply requires the main branch in $MAIN_DIR"
    [[ -z "$(git -C "$MAIN_DIR" status --porcelain)" ]] ||
      fail "Apply requires a clean main checkout in $MAIN_DIR"
    [[ "$(git -C "$MAIN_DIR" rev-parse HEAD)" == "$wanted" ]] ||
      fail "main is not at the approved candidate $wanted"
  else
    [[ "$(git -C "$MAIN_DIR" rev-parse refs/heads/main)" == "$wanted" ]] ||
      fail "main is not at the approved candidate $wanted"
  fi
}

consume_approval() {
  [[ -f "$APPROVAL_FILE" ]] || return 0
  local consumed="$APPROVAL_FILE.consumed.$(date -u +%Y%m%dT%H%M%SZ)"
  mv -f -- "$APPROVAL_FILE" "$consumed" || fail "Could not consume the used approval"
}

cmd_apply() {
  init_state
  local candidate tag base approval_sha approval_tag validation validation_sha validation_tag
  local expires approval_by log rc
  [[ -f "$APPROVAL_FILE" ]] || fail "No approval is on file; approval is required for every update"
  candidate="$(json_get "$CANDIDATE_JSON" candidate)" || fail "No prepared candidate to apply"
  tag="$(json_get "$CANDIDATE_JSON" tag)"
  base="$(json_get "$CANDIDATE_JSON" base)"

  approval_sha="$(json_get "$APPROVAL_FILE" candidate)" || fail "The approval has no candidate SHA"
  approval_tag="$(json_get "$APPROVAL_FILE" tag)" || fail "The approval has no tag"
  [[ "$approval_sha" == "$candidate" && "$approval_tag" == "$tag" ]] ||
    fail "The approval is for a different candidate or tag"

  validation="$(json_get "$VALIDATION_JSON" status 2>/dev/null || true)"
  [[ "$validation" == pass ]] || fail "Validation is not green for this candidate"
  validation_sha="$(json_get "$VALIDATION_JSON" candidate)"
  validation_tag="$(json_get "$VALIDATION_JSON" tag)"
  [[ "$validation_sha" == "$candidate" && "$validation_tag" == "$tag" ]] ||
    fail "The green validation is for a different candidate"

  expires="$(json_get "$APPROVAL_FILE" expiresAtEpoch)" || fail "The approval has no expiry"
  [[ "$expires" =~ ^[0-9]+$ ]] || fail "The approval expiry is invalid"
  local now
  now="$(date -u +%s)"
  if ((now >= expires)); then
    json_set "$STATUS_JSON" phase approval-expired
    json_set "$REPORT_JSON" status fail
    append_step apply failed "Approval for $candidate expired before apply"
    render_report
    fail "The approval has expired; no deployment was attempted"
  fi
  approval_by="$(json_get "$APPROVAL_FILE" approvedBy)"

  require_main_at_candidate "$candidate"
  log="$STATE_DIR/logs/apply-$tag.log"
  : > "$log"
  append_step apply ok "Preflight passed for $candidate approved by $approval_by; starting deploy"

  local -a deploy_args=() rollback_args=()
  local i
  if [[ -n "${CHARLIE_DEPLOY_COMMAND:-}" ]]; then
    read -r -a deploy_args <<< "$CHARLIE_DEPLOY_COMMAND"
  else
    deploy_args=("$REPO/scripts/deploy-charlie-server.sh" --approved-by-owner "$candidate")
  fi
  ((${#deploy_args[@]} > 0)) || fail "The deploy command is empty"
  if [[ -n "${CHARLIE_ROLLBACK_COMMAND:-}" ]]; then
    read -r -a rollback_args <<< "$CHARLIE_ROLLBACK_COMMAND"
  else
    rollback_args=("$REPO/scripts/deploy-charlie-server.sh" --approved-by-owner "$base")
  fi
  ((${#rollback_args[@]} > 0)) || fail "The rollback command is empty"
  # {sha} and {base} are argv token substitutions, never shell evaluation.
  for i in "${!deploy_args[@]}"; do
    case "${deploy_args[$i]}" in
      '{sha}') deploy_args[$i]="$candidate" ;;
      '{base}') deploy_args[$i]="$base" ;;
    esac
  done
  for i in "${!rollback_args[@]}"; do
    case "${rollback_args[$i]}" in
      '{sha}') rollback_args[$i]="$candidate" ;;
      '{base}') rollback_args[$i]="$base" ;;
    esac
  done

  set +e
  (cd "$MAIN_DIR" && "${deploy_args[@]}") 2>&1 | tee -a "$log"
  rc="${PIPESTATUS[0]}"
  set -e

  if ((rc == 0)); then
    append_step deploy ok "Deployed $tag at $candidate"
    json_set "$STATUS_JSON" lastAppliedTag "$tag"
    json_set "$STATUS_JSON" phase applied
    json_set "$REPORT_JSON" status pass
    consume_approval
    render_report
    echo "Applied $tag at $candidate."
    return 0
  fi

  append_step deploy failed "Deploy failed with exit $rc; restoring revision $base"
  if [[ -d "$MAIN_DIR/.git" || -f "$MAIN_DIR/.git" ]] &&
    [[ "$(git -C "$MAIN_DIR" rev-parse --is-bare-repository 2>/dev/null || printf '%s' true)" == false ]]; then
    git -C "$MAIN_DIR" reset --hard "$base" >>"$log" 2>&1 ||
      append_step rollback failed "Could not restore main to $base"
  else
    git -C "$MAIN_DIR" branch -f main "$base" >>"$log" 2>&1 ||
      append_step rollback failed "Could not restore main to $base"
  fi

  set +e
  (cd "$MAIN_DIR" && "${rollback_args[@]}") 2>&1 | tee -a "$log"
  rc="${PIPESTATUS[0]}"
  set -e
  if ((rc == 0)); then
    append_step rollback ok "Redeployed previous revision $base"
  else
    append_step rollback failed "Rollback deploy failed with exit $rc"
  fi
  json_set "$STATUS_JSON" phase rolled-back
  json_set "$REPORT_JSON" status fail
  consume_approval
  render_report
  echo "Deploy of $tag failed; previous revision $base was restored. See $log" >&2
  exit 1
}

cmd_report() {
  local format="${1:-markdown}"
  [[ "$format" == markdown || "$format" == json ]] || fail "Usage: report [markdown|json]"
  init_state
  if [[ "$format" == json ]]; then
    cat "$REPORT_JSON"
  else
    cat "$REPORT_MD"
  fi
}

usage() {
  cat >&2 <<'EOF'
Usage: charlie-upstream-pipeline {check|prepare|validate|approve|apply|report [markdown|json]}
  check     Detect the latest stable upstream tag and record the last seen tag.
  prepare   Merge into a temporary worktree, restore Charlie paths, commit a candidate.
  validate  Run install, audit, checks, check, build and focused tests on the candidate.
  approve   Require the phrase APPROVE UPDATE <sha> and record a short-lived approval.
  apply     Deploy only a clean main at the approved, validated candidate; roll back on failure.
  report    Print the markdown or JSON summary from the state directory.
EOF
  exit 2
}

command="${1:-}"
(($# > 0)) && shift || true
case "$command" in
  check) cmd_check "$@" ;;
  prepare) cmd_prepare "$@" ;;
  validate) cmd_validate "$@" ;;
  approve) cmd_approve "$@" ;;
  apply) cmd_apply "$@" ;;
  report) cmd_report "$@" ;;
  *) usage ;;
esac
