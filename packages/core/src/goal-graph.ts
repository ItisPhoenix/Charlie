/**
 * Deterministic, side-effect-free policy for Charlie's planned durable goal DAG.
 *
 * This does not schedule work. A future database dispatcher must repeat the
 * dependency checks under the same transaction as its fenced node claim.
 */
export const GOAL_GRAPH_LIMITS = {
  maxNodes: 64,
  maxEdges: 256,
  maxDepth: 16,
} as const;

export type GoalNodeStatus =
  | "pending"
  | "running"
  | "awaiting_verification"
  | "verified"
  | "failed"
  | "uncertain"
  | "cancelled";

export interface GoalGraphNode {
  /** Stable logical key within one goal revision, not a provider tool-call id. */
  id: string;
  dependsOn: readonly string[];
  status: GoalNodeStatus;
}

export type GoalGraphIssueCode =
  | "empty_graph"
  | "too_many_nodes"
  | "too_many_edges"
  | "too_deep"
  | "invalid_id"
  | "invalid_status"
  | "duplicate_id"
  | "duplicate_dependency"
  | "missing_dependency"
  | "self_dependency"
  | "cycle"
  | "started_before_dependency_verified";

export interface GoalGraphIssue {
  code: GoalGraphIssueCode;
  nodeId?: string;
  dependencyId?: string;
}

export type GoalGraphAnalysis =
  | { ok: false; issues: GoalGraphIssue[] }
  | {
      ok: true;
      /** Stable topological order; never used alone as dispatch permission. */
      order: string[];
      /** Pending nodes all of whose direct dependencies are verified. */
      ready: string[];
      /** Pending nodes waiting for successful verification elsewhere. */
      waiting: string[];
      /** Pending nodes with failed, uncertain, cancelled or transitively blocked prerequisites. */
      blocked: Array<{ nodeId: string; blockedBy: string[] }>;
      allVerified: boolean;
    };

const GOAL_ID_PATTERN = /^[A-Za-z0-9][A-Za-z0-9:_-]{0,127}$/;
const STATUSES = new Set<GoalNodeStatus>([
  "pending",
  "running",
  "awaiting_verification",
  "verified",
  "failed",
  "uncertain",
  "cancelled",
]);
const HARD_FAILURES = new Set<GoalNodeStatus>(["failed", "uncertain", "cancelled"]);
const STARTED_STATES = new Set<GoalNodeStatus>([
  "running",
  "awaiting_verification",
  "verified",
  "failed",
  "uncertain",
]);

/**
 * Validate graph shape and derive the safe frontier for the *current snapshot*.
 *
 * No identity or authority is implied by the graph keys. Persisted node claims
 * require tenant-scoped RLS, verified evidence and fenced database transactions.
 */
export function analyzeGoalGraph(nodes: readonly GoalGraphNode[]): GoalGraphAnalysis {
  const issues: GoalGraphIssue[] = [];
  if (nodes.length === 0) issues.push({ code: "empty_graph" });
  if (nodes.length > GOAL_GRAPH_LIMITS.maxNodes) {
    issues.push({ code: "too_many_nodes" });
  }
  if (issues.length > 0) return { ok: false, issues };

  const byId = new Map<string, GoalGraphNode>();
  let edges = 0;
  for (const node of nodes) {
    if (typeof node.id !== "string" || !GOAL_ID_PATTERN.test(node.id)) {
      issues.push({ code: "invalid_id", nodeId: String(node.id) });
    }
    if (!STATUSES.has(node.status)) {
      issues.push({ code: "invalid_status", nodeId: node.id });
    }
    if (byId.has(node.id)) {
      issues.push({ code: "duplicate_id", nodeId: node.id });
    } else {
      byId.set(node.id, node);
    }
    if (!Array.isArray(node.dependsOn)) {
      issues.push({ code: "missing_dependency", nodeId: node.id });
      continue;
    }
    edges += node.dependsOn.length;
  }
  if (edges > GOAL_GRAPH_LIMITS.maxEdges) issues.push({ code: "too_many_edges" });
  if (issues.length > 0) return { ok: false, issues };

  const outgoing = new Map<string, string[]>();
  const remaining = new Map<string, number>();
  for (const node of nodes) {
    outgoing.set(node.id, []);
    remaining.set(node.id, node.dependsOn.length);
  }

  for (const node of nodes) {
    const seen = new Set<string>();
    for (const dep of node.dependsOn) {
      if (seen.has(dep)) {
        issues.push({ code: "duplicate_dependency", nodeId: node.id, dependencyId: dep });
      }
      seen.add(dep);
      if (dep === node.id) {
        issues.push({ code: "self_dependency", nodeId: node.id, dependencyId: dep });
      } else if (!byId.has(dep)) {
        issues.push({ code: "missing_dependency", nodeId: node.id, dependencyId: dep });
      } else {
        outgoing.get(dep)?.push(node.id);
        if (STARTED_STATES.has(node.status) && byId.get(dep)?.status !== "verified") {
          issues.push({
            code: "started_before_dependency_verified",
            nodeId: node.id,
            dependencyId: dep,
          });
        }
      }
    }
  }
  if (issues.length > 0) return { ok: false, issues };

  const queue = [...remaining]
    .filter(([, count]) => count === 0)
    .map(([id]) => id)
    .sort();
  const order: string[] = [];
  const depth = new Map<string, number>();

  while (queue.length > 0) {
    const id = queue.shift();
    if (!id) break;
    order.push(id);
    const current = byId.get(id);
    if (!current) throw new Error("Goal DAG internal inconsistency");
    const level = 1 + Math.max(0, ...current.dependsOn.map((dep) => depth.get(dep) ?? 0));
    depth.set(id, level);
    if (level > GOAL_GRAPH_LIMITS.maxDepth) {
      issues.push({ code: "too_deep", nodeId: id });
    }
    for (const next of outgoing.get(id) ?? []) {
      const newCount = (remaining.get(next) ?? 0) - 1;
      remaining.set(next, newCount);
      if (newCount === 0) {
        queue.push(next);
        queue.sort();
      }
    }
  }

  if (order.length !== nodes.length) {
    issues.push({ code: "cycle" });
  }
  if (issues.length > 0) return { ok: false, issues };

  const ready: string[] = [];
  const waiting: string[] = [];
  const blocked: Array<{ nodeId: string; blockedBy: string[] }> = [];
  const blockedSet = new Set<string>();

  for (const id of order) {
    const node = byId.get(id);
    if (!node || node.status !== "pending") continue;
    const blockedBy = node.dependsOn
      .filter((dep) => {
        const dependency = byId.get(dep);
        return (dependency && HARD_FAILURES.has(dependency.status)) || blockedSet.has(dep);
      })
      .sort();
    if (blockedBy.length) {
      blockedSet.add(id);
      blocked.push({ nodeId: id, blockedBy });
    } else if (node.dependsOn.every((dep) => byId.get(dep)?.status === "verified")) {
      ready.push(id);
    } else {
      waiting.push(id);
    }
  }

  return {
    ok: true,
    order,
    ready,
    waiting,
    blocked,
    allVerified: nodes.every((node) => node.status === "verified"),
  };
}
