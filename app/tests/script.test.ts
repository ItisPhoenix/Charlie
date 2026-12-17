import { describe, expect, it } from "vitest";
import { groupSteps, parseScript } from "../src/annotate/script";

describe("drawing script interpreter", () => {
  it("parses the reference helper syntax into typed events", () => {
    const program = parseScript(`
      step(1);
      say("This is the Save button.");
      underline(756, 584, 40);
      curve([[100, 100], [180, 120], [240, 110]], { tone: "violet" });
      card({ x: 40, y: 40, w: 320, h: 180, title: "Save", text: "Writes your changes" });
      shape3d({ shape: "box", pos: [0, 0, 0], color: "cyan" });
    `);
    expect(program.maxStep).toBe(1);
    expect(program.events.map((event) => event.type)).toEqual(["step", "say", "draw", "draw", "draw", "draw", "draw", "scene3d"]);
    const underline = program.events.find((event) => event.type === "draw" && event.op.kind === "underline");
    expect(underline && underline.type === "draw" ? underline.op.x : null).toBe(756);
    const curve = program.events.find((event) => event.type === "draw" && event.op.kind === "path");
    expect(curve && curve.type === "draw" ? curve.op.color : null).toBe("#7a2cff");
    expect(curve && curve.type === "draw" ? curve.op.points?.length : 0).toBe(3);
    const scene = program.events.find((event) => event.type === "scene3d");
    expect(scene && scene.type === "scene3d" ? scene.scene.parts[0].shape : null).toBe("box");
  });

  it("supports interactive waits, next suggestions, progress markers and comments", () => {
    const program = parseScript(`
      // open the dialog
      step(1);
      say("Find the menu.");
      waitFor("Save", { mode: "click" });
      seen("clicked-save");
      askNext([["Next", "What happens next?"], ["Catch me up", "Summarize this"]]);
    `);
    const types = program.events.map((event) => event.type);
    expect(types).toEqual(["step", "say", "waitFor", "seen", "askNext"]);
    const wait = program.events.find((event) => event.type === "waitFor");
    expect(wait && wait.type === "waitFor" ? wait.mode : null).toBe("click");
    const ask = program.events.find((event) => event.type === "askNext");
    expect(ask && ask.type === "askNext" ? ask.options[0] : null).toEqual(["Next", "What happens next?"]);
  });

  it("groups events by step so finished steps can be skipped on resume", () => {
    const program = parseScript(`step(1); say("One"); step(2); say("Two"); waitFor("Done"); step(3); say("Three");`);
    const groups = groupSteps(program.events);
    expect(groups.map((group) => group.step)).toEqual([1, 2, 3]);
    expect(groups[1].events.map((event) => event.type)).toEqual(["say", "waitFor"]);
  });

  it("refuses arbitrary JavaScript and unknown helpers", () => {
    expect(() => parseScript(`window.location = "https://example.com";`)).toThrow();
    expect(() => parseScript(`eval("alert(1)");`)).toThrow();
    expect(() => parseScript(`say("ok"); require("fs");`)).toThrow();
    expect(() => parseScript(`say("unterminated);`)).toThrow();
    expect(() => parseScript(`step(1); ${`say("x"); `.repeat(250)}`)).toThrow();
  });

  it("renders figure3d recipes and curves with bounded values", () => {
    const program = parseScript(`shape3d({ parts: [{ shape: "lathe", pos: [0, 0, 0], profile: [[0, 0], [1, 1]] }, { shape: "tube", path: [[0, 0, 0], [1, 1, 1]] }], labels: [{ pos: [0, 1, 0], text: "Axis" }], mode: "davinci", title: "Vase" });`);
    const event = program.events.find((item) => item.type === "scene3d");
    expect(event && event.type === "scene3d" ? event.scene.parts.length : 0).toBe(2);
    expect(event && event.type === "scene3d" ? event.scene.mode : null).toBe("davinci");
    expect(event && event.type === "scene3d" ? event.scene.labels?.[0].text : null).toBe("Axis");
  });
});
