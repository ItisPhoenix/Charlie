import { describe, expect, it } from "vitest";
import { CHAT_WIDTH, chatHistory, chatPosition } from "../src/companion/chat";

describe("cursor chat", () => {
  const screen = { width: 1920, height: 1080 };

  it("opens beside the comet and stays on screen", () => {
    expect(chatPosition("cursor", { x: 100, y: 100 }, screen, 200)).toEqual({ left: 118, top: 122 });
    expect(chatPosition("cursor", { x: 1910, y: 1070 }, screen, 200)).toEqual({ left: 1920 - CHAT_WIDTH - 12, top: 1080 - 200 - 12 });
  });

  it("opens centred under the notch when set there", () => {
    expect(chatPosition("notch", { x: 5, y: 5 }, screen, 200)).toEqual({ left: (1920 - CHAT_WIDTH) / 2, top: 46 });
  });

  it("sends back only answered exchanges", () => {
    expect(chatHistory([{ ask: "a", reply: "b" }, { ask: "c", reply: "" }])).toEqual([{ ask: "a", reply: "b" }]);
  });
});
