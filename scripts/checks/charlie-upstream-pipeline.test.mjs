import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, sep } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

// Synthetic tag used only by these offline fixtures. It is never published.
const TAG = "v0.19.0";
const PIPELINE = fileURLToPath(new URL("../charlie-upstream/pipeline.sh", import.meta.url));
const OVERLAY = join(dirname(PIPELINE), "charlie-overlay.txt");
const PATH = process.env.PATH || "/usr/bin:/bin";

function git(args, cwd, env, { allowFailure = false } = {}) {
  const result = spawnSync("git", args, { cwd, env, encoding: "utf8" });
  if (!allowFailure) {
    assert.equal(result.status, 0, `git ${args.join(" ")} failed: ${result.stderr}`);
  }
  return result;
}

function readJson(file) {
  return JSON.parse(readFileSync(file, "utf8"));
}

function scenario(t, { conflict = false } = {}) {
  const root = mkdtempSync(join(tmpdir(), "charlie-upstream-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));

  const stateDir = join(root, "state");
  const repo = join(stateDir, "repo.git");
  const mirror = join(stateDir, "mirror.git");
  const fixtures = join(stateDir, "fixtures");
  const stubs = join(root, "stubs");
  const deployLog = join(stateDir, "deploy.log");
  const rollbackLog = join(stateDir, "rollback.log");
  for (const dir of [stateDir, fixtures, stubs]) mkdirSync(dir, { recursive: true });

  const setupEnv = {
    PATH,
    HOME: root,
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_AUTHOR_NAME: "Charlie fixture",
    GIT_AUTHOR_EMAIL: "fixture@example.invalid",
    GIT_COMMITTER_NAME: "Charlie fixture",
    GIT_COMMITTER_EMAIL: "fixture@example.invalid",
  };
  git(["init", "--bare", "--initial-branch=main", repo], root, setupEnv);

  const seed = join(root, "seed");
  mkdirSync(seed);
  git(["init", "--initial-branch=main"], seed, setupEnv);
  git(["config", "user.name", "Charlie fixture"], seed, setupEnv);
  git(["config", "user.email", "fixture@example.invalid"], seed, setupEnv);

  const put = (relative, contents) => {
    const file = join(seed, relative);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, contents);
  };
  put("README.md", "# Charlie\n");
  put(".github/workflows/charlie.yml", "name: charlie\n");
  put(".github/upstream-workflows/keep.yml", "name: kept\n");
  put("apps/web/src/pages/auth/Auth.tsx", "charlie auth\n");
  put("docs/UPDATES.md", "charlie updates\n");
  put("app.txt", "base app\n");
  git(["add", "-A"], seed, setupEnv);
  git(["commit", "-qm", "charlie base"], seed, setupEnv);
  git(["remote", "add", "upstream", repo], seed, setupEnv);
  git(["push", "-q", "upstream", "main"], seed, setupEnv);
  const base = git(["rev-parse", "HEAD"], seed, setupEnv).stdout.trim();

  git(["checkout", "-qb", "upstream-tag"], seed, setupEnv);
  put("README.md", "# Upstream\n");
  put(".github/workflows/upstream.yml", "name: upstream\n");
  put("app.txt", "upstream app\n");
  git(["add", "-A"], seed, setupEnv);
  git(["commit", "-qm", "upstream tag"], seed, setupEnv);
  git(["tag", TAG], seed, setupEnv);
  git(["push", "-q", "upstream", `refs/tags/${TAG}`], seed, setupEnv);

  if (conflict) {
    git(["checkout", "-q", "main"], seed, setupEnv);
    put("app.txt", "charlie conflicting app\n");
    git(["add", "-A"], seed, setupEnv);
    git(["commit", "-qm", "charlie diverged"], seed, setupEnv);
    git(["push", "-q", "upstream", "main"], seed, setupEnv);
  }

  const releases = join(fixtures, "releases.json");
  writeFileSync(
    releases,
    `${JSON.stringify(
      [
        { tag_name: "v9.0.0-rc.1", draft: false, prerelease: true },
        { tag_name: TAG, draft: false, prerelease: false },
        { tag_name: "not-a-stable-tag", draft: false, prerelease: false },
      ],
      null,
      2,
    )}\n`,
  );

  const validateStub = join(stubs, "validate.sh");
  writeFileSync(validateStub, "#!/usr/bin/env bash\nprintf 'stub validation passed\\n'\n");
  const deployStub = join(stubs, "deploy.sh");
  writeFileSync(
    deployStub,
    '#!/usr/bin/env bash\nprintf \'%s\\n\' "$*" >> "$DEPLOY_LOG"\nif [[ "$DEPLOY_FAIL" == 1 ]]; then exit 1; fi\n',
  );
  const rollbackStub = join(stubs, "rollback.sh");
  writeFileSync(rollbackStub, '#!/usr/bin/env bash\nprintf \'%s\\n\' "$*" >> "$ROLLBACK_LOG"\n');
  for (const stub of [validateStub, deployStub, rollbackStub]) chmodSync(stub, 0o755);

  const env = {
    PATH,
    HOME: root,
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_CONFIG_NOSYSTEM: "1",
    CHARLIE_UPSTREAM_STATE_DIR: stateDir,
    CHARLIE_UPSTREAM_REPO: repo,
    CHARLIE_UPSTREAM_GIT_URL: repo,
    CHARLIE_UPSTREAM_API_URL: releases,
    CHARLIE_UPSTREAM_OVERLAY_FILE: OVERLAY,
    CHARLIE_UPSTREAM_APPROVAL_FILE: join(stateDir, "approval.json"),
    CHARLIE_UPSTREAM_VALIDATE_COMMAND: validateStub,
    CHARLIE_DEPLOY_COMMAND: `${deployStub} --approved-by-owner {sha}`,
    CHARLIE_ROLLBACK_COMMAND: `${rollbackStub} --approved-by-owner {base}`,
    DEPLOY_LOG: deployLog,
    ROLLBACK_LOG: rollbackLog,
  };

  return {
    t,
    root,
    stateDir,
    repo,
    mirror,
    deployLog,
    rollbackLog,
    setupEnv,
    env,
    base,
  };
}

function run(s, args, overrides = {}, input = "") {
  return spawnSync("bash", [PIPELINE, ...args], {
    cwd: s.root,
    env: { ...s.env, ...overrides },
    encoding: "utf8",
    input,
    timeout: 20000,
  });
}

function ok(result, label) {
  assert.equal(result.status, 0, `${label} failed: ${result.stderr}\n${result.stdout}`);
  return result;
}

function approvedScenario(t) {
  const s = scenario(t);
  ok(run(s, ["check"]), "check");
  ok(run(s, ["prepare"]), "prepare");
  const candidate = readJson(join(s.stateDir, "candidate.json"));
  assert.match(candidate.candidate, /^[0-9a-f]{40}$/);
  ok(run(s, ["validate"]), "validate");
  ok(
    run(s, ["approve", candidate.candidate], {}, `APPROVE UPDATE ${candidate.candidate}\n`),
    "approve",
  );
  // The owner brings the reviewed candidate into main before apply.
  git(
    ["fetch", "-q", s.mirror, `refs/heads/${candidate.branch}:refs/heads/candidate`],
    s.repo,
    s.setupEnv,
  );
  git(["branch", "-f", "main", "candidate"], s.repo, s.setupEnv);
  return { s, candidate: candidate.candidate, base: candidate.base };
}

test("check detects the stable fixture tag and ignores a prerelease", (t) => {
  const s = scenario(t);
  ok(run(s, ["check"]), "check");
  const status = readJson(join(s.stateDir, "status.json"));
  assert.equal(status.lastSeenTag, TAG);
  assert.equal(status.phase, "detected");
  assert.match(readFileSync(join(s.stateDir, "report.md"), "utf8"), new RegExp(TAG));
});

test("prepare preserves Charlie paths and commits a candidate without deploying", (t) => {
  const s = scenario(t);
  ok(run(s, ["check"]), "check");
  ok(run(s, ["prepare"]), "prepare");
  const candidate = readJson(join(s.stateDir, "candidate.json"));
  assert.equal(candidate.tag, TAG);
  assert.equal(candidate.base, s.base);
  assert.equal(
    git(
      ["show-ref", "--verify", "--quiet", `refs/heads/automation/upstream-${TAG}`],
      s.mirror,
      s.setupEnv,
    ).status,
    0,
  );
  assert.ok(candidate.worktree.startsWith(`${s.stateDir}${sep}`));
  assert.equal(readFileSync(join(candidate.worktree, "README.md"), "utf8"), "# Charlie\n");
  assert.equal(existsSync(join(candidate.worktree, ".github/workflows/upstream.yml")), false);
  assert.equal(readFileSync(join(candidate.worktree, "app.txt"), "utf8"), "upstream app\n");
  assert.equal(existsSync(s.deployLog), false);
  assert.equal(readJson(join(s.stateDir, "report.json")).status, "pass");
});

test("prepare rejects an unresolved upstream conflict and never deploys", (t) => {
  const s = scenario(t, { conflict: true });
  const result = run(s, ["prepare"]);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Unresolved conflicts/);
  const conflicts = readJson(join(s.stateDir, "conflicts.json"));
  assert.equal(conflicts.tag, TAG);
  assert.match(conflicts.conflicts, /app\.txt/);
  assert.equal(existsSync(join(s.stateDir, "candidate.json")), false);
  assert.equal(existsSync(s.deployLog), false);
});

test("wrong-SHA and expired approvals block apply", (t) => {
  const { s, candidate } = approvedScenario(t);
  const approvalFile = join(s.stateDir, "approval.json");
  const now = Math.floor(Date.now() / 1000);

  const wrongApproval = run(s, ["approve", "0".repeat(40)]);
  assert.notEqual(wrongApproval.status, 0);
  writeFileSync(
    approvalFile,
    `${JSON.stringify({
      candidate: "0".repeat(40),
      tag: TAG,
      approvedBy: "owner",
      expiresAtEpoch: now + 600,
    })}\n`,
  );
  const wrongApply = run(s, ["apply"]);
  assert.notEqual(wrongApply.status, 0);
  assert.match(wrongApply.stderr, /different candidate/);

  writeFileSync(
    approvalFile,
    `${JSON.stringify({
      candidate,
      tag: TAG,
      approvedBy: "owner",
      expiresAtEpoch: now - 1,
    })}\n`,
  );
  const expiredApply = run(s, ["apply"]);
  assert.notEqual(expiredApply.status, 0);
  assert.match(expiredApply.stderr, /expired/);
  assert.equal(existsSync(s.deployLog), false);
});

test("a failed deploy restores and redeploys the previous revision", (t) => {
  const { s, candidate, base } = approvedScenario(t);
  const result = run(s, ["apply"], { DEPLOY_FAIL: "1" });
  assert.notEqual(result.status, 0);
  assert.match(readFileSync(s.deployLog, "utf8"), new RegExp(candidate));
  assert.match(readFileSync(s.rollbackLog, "utf8"), new RegExp(base));
  const report = readJson(join(s.stateDir, "report.json"));
  assert.ok(report.steps.some((step) => step.name === "deploy" && step.status === "failed"));
  assert.ok(report.steps.some((step) => step.name === "rollback" && step.status === "ok"));
  assert.equal(report.status, "fail");
  assert.equal(git(["rev-parse", "main"], s.repo, s.setupEnv).stdout.trim(), base);
});

test("a successful stubbed deploy writes a green report", (t) => {
  const { s, candidate } = approvedScenario(t);
  const approvalFile = join(s.stateDir, "approval.json");
  assert.equal(statSync(approvalFile).mode & 0o777, 0o600);
  ok(run(s, ["apply"]), "apply");
  assert.match(readFileSync(s.deployLog, "utf8"), new RegExp(candidate));
  assert.equal(readJson(join(s.stateDir, "status.json")).lastAppliedTag, TAG);
  assert.equal(readJson(join(s.stateDir, "report.json")).status, "pass");
  assert.match(readFileSync(join(s.stateDir, "report.md"), "utf8"), /Last applied: v0\.19\.0/);
  ok(run(s, ["report", "json"]), "report");
});

test("all pipeline state stays inside the configured state directory", (t) => {
  const s = scenario(t);
  const defaultDir = "/var/lib/charlie-upstream";
  const existedBefore = existsSync(defaultDir);
  ok(run(s, ["check"]), "check");
  ok(run(s, ["prepare"]), "prepare");
  const candidate = readJson(join(s.stateDir, "candidate.json"));
  assert.ok(candidate.worktree.startsWith(`${s.stateDir}${sep}`));
  for (const name of ["mirror.git", "logs", "worktrees", "report.json", "candidate.json"]) {
    assert.equal(existsSync(join(s.stateDir, name)), true, `${name} is missing from the state dir`);
  }
  assert.equal(existsSync(defaultDir), existedBefore);
});
