import { Group } from "../ink/Group";
import { Keys } from "../ink/Keys";

export function ShortcutsPage() {
  return (
    <>
      <div className="ink-page-head">
        <h2>Shortcuts</h2>
        <p>Keys that work anywhere.</p>
      </div>
      <Group>
        <Keys label="Talk" hint="Works in every listening style" keys={["Ctrl", "Alt"]} hold />
        <Keys label="Circle to ask" keys={["Ctrl", "Alt"]} hold extra="and drag" />
        <Keys label="Type a question" keys={["Ctrl", "Alt", "Space"]} />
        <Keys label="Dictate" keys={["Ctrl", "Win"]} hold />
        <Keys label="Rewind" hint="The last 50 answers" keys={["Ctrl", "Alt", "Z"]} />
        <Keys label="Stop" hint="Stops speaking and acting" keys={["Esc"]} />
      </Group>
    </>
  );
}
