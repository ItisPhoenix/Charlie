import { describe, expect, it } from "vitest";
import { archiveOwnerEditedSkill, archiveSkillContent } from "./agent-skill.js";

describe("learned skill revision lifecycle", () => {
  const original = "---\nname: TimerAudit\ndescription: Audit timers\n---\n\nRead the journal.";

  it("archives prior verification but invalidates it when the owner changes a learned skill", () => {
    const files = {
      "metadata/learning.json": JSON.stringify({
        status: "verified",
        sourceRunId: "source-1",
        verification: { contentSha256: "old-hash", reuseRunId: "reuse-1" },
      }),
    };
    const saved = archiveOwnerEditedSkill(files, original);
    expect(saved["history/1.md"]).toBe(original);
    expect(saved["history/1.learning.json"]).toBe(files["metadata/learning.json"]);
    expect(JSON.parse(saved["metadata/learning.json"]!)).toEqual({
      sourceRunId: "source-1", status: "needs_reverification",
    });
    expect(JSON.parse(saved["metadata/learning.json"]!)).not.toHaveProperty("verification");
  });

  it("does not make a user-authored skill look like an agent-generated skill", () => {
    const archived = archiveOwnerEditedSkill({}, original);
    expect(archived["history/1.md"]).toBe(original);
    expect(archived).not.toHaveProperty("metadata/learning.json");
  });

  it("keeps unattended candidate updates in candidate state", () => {
    const files = { "metadata/learning.json": '{"sourceRunId":"source-1","status":"candidate"}' };
    const archived = archiveSkillContent(files, original);
    expect(archived["metadata/learning.json"]).toBe(files["metadata/learning.json"]);
    expect(archived["history/1.md"]).toBe(original);
  });

  it("never preserves a verified label on malformed owner-edited metadata", () => {
    const saved = archiveOwnerEditedSkill({ "metadata/learning.json": "{broken" }, original);
    expect(saved["history/1.learning.json"]).toBe("{broken");
    expect(JSON.parse(saved["metadata/learning.json"]!).status).toBe("needs_reverification");
  });
});
