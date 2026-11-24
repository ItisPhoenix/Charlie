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
import { useRef, useState } from "react";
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

type EvidenceCursors = {
  messages?: string;
  effects?: string;
  artifacts?: string;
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
  onReconcileRefusal: (
    runId: string,
    effect: GoalRunEvidenceView["effects"][number],
    note: string,
  ) => Promise<void>;
  onOpenRunEvidence: (runId: string, cursors?: EvidenceCursors) => Promise<GoalRunEvidenceView>;
  onPreviewArtifact: (runId: string, artifactId: string) => Promise<GoalArtifactEvidenceView>;
  onViewFullArtifact: (runId: string, artifactId: string) => Promise<GoalArtifactFullView>;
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

/** Read-only view of the persisted Run evidence an owner inspects before review. */
function RunEvidencePanel({
  evidence,
  olderPages,
  loading,
  error,
  testId,
  onPreviewArtifact,
  onViewFullArtifact,
  onReconcileRefusal,
  fullArtifacts,
  unresolvedArtifacts,
  fullFailures,
  fullLoading,
  preview,
  previewLoading,
  previewError,
  onLoadOlder,
  olderLoading,
}: {
  evidence: GoalRunEvidenceView | null;
  olderPages: GoalRunEvidenceView[];
  loading: boolean;
  error: string | null;
  testId: string;
  onPreviewArtifact: (artifactId: string) => void;
  onViewFullArtifact: (artifactId: string) => void;
  onReconcileRefusal: (effect: GoalRunEvidenceView["effects"][number]) => void;
  fullArtifacts: Record<string, string>;
  unresolvedArtifacts: string[];
  fullFailures: Record<string, string>;
  fullLoading: boolean;
  preview: { artifactId: string; view: GoalArtifactEvidenceView } | null;
  previewLoading: boolean;
  previewError: string | null;
  onLoadOlder: () => void;
  olderLoading: boolean;
}) {
  const pages = evidence ? [evidence, ...olderPages] : [];
  const last = pages.at(-1);
  const hasOlder = Boolean(
    last?.cursors.messages || last?.cursors.effects || last?.cursors.artifacts,
  );
  const unique = <T extends { id: string }>(items: T[]) => [
    ...new Map(items.map((item) => [item.id, item])).values(),
  ];
  const messages = unique(pages.flatMap((page) => page.messages));
  const effects = unique(pages.flatMap((page) => page.effects));
  const artifacts = unique(pages.flatMap((page) => page.artifacts));
  const truncatedContent =
    messages.some((message) => message.contentTruncated) ||
    effects.some((effect) => effect.summaryTruncated || effect.factsTruncated);
  const truncatedNames = artifacts.some((artifact) => artifact.nameTruncated);

  return (
    <div data-testid={testId} className="space-y-2 text-body-sm">
      {loading ? (
        <p data-testid={`${testId}-loading`} className="text-muted-foreground">
          <Trans>Loading run evidence…</Trans>
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="text-destructive">
          {error}
        </p>
      ) : null}
      {evidence ? (
        <div className="max-h-64 space-y-2 overflow-auto rounded-lg bg-muted p-3 text-label">
          <p>
            <Trans>Run</Trans> {evidence.runId} · {evidence.botName} · {evidence.status} ·{" "}
            <Trans>Generation</Trans> {evidence.generation ?? "—"}
          </p>
          {!evidence.complete ? (
            <p data-testid={`${testId}-incomplete`} className="text-destructive">
              <Trans>
                Some evidence is missing or truncated. Owner verification is unavailable.
              </Trans>{" "}
              <Trans>
                The first page supports at most {evidence.limits.messages} messages,{" "}
                {evidence.limits.effects} effects and {evidence.limits.artifacts} artifacts.
              </Trans>
            </p>
          ) : null}
          {unresolvedArtifacts.length > 0 ? (
            <p data-testid={`${testId}-artifacts-unresolved`} className="text-destructive">
              <Trans>
                {unresolvedArtifacts.length} truncated artifact(s) still need full inspection. Owner
                verification is unavailable.
              </Trans>
            </p>
          ) : null}
          {previewLoading || fullLoading ? (
            <p data-testid={`${testId}-preview-loading`} className="text-muted-foreground">
              <Trans>Reading artifact evidence… Owner verification is paused.</Trans>
            </p>
          ) : null}
          {truncatedContent ? (
            <p data-testid={`${testId}-content-truncated`} className="text-destructive">
              <Trans>Some message content was omitted. Owner verification is unavailable.</Trans>
            </p>
          ) : null}
          {truncatedNames ? (
            <p data-testid={`${testId}-artifact-truncated`} className="text-destructive">
              <Trans>An artifact reference was truncated. Owner verification is unavailable.</Trans>
            </p>
          ) : null}
          {messages.flatMap((message) =>
            message.text
              ? [
                  <p key={`${message.id}-text`} data-testid={`${testId}-output`}>
                    {message.text}
                  </p>,
                ]
              : [],
          )}
          {messages.flatMap((message) =>
            message.toolSteps.map((step, index) => (
              <p key={`${message.id}-step-${index}`} data-testid={`${testId}-tool-step`}>
                <Trans>Tool</Trans>: {step.label} ({step.count})
              </p>
            )),
          )}
          {effects.map((effect) => (
            <div key={effect.id} className="space-y-1">
              <p data-testid={`${testId}-effect`}>
                <Trans>Effect</Trans>: {effect.outcome} ({effect.status}) · {effect.summary}
              </p>
              {effect.refusalReason ? (
                <>
                  <p data-testid={`${testId}-operation`}>
                    <Trans>Refused operation</Trans>: {effect.operationSummary}
                  </p>
                  <p data-testid={`${testId}-refusal-reason`}>
                    <Trans>Refusal reason</Trans>: {effect.refusalReason}
                  </p>
                </>
              ) : null}
              {effect.reconciliation === "audited" ? (
                <p data-testid={`${testId}-reconciled`} className="text-muted-foreground">
                  <Trans>Reconciled by the owner; the original effect is unchanged.</Trans>
                </p>
              ) : effect.refusalReason ? (
                <Button
                  size="sm"
                  variant="outline"
                  data-testid={`${testId}-reconcile-refusal`}
                  data-effect={effect.id}
                  onClick={() => onReconcileRefusal(effect)}
                >
                  <Trans>Reconcile refusal</Trans>
                </Button>
              ) : null}
            </div>
          ))}
          {artifacts.map((artifact) => (
            <span key={artifact.id} className="flex flex-wrap items-center gap-2">
              <span data-testid={`${testId}-artifact`}>
                <Trans>Artifact</Trans>: {artifact.name}
              </span>
              {artifact.previewable ? (
                <>
                  <Button
                    size="sm"
                    variant="ghost"
                    data-testid={`${testId}-artifact-preview`}
                    data-artifact={artifact.id}
                    onClick={() => onPreviewArtifact(artifact.id)}
                  >
                    <Trans>Preview</Trans>
                  </Button>
                  {unresolvedArtifacts.includes(artifact.id) ? (
                    <Button
                      size="sm"
                      variant="ghost"
                      data-testid={`${testId}-artifact-full`}
                      data-artifact={artifact.id}
                      onClick={() => onViewFullArtifact(artifact.id)}
                      disabled={fullLoading}
                    >
                      <Trans>View full artifact</Trans>
                    </Button>
                  ) : null}
                  {fullArtifacts[artifact.id] !== undefined ? (
                    <span
                      data-testid={`${testId}-artifact-full-loaded`}
                      className="text-muted-foreground"
                    >
                      <Trans>Full artifact inspected</Trans>
                    </span>
                  ) : null}
                  {fullFailures[artifact.id] ? (
                    <span
                      data-testid={`${testId}-artifact-full-failed`}
                      className="text-destructive"
                    >
                      {fullFailures[artifact.id]}
                    </span>
                  ) : null}
                </>
              ) : (
                <span
                  data-testid={`${testId}-artifact-unsupported`}
                  className="text-muted-foreground"
                >
                  <Trans>Preview unavailable for this format</Trans>
                </span>
              )}
            </span>
          ))}
          {preview ? (
            <div className="border-t pt-2">
              <div
                data-testid={`${testId}-artifact-preview-text`}
                className="max-h-40 max-w-full overflow-auto break-all whitespace-pre-wrap"
              >
                {fullArtifacts[preview.artifactId] ?? preview.view.text}
              </div>
              {preview.view.truncated && fullArtifacts[preview.artifactId] === undefined ? (
                <p
                  data-testid={`${testId}-artifact-preview-truncated`}
                  className="text-destructive"
                >
                  <Trans>
                    Only the first {evidence.limits.previewBytes} bytes are shown. Open the full
                    artifact before verification.
                  </Trans>
                </p>
              ) : null}
              {previewError ? (
                <p role="alert" className="text-destructive">
                  {previewError}
                </p>
              ) : null}
            </div>
          ) : null}
          {previewLoading ? (
            <p data-testid={`${testId}-artifact-preview-loading`} className="text-muted-foreground">
              <Trans>Loading artifact…</Trans>
            </p>
          ) : null}
          {hasOlder ? (
            <Button
              size="sm"
              variant="ghost"
              data-testid={`${testId}-older`}
              onClick={onLoadOlder}
              disabled={olderLoading}
            >
              {olderLoading ? (
                <Trans>Loading older evidence…</Trans>
              ) : (
                <Trans>Older evidence available</Trans>
              )}
            </Button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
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
  onReconcileRefusal,
  onOpenRunEvidence,
  onPreviewArtifact,
  onViewFullArtifact,
}: GoalsViewProps) {
  const { t } = useLingui();
  const [reviewing, setReviewing] = useState<GoalNodeView | null>(null);
  const [summary, setSummary] = useState("");
  const [inspected, setInspected] = useState(false);
  const [retrying, setRetrying] = useState<GoalNodeView | null>(null);
  const [reconciling, setReconciling] = useState<{
    runId: string;
    effect: GoalRunEvidenceView["effects"][number];
  } | null>(null);
  const [reconcileChecked, setReconcileChecked] = useState(false);
  const [reconcileNote, setReconcileNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [evidence, setEvidence] = useState<GoalRunEvidenceView | null>(null);
  const [evidenceRunId, setEvidenceRunId] = useState<string | null>(null);
  const [evidenceLoading, setEvidenceLoading] = useState(false);
  const [evidenceError, setEvidenceError] = useState<string | null>(null);
  const [inspecting, setInspecting] = useState(false);
  const [olderPages, setOlderPages] = useState<GoalRunEvidenceView[]>([]);
  const [olderLoading, setOlderLoading] = useState(false);
  // One entry per displayed page, aligned with [evidence, ...olderPages]. These
  // are the cursors that produced each page, so a refresh keeps pagination.
  const pageCursors = useRef<EvidenceCursors[]>([]);
  const [preview, setPreview] = useState<{
    artifactId: string;
    view: GoalArtifactEvidenceView;
  } | null>(null);
  // Per-artifact preview views let a later full read select and display that
  // same artifact without discarding the requirement held for another one.
  const [previewViews, setPreviewViews] = useState<Record<string, GoalArtifactEvidenceView>>({});
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [fullArtifacts, setFullArtifacts] = useState<Record<string, string>>({});
  const [unresolvedArtifacts, setUnresolvedArtifacts] = useState<string[]>([]);
  const [fullFailures, setFullFailures] = useState<Record<string, string>>({});
  const [fullLoading, setFullLoading] = useState(false);
  // In-flight preview or full reads, one entry per artifact. The server blocks
  // verification while any required inspection remains unresolved, so the gate
  // counts every outstanding request, not just the latest selection.
  const [activeArtifacts, setActiveArtifacts] = useState<string[]>([]);
  const inspectionSession = useRef(0);
  const inspectionSequence = useRef(0);
  const activeRequests = useRef<Map<string, Set<number>>>(new Map());
  const latestSelection = useRef(0);

  type InspectionRequest = { artifactId: string; session: number; id: number };
  const isSessionStale = (request: InspectionRequest) =>
    inspectionSession.current !== request.session;
  // Stale means the session changed, a newer request superseded this selection,
  // or the request is no longer outstanding; late responses must not touch the
  // gate or the selected preview.
  const isStale = (request: InspectionRequest) =>
    isSessionStale(request) ||
    request.id !== latestSelection.current ||
    !activeRequests.current.get(request.artifactId)?.has(request.id);

  /** Begin a request for one artifact; every outstanding request is tracked. */
  const beginInspectionRequest = (artifactId: string): InspectionRequest => {
    const request: InspectionRequest = {
      artifactId,
      session: inspectionSession.current,
      id: ++inspectionSequence.current,
    };
    latestSelection.current = request.id;
    const requests = activeRequests.current.get(artifactId) ?? new Set<number>();
    requests.add(request.id);
    activeRequests.current.set(artifactId, requests);
    setActiveArtifacts((current) =>
      current.includes(artifactId) ? current : [...current, artifactId],
    );
    return request;
  };

  /** Every completed request clears its own in-flight state; reports if busy. */
  const finishInspectionRequest = (request: InspectionRequest): boolean => {
    const requests = activeRequests.current.get(request.artifactId);
    if (!requests) return false;
    requests.delete(request.id);
    const stillInFlight = requests.size > 0;
    if (!stillInFlight) activeRequests.current.delete(request.artifactId);
    setActiveArtifacts((current) => current.filter((id) => activeRequests.current.has(id)));
    return stillInFlight;
  };

  /** Reset only when a new review/run starts, never on an artifact switch. */
  const resetArtifactInspection = () => {
    inspectionSession.current += 1;
    inspectionSequence.current += 1;
    latestSelection.current = inspectionSequence.current;
    activeRequests.current.clear();
    setPreview(null);
    setPreviewViews({});
    setPreviewError(null);
    setPreviewLoading(false);
    setFullArtifacts({});
    setUnresolvedArtifacts([]);
    setFullFailures({});
    setFullLoading(false);
    setActiveArtifacts([]);
  };

  /** Release cached bytes when an inspection session closes. */
  const releaseArtifactContent = () => {
    inspectionSession.current += 1;
    inspectionSequence.current += 1;
    latestSelection.current = inspectionSequence.current;
    activeRequests.current.clear();
    setPreview(null);
    setPreviewViews({});
    setFullArtifacts({});
    setActiveArtifacts([]);
  };

  const loadEvidence = async (runId: string) => {
    setEvidence(null);
    setEvidenceRunId(null);
    setEvidenceError(null);
    setOlderPages([]);
    pageCursors.current = [{}];
    // A reload replaces the inspected rows; any open confirmation must be
    // re-bound to the newly displayed evidence.
    setReconciling(null);
    resetArtifactInspection();
    setEvidenceLoading(true);
    try {
      const loaded = await onOpenRunEvidence(runId);
      setEvidence(loaded);
      setEvidenceRunId(loaded.runId);
    } catch (cause) {
      setEvidenceError(errorText(cause, t`Run evidence could not be loaded.`));
    } finally {
      setEvidenceLoading(false);
    }
  };

  /** Only streams that still have a cursor are requested; exhausted ones are omitted. */
  const activeCursors = (page: GoalRunEvidenceView): EvidenceCursors => {
    const cursors: EvidenceCursors = {};
    if (page.cursors.messages) cursors.messages = page.cursors.messages;
    if (page.cursors.effects) cursors.effects = page.cursors.effects;
    if (page.cursors.artifacts) cursors.artifacts = page.cursors.artifacts;
    return cursors;
  };

  const loadOlder = async () => {
    if (olderLoading) return;
    const last = olderPages.at(-1) ?? evidence;
    if (!last || !evidenceRunId) return;
    const cursors = activeCursors(last);
    if (!cursors.messages && !cursors.effects && !cursors.artifacts) return;
    setOlderLoading(true);
    try {
      const page = await onOpenRunEvidence(evidenceRunId, cursors);
      pageCursors.current = [...pageCursors.current, cursors];
      setOlderPages((pages) => [...pages, page]);
    } catch (cause) {
      setEvidenceError(errorText(cause, t`Earlier evidence could not be loaded.`));
    } finally {
      setOlderLoading(false);
    }
  };

  /** Re-read every displayed page with its own cursor after a decision. */
  const refreshEvidence = async (runId: string) => {
    try {
      const pages = await Promise.all(
        pageCursors.current.map((cursors) => onOpenRunEvidence(runId, cursors)),
      );
      if (pages.length === 0) return;
      setEvidence(pages[0]!);
      setOlderPages(pages.slice(1));
      setEvidenceRunId(pages[0]!.runId);
    } catch (cause) {
      setEvidenceError(errorText(cause, t`Evidence could not be refreshed.`));
    }
  };

  /** Begin a request for one artifact and mark it in flight. */

  const previewArtifact = async (runId: string, artifactId: string) => {
    const request = beginInspectionRequest(artifactId);
    setPreview(null);
    setPreviewError(null);
    setPreviewLoading(true);
    try {
      const view = await onPreviewArtifact(runId, artifactId);
      // Obligations are per artifact and independent of which preview wins the
      // race, so switching mid-load can never discard a truncation finding —
      // unless the inspection session already closed, in which case late
      // responses must not modify the gate at all.
      if (view.truncated && fullArtifacts[artifactId] === undefined && !isSessionStale(request)) {
        setUnresolvedArtifacts((ids) => (ids.includes(artifactId) ? ids : [...ids, artifactId]));
      }
      if (isStale(request)) return;
      setPreviewViews((views) => ({ ...views, [artifactId]: view }));
      setPreview({ artifactId, view });
    } catch (cause) {
      if (!isSessionStale(request)) {
        // A failed preview is an inspection gap too: keep it outstanding per
        // artifact so switching to another preview cannot bypass verification.
        setUnresolvedArtifacts((ids) => (ids.includes(artifactId) ? ids : [...ids, artifactId]));
      }
      if (isStale(request)) return;
      setPreviewError(errorText(cause, t`Artifact preview could not be loaded.`));
      setPreview({
        artifactId,
        view: {
          artifactId,
          name: "",
          mimeType: "",
          size: 0,
          previewable: false,
          truncated: false,
          text: "",
        },
      });
    } finally {
      const stillInFlight = finishInspectionRequest(request);
      if (!stillInFlight && !isSessionStale(request)) setPreviewLoading(false);
    }
  };

  const viewFullArtifact = async (runId: string, artifactId: string) => {
    if (fullArtifacts[artifactId] !== undefined || activeRequests.current.has(artifactId)) {
      // Already inspected, or another read of this artifact is outstanding.
      return;
    }
    const request = beginInspectionRequest(artifactId);
    setPreviewError(null);
    setFullLoading(true);
    try {
      const full = await onViewFullArtifact(runId, artifactId);
      if (isStale(request)) return;
      if (!full.ok) {
        // Keep the obligation unresolved when the full artifact cannot be
        // inspected, so verification stays blocked.
        setFullFailures((current) => ({
          ...current,
          [artifactId]:
            full.reason === "too_large"
              ? t`Full artifact exceeds the view limit.`
              : full.reason === "unsupported_encoding"
                ? t`Full artifact is not valid UTF-8.`
                : full.reason === "hash_mismatch"
                  ? t`Full artifact does not match the recorded content hash.`
                  : t`Full artifact could not be opened.`,
        }));
        return;
      }
      // Show the inspected artifact before resolving its obligation. Clearing
      // the requirement while another artifact's preview is on screen would
      // mean the full content was retrieved but never actually displayed.
      const meta = [
        ...(evidence?.artifacts ?? []),
        ...olderPages.flatMap((page) => page.artifacts),
      ].find((item) => item.id === artifactId);
      const view: GoalArtifactEvidenceView = previewViews[artifactId] ?? {
        artifactId,
        name: meta?.name ?? "",
        mimeType: meta?.mimeType ?? "",
        size: meta?.size ?? full.bytes,
        previewable: true,
        truncated: true,
        text: "",
      };
      setPreview({ artifactId, view });
      setFullArtifacts((current) => ({ ...current, [artifactId]: full.text }));
      setUnresolvedArtifacts((current) => current.filter((id) => id !== artifactId));
      setFullFailures((current) => {
        const next = { ...current };
        delete next[artifactId];
        return next;
      });
    } catch (cause) {
      if (isStale(request)) return;
      setFullFailures((current) => ({
        ...current,
        [artifactId]: errorText(cause, t`Full artifact could not be opened.`),
      }));
    } finally {
      const stillInFlight = finishInspectionRequest(request);
      if (!stillInFlight && !isSessionStale(request)) setFullLoading(false);
    }
  };

  const openEvidence = (node: GoalNodeView) => {
    if (!node.runId) return;
    setActionError(null);
    setInspecting(true);
    void loadEvidence(node.runId);
  };

  const openReview = (node: GoalNodeView) => {
    setActionError(null);
    setSummary("");
    setInspected(false);
    setReviewing(node);
    if (node.runId) void loadEvidence(node.runId);
  };
  const closeReview = () => {
    if (busy) return;
    releaseArtifactContent();
    setReviewing(null);
  };
  const closeInspection = () => {
    releaseArtifactContent();
    setInspecting(false);
  };
  // A truncated preview remains an obligation for its artifact until the full
  // content has been retrieved and displayed. Any in-flight read blocks too.
  const previewBlocked =
    unresolvedArtifacts.length > 0 ||
    activeArtifacts.length > 0 ||
    previewLoading ||
    fullLoading ||
    Boolean(previewError);
  const evidenceReady = Boolean(
    reviewing?.runId &&
      evidence?.complete &&
      evidenceRunId === reviewing.runId &&
      !evidenceLoading &&
      !evidenceError &&
      !previewBlocked,
  );
  const canConfirm = evidenceReady && inspected && summary.trim().length >= 80;

  const submitReview = async () => {
    if (!reviewing?.runId || !canConfirm) return;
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

  const openReconcile = (runId: string, effect: GoalRunEvidenceView["effects"][number]) => {
    setActionError(null);
    setReconcileChecked(false);
    setReconcileNote("");
    setReconciling({ runId, effect });
  };
  const closeReconcile = () => {
    if (busy) return;
    setReconciling(null);
  };
  const inspectedEffect = reconciling
    ? (evidence?.effects.find((effect) => effect.id === reconciling.effect.id) ??
      olderPages
        .flatMap((page) => page.effects)
        .find((effect) => effect.id === reconciling.effect.id))
    : undefined;
  const evidenceStillMatches =
    Boolean(inspectedEffect) &&
    inspectedEffect?.evidenceDigest === reconciling?.effect.evidenceDigest;
  const canReconcile = Boolean(
    reconciling &&
      inspectedEffect &&
      evidenceStillMatches &&
      reconcileChecked &&
      reconcileNote.trim().length >= 20 &&
      reconciling.effect.status === "completed" &&
      reconciling.effect.refusalReason &&
      reconciling.effect.reconciliation === "none",
  );
  const confirmReconciliation = async () => {
    if (!reconciling || !canReconcile) return;
    setBusy(true);
    setActionError(null);
    try {
      await onReconcileRefusal(reconciling.runId, reconciling.effect, reconcileNote.trim());
      // Re-read every displayed page with its saved cursor so the new status is
      // shown immediately without resetting the owner's position in history.
      await refreshEvidence(reconciling.runId);
      setReconciling(null);
      toast.success(t`Refusal reconciliation saved.`);
    } catch (cause) {
      setActionError(errorText(cause, t`The refusal could not be reconciled.`));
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
                    {node.runId ? (
                      <Button
                        size="sm"
                        variant="ghost"
                        data-testid={`node-evidence-open-${node.key}`}
                        onClick={() => openEvidence(node)}
                      >
                        <Trans>Inspect run evidence</Trans>
                      </Button>
                    ) : null}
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
              <RunEvidencePanel
                evidence={evidence}
                olderPages={olderPages}
                loading={evidenceLoading}
                error={evidenceError}
                testId="review-run-evidence"
                onPreviewArtifact={(artifactId) =>
                  void previewArtifact(evidence?.runId ?? "", artifactId)
                }
                onViewFullArtifact={(artifactId) =>
                  void viewFullArtifact(evidence?.runId ?? "", artifactId)
                }
                onReconcileRefusal={(effect) => openReconcile(evidence?.runId ?? "", effect)}
                fullArtifacts={fullArtifacts}
                unresolvedArtifacts={unresolvedArtifacts}
                fullFailures={fullFailures}
                fullLoading={fullLoading}
                preview={preview}
                previewLoading={previewLoading}
                previewError={previewError}
                onLoadOlder={() => void loadOlder()}
                olderLoading={olderLoading}
              />
              <label
                className="flex items-start gap-2 text-body-sm"
                htmlFor="goal-evidence-checked"
              >
                <Checkbox
                  id="goal-evidence-checked"
                  data-testid="review-confirm-checkbox"
                  checked={inspected}
                  disabled={busy || !evidenceReady}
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
                  disabled={busy || !canConfirm}
                  onClick={() => void submitReview()}
                >
                  <Trans>Confirm verification</Trans>
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
        ) : null}

        {inspecting ? (
          <Dialog open onOpenChange={(open) => (open ? undefined : closeInspection())}>
            <DialogContent>
              <DialogHeader>
                <DialogTitle>
                  <Trans>Run evidence</Trans>
                </DialogTitle>
              </DialogHeader>
              <RunEvidencePanel
                evidence={evidence}
                olderPages={olderPages}
                loading={evidenceLoading}
                error={evidenceError}
                testId="node-run-evidence"
                onPreviewArtifact={(artifactId) =>
                  void previewArtifact(evidence?.runId ?? "", artifactId)
                }
                onViewFullArtifact={(artifactId) =>
                  void viewFullArtifact(evidence?.runId ?? "", artifactId)
                }
                onReconcileRefusal={(effect) => openReconcile(evidence?.runId ?? "", effect)}
                fullArtifacts={fullArtifacts}
                unresolvedArtifacts={unresolvedArtifacts}
                fullFailures={fullFailures}
                fullLoading={fullLoading}
                preview={preview}
                previewLoading={previewLoading}
                previewError={previewError}
                onLoadOlder={() => void loadOlder()}
                olderLoading={olderLoading}
              />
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

        {reconciling ? (
          <Dialog open onOpenChange={(open) => (open ? undefined : closeReconcile())}>
            <DialogContent>
              <DialogHeader>
                <DialogTitle>
                  <Trans>Reconcile refusal</Trans>: {reconciling.effect.id}
                </DialogTitle>
              </DialogHeader>
              <p className="text-body-sm text-muted-foreground">
                <Trans>
                  Inspect the recorded operation and refusal reason. Reconciliation is audited and
                  never changes the original effect.
                </Trans>
              </p>
              <pre
                data-testid="reconcile-evidence"
                className="max-h-32 overflow-auto whitespace-pre-wrap break-words rounded-lg bg-muted p-3 text-label"
              >
                {reconciling.effect.summary}
              </pre>
              <p data-testid="reconcile-operation">
                <Trans>Refused operation</Trans>: {reconciling.effect.operationSummary}
              </p>
              <p data-testid="reconcile-refusal-reason">
                <Trans>Refusal reason</Trans>: {reconciling.effect.refusalReason}
              </p>
              <p data-testid="reconcile-status">
                <Trans>Reconciliation status</Trans>: {reconciling.effect.reconciliation}
              </p>
              {!evidenceStillMatches ? (
                <p role="alert" className="text-body text-destructive">
                  <Trans>The inspected evidence changed. Reopen it before confirming.</Trans>
                </p>
              ) : null}
              <label
                className="flex items-start gap-2 text-body-sm"
                htmlFor="refusal-evidence-checked"
              >
                <Checkbox
                  id="refusal-evidence-checked"
                  data-testid="reconcile-confirm-checkbox"
                  checked={reconcileChecked}
                  disabled={busy || !evidenceStillMatches}
                  onCheckedChange={(checked) => setReconcileChecked(checked === true)}
                />
                <Trans>I inspected the recorded refusal evidence.</Trans>
              </label>
              <Textarea
                data-testid="reconcile-note"
                aria-label={t`Audit note`}
                value={reconcileNote}
                disabled={busy}
                minLength={20}
                maxLength={2000}
                placeholder={t`Describe what you checked (at least 20 characters)`}
                onChange={(event) => setReconcileNote(event.target.value)}
              />
              {actionError ? (
                <p role="alert" className="text-body text-destructive">
                  {actionError}
                </p>
              ) : null}
              <DialogFooter>
                <Button variant="ghost" disabled={busy} onClick={closeReconcile}>
                  <Trans>Cancel</Trans>
                </Button>
                <Button
                  data-testid="reconcile-submit"
                  disabled={busy || !canReconcile}
                  onClick={() => void confirmReconciliation()}
                >
                  <Trans>Confirm reconciliation</Trans>
                </Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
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
          onReconcileRefusal={async (runId, effect, note) => {
            if (!selectedId) throw new Error("No goal selected.");
            await rpc.charlieGoals.reconcileRefusal({
              goalId: selectedId,
              runId,
              effectId: effect.id,
              evidenceDigest: effect.evidenceDigest,
              note,
              confirmed: true,
            });
            await refresh();
          }}
          onOpenRunEvidence={async (runId, cursors) => {
            if (!selectedId) throw new Error("No goal selected.");
            return await rpc.charlieGoals.runEvidence({
              goalId: selectedId,
              runId,
              ...(cursors?.messages ? { messageCursor: cursors.messages } : {}),
              ...(cursors?.effects ? { effectCursor: cursors.effects } : {}),
              ...(cursors?.artifacts ? { artifactCursor: cursors.artifacts } : {}),
            });
          }}
          onPreviewArtifact={async (runId, artifactId) => {
            if (!selectedId) throw new Error("No goal selected.");
            return await rpc.charlieGoals.artifactEvidence({
              goalId: selectedId,
              runId,
              artifactId,
            });
          }}
          onViewFullArtifact={async (runId, artifactId) => {
            if (!selectedId) throw new Error("No goal selected.");
            // Goal-scoped, owner-authorized and size-enforced full read path;
            // the server refuses oversized artifacts before fetching bytes.
            return await rpc.charlieGoals.fullArtifactEvidence({
              goalId: selectedId,
              runId,
              artifactId,
            });
          }}
        />
      </main>
    </div>
  );
}
