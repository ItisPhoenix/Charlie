import { Group } from "../ink/Group";
import { Keys } from "../ink/Keys";

export function ShortcutsPage() {
  return (
    <>
      <div className="ink-page-head">
        <h2>Shortcuts</h2>
      </div>
      <Group>
        <Keys label="Talk" keys={["Ctrl", "Alt"]} hold />
        <Keys label="Circle to ask" keys={["Ctrl", "Alt"]} hold extra="drag" />
        <Keys label="Type a question" keys={["Ctrl", "Alt", "Space"]} />
        <Keys label="Dictate" keys={["Ctrl", "Win"]} hold />
        <Keys label="Rewind" keys={["Ctrl", "Alt", "Z"]} />
        <Keys label="Stop" keys={["Esc"]} />
      </Group>
    </>
  );
}
