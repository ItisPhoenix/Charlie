import { describe, expect, it } from "vitest";
import { HAND_MS, acceptMessage, confirmSecondsLeft, handClick, handLifetime, pillWidth, rewindStep, showsLiveControls, tickerMs, windowDuring, withOutputLabel } from "../src/notch/model";

describe("notch pill", () => {
  it("stays one size for listening, looking and speaking", () => {
    for (const kind of ["idle", "listen", "think"] as const) expect(pillWidth({ kind }, "notch")).toBe(208);
    expect(pillWidth({ kind: "speak", caption: "Hi" }, "cursor")).toBe(208);
  });

  it("widens only while a sentence scrolls through it", () => {
    expect(pillWidth({ kind: "speak", caption: "The Save button is top left." }, "notch")).toBe(380);
    expect(pillWidth({ kind: "speak", caption: "" }, "notch")).toBe(208);
  });

  it("gives longer sentences longer to glide through", () => {
    expect(tickerMs("a much longer sentence than this")).toBeGreaterThan(tickerMs("short"));
  });

  it("reserves room for Pause and Stop while the hands-free Realtime session owns the pill", () => {
    expect(pillWidth({ kind: "listen", continuous: true }, "notch", true)).toBe(296 + 104);
    expect(pillWidth({ kind: "speak", caption: "Done." }, "notch", true)).toBe(380 + 104);
  });

  it("hides Realtime controls while Settings or Rewind owns the notch", () => {
    for (const kind of ["listen", "speak", "think", "act"] as const) {
      expect(showsLiveControls(true, false, false, kind)).toBe(true);
      expect(showsLiveControls(true, true, false, kind), `${kind} with Settings open`).toBe(false);
      expect(showsLiveControls(true, false, true, kind), `${kind} with Rewind open`).toBe(false);
    }
    expect(showsLiveControls(false, false, false, "listen")).toBe(false);
    expect(showsLiveControls(true, false, false, "idle")).toBe(false);
    expect(showsLiveControls(true, false, false, "hand")).toBe(false);
    expect(showsLiveControls(true, false, false, "confirm")).toBe(false);
  });

  it("shows the live reconnect/error status and effective output", () => {
    expect(acceptMessage(null, { kind: "status", caption: "Gemini Live: reconnecting in 2 s", retry_in_s: 2, output: "Earphones", from: "live" })).toEqual({ accept: true, owner: "live" });
    expect(acceptMessage("live", { kind: "status", caption: "Gemini Live: setup error", error: true, from: "live" }).accept).toBe(true);
    expect(pillWidth({ kind: "status", caption: "Gemini Live: reconnecting in 20 s", output: "Speakers" }, "notch")).toBe(360);
    expect(withOutputLabel("Listening", "Earphones")).toBe("Listening · Output: Earphones");
    expect(withOutputLabel("Listening", undefined)).toBe("Listening");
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

describe("rewind", () => {
  it("steps one answer at a time and holds at both ends", () => {
    expect(rewindStep(0, 120, 3)).toBe(1);
    expect(rewindStep(2, 40, 3)).toBe(2);
    expect(rewindStep(0, -40, 3)).toBe(0);
  });
});

describe("acting", () => {
  it("widens the pill for what Charlie is doing", () => {
    expect(pillWidth({ kind: "act", caption: "Click Save" }, "cursor")).toBe(320);
  });
});

describe("hand-back", () => {
  it("offers resume for paused steps and dismiss for a hard stop", () => {
    expect(handClick({ kind: "hand", caption: "Paused: you moved the mouse.", resume: true })).toBe("resume");
    expect(handClick({ kind: "hand", caption: "That's a password field." })).toBe("dismiss");
    expect(handClick({ kind: "idle" })).toBeNull();
    expect(handClick({ kind: "act", caption: "Click Save" })).toBeNull();
  });

  it("keeps a paused plan waiting until clicked but lets a hard stop fade", () => {
    expect(handLifetime({ kind: "hand", caption: "Paused", resume: true })).toBeNull();
    expect(handLifetime({ kind: "hand", caption: "Your turn" })).toBe(HAND_MS);
    expect(handLifetime({ kind: "idle" })).toBe(HAND_MS);
  });

  it("counts confirmation seconds down to zero and never below", () => {
    expect(confirmSecondsLeft(30, 0)).toBe(30);
    expect(confirmSecondsLeft(30, 1500)).toBe(29);
    expect(confirmSecondsLeft(30, 30_000)).toBe(0);
    expect(confirmSecondsLeft(30, 45_000)).toBe(0);
  });
});
