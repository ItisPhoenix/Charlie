import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { plainError } from "../../ui/plainError";
import { listen } from "@tauri-apps/api/event";
import type { BrainSettingsView } from "../brainApi";
import { Button, Buttons } from "../ink/Buttons";
import { Field } from "../ink/Field";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { Row } from "../ink/Row";
import { useSaved } from "../ink/saved";
import { Toggle } from "../ink/Toggle";
import type { BehaviorView } from "./ControlPage";
import { clickCheckNote } from "../settingsModel";

type Routine = { id: string; task: string; interval_minutes: number; enabled: boolean };

export function AdvancedPage() {
  const markSaved = useSaved();
  const [brain, setBrain] = useState<BrainSettingsView | null>(null);
  const [behavior, setBehavior] = useState<BehaviorView | null>(null);
  const [judge, setJudge] = useState(true);
  const [routinesOpen, setRoutinesOpen] = useState(false);
  const [routines, setRoutines] = useState<Routine[]>([]);
  const [routineTask, setRoutineTask] = useState("");
  const [routineMinutes, setRoutineMinutes] = useState("30");
  const [autostart, setAutostart] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let alive = true;
    void invoke<boolean>("autostart_get").then(
      (on) => {
        if (alive) setAutostart(on);
      },
      () => undefined,
    );
    const stop = listen<boolean>("startup://changed", ({ payload }) => {
      if (alive) setAutostart(payload);
    });
    return () => {
      alive = false;
      void stop.then((unlisten) => unlisten());
    };
  }, []);

  useEffect(() => {
    let alive = true;
    void invoke<BrainSettingsView>("brain_settings").then(
      (saved) => {
        if (alive) setBrain(saved);
      },
      () => undefined,
    );
    void invoke<BehaviorView>("behavior_get").then(
      (saved) => {
        if (!alive) return;
        setBehavior(saved);
        setJudge(saved.judge_enabled !== false);
      },
      () => undefined,
    );
    void invoke<Routine[]>("routines_list").then(
      (list) => {
        if (alive) setRoutines(list);
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, []);

  const saveJudge = (next: boolean): void => {
    setJudge(next);
    const base: BehaviorView = behavior ?? {
      mode: "drive",
      judge_enabled: true,
    };
    setError("");
    void invoke<BehaviorView>("behavior_save", {
      mode: base.mode,
      judgeEnabled: next,
    }).then(
      (saved) => {
        setBehavior({ ...base, ...saved, judge_enabled: next });
        markSaved();
      },
      (error_: unknown) => setError(String(error_)),
    );
  };

  const loadRoutines = async (): Promise<void> => {
    try {
      setRoutines(await invoke<Routine[]>("routines_list"));
    } catch (error) {
      setError(String(error));
    }
  };

  const addRoutine = async (): Promise<void> => {
    setError("");
    try {
      const list = await invoke<Routine[]>("routines_add", { task: routineTask, intervalMinutes: Number(routineMinutes) || 0 });
      setRoutines(list);
      setRoutineTask("");
    } catch (error) {
      setError(String(error));
    }
  };

  const toggleRoutine = async (routine: Routine): Promise<void> => {
    try {
      setRoutines(await invoke<Routine[]>("routines_toggle", { id: routine.id, enabled: !routine.enabled }));
    } catch (error) {
      setError(String(error));
    }
  };

  const removeRoutine = async (routine: Routine): Promise<void> => {
    try {
      setRoutines(await invoke<Routine[]>("routines_remove", { id: routine.id }));
    } catch (error) {
      setError(String(error));
    }
  };

  const saveAutostart = (next: boolean): void => {
    setAutostart(next);
    setError("");
    void invoke<boolean>("autostart_set", { enabled: next }).then(
      (actual) => {
        setAutostart(actual);
        markSaved();
      },
      (error_: unknown) => {
        setError(String(error_));
        void invoke<boolean>("autostart_get").then(
          (actual) => setAutostart(actual),
          () => undefined,
        );
      },
    );
  };

  const localBrain = brain?.brain_kind === "local";
  const errorInfo = error ? plainError(error, "Couldn't save that. Try again.") : null;
  return (
    <>
      <div className="ink-page-head">
        <h2>Advanced</h2>
        <p>Click check and routines.</p>
      </div>
      <Group title="Click check">
        <Toggle label="Check before every click" hint="A small model on this PC makes sure Charlie clicks the right thing" checked={judge} onChange={saveJudge} />
        <Note tone={judge ? "info" : "warn"}>{clickCheckNote(localBrain, judge)}</Note>
      </Group>
      <Group title="Routines">
        <Buttons label="Routines" hint="Runs your saved routines while you work">
          <Button onClick={() => {
            setRoutinesOpen((open) => {
              if (!open) void loadRoutines();
              return !open;
            });
          }}>
            {routinesOpen ? "Hide" : "Manage"}
          </Button>
        </Buttons>
        {routinesOpen && (
          <>
            {routines.length === 0 && <Note>No routines yet.</Note>}
            {routines.map((routine) => (
              <Row key={routine.id} label={routine.task} hint={`Every ${routine.interval_minutes} minutes`}>
                <Button onClick={() => void toggleRoutine(routine)}>{routine.enabled ? "Pause" : "Resume"}</Button>
                <Button onClick={() => void removeRoutine(routine)}>Remove</Button>
              </Row>
            ))}
            <Field label="New routine" value={routineTask} onChange={setRoutineTask} placeholder="What should Charlie do?" width={240} />
            <Field label="Every (minutes)" value={routineMinutes} onChange={setRoutineMinutes} width={90} />
            <Buttons label="Add routine">
              <Button primary disabled={!routineTask.trim()} onClick={() => void addRoutine()}>
                Add
              </Button>
            </Buttons>
          </>
        )}
      </Group>
      <Group title="Startup">
        <Toggle label="Start with Windows" hint="Open in the tray when you sign in" checked={autostart} onChange={saveAutostart} />
      </Group>
      {errorInfo && (
        <Group>
          <Note tone="warn" detail={errorInfo.detail}>{errorInfo.text}</Note>
        </Group>
      )}
    </>
  );
}
