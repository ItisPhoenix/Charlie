import { describe, expect, it } from "vitest";
import { acceptsSay, showsImmediately, wordBox } from "../src/companion/sayDispatch";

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

describe("boxes of shown words", () => {
  it("covers the words with room to spare and stays put for a small move", () => {
    const box = { left: 100, top: 200, right: 298, bottom: 236 };
    const [sent] = wordBox(box);
    expect(sent.x).toBeLessThanOrEqual(84);
    expect(sent.y).toBeLessThanOrEqual(184);
    expect(sent.x + sent.width).toBeGreaterThanOrEqual(314);
    expect(sent.y + sent.height).toBeGreaterThanOrEqual(252);
    expect(wordBox({ left: 102, top: 202, right: 300, bottom: 238 })).toEqual([sent]);
    expect(wordBox({ left: 0, top: 0, right: 0, bottom: 0 })).toEqual([]);
  });
});
