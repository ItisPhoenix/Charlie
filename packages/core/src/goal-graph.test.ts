import { describe, expect, it } from "vitest";
import type { GoalGraphIssueCode, GoalGraphNode } from "./goal-graph.js";
import { analyzeGoalGraph, GOAL_GRAPH_LIMITS } from "./goal-graph.js";

const node = (
  id: string,
  dependsOn: string[] = [],
  status: GoalGraphNode["status"] = "pending",
): GoalGraphNode => ({ id, dependsOn, status });

function codes(nodes: GoalGraphNode[]): GoalGraphIssueCode[] {
  const result = analyzeGoalGraph(nodes);
  if (result.ok) throw new Error("Expected invalid goal DAG");
  return result.issues.map((issue) => issue.code);
}

describe("Phase 5 durable goal graph policy", () => {
  it("returns deterministic ready nodes and waits on prerequisites", () => {
    const graph = [node("C", ["A", "B"]), node("B"), node("A")];
    const result = analyzeGoalGraph(graph);
    expect(result).toEqual({
      ok: true,
      order: ["A", "B", "C"],
      ready: ["A", "B"],
      waiting: ["C"],
      blocked: [],
      allVerified: false,
    });
    expect(analyzeGoalGraph([...graph].reverse())).toEqual(result);
  });

  it("only unlocks dependents after independent verification", () => {
    const unverified = analyzeGoalGraph([
      node("inspect", [], "verified"),
      node("fix", ["inspect"], "awaiting_verification"),
      node("report", ["fix"]),
    ]);
    expect(unverified.ok).toBe(true);
    if (unverified.ok) {
      expect(unverified.ready).toEqual([]);
      expect(unverified.waiting).toEqual(["report"]);
      expect(unverified.allVerified).toBe(false);
    }
    const verified = analyzeGoalGraph([
      node("inspect", [], "verified"),
      node("fix", ["inspect"], "verified"),
      node("report", ["fix"]),
    ]);
    expect(verified.ok).toBe(true);
    if (verified.ok) expect(verified.ready).toEqual(["report"]);
  });

  it("blocks failure and uncertainty transitively, without blocking independent work", () => {
    for (const failure of ["failed", "uncertain", "cancelled"] as const) {
      const graph = analyzeGoalGraph([
        node("audit", [], failure),
        node("repair", ["audit"]),
        node("validate", ["repair"]),
        node("documentation"),
      ]);
      expect(graph.ok).toBe(true);
      if (graph.ok) {
        expect(graph.ready).toEqual(["documentation"]);
        expect(graph.waiting).toEqual([]);
        expect(graph.blocked).toEqual([
          { nodeId: "repair", blockedBy: ["audit"] },
          { nodeId: "validate", blockedBy: ["repair"] },
        ]);
      }
    }
  });

  it("rejects an empty graph, invalid ids and duplicated nodes", () => {
    expect(codes([])).toContain("empty_graph");
    expect(codes([node(" "), node("valid")])).toContain("invalid_id");
    expect(codes([node("a"), node("a")])).toContain("duplicate_id");
    expect(codes([node("a", [], "invented" as GoalGraphNode["status"])])).toContain(
      "invalid_status",
    );
  });

  it("rejects dangling, self and duplicate dependency keys", () => {
    expect(codes([node("b", ["missing"])])).toContain("missing_dependency");
    expect(codes([node("b", ["b"])])).toContain("self_dependency");
    expect(codes([node("a"), node("b", ["a", "a"])])).toContain("duplicate_dependency");
  });

  it("rejects cycles before any dispatch decision", () => {
    expect(codes([node("a", ["b"]), node("b", ["a"])])).toContain("cycle");
  });

  it("rejects started nodes with unverified prerequisites", () => {
    for (const status of [
      "running",
      "awaiting_verification",
      "verified",
      "failed",
      "uncertain",
    ] as const) {
      expect(codes([node("a"), node("b", ["a"], status)])).toContain(
        "started_before_dependency_verified",
      );
    }
  });

  it("enforces node, edge and depth budgets", () => {
    expect(
      codes(
        Array.from({ length: GOAL_GRAPH_LIMITS.maxNodes + 1 }, (_, index) => node(`task${index}`)),
      ),
    ).toContain("too_many_nodes");

    const dense = Array.from({ length: 33 }, (_, index) =>
      node(
        `task${index}`,
        Array.from({ length: index }, (_, prior) => `task${prior}`),
      ),
    );
    expect(codes(dense)).toContain("too_many_edges");

    const chain = Array.from({ length: GOAL_GRAPH_LIMITS.maxDepth + 1 }, (_, index) =>
      node(`task${index}`, index === 0 ? [] : [`task${index - 1}`]),
    );
    expect(codes(chain)).toContain("too_deep");
  });

  it("reports the fully verified end state", () => {
    const result = analyzeGoalGraph([
      node("observe", [], "verified"),
      node("change", ["observe"], "verified"),
      node("check", ["change"], "verified"),
    ]);
    expect(result).toEqual({
      ok: true,
      order: ["observe", "change", "check"],
      ready: [],
      waiting: [],
      blocked: [],
      allVerified: true,
    });
  });
});
