import { describe, expect, it } from "vitest";
import { assertProductionBypassDisabled } from "./owner-cli-safety.js";

describe("owner CLI production safety", () => {
  it("rejects bypass flags in production and when NODE_ENV is unset", () => {
    for (const env of [
      { NODE_ENV: "production" },
      {},
    ]) {
      expect(() => assertProductionBypassDisabled(
        ["node", "owner-authority.ts", "grant", "--allow-unverified-owner"],
        env,
      )).toThrow(/forbidden outside explicit development/);
    }
    expect(() => assertProductionBypassDisabled(
      ["node", "owner-authority.ts", "grant"],
      { NODE_ENV: "production", CHARLIE_ALLOW_UNVERIFIED_OWNER: "1" },
    )).toThrow(/forbidden outside explicit development/);
  });

  it("allows bypass only with explicit development declaration", () => {
    expect(() => assertProductionBypassDisabled(
      ["node", "owner-authority.ts", "grant", "--allow-unverified-owner"],
      { NODE_ENV: "development" },
      "owner",
    )).not.toThrow();
  });
});
