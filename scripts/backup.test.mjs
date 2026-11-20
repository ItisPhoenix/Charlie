import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync, copyFileSync, existsSync, mkdtempSync, mkdirSync, readFileSync,
  readdirSync, rmSync, symlinkSync, writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const script = fileURLToPath(new URL("./backup.sh", import.meta.url));

function fixture(t, { withData = true } = {}) {
  const root = mkdtempSync(path.join(os.tmpdir(), "charlie-backup-test-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(path.join(root, "scripts"));
  mkdirSync(path.join(root, "infra/compose"), { recursive: true });
  copyFileSync(script, path.join(root, "scripts/backup.sh"));
  if (withData) {
    mkdirSync(path.join(root, "data"));
    writeFileSync(path.join(root, "data", "important.txt"), "MUST-KEEP");
  }
  const bin = path.join(root, "test-bin");
  mkdirSync(bin);
  const docker = path.join(bin, "docker");
  writeFileSync(docker, `#!/bin/sh
if [ "\$BACKUP_TEST_FAIL_DB" = "1" ]; then
  echo "simulated database failure" >&2
  exit 21
fi
if [ "\$BACKUP_TEST_EMPTY_DB" = "1" ]; then exit 0; fi
printf '%s\\n' "DUMP-\$BACKUP_TEST_DB_VERSION"
`);
  chmodSync(docker, 0o700);
  const tar = path.join(bin, "tar");
  writeFileSync(tar, `#!/bin/sh
if [ "\$BACKUP_TEST_FAIL_TAR" = "1" ]; then
  echo "simulated archive failure" >&2
  exit 27
fi
exec /usr/bin/tar "\$@"
`);
  chmodSync(tar, 0o700);

  const run = (stamp, extraEnv = {}) => spawnSync(
    "bash", [path.join(root, "scripts/backup.sh"), stamp],
    {
      cwd: root, encoding: "utf8",
      env: {
        ...process.env,
        BACKUP_TEST_DB_VERSION: "v1",
        BACKUP_TEST_FAIL_DB: "0",
        BACKUP_TEST_FAIL_TAR: "0",
        BACKUP_TEST_EMPTY_DB: "0",
        RAKAZO_BACKUP_SKIP_HOMES: "0",
        PATH: bin + ":" + process.env.PATH,
        ...extraEnv,
      },
    },
  );
  return { root, run, bin };
}

import { statSync as requireStat } from "node:fs";

test("backup publishes complete database and homes snapshot atomically", (t) => {
  const { root, run } = fixture(t);
  const result = run("first");
  assert.equal(result.status, 0, result.stderr);
  const out = path.join(root, "backups/first");
  assert.equal(readFileSync(path.join(out, "rakazo.sql"), "utf8"), "DUMP-v1\\n");
  const listing = spawnSync("/usr/bin/tar", ["-tzf", path.join(out, "homes.tgz")], {
    encoding: "utf8",
  });
  assert.equal(listing.status, 0, listing.stderr);
  assert.match(listing.stdout, /data\/important\.txt/);
  assert.equal(requireStat(path.join(out, "rakazo.sql")).mode & 0o777, 0o600);
  assert.equal(requireStat(path.join(out, "homes.tgz")).mode & 0o777, 0o600);
  assert.equal(requireStat(out).mode & 0o777, 0o700);
});

test("failed pg_dump leaves earlier snapshots untouched and removes staging", (t) => {
  const { root, run } = fixture(t);
  assert.equal(run("good").status, 0);
  const before = readFileSync(path.join(root, "backups/good/rakazo.sql"));
  const failed = run("bad", { BACKUP_TEST_FAIL_DB: "1", BACKUP_TEST_DB_VERSION: "v2" });
  assert.notEqual(failed.status, 0);
  assert.deepEqual(readFileSync(path.join(root, "backups/good/rakazo.sql")), before);
  assert.equal(existsSync(path.join(root, "backups/bad")), false);
  assert.equal(existsSync(path.join(root, "backups/.pending/bad")), false);
});

test("archive failure does not publish partial backup or replace prior snapshot", (t) => {
  const { root, run } = fixture(t);
  assert.equal(run("safe").status, 0);
  const failed = run("archive-failed", { BACKUP_TEST_FAIL_TAR: "1" });
  assert.notEqual(failed.status, 0);
  assert.equal(existsSync(path.join(root, "backups/safe/homes.tgz")), true);
  assert.equal(existsSync(path.join(root, "backups/archive-failed")), false);
  assert.equal(existsSync(path.join(root, "backups/.pending/archive-failed")), false);
});

test("duplicate backup stamp must not overwrite even a successful previous result", (t) => {
  const { root, run } = fixture(t);
  assert.equal(run("preserve").status, 0);
  const expected = readFileSync(path.join(root, "backups/preserve/rakazo.sql"));
  const second = run("preserve", { BACKUP_TEST_DB_VERSION: "v2" });
  assert.notEqual(second.status, 0);
  assert.match(second.stderr, /already exists/);
  assert.deepEqual(readFileSync(path.join(root, "backups/preserve/rakazo.sql")), expected);
});

test("missing data folder requires an explicit database-only backup", (t) => {
  const { root, run } = fixture(t, { withData: false });
  assert.notEqual(run("no-data").status, 0);
  assert.equal(existsSync(path.join(root, "backups/no-data")), false);
  const accepted = run("only-db", { RAKAZO_BACKUP_SKIP_HOMES: "1" });
  assert.equal(accepted.status, 0, accepted.stderr);
  assert.equal(existsSync(path.join(root, "backups/only-db/rakazo.sql")), true);
});

test("refuses symlinked backup root and empty dumps", (t) => {
  const { root, run } = fixture(t);
  const elsewhere = path.join(root, "elsewhere");
  mkdirSync(elsewhere);
  symlinkSync(elsewhere, path.join(root, "backups"));
  assert.notEqual(run("symlinked").status, 0);
  rmSync(path.join(root, "backups"));
  const empty = run("empty-dump", { BACKUP_TEST_EMPTY_DB: "1" });
  assert.notEqual(empty.status, 0);
  assert.equal(existsSync(path.join(root, "backups/empty-dump")), false);
});

test("rejects reserved backup stamps", (t) => {
  const { run } = fixture(t);
  for (const stamp of [".", "..", ".pending", "x/y"]) {
    assert.notEqual(run(stamp).status, 0);
  }
});
