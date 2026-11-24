// @vitest-environment jsdom

import type { ComponentProps, ReactNode } from "react";
import { act } from "react";
import type { Root } from "react-dom/client";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@lingui/react/macro", () => {
  const t = (parts: TemplateStringsArray, ...values: unknown[]) =>
    parts.reduce((text, part, index) => `${text}${index > 0 ? values[index - 1] : ""}${part}`, "");
  return {
    useLingui: () => ({ t }),
    Trans: ({ children }: { children: ReactNode }) => children,
  };
});

vi.mock("@rakazo/ui-web", () => {
  const Box = ({ children, ...rest }: { children?: ReactNode } & Record<string, unknown>) => (
    <div {...rest}>{children}</div>
  );
  return {
    Button: (props: ComponentProps<"button">) => <button type="button" {...props} />,
    Checkbox: ({
      onCheckedChange,
      ...props
    }: ComponentProps<"input"> & { onCheckedChange?: (checked: boolean) => void }) => (
      <input
        type="checkbox"
        {...props}
        onChange={(event) => onCheckedChange?.(event.target.checked)}
      />
    ),
    Dialog: Box,
    DialogContent: Box,
    DialogFooter: Box,
    DialogHeader: Box,
    DialogTitle: ({ children }: { children: ReactNode }) => <h2>{children}</h2>,
    Disclosure: ({ children }: { children: ReactNode }) => <div>{children}</div>,
    SectionHeading: ({ children }: { children: ReactNode }) => <h1>{children}</h1>,
    Textarea: (props: ComponentProps<"textarea">) => <textarea {...props} />,
    toast: { success: vi.fn() },
  };
});

vi.mock("../components/ConfirmDialog", () => {
  const ConfirmDialog = ({
    title,
    description,
    onConfirm,
  }: {
    title: ReactNode;
    description: ReactNode;
    onConfirm: () => void;
  }) => (
    <div data-testid="retry-confirm-dialog">
      <h2>{title}</h2>
      <p>{description}</p>
      <button type="button" data-testid="retry-confirm" onClick={onConfirm}>
        Confirm
      </button>
    </div>
  );
  return { ConfirmDialog };
});

vi.mock("./WindowChrome", () => ({
  WindowChrome: () => <div data-testid="window-chrome" />,
  Link: ({ children }: { children: ReactNode }) => <span>{children}</span>,
}));
vi.mock("../components/PageLoading", () => ({ PageLoading: () => <div>Loading</div> }));
vi.mock("../lib/query", () => ({ useSpaceQueries: () => ({}) }));
vi.mock("../lib/rpc", () => ({ rpc: {} }));
vi.mock("../lib/user-error", () => ({ errorText: (_: unknown, fallback: string) => fallback }));

import type {
  GoalArtifactEvidenceView,
  GoalArtifactFullView,
  GoalDetailView,
  GoalNodeView,
  GoalRunEvidenceView,
} from "./GoalsPage";
import { GoalsView } from "./GoalsPage";

const SUMMARY =
  "The owner opened the run evidence, compared each observation to the verification criteria, and confirmed the reported result is fully supported.";

const EVIDENCE: GoalRunEvidenceView = {
  goalId: "goal-1",
  runId: "run-1",
  nodeKey: "collect",
  generation: 1,
  runKind: "specialist",
  status: "completed",
  botId: "bot-1",
  botName: "Gordon",
  startedAt: "2026-11-23T00:00:00.000Z",
  completedAt: "2026-11-23T00:01:00.000Z",
  complete: true,
  counts: { messages: 1, effects: 1, artifacts: 1 },
  limits: {
    messages: 100,
    effects: 100,
    artifacts: 50,
    previewBytes: 65536,
    fullViewBytes: 262144,
  },
  cursors: { messages: null, effects: null, artifacts: null },
  messages: [
    {
      id: "message-1",
      role: "bot",
      seq: 2,
      createdAt: "2026-11-23T00:01:00.000Z",
      text: "Backup completed at 03:14 UTC and the journal entry is 42 bytes long.",
      textTruncated: false,
      toolSteps: [{ label: "Read journal", count: 1, succeeded: 1, failed: null, stopped: null }],
      stepsTruncated: false,
      blocksTruncated: false,
      cardLinesTruncated: false,
      contentTruncated: false,
      artifactRefs: [{ id: "artifact-1", name: "journal.txt", mimeType: "text/plain" }],
    },
  ],
  effects: [
    {
      id: "effect-1",
      kind: "read",
      status: "completed",
      outcome: "success",
      summary: "status: completed\nname: journal.txt",
      summaryTruncated: false,
      factsTruncated: false,
      refusalReason: null,
      operationSummary: "read journal.txt",
      reconciliation: "none",
      evidenceDigest: "a".repeat(64),
    },
  ],
  artifacts: [
    {
      id: "artifact-1",
      name: "journal.txt",
      mimeType: "text/plain",
      size: 42,
      hash: "hash-journal",
      createdAt: "2026-11-23T00:01:00.000Z",
      previewable: true,
      nameTruncated: false,
    },
  ],
};

const REFUSAL_EVIDENCE: GoalRunEvidenceView = {
  ...EVIDENCE,
  effects: [
    {
      id: "effect-refusal",
      kind: "shell",
      status: "completed",
      outcome: "failure",
      summary:
        "This command was not run: desktop-protection guard: protected command pkill. Shell access is still available.",
      summaryTruncated: false,
      factsTruncated: false,
      refusalReason: "protected command pkill",
      operationSummary: "shell · pkill command",
      reconciliation: "none",
      evidenceDigest: "b".repeat(64),
    },
  ],
};

const AUDIT_NOTE = "I checked the recorded command and the guard's refusal before reconciling.";

const PREVIEW = {
  artifactId: "artifact-1",
  name: "journal.txt",
  mimeType: "text/plain",
  size: 42,
  previewable: true,
  truncated: false,
  text: "journal line 1\njournal line 2",
};

const FULL_VIEW: GoalArtifactFullView = {
  artifactId: "artifact-1",
  ok: true,
  reason: null,
  bytes: 42,
  maxBytes: 262144,
  text: "journal line 1\njournal line 2",
};

function node(overrides: Partial<GoalNodeView>): GoalNodeView {
  return {
    id: "node-1",
    key: "collect",
    prompt: "Collect the evidence",
    status: "awaiting_verification",
    generation: 1,
    assigneeBotId: "bot-1",
    assigneeName: "Gordon",
    runId: "run-1",
    runStatus: "completed",
    verificationMode: "owner",
    criteria: "Owner checked the log timestamps",
    evidence: { verificationStatus: "unverified", runStatus: "completed" },
    attemptCount: 1,
    ...overrides,
  };
}

function detail(nodes: GoalNodeView[], status = "paused"): GoalDetailView {
  return {
    id: "goal-1",
    objective: "Verify the backup result",
    status,
    pauseReason: "terminal_node_blocker",
    updatedAt: "2026-11-23T00:00:00.000Z",
    progress: {
      total: nodes.length,
      verified: 0,
      awaitingVerification: 1,
      running: 0,
      pending: 0,
      failed: nodes.filter((item) => item.status === "failed").length,
      uncertain: nodes.filter((item) => item.status === "uncertain").length,
      cancelled: 0,
    },
    nodes,
    events: [
      { seq: 1, type: "goal.drafted", payload: {}, createdAt: "2026-11-23T00:00:00.000Z" },
      {
        seq: 2,
        type: "goal.paused",
        payload: { reason: "terminal_node_blocker" },
        createdAt: "2026-11-23T00:01:00.000Z",
      },
    ],
  };
}

type Props = ComponentProps<typeof GoalsView>;

let container: HTMLDivElement;
let root: Root;

async function render(props: Partial<Props>) {
  await act(async () => {
    root.render(
      <GoalsView
        goals={[]}
        detail={null}
        selectedGoalId={null}
        loading={false}
        error={null}
        onSelectGoal={() => undefined}
        onBack={() => undefined}
        onSubmitReview={async () => undefined}
        onRetryNode={async () => undefined}
        onReconcileRefusal={async () => undefined}
        onOpenRunEvidence={async () => EVIDENCE}
        onPreviewArtifact={async () => PREVIEW}
        onViewFullArtifact={async () => FULL_VIEW}
        {...props}
      />,
    );
  });
}

function findByText(text: string): HTMLElement {
  const target = [...container.querySelectorAll("button")].find((item) =>
    item.textContent?.includes(text),
  );
  if (!target) throw new Error(`Missing button containing ${text}`);
  return target;
}

function submitButton(): HTMLButtonElement {
  const target = container.querySelector("[data-testid='review-submit']");
  if (!target) throw new Error("Missing review submit button");
  return target as HTMLButtonElement;
}

function textareaElement(): HTMLTextAreaElement {
  const target = container.querySelector("textarea");
  if (!target) throw new Error("Missing evidence summary textarea");
  return target as HTMLTextAreaElement;
}

async function click(target: Element) {
  await act(async () => {
    target.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await Promise.resolve();
    await Promise.resolve();
  });
}

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("GoalsView", () => {
  it("shows attention in the list and dependencies in the detail", async () => {
    const goal = {
      id: "goal-1",
      objective: "Verify the backup result",
      status: "paused",
      updatedAt: "2026-11-23T00:00:00.000Z",
      progress: {
        total: 2,
        verified: 0,
        awaitingVerification: 1,
        running: 0,
        pending: 1,
        failed: 1,
        uncertain: 0,
        cancelled: 0,
      },
      needsAttention: true,
    };
    await render({ goals: [goal] });
    expect(container.querySelector('[data-testid="goal-attention-goal-1"]')).not.toBeNull();
    expect(container.querySelector('[data-testid="goal-list"]')?.textContent).toContain("0/2");
    await render({
      goals: [goal],
      detail: detail([
        node({ dependsOn: ["prepare"] }),
        node({ id: "node-2", key: "broken", status: "failed", runId: null }),
      ]),
      selectedGoalId: "goal-1",
    });
    expect(container.querySelector('[data-testid="goal-detail"]')).not.toBeNull();
    expect(container.querySelector('[data-testid="node-deps-collect"]')?.textContent).toContain(
      "prepare",
    );
  });

  it("shows the pause reason and clearly marks failed and uncertain tasks", async () => {
    await render({
      selectedGoalId: "goal-1",
      detail: detail([
        node({ id: "n1", key: "collect" }),
        node({ id: "n2", key: "broken", status: "failed", runStatus: "failed" }),
        node({ id: "n3", key: "maybe", status: "uncertain", runStatus: "running" }),
      ]),
    });
    expect(container.querySelector("[data-testid='goal-pause-reason']")?.textContent).toBe(
      "terminal_node_blocker",
    );
    expect(container.querySelector("[data-testid='node-status-broken']")?.textContent).toBe(
      "failed",
    );
    expect(container.querySelector("[data-testid='node-blocker-broken']")).not.toBeNull();
    expect(container.querySelector("[data-testid='node-blocker-maybe']")).not.toBeNull();
    expect(container.querySelector("[data-testid='node-run-collect']")?.textContent).toBe("run-1");
    expect(container.querySelectorAll("[data-testid='goal-events'] li")).toHaveLength(2);
  });

  it("requires inspection and a written summary before owner verification", async () => {
    const onSubmitReview = vi.fn(async () => undefined);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onSubmitReview,
    });

    await click(findByText("Review evidence"));
    const submit = container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!;
    expect(submit.disabled).toBe(true);
    const checkbox = container.querySelector<HTMLInputElement>(
      "[data-testid='review-confirm-checkbox']",
    )!;
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(container.querySelector("[data-testid='review-run-evidence']")?.textContent).toContain(
      "Backup completed at 03:14 UTC",
    );
    expect(checkbox.disabled).toBe(false);

    await act(async () => {
      checkbox.click();
    });
    expect(checkbox.checked).toBe(true);
    expect(submit.disabled).toBe(true);

    const textarea = container.querySelector<HTMLTextAreaElement>(
      "[data-testid='review-summary']",
    )!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textarea,
        SUMMARY,
      );
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(submit.disabled).toBe(false);

    await click(submit);
    expect(onSubmitReview).toHaveBeenCalledWith("collect", "run-1", SUMMARY);
  });

  it("requires inspected evidence and an audit note before reconciling a refusal", async () => {
    const onReconcileRefusal = vi.fn(async () => undefined);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n2", key: "broken", status: "failed", runStatus: "failed" })]),
      onOpenRunEvidence: async () => REFUSAL_EVIDENCE,
      onReconcileRefusal,
    });

    await click(findByText("Inspect run evidence"));
    expect(
      container.querySelector("[data-testid='node-run-evidence-operation']")?.textContent,
    ).toContain("shell · pkill command");
    const open = container.querySelector<HTMLButtonElement>(
      "[data-testid='node-run-evidence-reconcile-refusal']",
    )!;
    expect(open.dataset.effect).toBe("effect-refusal");
    await click(open);

    expect(container.querySelector("[data-testid='reconcile-evidence']")?.textContent).toContain(
      "desktop-protection guard",
    );
    expect(container.querySelector("[data-testid='reconcile-operation']")?.textContent).toContain(
      "shell · pkill command",
    );
    expect(
      container.querySelector("[data-testid='reconcile-refusal-reason']")?.textContent,
    ).toContain("protected command pkill");
    expect(container.querySelector("[data-testid='reconcile-status']")?.textContent).toContain(
      "none",
    );
    const submit = container.querySelector<HTMLButtonElement>("[data-testid='reconcile-submit']")!;
    expect(submit.disabled).toBe(true);
    const checkbox = container.querySelector<HTMLInputElement>(
      "[data-testid='reconcile-confirm-checkbox']",
    )!;
    await act(async () => checkbox.click());
    expect(submit.disabled).toBe(true);

    const textarea = container.querySelector<HTMLTextAreaElement>(
      "[data-testid='reconcile-note']",
    )!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textarea,
        AUDIT_NOTE,
      );
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(submit.disabled).toBe(false);
    await click(submit);
    expect(onReconcileRefusal).toHaveBeenCalledWith(
      "run-1",
      REFUSAL_EVIDENCE.effects[0],
      AUDIT_NOTE,
    );
  });

  it("shows already reconciled refusals without offering another decision", async () => {
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n2", key: "broken", status: "failed", runStatus: "failed" })]),
      onOpenRunEvidence: async () => ({
        ...REFUSAL_EVIDENCE,
        effects: [{ ...REFUSAL_EVIDENCE.effects[0]!, reconciliation: "audited" }],
      }),
    });
    await click(findByText("Inspect run evidence"));
    expect(container.querySelector("[data-testid='node-run-evidence-reconciled']")).not.toBeNull();
    expect(
      container.querySelector("[data-testid='node-run-evidence-reconcile-refusal']"),
    ).toBeNull();
  });

  it("requires explicit confirmation before retrying a failed node", async () => {
    const onRetryNode = vi.fn(async () => undefined);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n2", key: "broken", status: "failed", runStatus: "failed" })]),
      onRetryNode,
    });

    expect(container.querySelector("[data-testid='retry-confirm-dialog']")).toBeNull();
    await click(findByText("Retry task"));
    expect(container.querySelector("[data-testid='retry-confirm-dialog']")).not.toBeNull();
    expect(onRetryNode).not.toHaveBeenCalled();
    await click(container.querySelector("[data-testid='retry-confirm']")!);
    expect(onRetryNode).toHaveBeenCalledWith("broken");
  });

  it("displays actual Run output, tool steps, artifacts and effect outcomes before review", async () => {
    const onOpenRunEvidence = vi.fn(async () => EVIDENCE);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence,
    });

    await click(container.querySelector("[data-testid='node-evidence-open-collect']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(onOpenRunEvidence).toHaveBeenCalledWith("run-1");
    const panel = container.querySelector("[data-testid='node-run-evidence']")!;
    expect(panel.querySelector("[data-testid='node-run-evidence-output']")?.textContent).toContain(
      "Backup completed at 03:14 UTC",
    );
    expect(
      panel.querySelector("[data-testid='node-run-evidence-tool-step']")?.textContent,
    ).toContain("Read journal");
    expect(
      panel.querySelector("[data-testid='node-run-evidence-artifact']")?.textContent,
    ).toContain("journal.txt");
    expect(panel.querySelector("[data-testid='node-run-evidence-effect']")?.textContent).toContain(
      "success",
    );
    expect(panel.querySelector("[data-testid='node-run-evidence-effect']")?.textContent).toContain(
      "journal.txt",
    );
  });

  it("opens a bounded artifact preview from the evidence panel", async () => {
    const onPreviewArtifact = vi.fn(async () => PREVIEW);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onPreviewArtifact,
    });
    await click(container.querySelector("[data-testid='node-evidence-open-collect']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='node-run-evidence-artifact-preview']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(onPreviewArtifact).toHaveBeenCalledWith("run-1", "artifact-1");
    expect(
      container.querySelector("[data-testid='node-run-evidence-artifact-preview-text']")
        ?.textContent,
    ).toContain("journal line 1");
  });

  it("never permits owner verification when evidence is incomplete", async () => {
    const onSubmitReview = vi.fn(async () => undefined);
    const incomplete = {
      ...EVIDENCE,
      complete: false,
      cursors: { messages: "older-1", effects: null, artifacts: null },
    };
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onSubmitReview,
      onOpenRunEvidence: async () => incomplete,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-incomplete']"),
    ).not.toBeNull();
    const checkbox = container.querySelector<HTMLInputElement>(
      "[data-testid='review-confirm-checkbox']",
    )!;
    const submit = container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!;
    expect(checkbox.disabled).toBe(true);
    expect(submit.disabled).toBe(true);
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textareaElement(),
        SUMMARY,
      );
      textareaElement().dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(submit.disabled).toBe(true);
    await click(submit);
    expect(onSubmitReview).not.toHaveBeenCalled();
  });

  it("cannot complete owner review when evidence cannot be inspected", async () => {
    const onSubmitReview = vi.fn(async () => undefined);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onSubmitReview,
      onOpenRunEvidence: async () => {
        throw new Error("not authorized");
      },
    });

    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    const checkbox = container.querySelector<HTMLInputElement>(
      "[data-testid='review-confirm-checkbox']",
    )!;
    const submit = container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!;
    expect(checkbox.disabled).toBe(true);
    expect(submit.disabled).toBe(true);
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        container.querySelector("textarea"),
        SUMMARY,
      );
      container.querySelector("textarea")?.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(submit.disabled).toBe(true);
    await click(submit);
    expect(onSubmitReview).not.toHaveBeenCalled();
  });

  it("shows truncated previews explicitly and requires the full artifact before review", async () => {
    const onViewFullArtifact = vi.fn(
      async (): Promise<GoalArtifactFullView> => ({
        ...FULL_VIEW,
        text: "full artifact content",
      }),
    );
    const truncatedPreview = { ...PREVIEW, truncated: true, text: "first 64 KiB" };
    const onSubmitReview = vi.fn(async () => undefined);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onSubmitReview,
      onPreviewArtifact: async () => truncatedPreview,
      onViewFullArtifact,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-preview']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-preview-truncated']"),
    ).not.toBeNull();
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textareaElement(),
        SUMMARY,
      );
      textareaElement().dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(
      container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!.disabled,
    ).toBe(true);
    const disabledCheckbox = container.querySelector<HTMLInputElement>(
      "[data-testid='review-confirm-checkbox']",
    )!;
    expect(disabledCheckbox.disabled).toBe(true);
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-full']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(onViewFullArtifact).toHaveBeenCalledWith("run-1", "artifact-1");
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-full-loaded']"),
    ).not.toBeNull();
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-preview-text']")
        ?.textContent,
    ).toContain("full artifact content");
    const checkbox = container.querySelector<HTMLInputElement>(
      "[data-testid='review-confirm-checkbox']",
    )!;
    expect(checkbox.disabled).toBe(false);
    await act(async () => {
      checkbox.click();
    });
    expect(textareaElement().value).toHaveLength(SUMMARY.length);
    expect(
      container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!.disabled,
    ).toBe(false);
    await click(container.querySelector("[data-testid='review-submit']")!);
    expect(onSubmitReview).toHaveBeenCalled();
  });

  it("paginates only streams that still have a cursor", async () => {
    const onOpenRunEvidence = vi
      .fn()
      .mockImplementationOnce(async () => ({
        ...EVIDENCE,
        cursors: { messages: "older-message", effects: null, artifacts: null },
      }))
      .mockImplementation(async () => ({
        ...EVIDENCE,
        cursors: { messages: null, effects: null, artifacts: null },
      }));
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence,
    });
    await click(container.querySelector("[data-testid='node-evidence-open-collect']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(onOpenRunEvidence).toHaveBeenCalledTimes(1);
    await click(container.querySelector("[data-testid='node-run-evidence-older']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(onOpenRunEvidence).toHaveBeenCalledTimes(2);
    expect(onOpenRunEvidence).toHaveBeenLastCalledWith("run-1", {
      messages: "older-message",
    });
    // The continuation has no remaining cursors, so the button is gone and no
    // further request can be made for exhausted streams.
    expect(container.querySelector("[data-testid='node-run-evidence-older']")).toBeNull();
  });

  it("paginates mixed stream lengths through the UI without re-requesting exhausted streams", async () => {
    const first = { ...EVIDENCE, cursors: { messages: "m2", effects: "e2", artifacts: "a2" } };
    const second = { ...EVIDENCE, cursors: { messages: "m4", effects: null, artifacts: null } };
    const third = { ...EVIDENCE, cursors: { messages: null, effects: null, artifacts: null } };
    const onOpenRunEvidence = vi
      .fn()
      .mockImplementationOnce(async () => first)
      .mockImplementationOnce(async () => second)
      .mockImplementationOnce(async () => third);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence,
    });

    await click(container.querySelector("[data-testid='node-evidence-open-collect']")!);
    await click(container.querySelector("[data-testid='node-run-evidence-older']")!);
    await click(container.querySelector("[data-testid='node-run-evidence-older']")!);

    expect(onOpenRunEvidence).toHaveBeenCalledTimes(3);
    expect(onOpenRunEvidence.mock.calls[0]).toEqual(["run-1"]);
    expect(onOpenRunEvidence.mock.calls[1]).toEqual([
      "run-1",
      { messages: "m2", effects: "e2", artifacts: "a2" },
    ]);
    // Effects and artifacts were exhausted on the second page, so only the
    // still-active message stream is carried into the third request.
    expect(onOpenRunEvidence.mock.calls[2]).toEqual(["run-1", { messages: "m4" }]);
    expect(container.querySelector("[data-testid='node-run-evidence-older']")).toBeNull();
  });

  it("refreshes paged evidence with the new reconciliation status after confirmation", async () => {
    const paged = {
      ...REFUSAL_EVIDENCE,
      cursors: { messages: "m2", effects: null, artifacts: null },
    };
    const older = { ...EVIDENCE, cursors: { messages: null, effects: null, artifacts: null } };
    const audited = {
      ...paged,
      effects: [{ ...REFUSAL_EVIDENCE.effects[0]!, reconciliation: "audited" as const }],
    };
    const onOpenRunEvidence = vi
      .fn()
      .mockImplementationOnce(async () => paged)
      .mockImplementationOnce(async () => older)
      .mockImplementationOnce(async () => audited)
      .mockImplementationOnce(async () => older);
    const onReconcileRefusal = vi.fn(async () => undefined);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n2", key: "broken", status: "failed", runStatus: "failed" })]),
      onOpenRunEvidence,
      onReconcileRefusal,
    });

    await click(findByText("Inspect run evidence"));
    await click(container.querySelector("[data-testid='node-run-evidence-older']")!);
    await click(container.querySelector("[data-testid='node-run-evidence-reconcile-refusal']")!);
    await act(async () => {
      container
        .querySelector<HTMLInputElement>("[data-testid='reconcile-confirm-checkbox']")!
        .click();
    });
    const note = container.querySelector<HTMLTextAreaElement>("[data-testid='reconcile-note']")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        note,
        AUDIT_NOTE,
      );
      note.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await click(container.querySelector("[data-testid='reconcile-submit']")!);

    expect(onReconcileRefusal).toHaveBeenCalledTimes(1);
    expect(onOpenRunEvidence).toHaveBeenCalledTimes(4);
    // Both displayed pages were re-read with their original cursors.
    expect(onOpenRunEvidence.mock.calls[2]).toEqual(["run-1", {}]);
    expect(onOpenRunEvidence.mock.calls[3]).toEqual(["run-1", { messages: "m2" }]);
    expect(container.querySelector("[data-testid='node-run-evidence-reconciled']")).not.toBeNull();
    expect(
      container.querySelector("[data-testid='node-run-evidence-reconcile-refusal']"),
    ).toBeNull();
  });

  it("marks omitted message content and explains the first-page verification limit", async () => {
    const truncated = {
      ...EVIDENCE,
      complete: false,
      messages: [{ ...EVIDENCE.messages[0]!, contentTruncated: true, cardLinesTruncated: true }],
    };
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence: async () => truncated,
    });
    await click(container.querySelector("[data-testid='node-evidence-open-collect']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='node-run-evidence-content-truncated']"),
    ).not.toBeNull();
    expect(
      container.querySelector("[data-testid='node-run-evidence-incomplete']")?.textContent,
    ).toContain("100");
  });

  it("keeps a truncated artifact blocking after switching to a small artifact", async () => {
    const twoArtifacts = {
      ...EVIDENCE,
      artifacts: [
        ...EVIDENCE.artifacts,
        {
          id: "artifact-large",
          name: "large.txt",
          mimeType: "text/plain",
          size: 70_000,
          hash: "hash-large",
          createdAt: "2026-11-23T00:01:00.000Z",
          previewable: true,
          nameTruncated: false,
        },
      ],
    };
    const onPreviewArtifact = vi.fn(async (_runId: string, artifactId: string) => ({
      ...PREVIEW,
      artifactId,
      name: artifactId === "artifact-large" ? "large.txt" : "journal.txt",
      truncated: artifactId === "artifact-large",
      text: artifactId === "artifact-large" ? "first 64 KiB" : PREVIEW.text,
    }));
    const onViewFullArtifact = vi.fn(
      async (_runId: string, artifactId: string): Promise<GoalArtifactFullView> => ({
        ...FULL_VIEW,
        artifactId,
        text: "complete large artifact",
      }),
    );
    const onSubmitReview = vi.fn(async () => undefined);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence: async () => twoArtifacts,
      onPreviewArtifact,
      onViewFullArtifact,
      onSubmitReview,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-preview'][data-artifact='artifact-large']",
      )!,
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).not.toBeNull();

    // Switching to a small, fully previewed artifact must not clear the debt.
    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-preview'][data-artifact='artifact-1']",
      )!,
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-preview-truncated']"),
    ).toBeNull();
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).not.toBeNull();
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textareaElement(),
        SUMMARY,
      );
      textareaElement().dispatchEvent(new Event("input", { bubbles: true }));
    });
    const checkbox = container.querySelector<HTMLInputElement>(
      "[data-testid='review-confirm-checkbox']",
    )!;
    expect(checkbox.disabled).toBe(true);
    expect(
      container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!.disabled,
    ).toBe(true);

    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-full'][data-artifact='artifact-large']",
      )!,
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(onViewFullArtifact).toHaveBeenCalledWith("run-1", "artifact-large");
    // The obligation clears only once that artifact's full content is the one
    // on screen, not while the small artifact is still selected.
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-preview-text']")
        ?.textContent,
    ).toContain("complete large artifact");
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-preview-truncated']"),
    ).toBeNull();
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).toBeNull();
    expect(checkbox.disabled).toBe(false);
    await act(async () => {
      checkbox.click();
    });
    expect(
      container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!.disabled,
    ).toBe(false);
  });

  it("blocks confirmation while a preview is still loading", async () => {
    let resolvePreview!: (view: GoalArtifactEvidenceView) => void;
    const pending = new Promise<GoalArtifactEvidenceView>((resolve) => {
      resolvePreview = resolve;
    });
    const onPreviewArtifact = vi.fn(async () => await pending);
    const onSubmitReview = vi.fn(async () => undefined);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onPreviewArtifact,
      onSubmitReview,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textareaElement(),
        SUMMARY,
      );
      textareaElement().dispatchEvent(new Event("input", { bubbles: true }));
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-preview']")!);
    expect(
      container.querySelector("[data-testid='review-run-evidence-preview-loading']"),
    ).not.toBeNull();
    expect(
      container.querySelector<HTMLInputElement>("[data-testid='review-confirm-checkbox']")!
        .disabled,
    ).toBe(true);
    expect(
      container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!.disabled,
    ).toBe(true);
    await act(async () => {
      resolvePreview({ ...PREVIEW, truncated: true, text: "first 64 KiB" });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector<HTMLInputElement>("[data-testid='review-confirm-checkbox']")!
        .disabled,
    ).toBe(true);
    expect(
      container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!.disabled,
    ).toBe(true);
    await click(submitButton());
    expect(onSubmitReview).not.toHaveBeenCalled();
  });

  it("keeps verification blocked when the full artifact cannot be inspected", async () => {
    const tooLarge: GoalArtifactFullView = {
      ...FULL_VIEW,
      ok: false,
      reason: "too_large",
      text: "Full artifact exceeds the view limit.",
    };
    const onSubmitReview = vi.fn(async () => undefined);
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onSubmitReview,
      onPreviewArtifact: async () => ({ ...PREVIEW, truncated: true }),
      onViewFullArtifact: async () => tooLarge,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-preview']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-full']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-full-failed']"),
    ).not.toBeNull();
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).not.toBeNull();
    expect(
      container.querySelector<HTMLButtonElement>("[data-testid='review-submit']")!.disabled,
    ).toBe(true);
  });

  it("releases cached full-artifact content when an inspection session closes", async () => {
    const onViewFullArtifact = vi.fn(
      async (_runId: string, artifactId: string): Promise<GoalArtifactFullView> => ({
        ...FULL_VIEW,
        artifactId,
        text: "full artifact content",
      }),
    );
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onPreviewArtifact: async () => ({ ...PREVIEW, truncated: true }),
      onViewFullArtifact,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-preview']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-full']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-full-loaded']"),
    ).not.toBeNull();
    await click(findByText("Cancel"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(container.querySelector("[data-testid='review-run-evidence']")).toBeNull();
  });

  it("keeps a failed preview outstanding after switching to another artifact", async () => {
    const twoArtifacts = {
      ...EVIDENCE,
      artifacts: [
        ...EVIDENCE.artifacts,
        {
          id: "artifact-large",
          name: "large.txt",
          mimeType: "text/plain",
          size: 70_000,
          hash: "hash-large",
          createdAt: "2026-11-23T00:01:00.000Z",
          previewable: true,
          nameTruncated: false,
        },
      ],
    };
    const onViewFullArtifact = vi.fn(
      async (_runId: string, artifactId: string): Promise<GoalArtifactFullView> => ({
        ...FULL_VIEW,
        artifactId,
        text: "complete large artifact",
      }),
    );
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence: async () => twoArtifacts,
      onPreviewArtifact: async (_runId, artifactId) => {
        if (artifactId === "artifact-large") throw new Error("preview storage failure");
        return PREVIEW;
      },
      onViewFullArtifact,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-preview'][data-artifact='artifact-large']",
      )!,
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).not.toBeNull();

    // Switching to a readable artifact must not erase the earlier failure.
    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-preview'][data-artifact='artifact-1']",
      )!,
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).not.toBeNull();
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textareaElement(),
        SUMMARY,
      );
      textareaElement().dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(
      container.querySelector<HTMLInputElement>("[data-testid='review-confirm-checkbox']")!
        .disabled,
    ).toBe(true);
    expect(submitButton().disabled).toBe(true);

    // Only a successful full read of that artifact discharges the obligation.
    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-full'][data-artifact='artifact-large']",
      )!,
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(onViewFullArtifact).toHaveBeenCalledWith("run-1", "artifact-large");
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-preview-text']")
        ?.textContent,
    ).toContain("complete large artifact");
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).toBeNull();
  });

  it("tracks two truncated artifacts independently until both are fully inspected", async () => {
    const twoLarge = {
      ...EVIDENCE,
      artifacts: [
        ...EVIDENCE.artifacts,
        ...["artifact-large-a", "artifact-large-b"].map((id) => ({
          id,
          name: `${id}.txt`,
          mimeType: "text/plain",
          size: 70_000,
          hash: `${id}.hash`,
          createdAt: "2026-11-23T00:01:00.000Z",
          previewable: true,
          nameTruncated: false,
        })),
      ],
    };
    const onViewFullArtifact = vi.fn(
      async (_runId: string, artifactId: string): Promise<GoalArtifactFullView> => ({
        ...FULL_VIEW,
        artifactId,
        text: `complete ${artifactId}`,
      }),
    );
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence: async () => twoLarge,
      onPreviewArtifact: async (_runId, artifactId) => ({
        ...PREVIEW,
        artifactId,
        truncated: true,
        text: `prefix of ${artifactId}`,
      }),
      onViewFullArtifact,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    for (const artifactId of ["artifact-large-a", "artifact-large-b"]) {
      await click(
        container.querySelector(
          `[data-testid='review-run-evidence-artifact-preview'][data-artifact='${artifactId}']`,
        )!,
      );
      await act(async () => {
        await Promise.resolve();
        await Promise.resolve();
      });
    }
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']")
        ?.textContent,
    ).toContain("2");
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textareaElement(),
        SUMMARY,
      );
      textareaElement().dispatchEvent(new Event("input", { bubbles: true }));
    });

    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-full'][data-artifact='artifact-large-a']",
      )!,
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']")
        ?.textContent,
    ).toContain("1");
    expect(submitButton().disabled).toBe(true);

    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-full'][data-artifact='artifact-large-b']",
      )!,
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).toBeNull();
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-preview-text']")
        ?.textContent,
    ).toContain("complete artifact-large-b");
    const checkbox = container.querySelector<HTMLInputElement>(
      "[data-testid='review-confirm-checkbox']",
    )!;
    expect(checkbox.disabled).toBe(false);
    await act(async () => {
      checkbox.click();
    });
    expect(submitButton().disabled).toBe(false);
  });

  it("blocks confirmation while a full artifact is loading", async () => {
    let resolveFull!: (view: GoalArtifactFullView) => void;
    const pending = new Promise<GoalArtifactFullView>((resolve) => {
      resolveFull = resolve;
    });
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onPreviewArtifact: async () => ({ ...PREVIEW, truncated: true }),
      onViewFullArtifact: async () => await pending,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-preview']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textareaElement(),
        SUMMARY,
      );
      textareaElement().dispatchEvent(new Event("input", { bubbles: true }));
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-full']")!);
    expect(
      container.querySelector("[data-testid='review-run-evidence-preview-loading']"),
    ).not.toBeNull();
    expect(
      container.querySelector<HTMLInputElement>("[data-testid='review-confirm-checkbox']")!
        .disabled,
    ).toBe(true);
    expect(submitButton().disabled).toBe(true);
    await act(async () => {
      resolveFull({ ...FULL_VIEW, text: "complete artifact" });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector<HTMLInputElement>("[data-testid='review-confirm-checkbox']")!
        .disabled,
    ).toBe(false);
  });

  it("ignores a stale preview response after switching artifacts", async () => {
    let resolveLarge!: (view: GoalArtifactEvidenceView) => void;
    const large = new Promise<GoalArtifactEvidenceView>((resolve) => {
      resolveLarge = resolve;
    });
    const twoArtifacts = {
      ...EVIDENCE,
      artifacts: [
        ...EVIDENCE.artifacts,
        {
          id: "artifact-large",
          name: "large.txt",
          mimeType: "text/plain",
          size: 70_000,
          hash: "hash-large",
          createdAt: "2026-11-23T00:01:00.000Z",
          previewable: true,
          nameTruncated: false,
        },
      ],
    };
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence: async () => twoArtifacts,
      onPreviewArtifact: async (_runId, artifactId) =>
        artifactId === "artifact-large" ? await large : PREVIEW,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-preview'][data-artifact='artifact-large']",
      )!,
    );
    await click(
      container.querySelector(
        "[data-testid='review-run-evidence-artifact-preview'][data-artifact='artifact-1']",
      )!,
    );
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await act(async () => {
      resolveLarge({ ...PREVIEW, artifactId: "artifact-large", truncated: true, text: "stale" });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-preview-text']")
        ?.textContent,
    ).toBe(PREVIEW.text);
    // The stale large preview is still an obligation even though it is not shown.
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).not.toBeNull();
  });

  it("tracks concurrent inspections and stays blocked until every read finishes", async () => {
    const resolvers = new Map<string, (view: GoalArtifactEvidenceView) => void>();
    const largeArtifacts = {
      ...EVIDENCE,
      artifacts: ["artifact-large-a", "artifact-large-b"].map((id) => ({
        id,
        name: `${id}.txt`,
        mimeType: "text/plain",
        size: 70_000,
        hash: `${id}.hash`,
        createdAt: "2026-11-23T00:01:00.000Z",
        previewable: true,
        nameTruncated: false,
      })),
    };
    const onPreviewArtifact = vi.fn(
      (_runId: string, artifactId: string) =>
        new Promise<GoalArtifactEvidenceView>((resolve) => {
          resolvers.set(artifactId, resolve);
        }),
    );
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence: async () => largeArtifacts,
      onPreviewArtifact,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    const previewButton = (id: string) =>
      container.querySelector(
        `[data-testid='review-run-evidence-artifact-preview'][data-artifact='${id}']`,
      )!;
    await click(previewButton("artifact-large-a"));
    await click(previewButton("artifact-large-b"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    // Both reads are in flight and nothing is owed yet: verification is gated.
    expect(onPreviewArtifact).toHaveBeenCalledTimes(2);
    expect(
      container.querySelector<HTMLInputElement>("[data-testid='review-confirm-checkbox']")!
        .disabled,
    ).toBe(true);

    await act(async () => {
      resolvers.get("artifact-large-a")?.({
        ...PREVIEW,
        artifactId: "artifact-large-a",
        truncated: true,
      });
      await Promise.resolve();
      await Promise.resolve();
    });
    // First truncated read is now outstanding, but the second is still reading.
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']")
        ?.textContent,
    ).toContain("1");
    expect(
      container.querySelector<HTMLInputElement>("[data-testid='review-confirm-checkbox']")!
        .disabled,
    ).toBe(true);

    await act(async () => {
      resolvers.get("artifact-large-b")?.({
        ...PREVIEW,
        artifactId: "artifact-large-b",
        truncated: true,
      });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']")
        ?.textContent,
    ).toContain("2");
  });

  it("clears every in-flight inspection request once both full reads finish", async () => {
    const previewResolvers = new Map<string, (view: GoalArtifactEvidenceView) => void>();
    const fullResolvers = new Map<string, (view: GoalArtifactFullView) => void>();
    const largeArtifacts = {
      ...EVIDENCE,
      artifacts: ["artifact-a", "artifact-b"].map((id) => ({
        id,
        name: `${id}.txt`,
        mimeType: "text/plain",
        size: 70_000,
        hash: `${id}.hash`,
        createdAt: "2026-11-23T00:01:00.000Z",
        previewable: true,
        nameTruncated: false,
      })),
    };
    const onPreviewArtifact = vi.fn(
      (_runId: string, artifactId: string) =>
        new Promise<GoalArtifactEvidenceView>((resolve) => {
          previewResolvers.set(artifactId, resolve);
        }),
    );
    const onViewFullArtifact = vi.fn(
      (_runId: string, artifactId: string) =>
        new Promise<GoalArtifactFullView>((resolve) => {
          fullResolvers.set(artifactId, resolve);
        }),
    );
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onOpenRunEvidence: async () => largeArtifacts,
      onPreviewArtifact,
      onViewFullArtifact,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    const previewButton = (id: string) =>
      container.querySelector(
        `[data-testid='review-run-evidence-artifact-preview'][data-artifact='${id}']`,
      )!;
    const fullButton = (id: string) =>
      container.querySelector(
        `[data-testid='review-run-evidence-artifact-full'][data-artifact='${id}']`,
      )!;
    await click(previewButton("artifact-a"));
    await click(previewButton("artifact-b"));
    await act(async () => {
      previewResolvers.get("artifact-a")?.({
        ...PREVIEW,
        artifactId: "artifact-a",
        truncated: true,
      });
      previewResolvers.get("artifact-b")?.({
        ...PREVIEW,
        artifactId: "artifact-b",
        truncated: true,
      });
      await Promise.resolve();
      await Promise.resolve();
    });
    // Both previews are still an obligation until the full views are opened.
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']")
        ?.textContent,
    ).toContain("2");
    await click(fullButton("artifact-a"));
    await act(async () => {
      fullResolvers.get("artifact-a")?.({ ...FULL_VIEW, artifactId: "artifact-a", text: "full a" });
      await Promise.resolve();
      await Promise.resolve();
    });
    // One obligation cleared; the other one is still outstanding.
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']")
        ?.textContent,
    ).toContain("1");
    await click(fullButton("artifact-b"));
    await act(async () => {
      fullResolvers.get("artifact-b")?.({ ...FULL_VIEW, artifactId: "artifact-b", text: "full b" });
      await Promise.resolve();
      await Promise.resolve();
    });
    // Both full reads finished: no lingering in-flight requests, no obligations.
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).toBeNull();
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textareaElement(),
        SUMMARY,
      );
      textareaElement().dispatchEvent(new Event("input", { bubbles: true }));
    });
    const checkbox = container.querySelector<HTMLInputElement>(
      "[data-testid='review-confirm-checkbox']",
    )!;
    await act(async () => {
      checkbox.click();
    });
    expect(submitButton().disabled).toBe(false);
  });

  it("blocks confirmation while a full artifact read is in flight", async () => {
    let resolveFull!: (view: GoalArtifactFullView) => void;
    const pending = new Promise<GoalArtifactFullView>((resolve) => {
      resolveFull = resolve;
    });
    const truncated = { ...PREVIEW, truncated: true, text: "prefix" };
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onPreviewArtifact: async () => truncated,
      onViewFullArtifact: async () => await pending,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-preview']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-full']")!);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-preview-loading']"),
    ).not.toBeNull();
    expect(
      container.querySelector<HTMLInputElement>("[data-testid='review-confirm-checkbox']")!
        .disabled,
    ).toBe(true);
    expect(submitButton().disabled).toBe(true);
    await act(async () => {
      resolveFull({ ...FULL_VIEW, text: "complete artifact" });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifact-preview-text']")
        ?.textContent,
    ).toContain("complete artifact");
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(
        textareaElement(),
        SUMMARY,
      );
      textareaElement().dispatchEvent(new Event("input", { bubbles: true }));
    });
    const checkbox = container.querySelector<HTMLInputElement>(
      "[data-testid='review-confirm-checkbox']",
    )!;
    expect(checkbox.disabled).toBe(false);
    await act(async () => {
      checkbox.click();
    });
    expect(submitButton().disabled).toBe(false);
  });

  it("invalidates late responses when the inspection session closes", async () => {
    let resolveLarge!: (view: GoalArtifactEvidenceView) => void;
    const large = new Promise<GoalArtifactEvidenceView>((resolve) => {
      resolveLarge = resolve;
    });
    await render({
      selectedGoalId: "goal-1",
      detail: detail([node({ id: "n1", key: "collect" })]),
      onPreviewArtifact: async () => await large,
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(container.querySelector("[data-testid='review-run-evidence-artifact-preview']")!);
    await click(findByText("Cancel"));
    await act(async () => {
      resolveLarge({ ...PREVIEW, artifactId: "artifact-1", truncated: true, text: "late" });
      await Promise.resolve();
      await Promise.resolve();
    });
    await click(findByText("Review evidence"));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(
      container.querySelector("[data-testid='review-run-evidence-artifacts-unresolved']"),
    ).toBeNull();
  });
});
