import { createHash } from "node:crypto";
import type { Actor } from "@rakazo/contracts";
import type { PrismaClient } from "@rakazo/db";
import { describe, expect, it, vi } from "vitest";
import { createAgentSkillQualityService } from "./agent-skill-quality.js";

const actor: Actor = {
  spaceId: "space-1",
  userId: "owner-1",
  email: "owner@example.test",
  isDeploymentOwner: false,
};
const initialContent = "---\nname: SystemdTimerAudit\ndescription: Read-only timer audit\n---\n\nCheck history and actual results.";
const priorContent = "---\nname: SystemdTimerAudit\ndescription: Read-only timer audit\n---\n\nRead the journals.";
const sha = (content: string) => createHash("sha256").update(content).digest("hex");

function setup(options: {
  consulted?: boolean;
  hostWorked?: boolean;
  sourceWorked?: boolean;
  updatedAt?: Date;
  files?: Record<string, string>;
  content?: string;
  ownerRole?: string | null;
} = {}) {
  const row = {
    id: "skill-1",
    name: "SystemdTimerAudit",
    content: options.content ?? initialContent,
    files: options.files ?? {
      "metadata/learning.json": '{"sourceRunId":"source-1","status":"candidate"}',
    },
    updatedAt: options.updatedAt ?? new Date("2026-11-16T16:21:38Z"),
  };
  const agentSkill = {
    findFirst: vi.fn(async () => row),
    updateMany: vi.fn(async ({ data }: { data: Record<string, unknown> }) => {
      Object.assign(row, data);
      return { count: 1 };
    }),
  };
  const run = {
    findFirst: vi.fn(async ({ where }: { where: { id: string } }) =>
      where.id === "source-1"
        ? { id: "source-1" }
        : where.id === "reuse-1"
          ? { id: "reuse-1", createdAt: new Date("2026-11-16T16:31:24Z") }
          : null,
    ),
  };
  const event = {
    findMany: vi.fn(async ({ where }: { where: { runId: string } }) =>
      where.runId === "source-1"
        ? (options.sourceWorked === false ? [] : [
            { type: "computer.command", payload: { status: "done", exitCode: 0 } },
          ])
        : [
            ...(options.consulted === false ? [] : [
              { type: "skill.consulted", payload: { skillId: "skill-1" } },
            ]),
            ...(options.hostWorked === false ? [] : [
              { type: "computer.command", payload: { status: "done", exitCode: 0 } },
            ]),
          ],
    ),
  };
  const spaceMember = {
    findUnique: vi.fn(async () =>
      options.ownerRole === undefined
        ? { role: "owner" }
        : options.ownerRole === null ? null : { role: options.ownerRole },
    ),
  };
  const prisma = {
    agentSkill,
    spaceMember,
    $transaction: vi.fn(async (fn: (tx: unknown) => unknown) =>
      fn({ agentSkill, run, event, spaceMember }),
    ),
  } as unknown as PrismaClient;
  return { row, agentSkill, run, event, spaceMember, service: createAgentSkillQualityService(prisma) };
}

function promotionInput() {
  return {
    skillId: "skill-1",
    expectedContentSha256: sha(initialContent),
    reuseRunId: "reuse-1",
    evidenceSummary: "I independently compared the timer configuration, systemd journal history, real application evidence, the execution trace and the stated limitations. No privileged modifications were issued.",
    checkedProcedure: true,
    checkedLimitations: true,
    checkedSafety: true,
  };
}

describe("owner-attested skill verification", () => {
  it("promotes the exact reviewed bytes only with two real evidence-bearing tasks", async () => {
    const { service, row } = setup();
    const result = await service.promote(actor, promotionInput());
    expect(result).toMatchObject({
      skillId: "skill-1", status: "verified", contentSha256: sha(initialContent),
    });
    const marker = JSON.parse(row.files["metadata/learning.json"]!);
    expect(marker.status).toBe("verified");
    expect(marker.verification).toMatchObject({
      reuseRunId: "reuse-1", contentSha256: sha(initialContent),
      checkedProcedure: true, checkedLimitations: true, checkedSafety: true,
    });
  });

  it("rejects a stale digest without writing", async () => {
    const { service, agentSkill } = setup();
    await expect(service.promote(actor, {
      ...promotionInput(), expectedContentSha256: "0".repeat(64),
    })).rejects.toThrow("changed");
    expect(agentSkill.updateMany).not.toHaveBeenCalled();
  });

  it("refuses promotion without actual skill consultation and host evidence", async () => {
    for (const option of [{ consulted: false }, { hostWorked: false }, { sourceWorked: false }]) {
      const { service, agentSkill } = setup(option);
      await expect(service.promote(actor, promotionInput())).rejects.toThrow();
      expect(agentSkill.updateMany).not.toHaveBeenCalled();
    }
  });

  it("rejects member and missing Space membership for every quality route", async () => {
    for (const role of ["member", null]) {
      const { service, agentSkill, spaceMember } = setup({ ownerRole: role });
      await expect(service.revisions(actor, { skillId: "skill-1" }))
        .rejects.toThrow("Space owner");
      await expect(service.promote(actor, promotionInput()))
        .rejects.toThrow("Space owner");
      await expect(service.rollback(actor, {
        skillId: "skill-1", revision: 1, expectedContentSha256: sha(initialContent),
      })).rejects.toThrow("Space owner");
      expect(spaceMember.findUnique).toHaveBeenCalledTimes(3);
      expect(agentSkill.updateMany).not.toHaveBeenCalled();
      expect(agentSkill.findFirst).not.toHaveBeenCalled();
    }
  });

  it("allows an actual Space owner despite the retired deployment-owner flag being false", async () => {
    const { service, spaceMember } = setup();
    const result = await service.promote(actor, promotionInput());
    expect(result.status).toBe("verified");
    expect(actor.isDeploymentOwner).toBe(false);
    expect(spaceMember.findUnique).toHaveBeenCalledOnce();
  });

  it("requires explicit owner review rather than a model-only assertion", async () => {
    const { service, agentSkill } = setup();
    await expect(service.promote(actor, {
      ...promotionInput(), checkedLimitations: false,
    })).rejects.toThrow("review");
    expect(agentSkill.updateMany).not.toHaveBeenCalled();
  });

  it("refuses a reuse recorded before the skill was updated", async () => {
    const { service } = setup({ updatedAt: new Date("2026-11-16T16:40:00Z") });
    await expect(service.promote(actor, promotionInput())).rejects.toThrow("after");
  });

  it("lists archive digests without exposing old skill contents", async () => {
    const files = {
      "history/1.md": priorContent,
      "metadata/learning.json": '{"sourceRunId":"source-1","status":"candidate"}',
    };
    const { service } = setup({ files });
    const revisions = await service.revisions(actor, { skillId: "skill-1" });
    expect(revisions).toEqual({
      status: "candidate",
      contentSha256: sha(initialContent),
      revisions: [{ revision: 1, contentSha256: sha(priorContent) }],
    });
  });

  it("restores archived bytes but revokes the current verified label", async () => {
    const files = {
      "history/1.md": priorContent,
      "metadata/learning.json": JSON.stringify({
        status: "verified", sourceRunId: "source-1",
        verification: { contentSha256: sha(initialContent), reuseRunId: "reuse-1" },
      }),
    };
    const { service, row } = setup({ files });
    const restored = await service.rollback(actor, {
      skillId: "skill-1", revision: 1, expectedContentSha256: sha(initialContent),
    });
    expect(restored.status).toBe("needs_reverification");
    expect(row.content).toBe(priorContent);
    expect(row.files["history/2.md"]).toBe(initialContent);
    expect(row.files["history/2.learning.json"]).toBe(files["metadata/learning.json"]);
    expect(JSON.parse(row.files["metadata/learning.json"]!).status).toBe("needs_reverification");
  });
});
