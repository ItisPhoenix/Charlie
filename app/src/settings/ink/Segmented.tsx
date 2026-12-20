import type { KeyboardEvent } from "react";
import { Row } from "./Row";

export interface Option {
  value: string;
  label: string;
}

export interface SegmentedProps {
  label: string;
  hint?: string;
  value: string;
  options: readonly Option[];
  onChange: (value: string) => void;
  wide?: boolean;
  ariaLabel?: string;
  disabled?: boolean;
}

export function Segmented({ label, hint, value, options, onChange, wide = false, ariaLabel, disabled = false }: SegmentedProps) {
  const count = Math.max(1, options.length);
  const index = Math.max(0, options.findIndex((option) => option.value === value));
  const pick = (step: number): void => {
    if (disabled) return;
    const next = options[(index + step + options.length) % options.length];
    if (next && next.value !== value) onChange(next.value);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>): void => {
    if (event.key === "ArrowRight" || event.key === "ArrowDown") {
      event.preventDefault();
      pick(1);
    } else if (event.key === "ArrowLeft" || event.key === "ArrowUp") {
      event.preventDefault();
      pick(-1);
    }
  };
  return (
    <Row label={label} hint={hint} wide={wide}>
      <div
        role="radiogroup"
        aria-label={ariaLabel ?? label}
        className={`ink-seg${wide ? " wide" : ""}${disabled ? " disabled" : ""}`}
        style={{ gridTemplateColumns: `repeat(${count}, minmax(0, 1fr))` }}
        onKeyDown={onKeyDown}
      >
        <span
          aria-hidden="true"
          className="ink-seg-thumb"
          style={{ left: `calc(3px + ${index} * (100% - 6px) / ${count})`, width: `calc((100% - 6px) / ${count})` }}
        />
        {options.map((option) => (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={option.value === value}
            disabled={disabled}
            onClick={() => {
              if (!disabled && option.value !== value) onChange(option.value);
            }}
          >
            {option.label}
          </button>
        ))}
      </div>
    </Row>
  );
}
