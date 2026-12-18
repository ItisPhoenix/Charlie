import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { brainSaveArgs, type BrainSettingsView } from "../brainApi";
import { Button, Buttons } from "../ink/Buttons";
import { Field } from "../ink/Field";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { Row } from "../ink/Row";
import { useSaved } from "../ink/saved";
import { Segmented } from "../ink/Segmented";
import { Toggle } from "../ink/Toggle";
import type { BehaviorView } from "./ControlPage";
import { CLI_APP_OPTIONS, cliAppName, clickCheckNote } from "../settingsModel";

type Account = { installed: boolean; signed_in: boolean; connected: boolean; who: string };
type HermesStatus = { configured: boolean; url: string | null; state: string; message: string | null };
type Routine = { id: string; task: string; interval_minutes: number; enabled: boolean };

export function AdvancedPage() {
  const markSaved = useSaved();
  const [brain, setBrain] = useState<BrainSettingsView | null>(null);
  const [delegate, setDelegate] = useState(false);
  const [behavior, setBehavior] = useState<BehaviorView | null>(null);
  const [judge, setJudge] = useState(true);
  const [cliProvider, setCliProvider] = useState<"codex" | "claude">("codex");
  const [account, setAccount] = useState<Account | null>(null);
  const [signing, setSigning] = useState(false);
  const [hermes, setHermes] = useState<HermesStatus | null>(null);
  const [hermesUrl, setHermesUrl] = useState("");
  const [hermesKey, setHermesKey] = useState("");
  const [hermesNote, setHermesNote] = useState("");
  const [routinesOn, setRoutinesOn] = useState(false);
  const [routines, setRoutines] = useState<Routine[]>([]);
  const [routineTask, setRoutineTask] = useState("");
  const [routineMinutes, setRoutineMinutes] = useState("30");
  const [error, setError] = useState("");

  useEffect(() => {
    let alive = true;
    void invoke<BrainSettingsView>("brain_settings").then(
      (saved) => {
        if (!alive) return;
        setBrain(saved);
        setDelegate(Boolean(saved.delegate_hermes));
        if (saved.brain_kind === "cli" && (saved.provider === "claude" || saved.provider === "codex")) setCliProvider(saved.provider);
      },
      (error_: unknown) => {
        if (alive) setError(String(error_));
      },
    );
    void invoke<BehaviorView>("behavior_get").then(
      (saved) => {
        if (!alive) return;
        setBehavior(saved);
        setJudge(saved.judge_enabled !== false);
      },
      () => undefined,
    );
    void invoke<HermesStatus>("hermes_status").then(
      (saved) => {
        if (!alive) return;
        setHermes(saved);
        setHermesUrl(saved.url ?? "");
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

  useEffect(() => {
    let alive = true;
    void invoke<Account>("brain_cli_account", { provider: cliProvider }).then(
      (found) => {
        if (alive) setAccount(found);
      },
      () => {
        if (alive) setAccount(null);
      },
    );
    return () => {
      alive = false;
    };
  }, [cliProvider]);

  const saveDelegate = (next: boolean): void => {
    setDelegate(next);
    if (!brain) return;
    setError("");
    void invoke("brain_save", brainSaveArgs(brain, { delegateHermes: next })).then(
      () => {
        setBrain({ ...brain, delegate_hermes: next });
        markSaved();
      },
      (error_: unknown) => setError(String(error_)),
    );
  };

  const saveJudge = (next: boolean): void => {
    setJudge(next);
    const base: BehaviorView = behavior ?? {
      mode: "drive",
      dry_run: false,
      confirm_send: true,
      confirm_delete: true,
      confirm_pay: true,
      confirm_shell: true,
      judge_enabled: true,
    };
    setError("");
    void invoke<BehaviorView>("behavior_save", {
      mode: base.mode,
      dryRun: base.dry_run,
      confirmSend: base.confirm_send,
      confirmDelete: base.confirm_delete,
      confirmPay: base.confirm_pay,
      confirmShell: base.confirm_shell,
      judgeEnabled: next,
    }).then(
      (saved) => {
        setBehavior({ ...base, ...saved, judge_enabled: next });
        markSaved();
      },
      (error_: unknown) => setError(String(error_)),
    );
  };

  const saveHermes = async (): Promise<void> => {
    setHermesNote("");
    setError("");
    try {
      const saved = await invoke<HermesStatus>("hermes_save", { url: hermesUrl, key: hermesKey });
      setHermes(saved);
      setHermesKey("");
      setHermesNote("Saved.");
      markSaved();
    } catch (error) {
      setHermesNote(String(error));
    }
  };

  const testHermes = async (): Promise<void> => {
    setHermesNote("");
    try {
      const saved = await invoke<HermesStatus>("hermes_test");
      setHermes(saved);
      setHermesNote(saved.message ?? "Hermes connected.");
    } catch (error) {
      setHermesNote(String(error));
    }
  };

  const disconnectHermes = async (): Promise<void> => {
    try {
      const saved = await invoke<HermesStatus>("hermes_disconnect");
      setHermes(saved);
      setHermesKey("");
      setHermesNote("Disconnected.");
    } catch (error) {
      setHermesNote(String(error));
    }
  };

  const connectCli = async (): Promise<void> => {
    setSigning(true);
    setError("");
    try {
      const command = account?.connected ? "brain_cli_disconnect" : "brain_cli_connect";
      const found = await invoke<Account>(command, { provider: cliProvider });
      setAccount(found);
      if (!account?.connected && brain) {
        await invoke("brain_save", brainSaveArgs(brain, { brainKind: "cli", provider: cliProvider }));
        setBrain({ ...brain, brain_kind: "cli", provider: cliProvider });
        markSaved();
      }
    } catch (error) {
      setError(String(error));
    } finally {
      setSigning(false);
    }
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

  const localBrain = brain?.brain_kind === "local";
  const appName = cliAppName(cliProvider);
  return (
    <>
      <div className="ink-page-head">
        <h2>Advanced</h2>
        <p>Long tasks, coding apps and the click check.</p>
      </div>
      <Group title="Long tasks">
        <Toggle label="Hand long tasks to Hermes" hint="Off by default. Without it, Charlie stops after a few steps and tells you what is left." checked={delegate} onChange={saveDelegate} />
        {delegate && (
          <>
            <Field label="Hermes address" hint="Address of the Hermes server" value={hermesUrl} onChange={setHermesUrl} onBlur={() => { if (hermesUrl.trim() && hermesKey.trim()) void saveHermes(); }} placeholder="http://127.0.0.1:8080" />
            <Field label="Hermes key" hint="Kept on this PC" type="password" mono value={hermesKey} onChange={setHermesKey} onBlur={() => { if (hermesUrl.trim() && hermesKey.trim()) void saveHermes(); }} />
            <Buttons label="Hermes connection" hint={hermes?.configured ? (hermes.state === "connected" ? "Connected" : "Saved") : "Not connected"}>
              <Button onClick={() => void testHermes()} disabled={!hermes?.configured}>Test</Button>
              <Button onClick={() => void disconnectHermes()} disabled={!hermes?.configured}>Disconnect</Button>
            </Buttons>
            {hermesNote && <Note tone={hermesNote === "Saved." || hermesNote.includes("connected") ? "ok" : "warn"}>{hermesNote}</Note>}
          </>
        )}
        <Toggle
          label="Routines"
          hint="Runs your saved routines while you work"
          checked={routinesOn}
          onChange={(next) => {
            setRoutinesOn(next);
            if (next) void loadRoutines();
          }}
        />
        {routinesOn && (
          <>
            {routines.map((routine) => (
              <Row key={routine.id} label={routine.task} hint={`Every ${routine.interval_minutes} minutes`}>
                <Button onClick={() => void toggleRoutine(routine)}>{routine.enabled ? "Pause" : "Resume"}</Button>
                <Button onClick={() => void removeRoutine(routine)}>Remove</Button>
              </Row>
            ))}
            <Field label="New routine" value={routineTask} onChange={setRoutineTask} placeholder="What should Charlie do?" width={240} />
            <Field label="Every (minutes)" value={routineMinutes} onChange={setRoutineMinutes} width={90} />
            <Buttons label="Add routine">
              <Button primary disabled={!routineTask.trim()} onClick={() => void addRoutine()}>Add</Button>
            </Buttons>
          </>
        )}
      </Group>
      <Group title="Coding apps as the brain">
        <Segmented label="App" value={cliProvider} options={CLI_APP_OPTIONS} onChange={(next) => setCliProvider(next as "codex" | "claude")} />
        <Row label={appName} hint={account?.connected ? account.who || "Connected" : `Needs ${appName} installed and signed in on this PC`}>
          <Button primary disabled={signing} onClick={() => void connectCli()}>{account?.connected ? "Disconnect" : "Connect"}</Button>
        </Row>
      </Group>
      <Group title="Click check">
        <Toggle label="Check before every click" hint="A small model on this PC makes sure Charlie clicks the right thing" checked={judge} onChange={saveJudge} />
        <Note tone={judge ? "info" : "warn"}>{clickCheckNote(localBrain, judge)}</Note>
      </Group>
      {error && (
        <Group>
          <Note tone="warn">{error}</Note>
        </Group>
      )}
    </>
  );
}
