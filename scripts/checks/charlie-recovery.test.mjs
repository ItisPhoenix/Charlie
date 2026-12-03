import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, test } from "node:test";

const repoRoot = path.resolve(import.meta.dirname, "../..");
const temporaryDirectories = [];
after(() => {
  for (const directory of temporaryDirectories.splice(0)) {
    rmSync(directory, { recursive: true, force: true });
  }
});

function write(file, content, mode) {
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(file, content);
  if (mode) chmodSync(file, mode);
}
function git(cwd, ...args) {
  return execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
}

function fixture(name) {
  const root = mkdtempSync(path.join(os.tmpdir(), `charlie-recovery-${name}-`));
  temporaryDirectories.push(root);
  for (const script of ["scripts/deploy-charlie-server.sh", "scripts/charlie-recovery.sh"]) {
    write(path.join(root, script), readFileSync(path.join(repoRoot, script)));
  }
  write(path.join(root, ".env"), "COMPOSE_PROJECT_NAME=charlie\n");
  write(path.join(root, "fake-home.txt"), "synthetic bot home\n");
  write(
    path.join(root, ".gitignore"),
    "bin/\nbackups/\ndeploy-state/\nrecovery-state/\ncommands.log\n",
  );
  git(root, "init", "-q", "-b", "main");
  git(root, "config", "user.name", "Example");
  git(root, "config", "user.email", "example@example.test");
  git(root, "add", ".env", ".gitignore", "fake-home.txt", "scripts");
  git(root, "commit", "-qm", "fixture");
  const sha = git(root, "rev-parse", "HEAD");

  const bin = path.join(root, "bin");
  const commands = path.join(root, "commands.log");
  write(
    path.join(bin, "docker"),
    `#!/usr/bin/env bash
echo "$*" >> "${commands}"
case "$*" in
  *"logs "*) echo "database system is ready to accept connections"; echo "database system is ready to accept connections" ;;
  *"config --quiet"*) exit 0 ;;
  *"ps -q "*) echo "container-\${@: -1}" ;;
  *"image inspect --format"*"RepoTags"*) echo '["charlie/app:old"]' ;;
  *"inspect --format"*".Image"*) echo "sha256:old-image" ;;
  *"inspect --format"*"revision"*) echo "\${STUB_REVISION:-oldsha}" ;;
  *"exec -T api node -e"*) [[ "\${STUB_FAIL_HEALTH:-0}" != 1 ]] ;;
  *"exec -T postgres"*) echo 3 ;;
  *"exec -i "*"pg_restore"*) cat >/dev/null ;;
  *"exec "*"pg_isready"*) exit 0 ;;
  *"exec "*"psql"*) echo 3 ;;
  *"build "*) exit 0 ;;
  *"up -d "*) [[ "\${STUB_FAIL_UP:-0}" != 1 ]] ;;
  *"run --rm -i --network none"*) cat >/dev/null ;;
  *"network create"*) exit 0 ;;
  *"run -d "*) echo scratch-container ;;
  *"rm -f "*) exit 0 ;;
  *"network rm "*) exit 0 ;;
  *) exit 0 ;;
esac
`,
    0o755,
  );
  write(
    path.join(bin, "curl"),
    `#!/usr/bin/env bash\necho "$*" >> "${commands}"\nexit \${STUB_FAIL_CURL:-0}\n`,
    0o755,
  );
  write(
    path.join(bin, "backup-stub"),
    `#!/usr/bin/env bash
set -euo pipefail
echo "backup" >> "${commands}"
stamp="20261203T000000Z"
dir="\${CHARLIE_BACKUP_ROOT}/$stamp"
mkdir -p "$dir"
printf 'synthetic dump\\n' >"$dir/rakazo.dump"
tar -czf "$dir/appdata.tgz" -C "${root}" fake-home.txt
(cd "$dir" && sha256sum rakazo.dump appdata.tgz > SHA256SUMS)
`,
    0o755,
  );
  return { root, bin, commands, sha };
}

function run(root, bin, script, args, env = {}) {
  return spawnSync("bash", [path.join(root, script), ...args], {
    cwd: root,
    encoding: "utf8",
    env: {
      ...process.env,
      PATH: `${bin}:${process.env.PATH}`,
      CHARLIE_DEPLOY_STATE_DIR: path.join(root, "deploy-state"),
      CHARLIE_RECOVERY_STATE_DIR: path.join(root, "recovery-state"),
      CHARLIE_BACKUP_ROOT: path.join(root, "backups"),
      CHARLIE_BACKUP_COMMAND: path.join(bin, "backup-stub"),
      ...env,
    },
  });
}

test("deployment backs up first, records the previous images and reports health", () => {
  const { root, bin, commands, sha } = fixture("healthy");
  const result = run(root, bin, "scripts/deploy-charlie-server.sh", ["--approved-by-owner", sha], {
    STUB_REVISION: sha,
  });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  const log = readFileSync(path.join(root, "deploy-state/deploy.log"), "utf8");
  const calls = readFileSync(commands, "utf8").split("\n");
  assert.ok(log.includes("Taking and verifying a pre-deployment backup"));
  assert.ok(log.includes("Charlie deployment healthy at commit"));
  assert.ok(calls.indexOf("backup") < calls.findIndex((line) => line.includes(" build ")));
  const status = JSON.parse(readFileSync(path.join(root, "deploy-state/status.json"), "utf8"));
  assert.equal(status.status, "healthy");
  const state = JSON.parse(
    readFileSync(path.join(root, "deploy-state", readdirSyncFiles(root, "deploy-state")), "utf8"),
  );
  assert.equal(typeof state.previousRevision, "string");
  assert.equal(state.previousImages.length, 4);
});

test("failed health checks restore the previous images and report rollback", () => {
  const { root, bin, commands, sha } = fixture("rollback");
  const result = run(root, bin, "scripts/deploy-charlie-server.sh", ["--approved-by-owner", sha], {
    STUB_FAIL_HEALTH: "1",
  });
  assert.notEqual(result.status, 0);
  const calls = readFileSync(commands, "utf8").split("\n");
  assert.ok(
    calls.some((line) => line.startsWith("tag ")),
    "previous images were re-tagged",
  );
  assert.ok(
    calls.some((line) => line.includes("up -d --no-build")),
    "previous images were restarted",
  );
  const status = JSON.parse(readFileSync(path.join(root, "deploy-state/status.json"), "utf8"));
  assert.equal(status.status, "rolled-back");
  const state = JSON.parse(
    readFileSync(path.join(root, "deploy-state", readdirSyncFiles(root, "deploy-state")), "utf8"),
  );
  assert.equal(state.previousRevision, "oldsha");
});

test("recovery backup verifies checksums and an isolated restore drill compares table counts", () => {
  const { root, bin } = fixture("restore");
  const backup = run(root, bin, "scripts/charlie-recovery.sh", ["backup"]);
  assert.equal(backup.status, 0, backup.stderr);
  const status = JSON.parse(readFileSync(path.join(root, "recovery-state/status.json"), "utf8"));
  assert.equal(status.status, "backup-ok");
  assert.match(status.snapshot, /[0-9]{8}T[0-9]{6}Z/);

  const drill = run(root, bin, "scripts/charlie-recovery.sh", ["restore-test", status.snapshot]);
  assert.equal(drill.status, 0, drill.stderr);
  const drillStatus = JSON.parse(
    readFileSync(path.join(root, "recovery-state/status.json"), "utf8"),
  );
  assert.equal(drillStatus.status, "restore-tested");
  const log = readFileSync(path.join(root, "recovery-state/recovery.log"), "utf8");
  assert.ok(log.includes("source_tables=3 restored_tables=3"));
  assert.ok(log.includes("Restore drill passed"));
});

test("production restore refuses to run without explicit owner confirmation", () => {
  const { root, bin } = fixture("confirm");
  const result = run(root, bin, "scripts/charlie-recovery.sh", ["restore"]);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /RESTORE CHARLIE/);
});

function readdirSyncFiles(root, directory) {
  // The single state file is the one ending in .json that is not status.json.
  return readdirSync(path.join(root, directory))
    .filter((name) => name.endsWith(".json") && name !== "status.json")
    .sort()[0];
}
