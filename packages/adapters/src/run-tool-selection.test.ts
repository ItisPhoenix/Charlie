import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { selectBuiltinToolsForRun } from "./run-tool-selection.js";

// Synthetic ids only: production credentials never appear in source or tests.
const CHIEF_ID = "chief-synthetic-id-000000000001";
const OTHER_ID = "other-synthetic-id-00000000002";
const OWNER_ID = "owner-synthetic-id-00000000001";
const OTHER_USER_ID = "member-synthetic-id-00000000002";

const GOAL_TOOLS = [
  "goal_create",
  "goal_activate",
  "goal_list",
  "goal_get",
  "goal_pause",
  "goal_resume",
  "goal_cancel",
];

const base = {
  graphicalToolsAllowed: false,
  groupId: null,
  botId: CHIEF_ID,
  runUserId: OWNER_ID,
  botOwnerUserId: OWNER_ID,
  trigger: "user",
  semanticMemoryEnabled: false,
  messagingChannelRun: false,
};

function names(overrides: Record<string, unknown> = {}) {
  return selectBuiltinToolsForRun({ ...base, ...overrides } as never).map((tool) => tool.name);
}

describe("Goal Fabric tool selection (configured Chief identity)", () => {
  beforeEach(() => {
    vi.stubEnv("CHARLIE_OWNER_CHIEF_BOT_ID", CHIEF_ID);
    vi.stubEnv("CHARLIE_GOALS_DISPATCH_ENABLED", "true");
  });

  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it("allows the actual owner with the configured Chief id in a direct owner chat", () => {
    const offered = names();
    for (const name of GOAL_TOOLS) expect(offered).toContain(name);
  });

  it("denies the correct Chief id when the authenticated run user is not the bot owner", () => {
    const offered = names({ runUserId: OTHER_USER_ID, botOwnerUserId: OWNER_ID });
    for (const name of GOAL_TOOLS) expect(offered).not.toContain(name);
  });

  it("denies a different Space member even on a user-written follow-up in the bot's Space", () => {
    const offered = names({
      trigger: "follow_up",
      followUpFromUser: true,
      runUserId: OTHER_USER_ID,
      botOwnerUserId: OWNER_ID,
    });
    for (const name of GOAL_TOOLS) expect(offered).not.toContain(name);
  });

  it("fails closed when owner identity is missing or blank", () => {
    for (const overrides of [
      { runUserId: undefined },
      { botOwnerUserId: undefined },
      { runUserId: "" },
      { botOwnerUserId: "   " },
      { runUserId: undefined, botOwnerUserId: undefined },
    ]) {
      const offered = names(overrides);
      for (const name of GOAL_TOOLS) expect(offered).not.toContain(name);
    }
  });

  it("authorizes by id, not display name (a bot named Chief with the configured id is allowed)", () => {
    const offered = names({ botName: "Chief" });
    for (const name of GOAL_TOOLS) expect(offered).toContain(name);
  });

  it("denies a bot named Charlie when the id is incorrect", () => {
    const offered = names({ botId: OTHER_ID, botName: "Charlie" });
    for (const name of GOAL_TOOLS) expect(offered).not.toContain(name);
  });

  it("fails closed when the Chief id environment variable is missing or blank", () => {
    for (const value of [undefined, "", "   "]) {
      if (value === undefined) vi.stubEnv("CHARLIE_OWNER_CHIEF_BOT_ID", "");
      else vi.stubEnv("CHARLIE_OWNER_CHIEF_BOT_ID", value);
      const offered = names();
      for (const name of GOAL_TOOLS) expect(offered).not.toContain(name);
    }
  });

  it("denies other bots even with a valid configured id", () => {
    const offered = names({ botId: OTHER_ID, botName: "Gary" });
    for (const name of GOAL_TOOLS) expect(offered).not.toContain(name);
  });

  it("denies group and messaging-channel runs", () => {
    for (const offered of [
      names({ groupId: "synthetic-group-1" }),
      names({ messagingChannelRun: true }),
    ]) {
      for (const name of GOAL_TOOLS) expect(offered).not.toContain(name);
    }
  });

  it("denies non-owner runs (routine and follow-up not written by the owner)", () => {
    for (const offered of [
      names({ trigger: "routine" }),
      names({ trigger: "follow_up", followUpFromUser: false }),
    ]) {
      for (const name of GOAL_TOOLS) expect(offered).not.toContain(name);
    }
  });

  it("keeps read/stop controls but hides create/activate/resume while dispatch is disabled", () => {
    vi.stubEnv("CHARLIE_GOALS_DISPATCH_ENABLED", "false");
    const offered = names();
    for (const name of ["goal_create", "goal_activate", "goal_resume"]) {
      expect(offered).not.toContain(name);
    }
    for (const name of ["goal_list", "goal_get", "goal_pause", "goal_cancel"]) {
      expect(offered).toContain(name);
    }
  });
});
