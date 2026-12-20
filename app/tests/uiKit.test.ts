import { describe, expect, it } from "vitest";
import { noteDocumentText, placeUiRect, topicTokens, unrelatedTopic, validateUiOps } from "../src/annotate/uiKit";

function overlaps(a: { x: number; y: number; w: number; h: number }, b: { x: number; y: number; w: number; h: number }, pad = 0): boolean {
  return a.x < b.x + b.w + pad && a.x + a.w + pad > b.x && a.y < b.y + b.h + pad && a.y + a.h + pad > b.y;
}

describe("live UI kit placement", () => {
  it("picks a free rect near the cursor that avoids the explained element", () => {
    const viewport = { width: 1280, height: 720 };
    const avoid = { x: 200, y: 80, w: 460, h: 320 };
    const placed = placeUiRect(viewport, { w: 320, h: 220 }, { x: 180, y: 150 }, avoid);
    expect(placed.w).toBeGreaterThanOrEqual(160);
    expect(placed.h).toBeGreaterThanOrEqual(120);
    expect(placed.x).toBeGreaterThanOrEqual(8);
    expect(placed.y).toBeGreaterThanOrEqual(8);
    expect(placed.x + placed.w).toBeLessThanOrEqual(viewport.width - 8);
    expect(placed.y + placed.h).toBeLessThanOrEqual(viewport.height - 8);
    expect(overlaps(placed, avoid, 3)).toBe(false);
  });

  it("avoids existing kit items and stays inside a small viewport", () => {
    const viewport = { width: 800, height: 500 };
    const obstacles = [
      { x: 8, y: 8, w: 300, h: 200 },
      { x: 320, y: 8, w: 300, h: 200 },
    ];
    const placed = placeUiRect(viewport, { w: 340, h: 240 }, { x: 80, y: 60 }, null, obstacles);
    for (const obstacle of obstacles) expect(overlaps(placed, obstacle, 3)).toBe(false);
    expect(placed.x + placed.w).toBeLessThanOrEqual(viewport.width - 8);
    expect(placed.y + placed.h).toBeLessThanOrEqual(viewport.height - 8);
    const tiny = placeUiRect({ width: 200, height: 160 }, { w: 400, h: 400 }, { x: 100, y: 80 });
    expect(tiny.x + tiny.w).toBeLessThanOrEqual(192);
    expect(tiny.y + tiny.h).toBeLessThanOrEqual(152);
  });

  it("closes on a clearly unrelated topic but keeps related or pinned items", () => {
    expect(unrelatedTopic("What is photosynthesis?", "Quarterly sales chart sales growth")).toBe(true);
    expect(unrelatedTopic("Show the quarterly sales", "Quarterly sales chart")).toBe(false);
    expect(unrelatedTopic("", "Quarterly sales chart")).toBe(false);
    expect(unrelatedTopic("the and of", "Quarterly sales chart")).toBe(false);
    expect(unrelatedTopic("What is on screen?", "")).toBe(false);
    expect(topicTokens("What is the quarterly sales chart?").has("quarterly")).toBe(true);
    expect(topicTokens("the and of").size).toBe(0);
    expect(topicTokens("Café, CAFÉ! 2026").has("2026")).toBe(true);
    expect(topicTokens("Café, CAFÉ! 2026").has("caf")).toBe(true);
  });

  it("places deterministically, clamps inside a small viewport and avoids every obstacle", () => {
    const viewport = { width: 240, height: 180 };
    const first = placeUiRect(viewport, { w: 400, h: 400 }, { x: -100, y: 9999 }, null, []);
    const second = placeUiRect(viewport, { w: 400, h: 400 }, { x: -100, y: 9999 }, null, []);
    expect(first).toEqual(second);
    expect(first.x).toBeGreaterThanOrEqual(8);
    expect(first.y).toBeGreaterThanOrEqual(8);
    expect(first.x + first.w).toBeLessThanOrEqual(viewport.width - 8);
    expect(first.y + first.h).toBeLessThanOrEqual(viewport.height - 8);
    const avoid = { x: 0, y: 0, w: 120, h: 90 };
    const obstacles = [
      { x: 120, y: 0, w: 120, h: 90 },
      { x: 0, y: 90, w: 120, h: 80 },
    ];
    const roomy = { width: 400, height: 300 };
    const placed = placeUiRect(roomy, { w: 160, h: 120 }, { x: 120, y: 90 }, avoid, obstacles);
    expect(overlaps(placed, avoid, 3)).toBe(false);
    for (const obstacle of obstacles) expect(overlaps(placed, obstacle, 3)).toBe(false);
    expect(placed.x + placed.w).toBeLessThanOrEqual(roomy.width - 8);
    expect(placed.y + placed.h).toBeLessThanOrEqual(roomy.height - 8);
    const blocked = placeUiRect(
      { width: 360, height: 240 },
      { w: 200, h: 160 },
      { x: 180, y: 120 },
      { x: 0, y: 0, w: 360, h: 240 },
      [{ x: 0, y: 0, w: 360, h: 240 }],
    );
    expect(blocked.x).toBeGreaterThanOrEqual(8);
    expect(blocked.y).toBeGreaterThanOrEqual(8);
    expect(blocked.x + blocked.w).toBeLessThanOrEqual(352);
    expect(blocked.y + blocked.h).toBeLessThanOrEqual(232);
  });
});

describe("live UI kit schema validation", () => {
  it("accepts typed ops and aliases close to remove", () => {
    const ops = validateUiOps([
      { op: "create", id: "n1", component: "note", data: { title: "Plan", text: "Step one", bullets: ["A"], checklist: [{ text: "Done", done: true }] } },
      { op: "append", id: "n1", component: "note", data: { text: "more" } },
      { op: "create", id: "c1", component: "card", data: { title: "Answer", rows: [{ label: "Free", value: "212 GB" }], image: { x: 10, y: 20, w: 100, h: 80 }, sources: ["web"] } },
      { op: "create", id: "ch1", component: "chart", data: { kind: "bar", labels: ["A", "B"], values: [1, 2], units: "GB" } },
      { op: "create", id: "s1", component: "steps", data: { steps: [{ text: "Open", detail: "app" }, { text: "Type" }] } },
      { op: "create", id: "o1", component: "object3d", data: { parts: [{ shape: "gear", teeth: 12, material: "metal" }], labels: [{ part: 0, text: "Gear", say: "this gear" }] } },
      { op: "update", id: "ch1", component: "chart", data: { values: [3, 4] } },
      { op: "close", id: "n1" },
    ]);
    expect(ops).toHaveLength(8);
    expect(ops[6].op).toBe("update");
    expect(ops[7]).toEqual({ op: "remove", id: "n1", data: null });
  });

  it("drops invalid ops and rejects oversized charts or missing ids", () => {
    const many = Array.from({ length: 201 }, (_, index) => index);
    const ops = validateUiOps([
      { op: "create", component: "note", data: { title: "No id" } },
      { op: "create", id: "bad id!", component: "note", data: { title: "Bad" } },
      { op: "create", id: "ch", component: "chart", data: { values: many } },
      { op: "create", id: "ch2", component: "chart", data: { kind: "radar", values: [1] } },
      { op: "create", id: "ch3", component: "chart", data: { values: [1, Number.NaN] } },
      { op: "append", id: "n1", component: "note", data: {} },
      { op: "append", id: "o1", component: "object3d", data: { parts: [{ shape: "box" }] } },
      { op: "create", id: "ok", component: "chart", data: { labels: [{ text: "A" }], values: [2] } },
    ]);
    expect(ops).toHaveLength(1);
    expect(ops[0].id).toBe("ok");
    expect(ops[0].data).toMatchObject({ labels: ["A"], values: [2] });
    expect(validateUiOps("nope")).toEqual([]);
  });

  it("formats note text for autosave and copy", () => {
    const text = noteDocumentText({ text: "Goals", bullets: ["Ship", "Test"], checklist: [{ text: "Done", done: true }, { text: "Todo", done: false }] });
    expect(text).toBe("Goals\n- Ship\n- Test\n[x] Done\n[ ] Todo");
    expect(noteDocumentText({ text: "   ", bullets: ["", 5], checklist: ["bad", { text: 1 }, { text: "Done", done: true }] })).toBe("[x] Done");
    expect(noteDocumentText({})).toBe("");
  });

  it("handles batch limits, ids, unicode and lenient drops", () => {
    expect(validateUiOps(null)).toEqual([]);
    expect(validateUiOps({})).toEqual([]);
    expect(validateUiOps([null, 5, "x", {}, { op: "create", id: "n", component: "note", data: { title: "ok" } }])).toHaveLength(1);
    const focus = (index: number, id = `i${index}`) => ({ op: "focus", id });
    expect(validateUiOps(Array.from({ length: 8 }, (_, i) => focus(i)))).toHaveLength(8);
    expect(validateUiOps(Array.from({ length: 12 }, (_, i) => focus(i)))).toHaveLength(8);
    expect(validateUiOps([{ op: "focus", id: "a".repeat(40) }])).toHaveLength(1);
    expect(validateUiOps([{ op: "focus", id: "a".repeat(41) }])).toHaveLength(0);
    expect(validateUiOps([{ op: "focus", id: "é".repeat(4) }])).toHaveLength(0);
    expect(validateUiOps([{ op: "focus", id: "  spaced  " }])).toEqual([{ op: "focus", id: "spaced", data: null }]);
    expect(validateUiOps([{ op: "remove", id: "x", component: "note", data: { anything: true } }])[0]).toEqual({ op: "remove", id: "x", data: null });
    expect(validateUiOps([{ op: "close", id: "x" }])[0]).toEqual({ op: "remove", id: "x", data: null });
    expect(validateUiOps([{ op: "update", id: "u" }])).toEqual([]);
    expect(validateUiOps([{ op: "bogus", id: "u" }])).toEqual([]);
  });

  it("normalizes every component and rejects invalid shapes and numeric bounds", () => {
    const emoji = "😀".repeat(90);
    const ops = validateUiOps([
      { op: "create", id: "n1", component: "note", data: { title: emoji, text: "x".repeat(5000), bullets: [" ", "A", 5], checklist: ["done", { text: "Todo", done: true }, { text: "Bad" }], pinned: true } },
      { op: "append", id: "n1", component: "note", data: { title: "drop", pinned: false, text: "more", bullets: [] } },
      { op: "create", id: "c1", component: "card", data: { title: "Card", rows: [{ key: "k", value: "v" }, { label: "", value: "" }, { label: "only" }], image: { x: -5, y: 9999, w: 9999, h: 1 }, sources: ["a", "b", "c", "d"] } },
      { op: "create", id: "ch1", component: "chart", data: { kind: "donut", title: "Split", units: "éééééééééééééééééé", labels: ["A", { text: "B" }], values: [0, -2, 1e12], sources: ["s"] } },
      { op: "append", id: "ch1", component: "chart", data: { kind: "bar", title: "drop", units: "drop", labels: ["C"], values: [3] } },
      { op: "create", id: "s1", component: "steps", data: { title: "Flow", steps: [{ text: "Open", detail: "app" }, "Type", { text: "  " }, { text: "Verify" }] } },
      { op: "append", id: "s1", component: "steps", data: { title: "drop", steps: ["More"] } },
      { op: "create", id: "o1", component: "object3d", data: { parts: [{ shape: "box" }], clear: true } },
    ]);
    expect(ops).toHaveLength(8);
    const d = (index: number) => (ops[index]?.data ?? {}) as Record<string, unknown>;
    expect(d(0)).toMatchObject({ title: "😀".repeat(80), pinned: true });
    expect(Array.from(String(d(0).text)).length).toBe(4000);
    expect(Array.from(String(d(0).title)).length).toBe(80);
    expect(d(0).bullets).toEqual(["A"]);
    expect(d(0).checklist).toEqual([{ text: "done", done: false }, { text: "Todo", done: true }, { text: "Bad", done: false }]);
    expect(d(1).title).toBeUndefined();
    expect(d(1).pinned).toBeUndefined();
    expect(d(2).rows).toEqual([{ label: "k", value: "v" }, { label: "only", value: "" }]);
    expect(d(2).image).toEqual({ x: 0, y: 719, w: 1280, h: 1 });
    expect(d(3).labels).toEqual(["A", "B"]);
    expect(String(d(3).units)).toBe("é".repeat(16));
    expect(d(4).kind).toBeUndefined();
    expect(d(4).title).toBeUndefined();
    expect(d(4).units).toBeUndefined();
    expect(d(5).steps).toEqual([{ text: "Open", detail: "app" }, { text: "Type", detail: "" }, { text: "Verify", detail: "" }]);
    expect(d(6).title).toBeUndefined();
    expect(d(6).steps).toEqual([{ text: "More", detail: "" }]);
    expect(d(7).clear).toBe(false);

    const rejected = [
      { op: "create", id: "n", component: "note", data: "text" },
      { op: "create", id: "n", component: "note", data: { title: 5 } },
      { op: "create", id: "n", component: "note", data: { bullets: "A" } },
      { op: "create", id: "n", component: "note", data: { bullets: Array.from({ length: 13 }, (_, i) => String(i)) } },
      { op: "create", id: "n", component: "note", data: { checklist: Array.from({ length: 13 }, () => "x") } },
      { op: "create", id: "n", component: "note", data: { checklist: [{ text: 5 }] } },
      { op: "create", id: "n", component: "note", data: { pinned: "yes" } },
      { op: "append", id: "n", component: "note", data: { title: "only" } },
      { op: "create", id: "c", component: "card", data: { title: "x", rows: "bad" } },
      { op: "create", id: "c", component: "card", data: { title: "x", rows: Array.from({ length: 13 }, () => ({ label: "a", value: "b" })) } },
      { op: "create", id: "c", component: "card", data: { title: "x", rows: [5] } },
      { op: "create", id: "c", component: "card", data: { title: "x", image: { x: 0, y: 0, w: 0, h: 1 } } },
      { op: "create", id: "c", component: "card", data: { title: "x", image: { x: Number.NaN, y: 0, w: 1, h: 1 } } },
      { op: "create", id: "c", component: "card", data: { title: "x", image: { x: 0, y: 0, w: Infinity, h: 1 } } },
      { op: "create", id: "c", component: "card", data: { title: "x", image: { x: 2_000_000, y: 0, w: 1, h: 1 } } },
      { op: "create", id: "c", component: "card", data: { title: "x", sources: ["a", "b", "c", "d", "e"] } },
      { op: "create", id: "c", component: "card", data: {} },
      { op: "create", id: "ch", component: "chart", data: { kind: "radar", values: [1] } },
      { op: "create", id: "ch", component: "chart", data: { values: [Number.NaN] } },
      { op: "create", id: "ch", component: "chart", data: { values: [1e13] } },
      { op: "create", id: "ch", component: "chart", data: { values: [] } },
      { op: "create", id: "ch", component: "chart", data: { labels: [5], values: [1] } },
      { op: "create", id: "ch", component: "chart", data: { labels: Array.from({ length: 201 }, () => "x"), values: [1] } },
      { op: "create", id: "ch", component: "chart", data: { values: Array.from({ length: 201 }, () => 1) } },
      { op: "create", id: "ch", component: "chart", data: { labels: Array.from({ length: 201 }, () => "x") } },
      { op: "append", id: "ch", component: "chart", data: { units: "GB" } },
      { op: "create", id: "s", component: "steps", data: {} },
      { op: "create", id: "s", component: "steps", data: { steps: [] } },
      { op: "create", id: "s", component: "steps", data: { steps: ["  "] } },
      { op: "create", id: "s", component: "steps", data: { steps: Array.from({ length: 21 }, () => "x") } },
      { op: "create", id: "s", component: "steps", data: { steps: [{ text: 5 }] } },
      { op: "create", id: "s", component: "steps", data: { steps: [{ text: "x", detail: 5 }] } },
      { op: "create", id: "s", component: "steps", data: { steps: [5] } },
      { op: "append", id: "s", component: "steps", data: { steps: [] } },
      { op: "append", id: "o", component: "object3d", data: { parts: [{ shape: "box" }] } },
      { op: "create", id: "o", component: "object3d", data: { parts: [] } },
      { op: "create", id: "o", component: "object3d", data: { parts: Array.from({ length: 65 }, () => ({ shape: "box" })) } },
      { op: "create", id: "o", component: "object3d", data: { parts: [{ shape: "blob" }] } },
    ];
    expect(validateUiOps(rejected)).toEqual([]);
    expect(validateUiOps([{ op: "append", id: "ch", component: "chart", data: { labels: ["C"] } }])).toHaveLength(1);
    expect(validateUiOps([{ op: "create", id: "ch", component: "chart", data: { values: Array.from({ length: 200 }, (_, i) => i), labels: Array.from({ length: 200 }, () => "x") } }])).toHaveLength(1);
  });
});
