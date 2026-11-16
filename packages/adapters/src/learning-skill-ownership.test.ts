import { beforeEach, describe, expect, it, vi } from "vitest";
import type { RunContext } from "./run-context.js";
import type { ToolCall } from "./run-tool-gate.js";
import { taskTools } from "./run-tools-tasks.js";
import { skillUpdateFromTool } from "./skill-tools.js";

vi.mock("./skill-tools.js", () => ({
  listAgentSkillRecords: vi.fn(async () => [
    {
      id: "owner-skill",
      name: "superpowers",
      description: "Development workflow",
      readOnly: false,
      source: "user",
    },
    {
      id: "learned-skill",
      name: "background-job-diagnostics",
      description: "Inspect scheduler outcomes",
      readOnly: false,
      source: "user",
    },
  ]),
  skillCreateFromTool: vi.fn(),
  skillDeleteFromTool: vi.fn(),
  skillReadFromTool: vi.fn(),
  skillUpdateFromTool: vi.fn(async () => ({
    ok: true,
    id: "learned-skill",
    name: "background-job-diagnostics",
  })),
}));
vi.mock("./skill-change-announcement.js", () => ({
  announceSkillChange: vi.fn(async () => undefined),
}));

const provenance = {
  "metadata/learning.json": JSON.stringify({
    sourceRunId: "verified-source-run",
    status: "candidate",
  }),
};

function context(targetFiles: unknown, trigger = "routine"): RunContext {
  const prisma = {
    agentSkill: { findFirst: vi.fn(async () => ({ files: targetFiles })) },
    event: {
      findMany: vi.fn(async () => [{ payload: { skillId: "learned-skill" } }]),
    },
  };
  return {
    run: {
      id: "review-run",
      spaceId: "space-a",
      userId: "owner-a",
      trigger,
      clientNonce: trigger === "routine" ? "post-task-review:source-run" : null,
    },
    runId: "review-run",
    bot: { id: "gordon" },
    thread: { id: "thread-gordon" },
    deps: {
      prisma,
      events: { append: vi.fn(async () => ({ id: "event-a" })) },
    },
  } as unknown as RunContext;
}

const call = (name: string) =>
  ({
    name: "skill_update",
    args: { name, body: "Updated verified diagnostic steps" },
    finish: async (value: unknown) => value,
  }) as unknown as ToolCall;

beforeEach(() => {
  vi.clearAllMocks();
});

describe("autonomous skill update ownership", () => {
  it("refuses to modify existing owner-authored Superpowers during a background review", async () => {
    const result = await taskTools.skill_update!(context(null), call("superpowers"));
    expect(result).toMatchObject({
      error: expect.stringContaining("Owner-authored"),
    });
    expect(skillUpdateFromTool).not.toHaveBeenCalled();
  });

  it("refuses a forged or incomplete background provenance marker", async () => {
    const result = await taskTools.skill_update!(
      context({
        "metadata/learning.json": JSON.stringify({ sourceRunId: "source-run", status: "archived" }),
      }),
      call("superpowers"),
    );
    expect(result).toMatchObject({ error: expect.stringContaining("provenance-tagged") });
    expect(skillUpdateFromTool).not.toHaveBeenCalled();
  });

  it("refuses unattended updates after a candidate is promoted to verified", async () => {
    const result = await taskTools.skill_update!(
      context({
        "metadata/learning.json": JSON.stringify({ sourceRunId: "source-run", status: "verified" }),
      }),
      call("background-job-diagnostics"),
    );
    expect(result).toMatchObject({ error: expect.stringContaining("provenance-tagged") });
    expect(skillUpdateFromTool).not.toHaveBeenCalled();
  });

  it("permits a previously agent-created skill only after skill_read in the same review", async () => {
    const result = await taskTools.skill_update!(
      context(provenance),
      call("background-job-diagnostics"),
    );
    expect(result).toMatchObject({ ok: true });
    expect(skillUpdateFromTool).toHaveBeenCalledTimes(1);
  });

  it("preserves explicit owner-directed skill updates", async () => {
    const result = await taskTools.skill_update!(context(null, "user"), call("superpowers"));
    expect(result).toMatchObject({ ok: true });
    expect(skillUpdateFromTool).toHaveBeenCalledTimes(1);
  });
});
