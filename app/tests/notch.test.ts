import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { DEFAULT_PREFS, HAND_COLLAPSED_SIZE, HAND_MS, LIVE_PILL_WIDTH, PAUSED_MS, PILL_HEIGHT, acceptMessage, afterHandTimeout, cloudAudioTag, handClick, handLifetime, isAlwaysListening, islandVisible, listenCaption, normalizeClosedStyle, notchPillShown, pillWidth, questionStays, rewindStep, screenControl, showsLiveControls, stateTarget, tickerMs, windowDuring, withCloudAudioLabel, withOutputLabel, type NotchState, islandWindowSize } from "../src/notch/model";
import { pillView } from "../src/notch/pills";

describe("notch pill", () => {
  it("stays one size for listening, looking and speaking", () => {
    for (const kind of ["idle", "listen"] as const) expect(pillWidth({ kind }, "notch")).toBe(208);
    expect(pillWidth({ kind: "think" }, "notch")).toBe(220);
    expect(pillWidth({ kind: "speak", caption: "Hi" }, "cursor")).toBe(208);
  });

  it("widens only while a sentence scrolls through it", () => {
    expect(pillWidth({ kind: "speak", caption: "The Save button is top left." }, "notch")).toBe(380);
    expect(pillWidth({ kind: "speak", caption: "" }, "notch")).toBe(208);
  });

  it("gives longer sentences longer to glide through", () => {
    expect(tickerMs("a much longer sentence than this")).toBeGreaterThan(tickerMs("short"));
  });

  it("names the active listening style and marks audio going to Gemini", () => {
    expect(listenCaption("hold")).toBe("Hold Ctrl+Alt");
    expect(listenCaption("wake")).toBe('Say "Hey Charlie"');
    expect(listenCaption("always")).toBe("Listening");
    expect(listenCaption()).toBe("Listening");
    expect(cloudAudioTag(true)).toBe("To Gemini");
    expect(cloudAudioTag(false)).toBe("");
    expect(withCloudAudioLabel("Listening", true)).toBe("Listening · To Gemini");
    expect(withCloudAudioLabel("Listening", false)).toBe("Listening");
    expect(pillWidth({ kind: "listen", style: "wake" }, "notch")).toBe(208);
    expect(pillWidth({ kind: "listen", continuous: true, style: "always", cloud_audio: true, output: "Earphones" }, "notch", true)).toBe(LIVE_PILL_WIDTH);
    expect(pillWidth({ kind: "listen", continuous: true, style: "wake", cloud_audio: false }, "notch", true)).toBe(LIVE_PILL_WIDTH);
  });

  it("labels the screen pause and resume control", () => {
    expect(screenControl(false)).toEqual({ label: "Screen off", aria: "Pause screen sharing" });
    expect(screenControl(true)).toEqual({ label: "Screen on", aria: "Resume screen sharing" });
  });

  it("gives the always-listening pill room for mic, screen, Pause/Resume and Stop inside its width", () => {
    expect(pillWidth({ kind: "listen", continuous: true, style: "always", cloud_audio: true }, "notch", true)).toBe(LIVE_PILL_WIDTH);
    expect(pillWidth({ kind: "speak", caption: "Done." }, "notch", true)).toBe(380);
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
    expect(showsLiveControls(true, false, false, "paused")).toBe(false);
  });

  it("shows the live reconnect/error status and effective output", () => {
    expect(acceptMessage(null, { kind: "status", caption: "Gemini Live: reconnecting in 2 s", retry_in_s: 2, output: "Earphones", style: "always", cloud_audio: true, screen_paused: false, from: "live" })).toEqual({ accept: true, owner: "live" });
    expect(acceptMessage("live", { kind: "status", caption: "Gemini Live: setup error", error: true, from: "live" }).accept).toBe(true);
    expect(pillWidth({ kind: "status", caption: "Gemini Live: reconnecting in 20 s", output: "Speakers" }, "notch")).toBe(290);
    expect(withOutputLabel("Listening", "Earphones")).toBe("Listening · Output: Earphones");
    expect(withOutputLabel("Listening", undefined)).toBe("Listening");
  });

  it("carries screen pause state beside the live listening pill", () => {
    const payload = { kind: "listen" as const, continuous: true, paused: false, screen_paused: true, style: "wake" as const, cloud_audio: true, output: "Speakers", from: "live" };
    expect(acceptMessage(null, payload)).toEqual({ accept: true, owner: "live" });
    expect(listenCaption(payload.style)).toBe('Say "Hey Charlie"');
    expect(withCloudAudioLabel(listenCaption(payload.style), payload.cloud_audio)).toBe('Say "Hey Charlie" · To Gemini');
  });

  it("routes listening status and errors to the floating pill only while it is visible", () => {
    const reconnecting = { kind: "status" as const, caption: "Gemini Live: reconnecting in 2 s", reconnecting: true, retry_in_s: 2, from: "live" };
    const refused = { kind: "status" as const, caption: "Gemini Live: Gemini Live refused (1008): nope", error: true, retry_in_s: 2, from: "live" };
    const connecting = { kind: "status" as const, caption: "Gemini Live: connecting", connecting: true, from: "live" };
    const localMic = { kind: "status" as const, caption: "Listening unavailable: The microphone is unavailable", error: true, from: "listen" };
    const localTurn = { kind: "status" as const, caption: "offline", error: true, from: "listen" };
    const pushToTalk = { kind: "status" as const, caption: "Realtime needs the Gemini provider and its key", error: true, from: "overlay-0" };
    const always = { kind: "listen" as const, continuous: true, style: "always" as const, cloud_audio: true, from: "live" };
    for (const status of [reconnecting, refused, connecting, localMic, localTurn]) {
      expect(stateTarget(status, true), status.caption).toBe("pill");
      expect(stateTarget(status, false), status.caption).toBe("notch");
    }
    expect(stateTarget(pushToTalk, true)).toBe("notch");
    expect(stateTarget(always, true)).toBe("pill");
    expect(stateTarget({ kind: "speak", caption: "Hi" }, true)).toBe("notch");
    expect(stateTarget({ kind: "idle" }, true)).toBe("notch");
    expect(stateTarget({ kind: "status", caption: "Gemini Live: connecting" }, true)).toBe("pill");
    expect(stateTarget({ kind: "status", caption: "Something failed", error: true }, true)).toBe("notch");
  });

  it("does not show a listening error or reconnecting pill on the notch while the floating pill is visible", () => {
    const reconnecting: NotchState & { from: string } = { kind: "status", caption: "Gemini Live: reconnecting in 2 s", retry_in_s: 2, from: "live" };
    const failed: NotchState & { from: string } = { kind: "status", caption: "Gemini Live: Gemini Live refused (1008): nope", error: true, from: "live" };
    const localFailed: NotchState & { from: string } = { kind: "status", caption: "Listening unavailable: The microphone is unavailable", error: true, from: "listen" };
    const pushToTalk: NotchState & { from: string } = { kind: "status", caption: "Push-to-talk failed", error: true, from: "overlay-0" };
    for (const state of [reconnecting, failed, localFailed]) {
      expect(notchPillShown(state, false, false, true), state.caption).toBe(false);
      expect(islandVisible(state, false, false, true), state.caption).toBe(true);
      expect(notchPillShown(state, false, false, false), state.caption).toBe(true);
      expect(islandVisible(state, false, false, false), state.caption).toBe(false);
    }
    expect(notchPillShown(pushToTalk, false, false, true)).toBe(true);
    const always = { kind: "listen" as const, continuous: true, style: "always" as const, cloud_audio: true };
    expect(notchPillShown(always, false, false, true)).toBe(false);
    expect(notchPillShown(always, false, false, false)).toBe(false);
  });
});

describe("notch window and owner", () => {
  it("keeps the island visible and the notch pill hidden while always listening for every brain", () => {
    const live = { kind: "listen", continuous: true, style: "always", cloud_audio: true, paused: false, screen_paused: false } as const;
    expect(notchPillShown(live, false, false)).toBe(false);
    expect(islandVisible(live, false, false)).toBe(true);
    expect(notchPillShown(live, true, false)).toBe(true);
    expect(islandVisible(live, true, false)).toBe(false);
    expect(notchPillShown(live, false, true)).toBe(true);
    for (const style of ["always", "wake"] as const) {
      for (const cloud_audio of [false, true]) {
        const state = { kind: "listen", continuous: true, style, cloud_audio, paused: false, screen_paused: false } as const;
        expect(isAlwaysListening(state), `${style} cloud=${cloud_audio}`).toBe(true);
        expect(notchPillShown(state, false, false), `${style} cloud=${cloud_audio}`).toBe(false);
        expect(islandVisible(state, false, false), `${style} cloud=${cloud_audio}`).toBe(true);
      }
    }
    expect(isAlwaysListening({ kind: "listen", continuous: false, style: "always", cloud_audio: false })).toBe(false);
    expect(isAlwaysListening({ kind: "listen", continuous: true, style: "hold" })).toBe(false);
    expect(isAlwaysListening({ kind: "listen", style: "wake" })).toBe(false);
    const speaking = { kind: "speak", caption: "Done." } as const;
    expect(notchPillShown(speaking, false, false)).toBe(true);
    expect(islandVisible(speaking, false, false)).toBe(false);
  });

  it("normalizes legacy closed island styles", () => {
    expect(normalizeClosedStyle("pill")).toBe("clock");
    expect(normalizeClosedStyle("clock")).toBe("clock");
    expect(normalizeClosedStyle("mini")).toBe("line");
    expect(normalizeClosedStyle("minimized")).toBe("line");
    expect(normalizeClosedStyle("line")).toBe("line");
    expect(normalizeClosedStyle(undefined)).toBe("clock");
  });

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

describe("question", () => {
  it("shows Yes and No and stays while Charlie listens or speaks", () => {
    const state: NotchState = { kind: "ask", caption: 'Pay now? (<b>"Place order"</b>)' };
    const html = pillView(state)?.html ?? "";
    expect(html).toContain('data-action="ask-yes"');
    expect(html).toContain('data-action="ask-no"');
    expect(html).not.toContain("<b>");
    for (const kind of ["idle", "listen", "speak", "think", "status"] as const) expect(questionStays(state, kind)).toBe(true);
    for (const kind of ["act", "hand", "ask"] as const) expect(questionStays(state, kind)).toBe(false);
    expect(questionStays({ kind: "act", caption: "Click" }, "idle")).toBe(false);
  });
});

describe("hand-back", () => {
  it("offers resume for paused steps and dismiss for a hard stop", () => {
    expect(handClick({ kind: "hand", caption: "Paused: you moved the mouse.", resume: true })).toBe("resume");
    expect(handClick({ kind: "hand", caption: "That's a password field." })).toBe("dismiss");
    expect(handClick({ kind: "idle" })).toBeNull();
    expect(handClick({ kind: "act", caption: "Click Save" })).toBeNull();
  });

  it("returns resume/paused to idle after 3 s and collapses hard stops to a small amber pill after 3 s", () => {
    expect(HAND_MS).toBe(3000);
    expect(PAUSED_MS).toBe(3000);

    const pausedMove: NotchState = { kind: "hand", caption: "Paused: you moved the mouse.", resume: true };
    expect(handLifetime(pausedMove)).toBe(3000);
    expect(afterHandTimeout(pausedMove)).toEqual({ kind: "idle" });

    const pausedState: NotchState = { kind: "paused" };
    expect(handLifetime(pausedState)).toBe(3000);
    expect(afterHandTimeout(pausedState)).toEqual({ kind: "idle" });

    const hardStop: NotchState = { kind: "hand", caption: "Your turn" };
    expect(handLifetime(hardStop)).toBe(3000);
    const collapsed = afterHandTimeout(hardStop);
    expect(collapsed).toEqual({ kind: "hand", caption: "Your turn", collapsed: true });
    if (collapsed?.kind === "hand") {
      expect(handLifetime(collapsed)).toBeNull();
      expect(afterHandTimeout(collapsed)).toBeNull();
      expect(handClick(collapsed)).toBe("dismiss");
      expect(pillWidth(collapsed, "notch")).toBe(HAND_COLLAPSED_SIZE.width);
      const rendered = pillView(collapsed);
      expect(rendered?.width).toBe(HAND_COLLAPSED_SIZE.width);
      expect(rendered?.height).toBe(PILL_HEIGHT);
      expect(rendered?.html).toContain("pill-hand-collapsed");
      expect(rendered?.html).toContain("Your turn");
    }

    expect(handLifetime({ kind: "idle" })).toBeNull();
    expect(afterHandTimeout({ kind: "idle" })).toBeNull();
  });
});

describe("showing Charlie in recordings", () => {
  it("is off by default and never moves the captions", () => {
    expect(DEFAULT_PREFS.showInRecordings).toBe(false);
    for (const file of ["../src/notch/notch.ts", "../src/companion/overlay.ts"]) {
      const source = readFileSync(new URL(file, import.meta.url), "utf8");
      expect(source).toContain("prefs.captions");
      expect(source).not.toMatch(/showInRecordings[^\n]*(captions|say\()/);
    }
  });
});

describe("quiet in full screen", () => {
  it("leaves nothing over the app that takes clicks", () => {
    expect(islandWindowSize({ width: 208, height: 36 })).toEqual({ width: 208, height: 36 });
    expect(islandWindowSize(null)).toEqual({ width: 1, height: 1 });
  });
});
