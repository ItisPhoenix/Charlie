import { describe, expect, it } from "vitest";
import { acceptMessage, pillWidth, tickerMs, windowDuring } from "../src/notch/model";

describe("notch pill", () => {
  it("stays one size for listening, looking and speaking", () => {
    for (const kind of ["idle", "listen", "think"] as const) expect(pillWidth({ kind }, "notch")).toBe(200);
    expect(pillWidth({ kind: "speak", caption: "Hi" }, "cursor")).toBe(200);
  });

  it("widens only while a sentence scrolls through it", () => {
    expect(pillWidth({ kind: "speak", caption: "The Save button is top left." }, "notch")).toBe(360);
    expect(pillWidth({ kind: "speak", caption: "" }, "notch")).toBe(200);
  });

  it("gives longer sentences longer to glide through", () => {
    expect(tickerMs("a much longer sentence than this")).toBeGreaterThan(tickerMs("short"));
  });
});

describe("notch window and owner", () => {
  it("keeps room for both shapes while one animates into the other", () => {
    expect(windowDuring({ width: 780, height: 460 }, { width: 360, height: 34 })).toEqual({ width: 780, height: 460 });
    expect(windowDuring({ width: 200, height: 34 }, { width: 360, height: 34 })).toEqual({ width: 360, height: 34 });
  });

  it("ignores a late idle from an overlay that lost the turn", () => {
    let owner = acceptMessage(null, { kind: "listen", from: "overlay-1" }).owner;
    expect(acceptMessage(owner, { kind: "idle", from: "overlay-0" })).toEqual({ accept: false, owner: "overlay-1" });
    owner = acceptMessage(owner, { kind: "idle", from: "overlay-1" }).owner;
    expect(owner).toBeNull();
  });
});
