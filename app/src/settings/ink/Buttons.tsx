import type { ReactNode } from "react";
import { Row } from "./Row";

export function Button({
  children,
  onClick,
  primary = false,
  disabled = false,
  ariaLabel,
  title,
  autoFocus = false,
}: {
  children: ReactNode;
  onClick?: () => void;
  primary?: boolean;
  disabled?: boolean;
  ariaLabel?: string;
  title?: string;
  autoFocus?: boolean;
}) {
  return (
    <button
      type="button"
      className={`ink-btn${primary ? " primary" : ""}`}
      onClick={onClick}
      disabled={disabled}
      aria-label={ariaLabel}
      title={title}
      autoFocus={autoFocus}
    >
      {children}
    </button>
  );
}

export function Buttons({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <Row label={label} hint={hint}>
      {children}
    </Row>
  );
}
