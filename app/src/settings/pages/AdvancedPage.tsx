import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { plainError } from "../../ui/plainError";
import { brainSaveArgs, type BrainSettingsView } from "../brainApi";
import { Button } from "../ink/Buttons";
import { Field } from "../ink/Field";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { useSaved } from "../ink/saved";
import { StatusChip, type ConnectionState } from "../ink/StatusChip";
import { Toggle } from "../ink/Toggle";

type Ping = { ok: boolean; ms: number; error?: string };

const RECHECK_DEBOUNCE_MS = 800;

export function AdvancedPage() {
  const markSaved = useSaved();
  const [brain, setBrain] = useState<BrainSettingsView | null>(null);
  const [pointerUrl, setPointerUrl] = useState("");
  const [pointerModel, setPointerModel] = useState("");
  const [pointerChip, setPointerChip] = useState<ConnectionState>({ kind: "not_set" });
  const [testingPointer, setTestingPointer] = useState(false);
  const [autostart, setAutostart] = useState(false);
  const [error, setError] = useState("");
  const loadedPointer = useRef(false);
  const savedPointer = useRef("");
  const testSeq = useRef(0);
  const recheckTimer = useRef(0);

  const testPointer = useCallback(async (urlValue: string, modelValue: string): Promise<void> => {
    const cleanUrl = urlValue.trim();
    const cleanModel = modelValue.trim();
    if (!cleanUrl || !cleanModel) {
      setPointerChip({ kind: "not_set" });
      return;
    }
    const seq = ++testSeq.current;
    setTestingPointer(true);
    setPointerChip({ kind: "checking" });
    try {
      const result = await invoke<Ping>("pointer_model_test", { url: cleanUrl, model: cleanModel });
      if (seq !== testSeq.current) return;
      if (result.ok) {
        setPointerChip({ kind: "connected", ms: result.ms });
      } else {
        setPointerChip({ kind: "error", message: plainError(result.error ?? "The pointer model is unavailable.", "The pointer model is unavailable.").text });
      }
    } catch (error_) {
      if (seq !== testSeq.current) return;
      setPointerChip({ kind: "error", message: plainError(String(error_), "The pointer model is unavailable.").text });
    } finally {
      if (seq === testSeq.current) setTestingPointer(false);
    }
  }, []);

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
        if (!alive) return;
        const url = saved.pointer_url ?? "";
        const model = saved.pointer_model ?? "";
        setBrain(saved);
        setPointerUrl(url);
        setPointerModel(model);
        savedPointer.current = JSON.stringify({ pointerUrl: url, pointerModel: model });
        loadedPointer.current = true;
        if (url.trim() && model.trim()) {
          void testPointer(url, model);
        }
      },
      () => undefined,
    );
    return () => {
      alive = false;
      window.clearTimeout(recheckTimer.current);
    };
  }, [testPointer]);

  useEffect(() => {
    if (!loadedPointer.current || !brain) return;
    const snap = JSON.stringify({ pointerUrl, pointerModel });
    if (snap === savedPointer.current) return;
    const timer = window.setTimeout(() => {
      setError("");
      void invoke("brain_save", brainSaveArgs(brain, { pointerUrl, pointerModel })).then(
        () => {
          savedPointer.current = snap;
          setBrain((current) => (current ? { ...current, pointer_url: pointerUrl, pointer_model: pointerModel } : current));
          markSaved();
        },
        (error_: unknown) => setError(String(error_)),
      );
    }, 350);
    return () => window.clearTimeout(timer);
    // Saves whenever either pointer model field changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pointerUrl, pointerModel]);

  useEffect(() => {
    if (!loadedPointer.current) return;
    testSeq.current += 1;
    window.clearTimeout(recheckTimer.current);
    recheckTimer.current = window.setTimeout(() => {
      void testPointer(pointerUrl, pointerModel);
    }, RECHECK_DEBOUNCE_MS);
    return () => window.clearTimeout(recheckTimer.current);
  }, [pointerUrl, pointerModel, testPointer]);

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

  const errorInfo = error ? plainError(error, "Couldn't save that. Try again.") : null;

  return (
    <>
      <div className="ink-page-head">
        <h2>Advanced</h2>
      </div>
      <Group title="Pointer model">
        <Field
          label="URL"
          value={pointerUrl}
          onChange={(next) => {
            setPointerUrl(next);
            setPointerChip({ kind: "not_set" });
          }}
          placeholder="http://127.0.0.1:1234/v1"
          mono
        />
        <Field
          label="Model"
          value={pointerModel}
          onChange={(next) => {
            setPointerModel(next);
            setPointerChip({ kind: "not_set" });
          }}
          placeholder="google/gemma-4-e2b"
          mono
        />
        <div className="ink-status-row">
          <div className="ink-status-slot">
            <StatusChip state={pointerChip} />
          </div>
          <Button onClick={() => void testPointer(pointerUrl, pointerModel)} disabled={testingPointer}>
            Test
          </Button>
        </div>
      </Group>
      <Group title="Startup">
        <Toggle label="Start with Windows" checked={autostart} onChange={saveAutostart} />
      </Group>
      {errorInfo && (
        <Group>
          <Note tone="warn" detail={errorInfo.detail}>{errorInfo.text}</Note>
        </Group>
      )}
    </>
  );
}
