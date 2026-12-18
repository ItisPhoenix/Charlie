import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { useSaved } from "../ink/saved";
import { Segmented } from "../ink/Segmented";
import { Toggle } from "../ink/Toggle";
import { CONTROL_MODE_OPTIONS, controlModeNote } from "../settingsModel";

export interface BehaviorView {
  mode: "drive" | "background";
  dry_run: boolean;
  confirm_send: boolean;
  confirm_delete: boolean;
  confirm_pay: boolean;
  confirm_shell: boolean;
  judge_enabled?: boolean;
}

const DEFAULTS: BehaviorView = {
  mode: "drive",
  dry_run: false,
  confirm_send: true,
  confirm_delete: true,
  confirm_pay: true,
  confirm_shell: true,
  judge_enabled: true,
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
      dryRun: next.dry_run,
      confirmSend: next.confirm_send,
      confirmDelete: next.confirm_delete,
      confirmPay: next.confirm_pay,
      confirmShell: next.confirm_shell,
      judgeEnabled: Boolean(next.judge_enabled),
    }).then(
      (saved) => {
        setView({ ...next, ...saved });
        markSaved();
      },
      (error_: unknown) => setError(String(error_)),
    );
  };

  return (
    <>
      <div className="ink-page-head">
        <h2>Control</h2>
        <p>How Charlie uses your mouse and keyboard.</p>
      </div>
      <Group title="How Charlie moves">
        <Segmented label="Mode" value={view.mode} options={CONTROL_MODE_OPTIONS} onChange={(next) => change({ mode: next as BehaviorView["mode"] })} wide />
        <Note>{controlModeNote(view.mode)}</Note>
        <Toggle label="Show the plan first" hint="Charlie lists its steps and waits until you say go" checked={view.dry_run} onChange={(dry_run) => change({ dry_run })} />
      </Group>
      <Group title="Ask me first">
        <Toggle label="Sending messages" hint="Charlie waits 30 seconds for your OK, then cancels." checked={view.confirm_send} onChange={(confirm_send) => change({ confirm_send })} />
        <Toggle label="Deleting files" checked={view.confirm_delete} onChange={(confirm_delete) => change({ confirm_delete })} />
        <Toggle label="Paying for things" checked={view.confirm_pay} onChange={(confirm_pay) => change({ confirm_pay })} />
        <Toggle label="Changing PC settings" hint="Like installing apps or running system commands" checked={view.confirm_shell} onChange={(confirm_shell) => change({ confirm_shell })} />
        <Note>Charlie always asks before closing apps, and never types your passwords.</Note>
      </Group>
      {error && (
        <Group>
          <Note tone="warn">{error}</Note>
        </Group>
      )}
    </>
  );
}
