import { beforeEach, describe, expect, it, vi } from "vitest";
import { announceSkillChange, skillChangeBlock } from "./skill-change-announcement.js";
import { publishMessage } from "./run-messages.js";

vi.mock("@rakazo/logging", () => ({ getLogger: () => ({ error: vi.fn() }) }));

vi.mock("./run-messages.js", () => ({
  publishMessage: vi.fn(async () => ({ id: "saved-message" })),
}));

const saved = {
  ok: true,
  id: "skill-one",
  name: "Docker Reliability Audit",
  description: "Check failures, restart policies and reboot readiness",
};

function context(background = true) {
  return {
    deps: {},
    run: {
      id: "review-run",
      spaceId: "space-a",
      threadId: "thread-a",
      botId: "gordon",
      trigger: background ? "routine" : "user",
      clientNonce: background ? "post-task-review:source-run" : null,
    },
  } as never;
}

describe("durable skill change chat announcements", () => {
  beforeEach(() => vi.clearAllMocks());

  it("requires a verified, named persisted skill result", () => {
    expect(skillChangeBlock("created", { ...saved, ok: false }, true)).toBeNull();
    expect(skillChangeBlock("created", { ok: true, name: "Untitled" }, true)).toBeNull();
    expect(skillChangeBlock("updated", { ok: true, id: "x", name: "" }, false)).toBeNull();
    expect(skillChangeBlock("created", saved, true)).toMatchObject({
      kind: "skill_change",
      skillId: "skill-one",
      action: "created",
      background: true,
    });
  });

  it("persists one chat-only card for background skill creation, without unread or push", async () => {
    await announceSkillChange(context(), "created", saved);
    expect(publishMessage).toHaveBeenCalledTimes(1);
    expect(publishMessage).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({ id: "review-run" }),
      "bot",
      [expect.objectContaining({ kind: "skill_change", action: "created", background: true })],
      false,
      "skill-change:review-run:created:skill-one",
    );
  });

  it("also announces foreground updates, without claiming background learning", async () => {
    await announceSkillChange(context(false), "updated", saved);
    expect(publishMessage).toHaveBeenCalledWith(
      expect.anything(),
      expect.anything(),
      "bot",
      [expect.objectContaining({ action: "updated", background: false })],
      false,
      "skill-change:review-run:updated:skill-one",
    );
  });

  it("does not publish a card for a failed skill tool", async () => {
    await announceSkillChange(context(), "created", { error: "Denied" });
    expect(publishMessage).not.toHaveBeenCalled();
  });

  it("does not turn a chat write failure into a failed skill mutation", async () => {
    vi.mocked(publishMessage).mockRejectedValueOnce(new Error("temporary stream failure"));
    await expect(announceSkillChange(context(), "created", saved)).resolves.toBeUndefined();
  });
});
