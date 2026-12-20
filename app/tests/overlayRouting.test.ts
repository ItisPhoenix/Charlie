import { describe, expect, it } from "vitest";
import { acceptsSay, showsImmediately } from "../src/companion/sayDispatch";

describe("companion://say routing", () => {
  it("drops late Classic lines from an older ask but accepts hands-free Realtime lines", () => {
    expect(acceptsSay({ turn: 4, say: "Hi", voiced: false }, 4)).toBe(true);
    expect(acceptsSay({ turn: 3, say: "Old", voiced: false }, 4)).toBe(false);
    expect(acceptsSay({ turn: 99, say: "Done.", voiced: true, hands_free: true }, 4)).toBe(true);
  });

  it("shows voiced Realtime lines and marks-only lines immediately", () => {
    expect(showsImmediately({ turn: 1, say: "Done.", voiced: true })).toBe(true);
    expect(showsImmediately({ turn: 1, say: "", voiced: false })).toBe(true);
    expect(showsImmediately({ turn: 1, say: "Done.", voiced: true, hands_free: true })).toBe(true);
    expect(showsImmediately({ turn: 1, say: "Classic reply.", voiced: false })).toBe(false);
  });
});
