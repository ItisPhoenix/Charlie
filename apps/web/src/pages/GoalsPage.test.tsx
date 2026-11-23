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
        data-testid="review-confirm-checkbox"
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

import type { GoalDetailView, GoalNodeView } from "./GoalsPage";
import { GoalsView } from "./GoalsPage";

const SUMMARY =
  "The owner opened the run evidence, compared each observation to the verification criteria, and confirmed the reported result is fully supported.";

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
});
