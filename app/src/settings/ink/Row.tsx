import type { ReactNode } from "react";

export interface RowProps {
  label?: string;
  hint?: string;
  children?: ReactNode;
  /** Control block takes the full width under the label, as the mockup does for wide segmented and dock rows. */
  wide?: boolean;
  /** Control block aligns left instead of right. */
  start?: boolean;
  className?: string;
}

export function Row({ label, hint, children, wide = false, start = false, className = "" }: RowProps) {
  const ctl = `ink-row-ctl${wide ? " wide" : ""}${start ? " start" : ""}`;
  return (
    <div className={`ink-row${className ? ` ${className}` : ""}`}>
      {label !== undefined && (
        <div className="ink-row-main">
          <span className="ink-row-label">{label}</span>
          {hint ? <span className="ink-row-hint">{hint}</span> : null}
        </div>
      )}
      <div className={ctl}>{children}</div>
    </div>
  );
}

/** A read-only fact: the value is a plain sentence, not a control. */
export function TextRow({ label, hint, value }: { label: string; hint?: string; value: string }) {
  return (
    <Row label={label} hint={hint}>
      <span className="ink-row-text">{value}</span>
    </Row>
  );
}
