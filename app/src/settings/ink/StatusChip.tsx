export type ConnectionState =
  | { kind: "not_set" }
  | { kind: "checking" }
  | { kind: "connected"; label?: string; ms?: number }
  | { kind: "error"; message: string };

/** Compact state pill shown in its own stable slot for keyed connections and brain sources. */
export function StatusChip({ state }: { state: ConnectionState }) {
  if (state.kind === "connected") {
    const parts = ["Connected"];
    if (state.label) parts.push(state.label);
    if (state.ms !== undefined && Number.isFinite(state.ms)) {
      const value = Math.max(0, Math.round(state.ms));
      parts.push(value >= 1000 ? `${(value / 1000).toFixed(1)} s` : `${value} ms`);
    }
    const text = parts.join(" · ");
    return (
      <span className="ink-status-chip ok" role="status" title={text}>
        {text}
      </span>
    );
  }
  if (state.kind === "error") {
    return (
      <span className="ink-status-chip err" role="status" title={state.message}>
        {state.message}
      </span>
    );
  }
  if (state.kind === "checking") {
    return (
      <span className="ink-status-chip muted" role="status">
        Checking…
      </span>
    );
  }
  return (
    <span className="ink-status-chip muted" role="status">
      Not set
    </span>
  );
}
