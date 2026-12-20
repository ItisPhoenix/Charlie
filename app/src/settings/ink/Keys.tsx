import { Row } from "./Row";

export function Keys({ label, hint, keys, hold = false, extra }: { label: string; hint?: string; keys: readonly string[]; hold?: boolean; extra?: string }) {
  return (
    <Row label={label} hint={hint}>
      <span className="ink-keys">
        {hold && <span className="ink-hold">Hold</span>}
        {keys.map((key) => (
          <kbd key={key}>{key}</kbd>
        ))}
        {extra && <span className="ink-extra">{extra}</span>}
      </span>
    </Row>
  );
}
