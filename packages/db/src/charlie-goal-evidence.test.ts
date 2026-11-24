import { desktopProtectionGuardMessage } from "@rakazo/core";
import { describe, expect, it } from "vitest";
import {
  buildArtifactPreview,
  canInspectFullArtifact,
  decodeGoalArtifactText,
  describeOperation,
  GOAL_ARTIFACT_FULL_VIEW_BYTES,
  GOAL_ARTIFACT_PREVIEW_BYTES,
  goalEvidenceBlocks,
  summarizeEffectResult,
} from "./charlie-goal-evidence.js";

describe("goalEvidenceBlocks truncation", () => {
  it("marks a card with more than 40 lines as truncated", () => {
    const lines = Array.from({ length: 45 }, (_, index) => ({ k: `k${index}`, v: `v${index}` }));
    const result = goalEvidenceBlocks([{ kind: "card", lines }]);
    expect(result.cardLinesTruncated).toBe(true);
    expect(result.contentTruncated).toBe(true);
    expect(result.text).toContain("k39: v39");
    expect(result.text).not.toContain("k40: v40");
  });

  it("marks overflowing block lists as truncated", () => {
    const blocks = Array.from({ length: 105 }, () => ({ kind: "text", text: "line" }));
    const result = goalEvidenceBlocks(blocks);
    expect(result.blocksTruncated).toBe(true);
    expect(result.contentTruncated).toBe(true);
  });

  it("does not mark a small card as truncated", () => {
    const result = goalEvidenceBlocks([{ kind: "card", lines: [{ k: "one", v: "two" }] }]);
    expect(result.cardLinesTruncated).toBe(false);
    expect(result.contentTruncated).toBe(false);
  });
});

describe("buildArtifactPreview", () => {
  it("reports truncation for content over 64 KiB and never returns the tail", () => {
    const bytes = new TextEncoder().encode("a".repeat(GOAL_ARTIFACT_PREVIEW_BYTES + 100));
    const preview = buildArtifactPreview(bytes);
    expect(preview.truncated).toBe(true);
    expect(preview.text).toHaveLength(GOAL_ARTIFACT_PREVIEW_BYTES);
  });

  it("is explicit when a preview fits", () => {
    const preview = buildArtifactPreview(new TextEncoder().encode("short text"));
    expect(preview.truncated).toBe(false);
    expect(preview.text).toBe("short text");
    expect(preview.ok).toBe(true);
  });

  it("reports an undecodable artifact as unavailable rather than a preview", () => {
    const preview = buildArtifactPreview(new Uint8Array([0xff, 0xfe, 0xfd]));
    expect(preview.ok).toBe(false);
    expect(preview.text).toContain("not available");
  });

  it("keeps truncation explicit when a multibyte character crosses the exact boundary", () => {
    // "€" is three bytes. The 65,536-byte prefix ends mid-character.
    const bytes = new TextEncoder().encode(`${"a".repeat(GOAL_ARTIFACT_PREVIEW_BYTES - 2)}€tail`);
    const preview = buildArtifactPreview(bytes);
    expect(preview.ok).toBe(true);
    expect(preview.truncated).toBe(true);
    expect(preview.text).toBe("a".repeat(GOAL_ARTIFACT_PREVIEW_BYTES - 2));
  });

  it("preserves truncation even when the bounded prefix cannot be decoded", () => {
    const bytes = new Uint8Array([
      ...new TextEncoder().encode("a".repeat(50)),
      0xff,
      ...new TextEncoder().encode("a".repeat(50)),
    ]);
    const preview = buildArtifactPreview(bytes, 100);
    expect(preview.truncated).toBe(true);
    expect(preview.ok).toBe(false);
  });

  it("keeps a four-byte character split at the exact boundary decodable and truncated", () => {
    const bytes = new TextEncoder().encode(
      `${"a".repeat(GOAL_ARTIFACT_PREVIEW_BYTES - 1)}\u{1F6E1}tail`,
    );
    const preview = buildArtifactPreview(bytes);
    expect(preview.ok).toBe(true);
    expect(preview.truncated).toBe(true);
    expect(preview.text).toBe("a".repeat(GOAL_ARTIFACT_PREVIEW_BYTES - 1));
  });

  it("reports invalid bytes in the final three bytes of a short file as unsupported", () => {
    const encoder = new TextEncoder();
    const incomplete = new Uint8Array([...encoder.encode("abc"), 0xe2, 0x82]);
    expect(buildArtifactPreview(incomplete, 100)).toMatchObject({
      ok: false,
      truncated: false,
    });
    expect(
      buildArtifactPreview(new Uint8Array([...encoder.encode("abc"), 0xff]), 100),
    ).toMatchObject({ ok: false, truncated: false });
  });

  it("does not accept an invalid continuation at the multi-byte boundary", () => {
    const bytes = new Uint8Array([
      ...new TextEncoder().encode("a".repeat(10)),
      0xe2,
      0x82,
      0x41,
      ...new TextEncoder().encode("a".repeat(10)),
    ]);
    expect(buildArtifactPreview(bytes, 12)).toMatchObject({ ok: false, truncated: true });
  });
});

describe("full artifact resource policy", () => {
  it("allows exactly the documented maximum and refuses larger artifacts", () => {
    expect(canInspectFullArtifact(GOAL_ARTIFACT_FULL_VIEW_BYTES)).toBe(true);
    expect(canInspectFullArtifact(GOAL_ARTIFACT_FULL_VIEW_BYTES + 1)).toBe(false);
    expect(canInspectFullArtifact(Number.NaN)).toBe(false);
    expect(canInspectFullArtifact(Number.POSITIVE_INFINITY)).toBe(false);
    expect(canInspectFullArtifact(-1)).toBe(false);
  });
});

describe("decodeGoalArtifactText redaction", () => {
  it("redacts credentials appearing beyond the preview boundary", () => {
    // Deliberately low-entropy and obviously synthetic: this exercises the
    // bearer-token redaction path without resembling a real credential.
    const token = "SYNTHETIC_NOT_A_REAL_TOKEN_0000";
    const bytes = new TextEncoder().encode(
      `${"a".repeat(GOAL_ARTIFACT_PREVIEW_BYTES + 100)}\nbearer ${token}\n`,
    );
    const decoded = decodeGoalArtifactText(bytes);
    expect(decoded.ok).toBe(true);
    expect(decoded.text).not.toContain(token);
    expect(decoded.text).toContain("[redacted]");
  });

  it("returns ok:false for undecodable artifacts without a text preview", () => {
    const decoded = decodeGoalArtifactText(new Uint8Array([0xff, 0xfe, 0xfd]));
    expect(decoded.ok).toBe(false);
    expect(decoded.text).toBe("");
  });
});

describe("describeOperation", () => {
  it("names only an allowlisted command structure, never arguments or credentials", () => {
    const secret = "a".repeat(60);
    const shown = describeOperation("shell", {
      command: `pkill chromium --token=${secret} ${"b".repeat(300)}`,
    });
    expect(shown).toBe("shell · pkill command");
    expect(shown).not.toContain("chromium");
    expect(shown).not.toContain(secret);
    expect(shown).not.toContain("token");
  });

  it("withholds structures outside the allowlist", () => {
    expect(describeOperation("shell", { command: "curl https://user:pass@example.test" })).toBe(
      "shell · command structure withheld",
    );
  });

  it("classifies file writes without exposing a path or file contents", () => {
    const shown = describeOperation("write_file", {
      path: "scripts/activate",
      content: "secret body",
    });
    expect(shown).toBe("file write · activation script");
    expect(shown).not.toContain("scripts/activate");
    expect(shown).not.toContain("secret body");
  });

  it("is explicit when no operation is stored", () => {
    expect(describeOperation("fixture_send_message", { to: "owner" })).toContain(
      "No stored operation",
    );
  });
});

describe("summarizeEffectResult states", () => {
  it("never reads an unfinished effect as success", () => {
    expect(summarizeEffectResult({ outcome: "success" }, "executing").outcome).toBe("executing");
    expect(summarizeEffectResult({ outcome: "success" }, "intended").outcome).toBe("executing");
  });

  it("flags truncation when a verification fact exceeds the fact cap", () => {
    const small = summarizeEffectResult({ name: "journal.txt" }, "completed");
    expect(small.factsTruncated).toBe(false);
    expect(small.summary).toContain("journal.txt");
    const long = summarizeEffectResult({ name: `${"a".repeat(200)}`, count: 1 }, "completed");
    expect(long.factsTruncated).toBe(true);
  });

  it("never shows null, missing or malformed completed outcomes as success", () => {
    for (const result of [undefined, null, {}, { outcome: "unknown" }, { outcome: 1 }, "plain"]) {
      expect(summarizeEffectResult(result, "completed").outcome).toBe("failure");
    }
    expect(summarizeEffectResult({ outcome: "success" }, "completed").outcome).toBe("success");
    expect(summarizeEffectResult({ outcome: "success", error: "x" }, "completed").outcome).toBe(
      "failure",
    );
    expect(summarizeEffectResult({ error: "x", uncertain: true }, "completed").outcome).toBe(
      "uncertain",
    );
  });

  it("surfaces only the guard's own refusal reason", () => {
    const message = desktopProtectionGuardMessage("protected command pkill");
    const shown = summarizeEffectResult({ error: message, outcome: "failure" }, "completed");
    expect(shown.outcome).toBe("failure");
    expect(shown.refusalReason).toBe("protected command pkill");
    expect(
      summarizeEffectResult(
        { error: "This command was not run because the owner said so" },
        "completed",
      ).refusalReason,
    ).toBeNull();
  });
});
