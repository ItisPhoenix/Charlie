// @vitest-environment jsdom

import type { ReactNode } from "react";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useGoalSpace } from "./use-goal-space";

const switchSpace = vi.hoisted(() => vi.fn());
const focus = vi.hoisted(() => vi.fn());
const selected = vi.hoisted(() => ({ id: "space-1" as string | undefined }));
let container: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
let state: boolean;

vi.mock("expo-router", () => ({
  useFocusEffect: (callback: () => (() => void) | undefined) => {
    focus(callback);
  },
}));
vi.mock("./api", () => ({ selectedSpaceId: () => selected.id }));
vi.mock("./organizations", () => ({ selectSpaceAcrossOrganizations: switchSpace }));

function Probe({ spaceId }: { spaceId?: string }) {
  state = useGoalSpace(spaceId);
  return null as unknown as ReactNode;
}

async function render(spaceId?: string) {
  await act(async () => {
    root.render(<Probe spaceId={spaceId} />);
  });
  const callback = focus.mock.calls.at(-1)?.[0] as (() => (() => void) | undefined) | undefined;
  await act(async () => {
    callback?.();
  });
}

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  selected.id = "space-1";
  switchSpace.mockReset().mockResolvedValue(true);
  focus.mockReset();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

describe("useGoalSpace", () => {
  it("shows a goal already in the selected Space without switching", async () => {
    await render("space-1");
    expect(state).toBe(true);
    expect(switchSpace).not.toHaveBeenCalled();
  });

  it("shows a cold-start goal with no Space hint", async () => {
    await render(undefined);
    expect(state).toBe(true);
    expect(switchSpace).not.toHaveBeenCalled();
  });

  it("switches to the notification's Space before showing a cross-Space goal", async () => {
    await render("space-2");
    expect(switchSpace).toHaveBeenCalledWith("space-2");
    await act(async () => undefined);
    expect(state).toBe(false);
    selected.id = "space-2";
    switchSpace.mockResolvedValue(true);
    await render("space-2");
    expect(state).toBe(true);
  });

  it("does not show a goal when the Space switch fails", async () => {
    switchSpace.mockResolvedValue(false);
    await render("space-2");
    await act(async () => undefined);
    expect(state).toBe(false);
  });
});
