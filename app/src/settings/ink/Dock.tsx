import { APP_COLOURS, appInitial } from "../../island/apps";
import { CLOSE_ICON } from "./icons";

export interface DockItem {
  name: string;
  color?: string;
  initial?: string;
}

export function Dock({ items, onRemove }: { items: readonly DockItem[]; onRemove: (name: string) => void }) {
  return (
    <span className="ink-dock">
      {items.length === 0 && <span className="ink-dock-empty">Nothing pinned yet</span>}
      {items.map((item) => (
        <span className="ink-dock-chip" key={item.name}>
          <span className="ink-dock-glyph" style={{ background: item.color ?? APP_COLOURS[item.name] ?? "#555" }} aria-hidden="true">
            {item.initial ?? appInitial(item.name)}
          </span>
          <span className="ink-dock-name" title={item.name}>{item.name}</span>
          <button type="button" className="ink-dock-x" aria-label={`Remove ${item.name} from the dock`} title={`Remove ${item.name}`} onClick={() => onRemove(item.name)}>
            {CLOSE_ICON}
          </button>
        </span>
      ))}
    </span>
  );
}
