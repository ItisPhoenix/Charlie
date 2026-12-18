import { Row } from "./Row";

export interface FieldProps {
  label: string;
  hint?: string;
  value: string;
  onChange: (value: string) => void;
  onBlur?: () => void;
  placeholder?: string;
  type?: "text" | "password";
  mono?: boolean;
  width?: number | string;
  ariaLabel?: string;
  disabled?: boolean;
  autoComplete?: string;
}

export function Field({ label, hint, value, onChange, onBlur, placeholder, type = "text", mono = false, width, ariaLabel, disabled, autoComplete = "off" }: FieldProps) {
  return (
    <Row label={label} hint={hint}>
      <input
        className={`ink-input${mono ? " mono" : ""}`}
        aria-label={ariaLabel ?? label}
        type={type}
        value={value}
        placeholder={placeholder}
        disabled={disabled}
        autoComplete={autoComplete}
        spellCheck={false}
        style={width === undefined ? undefined : { width: typeof width === "number" ? `${width}px` : width }}
        onChange={(event) => onChange(event.target.value)}
        onBlur={onBlur}
      />
    </Row>
  );
}
