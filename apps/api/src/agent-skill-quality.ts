import { createHash } from "node:crypto";
import { ORPCError } from "@orpc/server";
import type { Actor } from "@rakazo/contracts";
import { archiveOwnerEditedSkill, parseSkillMd } from "@rakazo/core";
import type { PrismaClient } from "@rakazo/db";
import { IsolationError, isOwnerRole } from "@rakazo/db";

type SkillFiles = Record<string, string>;
type LearningMarker = {
  sourceRunId: string;
  status: "candidate" | "verified" | "needs_reverification";
};

const SKILL_SCOPE = (actor: Actor, skillId: string) => ({
  id: skillId,
  spaceId: actor.spaceId,
  userId: actor.userId,
  source: "user" as const,
  allSpaces: false,
  availableIn: { none: {} },
});

async function requireCurrentSpaceOwner(
  db: Pick<PrismaClient, "spaceMember">,
  actor: Actor,
): Promise<void> {
  // App actors always have isDeploymentOwner=false; authorize against the
  // CURRENT Space membership instead of the retired deployment-owner flag.
  const membership = await db.spaceMember.findUnique({
    where: { spaceId_userId: { spaceId: actor.spaceId, userId: actor.userId } },
    select: { role: true },
  });
  if (!membership || !isOwnerRole(membership.role)) {
    throw new ORPCError("FORBIDDEN", {
      message: "Only the authenticated Space owner can verify or restore learned skills.",
    });
  }
}

function fail(message: string): never {
  throw new ORPCError("BAD_REQUEST", { message });
}

function conflict(message: string): never {
  throw new ORPCError("CONFLICT", { message });
}

function digest(content: string): string {
  return createHash("sha256").update(content, "utf8").digest("hex");
}

function filesOf(value: unknown): SkillFiles {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  return Object.fromEntries(
    Object.entries(value).filter(
      (entry): entry is [string, string] => typeof entry[1] === "string",
    ),
  );
}

function markerOf(files: SkillFiles): LearningMarker | undefined {
  const raw = files["metadata/learning.json"];
  if (!raw) return;
  try {
    const marker: unknown = JSON.parse(raw);
    if (!marker || typeof marker !== "object" || Array.isArray(marker)) return;
    if (!("sourceRunId" in marker) || typeof marker.sourceRunId !== "string" ||
        marker.sourceRunId.trim().length === 0) return;
    if (!("status" in marker) || !["candidate", "verified", "needs_reverification"].includes(String(marker.status)))
      return;
    return { sourceRunId: marker.sourceRunId, status: marker.status as LearningMarker["status"] };
  } catch {
    return;
  }
}

function assertionFromEvents(events: readonly { type: string; payload: unknown }[], skillId: string) {
  let consulted = false;
  let completedCommand = false;
  for (const event of events) {
    const payload = event.payload;
    if (!payload || typeof payload !== "object" || Array.isArray(payload)) continue;
    if (event.type === "skill.consulted" && "skillId" in payload && payload.skillId === skillId)
      consulted = true;
    if (event.type === "computer.command" && "status" in payload &&
        payload.status === "done" && "exitCode" in payload && payload.exitCode === 0)
      completedCommand = true;
  }
  return { consulted, completedCommand };
}

/**
 * Owner-attested procedural verification, not automated model self-assessment.
 *
 * Live records establish provenance, an independent successful task, the actual
 * skill_read, and completed host work. The owner must review whether the steps,
 * uncertainty and safety claims are substantiated. "Verified" never means a
 * causal improvement score and never expands execution authority.
 */
export function createAgentSkillQualityService(prisma: PrismaClient) {
  return {
    async revisions(actor: Actor, input: { skillId: string }): Promise<{
      status: LearningMarker["status"];
      contentSha256: string;
      revisions: Array<{ revision: number; contentSha256: string }>;
    }> {
      await requireCurrentSpaceOwner(prisma, actor);
      const row = await prisma.agentSkill.findFirst({
        where: SKILL_SCOPE(actor, input.skillId),
        select: { content: true, files: true },
      });
      if (!row) throw new IsolationError();
      const files = filesOf(row.files);
      const marker = markerOf(files);
      if (!marker) fail("No agent-created learning provenance was found.");
      const revisions = Object.entries(files)
        .flatMap(([name, content]) => {
          const match = /^history\/([0-9]+)\.md$/.exec(name);
          return match ? [{ revision: Number(match[1]), contentSha256: digest(content) }] : [];
        })
        .filter((item) => Number.isSafeInteger(item.revision) && item.revision > 0)
        .sort((a, b) => b.revision - a.revision)
        .slice(0, 100);
      return { status: marker.status, contentSha256: digest(row.content), revisions };
    },

    async promote(
      actor: Actor,
      input: {
        skillId: string;
        expectedContentSha256: string;
        reuseRunId: string;
        evidenceSummary: string;
        checkedProcedure: boolean;
        checkedLimitations: boolean;
        checkedSafety: boolean;
      },
    ): Promise<{ skillId: string; status: "verified"; contentSha256: string }> {
      if (!/^[a-f0-9]{64}$/.test(input.expectedContentSha256)) fail("Provide the exact current SHA-256.");
      if (input.evidenceSummary.trim().length < 80 || input.evidenceSummary.length > 2000)
        fail("Provide a substantive evidence review (80–2000 characters).");
      if (!input.checkedProcedure || !input.checkedLimitations || !input.checkedSafety)
        fail("Explicitly review the procedure, limitations and safety boundary.");

      return prisma.$transaction(async (tx) => {
        await requireCurrentSpaceOwner(tx, actor);
        const row = await tx.agentSkill.findFirst({
          where: SKILL_SCOPE(actor, input.skillId),
          select: { id: true, content: true, files: true, updatedAt: true },
        });
        if (!row) throw new IsolationError();
        const contentSha256 = digest(row.content);
        if (input.expectedContentSha256 !== contentSha256)
          conflict("Skill contents changed. Review the latest revision before promotion.");
        const files = filesOf(row.files);
        const marker = markerOf(files);
        if (!marker || !["candidate", "needs_reverification"].includes(marker.status))
          fail("Only provenance-tagged unverified agent-created skills can be promoted.");
        if (marker.sourceRunId === input.reuseRunId)
          fail("Independent reuse must come from a different run.");

        const source = await tx.run.findFirst({
          where: {
            id: marker.sourceRunId, spaceId: actor.spaceId, userId: actor.userId,
            status: "completed", trigger: "user",
          },
          select: { id: true },
        });
        const reuse = await tx.run.findFirst({
          where: {
            id: input.reuseRunId, spaceId: actor.spaceId, userId: actor.userId,
            status: "completed", trigger: "user",
          },
          select: { id: true, createdAt: true },
        });
        if (!source || !reuse) fail("Source and independent reuse must be completed owner tasks.");
        if (reuse.createdAt < row.updatedAt)
          fail("The independent reuse must occur after the current skill revision.");

        const originalEvidence = await tx.event.findMany({
          where: { runId: source.id, spaceId: actor.spaceId, type: "computer.command" },
          take: 100,
          select: { type: true, payload: true },
        });
        if (!assertionFromEvents(originalEvidence, input.skillId).completedCommand)
          fail("No independently recorded successful command exists in the source task.");

        const reuseEvidence = await tx.event.findMany({
          where: {
            runId: reuse.id, spaceId: actor.spaceId,
            type: { in: ["skill.consulted", "computer.command"] },
          },
          take: 100,
          select: { type: true, payload: true },
        });
        const evidence = assertionFromEvents(reuseEvidence, input.skillId);
        if (!evidence.consulted || !evidence.completedCommand)
          fail("The reuse task must have consulted this skill and completed recorded host work.");

        const now = new Date();
        const learning = JSON.stringify({
          sourceRunId: marker.sourceRunId,
          status: "verified",
          verification: {
            contentSha256,
            reviewedByUserId: actor.userId,
            reviewedAt: now.toISOString(),
            reuseRunId: reuse.id,
            evidenceSummary: input.evidenceSummary.trim(),
            checkedProcedure: true,
            checkedLimitations: true,
            checkedSafety: true,
            meaning: "procedural-evidence-only; no proven causal uplift or authority change",
          },
        });
        const updated = await tx.agentSkill.updateMany({
          where: { ...SKILL_SCOPE(actor, row.id), updatedAt: row.updatedAt, content: row.content },
          data: { files: { ...files, "metadata/learning.json": learning } },
        });
        if (updated.count !== 1) conflict("Skill changed during promotion.");
        return { skillId: row.id, status: "verified" as const, contentSha256 };
      });
    },

    async rollback(
      actor: Actor,
      input: { skillId: string; revision: number; expectedContentSha256: string },
    ): Promise<{ skillId: string; status: "needs_reverification"; restoredRevision: number }> {
      if (!Number.isSafeInteger(input.revision) || input.revision < 1)
        fail("Invalid archived revision.");
      return prisma.$transaction(async (tx) => {
        await requireCurrentSpaceOwner(tx, actor);
        const row = await tx.agentSkill.findFirst({
          where: SKILL_SCOPE(actor, input.skillId),
          select: { id: true, name: true, content: true, files: true, updatedAt: true },
        });
        if (!row) throw new IsolationError();
        if (digest(row.content) !== input.expectedContentSha256)
          conflict("Skill contents changed. Inspect the latest revision before rollback.");
        const files = filesOf(row.files);
        if (!markerOf(files)) fail("Rollback is restricted to provenance-tagged learned skills.");
        const archived = files["history/" + input.revision + ".md"];
        if (!archived) fail("Archived revision does not exist.");
        const parsed = parseSkillMd(archived);
        if ("error" in parsed) fail("Archived SKILL.md is invalid.");
        if (parsed.name.toLowerCase() !== row.name.toLowerCase())
          fail("Archived revision renames the skill; this rollback requires a stable identity.");
        if (archived === row.content) fail("Selected revision is already active.");

        const updated = await tx.agentSkill.updateMany({
          where: { ...SKILL_SCOPE(actor, row.id), updatedAt: row.updatedAt, content: row.content },
          data: {
            name: parsed.name,
            description: parsed.description,
            content: archived,
            files: archiveOwnerEditedSkill(files, row.content),
          },
        });
        if (updated.count !== 1) conflict("Skill changed during rollback.");
        return { skillId: row.id, status: "needs_reverification" as const, restoredRevision: input.revision };
      });
    },
  };
}
