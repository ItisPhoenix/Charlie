import { useLingui } from "@lingui/react/macro";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useSpaceQueries } from "./query";
import { rpc } from "./rpc";
import { errorText } from "./user-error";

export type GoalNodeView = {
  id: string;
  key: string;
  prompt: string;
  status: string;
  generation: number;
  assigneeBotId: string | null;
  assigneeName: string | null;
  dependsOn?: string[];
  runId: string | null;
  runStatus: string | null;
  verificationMode: string;
  criteria: string;
  evidence: unknown;
  attemptCount: number;
};

export type GoalEventView = {
  seq: number;
  type: string;
  payload: unknown;
  createdAt: string;
};

export type GoalArtifactEvidenceView = {
  artifactId: string;
  name: string;
  mimeType: string;
  size: number;
  previewable: boolean;
  truncated: boolean;
  text: string;
};

export type GoalArtifactFullView = {
  artifactId: string;
  ok: boolean;
  reason: "too_large" | "unsupported_encoding" | "hash_mismatch" | null;
  bytes: number;
  maxBytes: number;
  text: string;
};

export type GoalRunEvidenceView = {
  goalId: string;
  runId: string;
  nodeKey: string | null;
  generation: number | null;
  runKind: "specialist" | "verifier";
  status: string;
  botId: string;
  botName: string;
  startedAt: string | null;
  completedAt: string | null;
  complete: boolean;
  counts: { messages: number; effects: number; artifacts: number };
  limits: {
    messages: number;
    effects: number;
    artifacts: number;
    previewBytes: number;
    fullViewBytes: number;
  };
  cursors: { messages: string | null; effects: string | null; artifacts: string | null };
  messages: Array<{
    id: string;
    role: string;
    seq: number;
    createdAt: string;
    text: string;
    textTruncated: boolean;
    toolSteps: Array<{
      label: string;
      count: number;
      succeeded: number | null;
      failed: number | null;
      stopped: number | null;
    }>;
    stepsTruncated: boolean;
    blocksTruncated: boolean;
    cardLinesTruncated: boolean;
    contentTruncated: boolean;
    artifactRefs: Array<{ id: string; name: string | null; mimeType: string | null }>;
  }>;
  effects: Array<{
    id: string;
    kind: string;
    status: string;
    outcome: string;
    summary: string;
    summaryTruncated: boolean;
    factsTruncated: boolean;
    refusalReason: string | null;
    operationSummary: string;
    reconciliation: "none" | "audited";
    evidenceDigest: string;
  }>;
  artifacts: Array<{
    id: string;
    name: string;
    mimeType: string;
    size: number;
    hash: string;
    createdAt: string;
    previewable: boolean;
    nameTruncated: boolean;
  }>;
};

export type EvidenceCursors = {
  messages?: string;
  effects?: string;
  artifacts?: string;
};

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

export type GoalDetailView = {
  id: string;
  objective: string;
  status: string;
  pauseReason: string | null;
  updatedAt: string;
  progress?: GoalStatusCounts &
    Partial<{
      ready: number;
      blocked: number;
      validGraph: boolean;
    }>;
  nodes: GoalNodeView[];
  events: GoalEventView[];
};

export type GoalSummary = {
  id: string;
  objective: string;
  status: string;
  updatedAt: string;
  progress?: GoalStatusCounts;
  needsAttention?: boolean;
};

export type GoalsViewProps = {
  goals: GoalSummary[];
  detail: GoalDetailView | null;
  selectedGoalId: string | null;
  loading: boolean;
  error: string | null;
  onSelectGoal: (id: string) => void;
  onBack: () => void;
  onSubmitReview: (nodeKey: string, runId: string, summary: string) => Promise<void>;
  onRetryNode: (nodeKey: string) => Promise<void>;
  onReconcileRefusal: (
    runId: string,
    effect: GoalRunEvidenceView["effects"][number],
    note: string,
  ) => Promise<void>;
  onOpenRunEvidence: (runId: string, cursors?: EvidenceCursors) => Promise<GoalRunEvidenceView>;
  onPreviewArtifact: (runId: string, artifactId: string) => Promise<GoalArtifactEvidenceView>;
  onViewFullArtifact: (runId: string, artifactId: string) => Promise<GoalArtifactFullView>;
};

/** The configured Chief bot id for this owner and Space, or null when ineligible. */
export function useChiefGoalsCapability(enabled = true): string | null {
  const queries = useSpaceQueries();
  const capability = useQuery({
    ...queries.charlieGoals.capability.queryOptions(),
    enabled,
    staleTime: 60_000,
  });
  return capability.data?.chiefBotId ?? null;
}

/** A small badge source shared by the Goals tab and the Chief chat button. */
export function useGoalsAttention(enabled = true): boolean {
  const queries = useSpaceQueries();
  const list = useQuery({
    ...queries.charlieGoals.list.queryOptions(),
    enabled,
    select: (data) => data.goals.some((goal) => goalNeedsAttention(goal)),
    refetchInterval: 15_000,
    refetchIntervalInBackground: false,
  });
  return list.data === true;
}

/** Owner attention comes from durable node state, never from model text. */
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

/**
 * Shared data and mutation wiring for the Goals page and Chief's Goals panel.
 * Both surfaces render the same `GoalsView` and call the same owner-scoped RPCs.
 */
export function useGoalsController({
  selectedGoalId,
  onSelectGoal,
  pollMs = 15_000,
}: {
  selectedGoalId: string | null;
  onSelectGoal: (id: string | null) => void;
  pollMs?: number;
}): GoalsViewProps {
  const { t } = useLingui();
  const queries = useSpaceQueries();
  const queryClient = useQueryClient();
  const list = useQuery({
    ...queries.charlieGoals.list.queryOptions(),
    // Goals change on the Worker, not in this tab. Poll only while visible so
    // Web and the packaged desktop renderer show live status without WebSockets.
    refetchInterval: (query) =>
      typeof document === "undefined" || document.visibilityState !== "visible"
        ? false
        : query.state.status === "error"
          ? false
          : pollMs,
    refetchIntervalInBackground: false,
  });
  const detail = useQuery({
    ...queries.charlieGoals.get.queryOptions({ input: { goalId: selectedGoalId ?? "" } }),
    enabled: Boolean(selectedGoalId),
    refetchInterval: (query) =>
      typeof document === "undefined" || document.visibilityState !== "visible"
        ? false
        : query.state.status === "error"
          ? false
          : pollMs,
    refetchIntervalInBackground: false,
  });

  const refresh = async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: queries.charlieGoals.list.key() }),
      selectedGoalId
        ? queryClient.invalidateQueries({
            queryKey: queries.charlieGoals.get.key({ input: { goalId: selectedGoalId } }),
          })
        : Promise.resolve(),
    ]);
  };

  return {
    goals: list.data?.goals ?? [],
    detail: detail.data ?? null,
    selectedGoalId,
    loading: list.isPending || (Boolean(selectedGoalId) && detail.isPending),
    error: list.error ? errorText(list.error, t`Goals are unavailable.`) : null,
    onSelectGoal: (id) => onSelectGoal(id),
    onBack: () => onSelectGoal(null),
    onSubmitReview: async (nodeKey, runId, evidenceSummary) => {
      if (!selectedGoalId) return;
      await rpc.charlieGoals.ownerReview({
        goalId: selectedGoalId,
        nodeKey,
        runId,
        evidenceSummary,
      });
      await refresh();
    },
    onRetryNode: async (nodeKey) => {
      if (!selectedGoalId) return;
      await rpc.charlieGoals.retryNode({ goalId: selectedGoalId, nodeKey });
      await refresh();
    },
    onReconcileRefusal: async (runId, effect, note) => {
      if (!selectedGoalId) throw new Error("No goal selected.");
      await rpc.charlieGoals.reconcileRefusal({
        goalId: selectedGoalId,
        runId,
        effectId: effect.id,
        evidenceDigest: effect.evidenceDigest,
        note,
        confirmed: true,
      });
      await refresh();
    },
    onOpenRunEvidence: async (runId, cursors) => {
      if (!selectedGoalId) throw new Error("No goal selected.");
      return await rpc.charlieGoals.runEvidence({
        goalId: selectedGoalId,
        runId,
        ...(cursors?.messages ? { messageCursor: cursors.messages } : {}),
        ...(cursors?.effects ? { effectCursor: cursors.effects } : {}),
        ...(cursors?.artifacts ? { artifactCursor: cursors.artifacts } : {}),
      });
    },
    onPreviewArtifact: async (runId, artifactId) => {
      if (!selectedGoalId) throw new Error("No goal selected.");
      return await rpc.charlieGoals.artifactEvidence({
        goalId: selectedGoalId,
        runId,
        artifactId,
      });
    },
    onViewFullArtifact: async (runId, artifactId) => {
      if (!selectedGoalId) throw new Error("No goal selected.");
      // Goal-scoped, owner-authorized and size-enforced full read path;
      // the server refuses oversized artifacts before fetching bytes.
      return await rpc.charlieGoals.fullArtifactEvidence({
        goalId: selectedGoalId,
        runId,
        artifactId,
      });
    },
  };
}
