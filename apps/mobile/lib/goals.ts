/** Shared native presentation rules for owner-scoped goals. No business logic is duplicated here. */

export type GoalStatusCounts = {
  total: number;
  verified: number;
  awaitingVerification: number;
  running: number;
  pending: number;
  failed: number;
  uncertain: number;
  cancelled: number;
};

export type GoalSummary = {
  id: string;
  objective: string;
  status: string;
  updatedAt: string;
  progress?: GoalStatusCounts;
  needsAttention?: boolean;
};

export type GoalNode = {
  key: string;
  prompt: string;
  status: string;
  generation: number;
  assigneeName: string | null;
  assigneeBotId: string | null;
  dependsOn?: readonly string[];
  runId: string | null;
  runStatus: string | null;
  verificationMode: string;
  criteria: string;
  attemptCount: number;
};

export type GoalEffect = {
  id: string;
  outcome: string;
  status: string;
  summary: string;
  refusalReason: string | null;
  operationSummary: string;
  reconciliation: "none" | "audited";
  evidenceDigest: string;
};

/** Attention is derived from durable state, never from model text or display names. */
export function goalNeedsAttention(goal: GoalSummary): boolean {
  if (goal.needsAttention !== undefined) return goal.needsAttention;
  const counts = goal.progress;
  return (
    goal.status === "failed" ||
    goal.status === "uncertain" ||
    Boolean(
      counts && (counts.awaitingVerification > 0 || counts.failed > 0 || counts.uncertain > 0),
    )
  );
}

export function goalProgressLabel(goal: GoalSummary): string {
  const counts = goal.progress;
  if (!counts) return goal.status;
  const waiting = counts.awaitingVerification || counts.failed || counts.uncertain;
  return `${goal.status} · ${counts.verified}/${counts.total} verified${waiting ? ` · ${waiting} need attention` : ""}`;
}

export function canOwnerVerify(node: GoalNode): boolean {
  return (
    node.status === "awaiting_verification" &&
    node.runStatus === "completed" &&
    node.verificationMode === "owner" &&
    Boolean(node.runId)
  );
}

export function canReconcileRefusal(effect: GoalEffect): boolean {
  return (
    effect.status === "completed" &&
    Boolean(effect.refusalReason) &&
    effect.reconciliation === "none" &&
    /^[a-f0-9]{64}$/.test(effect.evidenceDigest)
  );
}

export function canRetryNode(node: GoalNode): boolean {
  return node.status === "failed" && Boolean(node.runId);
}

/** The last update is a first-class fact on both the list and detail screens. */
export function goalUpdatedLabel(updatedAt: string): string {
  const date = new Date(updatedAt);
  return Number.isNaN(date.getTime()) ? updatedAt : date.toLocaleString();
}
