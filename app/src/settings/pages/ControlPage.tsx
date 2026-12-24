import { useEffect, useRef, useState } from "react";
import { plainError } from "../../ui/plainError";
import { invoke } from "@tauri-apps/api/core";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { useSaved } from "../ink/saved";
import { Segmented } from "../ink/Segmented";
import { Toggle } from "../ink/Toggle";
import { CONTROL_MODE_OPTIONS, controlModeNote } from "../settingsModel";

export interface BehaviorView {
  mode: "drive" | "background";
  judge_enabled?: boolean;
  ask_first?: boolean;
  quiet_full_screen?: boolean;
}

const DEFAULTS: BehaviorView = {
  mode: "drive",
  judge_enabled: true,
  ask_first: true,
  quiet_full_screen: true,
};

export function ControlPage() {
  const markSaved = useSaved();
  const [view, setView] = useState<BehaviorView>(DEFAULTS);
  const [error, setError] = useState("");
  const loaded = useRef(false);

  useEffect(() => {
    let alive = true;
    void invoke<BehaviorView>("behavior_get").then(
      (saved) => {
        if (!alive) return;
        setView({ ...DEFAULTS, ...saved });
        loaded.current = true;
      },
      (error_: unknown) => {
        if (alive) setError(String(error_));
      },
    );
    return () => {
      alive = false;
    };
  }, []);

  const change = (patch: Partial<BehaviorView>): void => {
    if (!loaded.current) return;
    const next = { ...view, ...patch };
    setView(next);
    setError("");
    void invoke<BehaviorView>("behavior_save", {
      mode: next.mode,
      judgeEnabled: Boolean(next.judge_enabled),
      askFirst: Boolean(next.ask_first),
      quietFullScreen: Boolean(next.quiet_full_screen),
    }).then(
      (saved) => {
        setView({ ...next, ...saved });
        markSaved();
      },
      (error_: unknown) => setError(String(error_)),
    );
  };

  const errorInfo = error ? plainError(error, "Couldn't save that. Try again.") : null;
  return (
    <>
      <div className="ink-page-head">
        <h2>Control</h2>
        <p>How Charlie uses your mouse and keyboard.</p>
      </div>
      <Group title="How Charlie moves">
        <Segmented label="Mode" value={view.mode} options={CONTROL_MODE_OPTIONS} onChange={(next) => change({ mode: next as BehaviorView["mode"] })} wide />
        <Note>{controlModeNote(view.mode)}</Note>
      </Group>
      <Group title="Asking first">
        <Toggle label="Ask before paying or deleting for good" hint="Also before sending or deleting something you didn't ask for." checked={Boolean(view.ask_first)} onChange={(next) => change({ ask_first: next })} />
      </Group>
      <Group title="Games and films">
        <Toggle label="Quiet in full screen" hint="Charlie answers only to its name or Ctrl+Alt." checked={Boolean(view.quiet_full_screen)} onChange={(next) => change({ quiet_full_screen: next })} />
      </Group>
      <Group title="Never allowed">
        <Note>Charlie never closes apps by keyboard (Alt+F4, Ctrl+Q), locks or signs you out, shuts down, or runs destructive terminal commands. It stops at password, card and CAPTCHA fields and hands them to you.</Note>
      </Group>
      {errorInfo && (
        <Group>
          <Note tone="warn" detail={errorInfo.detail}>{errorInfo.text}</Note>
        </Group>
      )}
    </>
  );
}
