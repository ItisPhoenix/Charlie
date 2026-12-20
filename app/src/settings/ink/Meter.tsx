import { Row } from "./Row";

export function Meter({ label, hint, value, percent }: { label: string; hint?: string; value: string; percent: number }) {
  const width = Math.min(100, Math.max(0, Math.round(percent)));
  return (
    <Row label={label} hint={hint}>
      <span className="ink-meter">
        <span className="ink-meter-track">
          <i style={{ width: `${width}%` }} />
        </span>
        <span>{value}</span>
      </span>
    </Row>
  );
}
