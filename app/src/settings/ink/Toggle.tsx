import { Row } from "./Row";

export function Toggle({ label, hint, checked, onChange, disabled = false }: { label: string; hint?: string; checked: boolean; onChange: (checked: boolean) => void; disabled?: boolean }) {
  return (
    <Row label={label} hint={hint}>
      <button type="button" role="switch" aria-checked={checked} aria-label={label} className="ink-toggle" disabled={disabled} onClick={() => onChange(!checked)}>
        <span className="ink-knob" aria-hidden="true" />
      </button>
    </Row>
  );
}
