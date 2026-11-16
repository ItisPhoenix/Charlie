import type { PrismaClient } from "@rakazo/db";
import { describe, expect, it, vi } from "vitest";
import { skillUpdateFromTool } from "./skill-tools.js";

const content = [
  "---",
  "name: TimerAudit",
  "description: Reusable read-only audit",
  "---",
  "",
  "Check systemd history and actual outcomes.",
].join("\n");
const owner = { spaceId: "space-a", userId: "owner-a" };
const marker = (status: string) => ({
  "metadata/learning.json": JSON.stringify({ sourceRunId: "source-1", status }),
});

function setup(input: { status: string; updateCount?: number }) {
  const original = {
    id: "skill-1",
    name: "TimerAudit",
    description: "Reusable read-only audit",
    content,
    source: "user",
  };
  const agentSkill = {
    findMany: vi.fn(async () => [original]),
    findFirst: vi.fn(async () => ({
      content,
      files: marker(input.status),
      updatedAt: new Date("2026-11-16T16:21:38.000Z"),
    })),
    updateMany: vi.fn(async (_args: { where: Record<string, unknown>; data: Record<string, unknown> }) => ({ count: input.updateCount ?? 1 })),
  };
  return {
    agentSkill,
    prisma: { agentSkill } as unknown as PrismaClient,
  };
}

describe("skill update rechecks current provenance", () => {
  it("rejects a promoted candidate at the final database-write boundary", async () => {
    const { agentSkill, prisma } = setup({ status: "verified" });
    const result = await skillUpdateFromTool(prisma, owner, {
      skillId: "skill-1",
      body: "Check timer outcomes and journals.",
      ownerDirected: false,
    });
    expect(result).toMatchObject({
      error: expect.stringContaining("no longer an editable background-learning candidate"),
    });
    expect(agentSkill.updateMany).not.toHaveBeenCalled();
  });

  it("allows an unchanged candidate and uses revision compare-and-swap", async () => {
    const { agentSkill, prisma } = setup({ status: "candidate" });
    const result = await skillUpdateFromTool(prisma, owner, {
      skillId: "skill-1",
      body: "Check timer outcomes and journals.",
      ownerDirected: false,
    });
    expect(result).toMatchObject({ ok: true });
    const update = agentSkill.updateMany.mock.calls[0]![0] as {
      where: { content: string; updatedAt: Date };
      data: { files: Record<string, string> };
    };
    expect(update.where.content).toBe(content);
    expect(update.where.updatedAt).toBeInstanceOf(Date);
    expect(update.data.files["metadata/learning.json"]).toBe(marker("candidate")["metadata/learning.json"]);
    expect(update.data.files["history/1.md"]).toBe(content);
  });

  it("rejects a concurrent promotion that wins the version race", async () => {
    const { agentSkill, prisma } = setup({ status: "candidate", updateCount: 0 });
    const result = await skillUpdateFromTool(prisma, owner, {
      skillId: "skill-1",
      body: "Check timer outcomes and journals.",
      ownerDirected: false,
    });
    expect(result).toMatchObject({ error: expect.stringContaining("changed during this edit") });
    expect(agentSkill.updateMany).toHaveBeenCalledOnce();
  });

  it("owner-directed edits archive formerly verified evidence and invalidate the label", async () => {
    const { agentSkill, prisma } = setup({ status: "verified" });
    const result = await skillUpdateFromTool(prisma, owner, {
      skillId: "skill-1",
      body: "Check timer outcomes and journals.",
      ownerDirected: true,
    });
    expect(result).toMatchObject({ ok: true });
    const update = agentSkill.updateMany.mock.calls[0]![0] as {
      data: { files: Record<string, string> };
    };
    expect(update.data.files["history/1.md"]).toBe(content);
    expect(JSON.parse(update.data.files["history/1.learning.json"]!).status).toBe("verified");
    expect(JSON.parse(update.data.files["metadata/learning.json"]!).status).toBe("needs_reverification");
  });
});
