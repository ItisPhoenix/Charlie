// @vitest-environment jsdom

import type { ReactNode } from "react";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  GoalDetailContent,
  GoalEvidenceContent,
  GoalListContent,
  GoalRefusalForm,
  GoalReviewForm,
} from "../components/goal-views";

const press = vi.hoisted(() => vi.fn());

vi.mock("react-native", () => ({
  ActivityIndicator: () => <span>loading</span>,
  Pressable: ({
    children,
    onPress,
    accessibilityLabel,
  }: {
    children: ReactNode;
    onPress?: () => void;
    accessibilityLabel?: string;
  }) => (
    <button type="button" aria-label={accessibilityLabel} onClick={onPress}>
      {children}
    </button>
  ),
  RefreshControl: () => null,
  ScrollView: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  StyleSheet: { create: (styles: unknown) => styles },
  Switch: ({
    value,
    onValueChange,
    accessibilityLabel,
  }: {
    value: boolean;
    onValueChange: (next: boolean) => void;
    accessibilityLabel?: string;
  }) => (
    <input
      type="checkbox"
      aria-label={accessibilityLabel}
      checked={value}
      onChange={(event) => onValueChange(event.target.checked)}
    />
  ),
  Text: ({ children }: { children: ReactNode }) => <span>{children}</span>,
  TextInput: ({
    value,
    onChangeText,
    accessibilityLabel,
  }: {
    value: string;
    onChangeText: (next: string) => void;
    accessibilityLabel?: string;
  }) => (
    <textarea
      aria-label={accessibilityLabel}
      value={value}
      onChange={(event) => onChangeText(event.target.value)}
    />
  ),
  View: ({ children }: { children: ReactNode }) => <div>{children}</div>,
}));

vi.mock("./i18n", () => ({
  useI18n: () => ({
    t: (text: string, values?: Record<string, unknown>) =>
      values ? text.replace(/\{(\w+)\}/g, (_, key) => String(values[key] ?? "")) : text,
  }),
}));
vi.mock("./appearance", () => ({
  mobileTokens: () => ({ primary: "#000000", destructive: "#b00020", mutedForeground: "#666" }),
}));
vi.mock("./native", () => ({
  native: { label: "#000000", secondaryLabel: "#666666", destructive: "#b00020" },
  useThemedStyles: (factory: () => unknown) => factory(),
}));
vi.mock("../components/native-action-button", () => ({
  NativeActionButton: ({
    label,
    onPress,
    disabled,
    busy,
  }: {
    label: string;
    onPress: () => void;
    disabled?: boolean;
    busy?: boolean;
  }) => (
    <button type="button" disabled={disabled || busy} onClick={onPress}>
      {label}
    </button>
  ),
}));
vi.mock("../components/settings-group", () => ({
  SettingsGroup: ({ label, children }: { label?: string; children: ReactNode }) => (
    <section aria-label={label}>
      {label ? <h2>{label}</h2> : null}
      {children}
    </section>
  ),
  SettingsRow: ({
    title,
    detail,
    value,
    onPress,
    trailing,
  }: {
    title: string;
    detail?: string;
    value?: string;
    onPress?: () => void;
    trailing?: ReactNode;
  }) => (
    <button
      type="button"
      onClick={() => {
        if (onPress) {
          press(title);
          onPress();
        }
      }}
    >
      <span>{title}</span>
      <span>{detail}</span>
      <span>{value}</span>
      {trailing}
    </button>
  ),
  SettingsInputRow: (props: {
    value: string;
    onChangeText: (next: string) => void;
    accessibilityLabel?: string;
  }) => (
    <textarea
      aria-label={props.accessibilityLabel}
      value={props.value}
      onChange={(event) => props.onChangeText(event.target.value)}
    />
  ),
}));

let container: HTMLDivElement;
let root: ReturnType<typeof createRoot>;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  press.mockClear();
});

async function render(node: ReactNode) {
  await act(async () => {
    root.render(node);
  });
}

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

describe("native goal views", () => {
  it("lists owner goals with progress, attention and refresh", async () => {
    await render(
      <GoalListContent
        goals={[
          {
            id: "goal-1",
            objective: "Back up the journal",
            status: "paused",
            updatedAt: "2026-11-23T00:00:00Z",
            progress: {
              total: 2,
              verified: 0,
              awaitingVerification: 1,
              running: 0,
              pending: 0,
              failed: 1,
              uncertain: 0,
              cancelled: 0,
            },
          },
        ]}
        onRefresh={() => undefined}
        onOpen={() => undefined}
      />,
    );
    expect(container.textContent).toContain("Back up the journal");
    expect(container.textContent).toContain("0/2 verified");
    expect(container.textContent).toContain("Needs attention");
  });

  it("renders empty, loading and error states", async () => {
    await render(
      <GoalListContent goals={[]} onRefresh={() => undefined} onOpen={() => undefined} />,
    );
    expect(container.textContent).toContain("No goals yet.");
    await render(
      <GoalListContent goals={[]} busy onRefresh={() => undefined} onOpen={() => undefined} />,
    );
    expect(container.textContent).toContain("loading");
    await render(
      <GoalListContent
        goals={[]}
        error="Offline"
        onRefresh={() => undefined}
        onOpen={() => undefined}
      />,
    );
    expect(container.textContent).toContain("Offline");
  });

  it("shows dependencies, specialist and owner actions in detail", async () => {
    const verify = vi.fn();
    await render(
      <GoalDetailContent
        goal={{
          objective: "Back up the journal",
          status: "paused",
          updatedAt: "2026-11-23T00:00:00Z",
          nodes: [
            {
              key: "collect",
              prompt: "Collect evidence",
              status: "awaiting_verification",
              generation: 1,
              assigneeName: "Gordon",
              assigneeBotId: "bot-1",
              dependsOn: ["prepare"],
              runId: "run-1",
              runStatus: "completed",
              verificationMode: "owner",
              criteria: "Check the journal",
              attemptCount: 1,
            },
          ],
          events: [{ seq: 1, type: "goal.drafted", createdAt: "2026-11-23T00:00:00Z" }],
        }}
        onRefresh={() => undefined}
        onOpenEvidence={() => undefined}
        onVerify={verify}
        onRetry={() => undefined}
      />,
    );
    expect(container.textContent).toContain("Depends on: prepare");
    expect(container.textContent).toContain("Specialist: Gordon");
    await act(async () => {
      container.querySelector("button")?.click();
    });
    await act(async () => {
      const review = [...container.querySelectorAll("button")].find(
        (button) => button.textContent === "Review evidence",
      );
      review?.click();
    });
    expect(verify).toHaveBeenCalledOnce();
  });

  it("shows actual effect summaries and artifact inspection controls", async () => {
    await render(
      <GoalEvidenceContent
        evidence={{
          status: "completed",
          complete: true,
          messages: [
            {
              id: "m1",
              role: "bot",
              text: "nightly job finished at 03:14 UTC",
              toolSteps: [{ label: "Read journal", succeeded: 1, failed: 0 }],
            },
          ],
          effects: [
            {
              id: "e1",
              outcome: "success",
              status: "completed",
              summary: "Read 42 journal lines",
              refusalReason: null,
              operationSummary: "journal.read",
              reconciliation: "none",
              evidenceDigest: "a".repeat(64),
            },
          ],
          artifacts: [{ id: "a1", name: "journal.txt", previewable: true }],
        }}
        onRefresh={() => undefined}
        onPreview={() => undefined}
        onFull={() => undefined}
        onReconcile={() => undefined}
      />,
    );
    expect(container.textContent).toContain("nightly job finished");
    expect(container.textContent).toContain("Read 42 journal lines");
    expect(container.textContent).toContain("journal.txt");
  });

  it("requires an explicit confirmation and a written summary before verifying", async () => {
    const submit = vi.fn();
    await render(
      <GoalReviewForm
        summary="short"
        inspected={false}
        onSummary={() => undefined}
        onInspected={() => undefined}
        onSubmit={submit}
      />,
    );
    expect([...container.querySelectorAll("button")].at(-1)?.disabled).toBe(true);
    await render(
      <GoalReviewForm
        summary={`${"x".repeat(90)}`}
        inspected
        onSummary={() => undefined}
        onInspected={() => undefined}
        onSubmit={submit}
      />,
    );
    await act(async () => {
      [...container.querySelectorAll("button")].at(-1)?.click();
    });
    expect(submit).toHaveBeenCalledOnce();
  });

  it("requires an audited note and confirmation for refusals", async () => {
    const submit = vi.fn();
    await render(
      <GoalRefusalForm
        note="short"
        confirmed={false}
        onNote={() => undefined}
        onConfirmed={() => undefined}
        onSubmit={submit}
      />,
    );
    expect([...container.querySelectorAll("button")].at(-1)?.disabled).toBe(true);
    await render(
      <GoalRefusalForm
        note="The guard refused a non-idempotent host action."
        confirmed
        onNote={() => undefined}
        onConfirmed={() => undefined}
        onSubmit={submit}
      />,
    );
    await act(async () => {
      [...container.querySelectorAll("button")].at(-1)?.click();
    });
    expect(submit).toHaveBeenCalledOnce();
  });
});
