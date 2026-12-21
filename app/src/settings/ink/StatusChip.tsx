export type ConnectionState =
  | { kind: "not_set" }
  | { kind: "checking" }
  | { kind: "connected"; label?: string }
  | { kind: "error"; message: string };

/** Compact state pill shown next to keyed connections and brain sources. */
export function StatusChip({ state }: { state: ConnectionState }) {
  if (state.kind === "connected") {
    return (
      <span className="ink-status-chip ok" role="status">
        {state.label ? `Connected · ${state.label}` : "Connected"}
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
