import { Trans, useLingui } from "@lingui/react/macro";
import {
  Button,
  Checkbox,
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Disclosure,
  SectionHeading,
  Textarea,
  toast,
} from "@rakazo/ui-web";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ChevronLeft } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router-dom";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { PageLoading } from "../components/PageLoading";
import { useSpaceQueries } from "../lib/query";
import { rpc } from "../lib/rpc";
import { errorText } from "../lib/user-error";
import { WindowChrome } from "./WindowChrome";

export type GoalNodeView = {
  id: string;
  key: string;
  prompt: string;
  status: string;
  generation: number;
  assigneeBotId: string | null;
  assigneeName: string | null;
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

export type GoalDetailView = {
  id: string;
  objective: string;
  status: string;
  pauseReason: string | null;
  updatedAt: string;
  progress?: {
    total: number;
    verified: number;
    awaitingVerification: number;
    running: number;
    pending: number;
    failed: number;
    uncertain: number;
    cancelled: number;
  };
  nodes: GoalNodeView[];
  events: GoalEventView[];
};

type GoalSummary = {
  id: string;
  objective: string;
  status: string;
  updatedAt: string;
};

type GoalsViewProps = {
  goals: GoalSummary[];
  detail: GoalDetailView | null;
  selectedGoalId: string | null;
  loading: boolean;
  error: string | null;
  onSelectGoal: (id: string) => void;
  onBack: () => void;
  onSubmitReview: (nodeKey: string, runId: string, summary: string) => Promise<void>;
  onRetryNode: (nodeKey: string) => Promise<void>;
};

const TERMINAL_STATUSES = new Set(["failed", "uncertain", "cancelled"]);

function evidenceText(evidence: unknown): string {
  if (evidence === null || evidence === undefined) return "";
  try {
    return JSON.stringify(evidence, null, 2);
  } catch {
    return String(evidence);
  }
}

/** Presentational goals view. All mutations are explicit, owner-driven callbacks. */
export function GoalsView({
  goals,
  detail,
  selectedGoalId,
  loading,
  error,
  onSelectGoal,
  onBack,
  onSubmitReview,
  onRetryNode,
}: GoalsViewProps) {
  const { t } = useLingui();
  const [reviewing, setReviewing] = useState<GoalNodeView | null>(null);
  const [summary, setSummary] = useState("");
  const [inspected, setInspected] = useState(false);
  const [retrying, setRetrying] = useState<GoalNodeView | null>(null);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);

  const openReview = (node: GoalNodeView) => {
    setActionError(null);
    setSummary("");
    setInspected(false);
    setReviewing(node);
  };
  const closeReview = () => {
    if (busy) return;
    setReviewing(null);
  };
  const submitReview = async () => {
    if (!reviewing?.runId || !inspected || summary.trim().length < 80) return;
    setBusy(true);
    setActionError(null);
    try {
      await onSubmitReview(reviewing.key, reviewing.runId, summary.trim());
      setReviewing(null);
      toast.success(t`Owner verification saved.`);
    } catch (cause) {
      setActionError(errorText(cause, t`Owner verification could not be saved.`));
    } finally {
      setBusy(false);
    }
  };

  const closeRetry = () => {
    if (busy) return;
    setRetrying(null);
  };
  const confirmRetry = async () => {
    if (!retrying) return;
    setBusy(true);
    setActionError(null);
    try {
      await onRetryNode(retrying.key);
      setRetrying(null);
      toast.success(t`Failed task queued for a new attempt.`);
    } catch (cause) {
      setActionError(errorText(cause, t`The task could not be retried.`));
    } finally {
      setBusy(false);
    }
  };

  if (selectedGoalId && detail) {
    const progress = detail.progress;
    return (
      <div data-testid="goal-detail" className="mx-auto w-full max-w-3xl space-y-6 px-4 py-6">
        <div className="flex items-center gap-3">
          <Button variant="ghost" size="icon" aria-label={t`Back to goals`} onClick={onBack}>
            <ChevronLeft />
          </Button>
          <SectionHeading className="min-w-0 flex-1 truncate">{detail.objective}</SectionHeading>
          <span data-testid="goal-status" className="text-body-sm text-muted-foreground">
            {detail.status}
          </span>
        </div>

        {detail.status === "paused" ? (
          <div
            data-testid="goal-pause-notice"
            role="status"
            className="rounded-xl border border-warning/40 bg-warning/10 px-4 py-3 text-body-sm"
          >
            <p className="font-medium">
              <Trans>Dispatch is paused.</Trans>
            </p>
            <p className="text-muted-foreground">
              <Trans>Reason:</Trans>{" "}
              <span data-testid="goal-pause-reason">{detail.pauseReason ?? "unspecified"}</span>
            </p>
          </div>
        ) : null}

        {progress ? (
          <div data-testid="goal-progress" className="flex flex-wrap gap-x-5 gap-y-1 text-body-sm">
            <span>
              <Trans>Verified</Trans>: {progress.verified}/{progress.total}
            </span>
            <span>
              <Trans>Awaiting review</Trans>: {progress.awaitingVerification}
            </span>
            <span>
              <Trans>Running</Trans>: {progress.running}
            </span>
            <span>
              <Trans>Failed</Trans>: {progress.failed}
            </span>
            <span>
              <Trans>Uncertain</Trans>: {progress.uncertain}
            </span>
            <span>
              <Trans>Cancelled</Trans>: {progress.cancelled}
            </span>
          </div>
        ) : null}

        <section aria-label={t`Tasks`} className="space-y-3">
          <h2 className="text-heading2">
            <Trans>Tasks</Trans>
          </h2>
          <ul className="divide-y divide-border rounded-xl border border-border">
            {detail.nodes.map((node) => {
              const terminal = TERMINAL_STATUSES.has(node.status);
              const canReview =
                node.status === "awaiting_verification" &&
                node.runStatus === "completed" &&
                node.verificationMode === "owner" &&
                Boolean(node.runId);
              return (
                <li
                  key={node.id}
                  data-testid="goal-node"
                  data-status={node.status}
                  className="space-y-2 px-4 py-4"
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-medium">{node.key}</span>
                    <span
                      data-testid={`node-status-${node.key}`}
                      className={`rounded-full border px-2 py-0.5 text-label ${
                        terminal
                          ? "border-destructive/40 text-destructive"
                          : "border-border text-muted-foreground"
                      }`}
                    >
                      {node.status}
                    </span>
                    <span className="text-label text-muted-foreground">
                      <Trans>Generation</Trans> {node.generation}
                    </span>
                  </div>
                  <p className="text-body-sm">{node.prompt}</p>
                  <p className="text-label text-muted-foreground">
                    <Trans>Specialist</Trans>: {node.assigneeName ?? node.assigneeBotId ?? "—"} ·{" "}
                    <Trans>Run</Trans>:{" "}
                    <span data-testid={`node-run-${node.key}`}>{node.runId ?? "—"}</span>
                  </p>
                  <p className="text-label text-muted-foreground">
                    <Trans>Verification criteria</Trans>: {node.criteria || "—"}
                  </p>
                  {node.evidence ? (
                    <Disclosure summary={t`Evidence`} summaryClassName="text-label">
                      <pre
                        data-testid={`node-evidence-${node.key}`}
                        className="mt-2 max-h-48 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-label"
                      >
                        {evidenceText(node.evidence)}
                      </pre>
                    </Disclosure>
                  ) : null}
                  {terminal ? (
                    <p
                      data-testid={`node-blocker-${node.key}`}
                      className="text-body-sm text-destructive"
                    >
                      <Trans>
                        This task cannot be verified. Resolve its outcome before the goal continues.
                      </Trans>
                    </p>
                  ) : null}
                  <div className="flex gap-2">
                    {canReview ? (
                      <Button size="sm" onClick={() => openReview(node)}>
                        <Trans>Review evidence</Trans>
                      </Button>
                    ) : null}
                    {node.status === "failed" && node.runId ? (
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={() => {
                          setActionError(null);
                          setRetrying(node);
                        }}
                      >
                        <Trans>Retry task</Trans>
                      </Button>
                    ) : null}
                  </div>
                </li>
              );
            })}
          </ul>
        </section>

        <Disclosure summary={t`History`} summaryClassName="text-heading2">
          <ol data-testid="goal-events" className="mt-2 space-y-1 text-body-sm">
            {detail.events.map((event) => (
              <li key={event.seq} className="flex gap-3 text-muted-foreground">
                <span className="shrink-0 text-label">#{event.seq}</span>
                <span>{event.type}</span>
                <span className="text-label">{new Date(event.createdAt).toLocaleString()}</span>
              </li>
            ))}
          </ol>
        </Disclosure>

        {reviewing ? (
          <Dialog open onOpenChange={(open) => (open ? undefined : closeReview())}>
            <DialogContent>
              <DialogHeader>
                <DialogTitle>
                  <Trans>Verify task</Trans>: {reviewing.key}
                </DialogTitle>
              </DialogHeader>
              <p className="text-body-sm text-muted-foreground">
                <Trans>
                  Inspect the persisted evidence, then describe what you checked. Verification is
                  never automatic.
                </Trans>
              </p>
              {reviewing.evidence ? (
                <pre className="max-h-40 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-label">
                  {evidenceText(reviewing.evidence)}
                </pre>
              ) : null}
              <label
                className="flex items-start gap-2 text-body-sm"
                htmlFor="goal-evidence-checked"
              >
                <Checkbox
                  id="goal-evidence-checked"
                  data-testid="review-confirm-checkbox"
                  checked={inspected}
                  disabled={busy}
                  onCheckedChange={(checked) => setInspected(checked === true)}
                />
                <Trans>I inspected the evidence for this task.</Trans>
              </label>
              <Textarea
                data-testid="review-summary"
                aria-label={t`Evidence summary`}
                value={summary}
                disabled={busy}
                minLength={80}
                maxLength={2000}
                placeholder={t`Describe the evidence you checked (at least 80 characters)`}
                onChange={(event) => setSummary(event.target.value)}
              />
              {actionError ? (
                <p role="alert" className="text-body text-destructive">
                  {actionError}
                </p>
              ) : null}
              <DialogFooter>
                <Button variant="ghost" disabled={busy} onClick={closeReview}>
                  <Trans>Cancel</Trans>
                </Button>
                <Button
                  data-testid="review-submit"
                  disabled={busy || !inspected || summary.trim().length < 80}
                  onClick={() => void submitReview()}
                >
                  <Trans>Confirm verification</Trans>
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
        ) : null}

        {retrying ? (
          <ConfirmDialog
            title={t`Retry failed task?`}
            description={t`A new attempt will use a distinct idempotency nonce. The previous run and its effects stay in history.`}
            confirmLabel={t`Retry task`}
            busy={busy}
            error={actionError}
            onCancel={closeRetry}
            onConfirm={() => void confirmRetry()}
          />
        ) : null}
      </div>
    );
  }

  return (
    <div data-testid="goal-list" className="mx-auto w-full max-w-3xl space-y-4 px-4 py-6">
      {error ? (
        <p role="alert" className="text-body text-destructive">
          {error}
        </p>
      ) : null}
      {loading ? <PageLoading /> : null}
      {!loading && goals.length === 0 && !error ? (
        <p data-testid="goals-empty" className="text-body-sm text-muted-foreground">
          <Trans>No goals yet.</Trans>
        </p>
      ) : null}
      <ul className="divide-y divide-border rounded-xl border border-border">
        {goals.map((goal) => (
          <li key={goal.id} data-testid="goal-row" className="px-4 py-4">
            <Button
              variant="ghost"
              className="h-auto w-full justify-start px-0 text-start font-normal"
              onClick={() => onSelectGoal(goal.id)}
            >
              <span className="min-w-0 space-y-1">
                <span className="block truncate text-body font-medium">{goal.objective}</span>
                <span className="block text-label text-muted-foreground">
                  {goal.status} · {new Date(goal.updatedAt).toLocaleString()}
                </span>
              </span>
            </Button>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Owner-scoped goals screen. The server derives owner identity from the session. */
export function GoalsPage() {
  const { t } = useLingui();
  const queries = useSpaceQueries();
  const queryClient = useQueryClient();
  const list = useQuery(queries.charlieGoals.list.queryOptions());
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const detail = useQuery({
    ...queries.charlieGoals.get.queryOptions({ input: { goalId: selectedId ?? "" } }),
    enabled: Boolean(selectedId),
  });

  const refresh = async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: queries.charlieGoals.list.key() }),
      selectedId
        ? queryClient.invalidateQueries({
            queryKey: queries.charlieGoals.get.key({ input: { goalId: selectedId } }),
          })
        : Promise.resolve(),
    ]);
  };

  return (
    <div className="flex h-full min-w-0 flex-col overflow-hidden bg-background text-foreground">
      <WindowChrome />
      <header className="flex items-center gap-3 border-b px-4 py-3">
        <Link to="/app" className="text-body-sm text-muted-foreground" aria-label={t`Back`}>
          <Trans>Goals</Trans>
        </Link>
      </header>
      <main className="min-h-0 flex-1 overflow-y-auto">
        <GoalsView
          goals={list.data?.goals ?? []}
          detail={detail.data ?? null}
          selectedGoalId={selectedId}
          loading={list.isPending || (Boolean(selectedId) && detail.isPending)}
          error={list.error ? errorText(list.error, t`Goals are unavailable.`) : null}
          onSelectGoal={setSelectedId}
          onBack={() => setSelectedId(null)}
          onSubmitReview={async (nodeKey, runId, evidenceSummary) => {
            if (!selectedId) return;
            await rpc.charlieGoals.ownerReview({
              goalId: selectedId,
              nodeKey,
              runId,
              evidenceSummary,
            });
            await refresh();
          }}
          onRetryNode={async (nodeKey) => {
            if (!selectedId) return;
            await rpc.charlieGoals.retryNode({ goalId: selectedId, nodeKey });
            await refresh();
          }}
        />
      </main>
    </div>
  );
}
