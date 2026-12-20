import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { plainError } from "../../ui/plainError";
import type { UiPrefs } from "../../notch/model";
import { DEFAULT_PREFS } from "../../notch/model";
import { Button, Buttons } from "../ink/Buttons";
import { Group } from "../ink/Group";
import { Meter } from "../ink/Meter";
import { Note } from "../ink/Note";
import { useSaved } from "../ink/saved";
import { Toggle } from "../ink/Toggle";

type FrameStats = { considered: number; sent: number; skipped: number; bytes_not_sent: number; skipped_share: number };

export function DiagnosticsPage() {
  const markSaved = useSaved();
  const [stats, setStats] = useState<FrameStats | null>(null);
  const [statsLoaded, setStatsLoaded] = useState(false);
  const [prefs, setPrefs] = useState<UiPrefs>(DEFAULT_PREFS);
  const current = useRef<UiPrefs>(DEFAULT_PREFS);
  const loaded = useRef(false);
  const [note, setNote] = useState("");
  const [error, setError] = useState("");

  useEffect(() => {
    let alive = true;
    void invoke<FrameStats>("frames_stats").then(
      (saved) => {
        if (!alive) return;
        setStats(saved);
        setStatsLoaded(true);
      },
      () => {
        if (alive) setStatsLoaded(true);
      },
    );
    void invoke<UiPrefs>("ui_prefs").then(
      (saved) => {
        if (!alive) return;
        const next = { ...DEFAULT_PREFS, ...saved };
        current.current = next;
        setPrefs(next);
        loaded.current = true;
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, []);

  const changeDebug = (debugBoxes: boolean): void => {
    if (!loaded.current) return;
    const next = { ...current.current, debugBoxes };
    current.current = next;
    setPrefs(next);
    setError("");
    void invoke("ui_prefs_save", { prefs: next }).then(
      () => markSaved(),
      (error_: unknown) => setError(String(error_)),
    );
  };

  const copyLogs = (): void => {
    setNote("");
    setError("");
    void invoke<string>("diagnostics_copy_logs").then(
      () => setNote("Logs copied."),
      (error_: unknown) => setError(String(error_)),
    );
  };

  const openFolder = (): void => {
    setError("");
    void invoke("diagnostics_open_folder").catch((error_: unknown) => setError(String(error_)));
  };

  const percent = stats && stats.considered > 0 ? stats.skipped_share * 100 : 0;
  const errorInfo = error ? plainError(error, "That didn't work. Try again.") : null;
  return (
    <>
      <div className="ink-page-head">
        <h2>Diagnostics</h2>
        <p>Help when something is not working.</p>
      </div>
      <Group title="Screen checks">
        <Meter
          label="Skipped today"
          hint="Charlie skips screens that have not changed, to save time"
          value={stats ? `${stats.skipped} of ${stats.considered}` : statsLoaded ? "No checks yet" : "Loading…"}
          percent={percent}
        />
        <Note>Only counts are saved, never pictures of your screen.</Note>
      </Group>
      <Group title="When something goes wrong">
        <Buttons label="Logs" hint="Copy them into a bug report">
          <Button onClick={copyLogs}>Copy logs</Button>
          <Button onClick={openFolder}>Open folder</Button>
        </Buttons>
        <Toggle label="Show what Charlie sees" hint="Draws a box around every item Charlie can click" checked={prefs.debugBoxes} onChange={changeDebug} />
      </Group>
      {(note || errorInfo) && (
        <Group>
          <Note tone={errorInfo ? "warn" : "ok"} detail={errorInfo?.detail}>{errorInfo ? errorInfo.text : note}</Note>
        </Group>
      )}
    </>
  );
}
