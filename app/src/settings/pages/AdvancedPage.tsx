import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { plainError } from "../../ui/plainError";
import { brainSaveArgs, type BrainSettingsView } from "../brainApi";
import { Button, Buttons } from "../ink/Buttons";
import { Field } from "../ink/Field";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { useSaved } from "../ink/saved";
import { Toggle } from "../ink/Toggle";

export function AdvancedPage() {
  const markSaved = useSaved();
  const [brain, setBrain] = useState<BrainSettingsView | null>(null);
  const [pointerUrl, setPointerUrl] = useState("");
  const [pointerModel, setPointerModel] = useState("");
  const [pointerResult, setPointerResult] = useState<{ text: string; ok: boolean } | null>(null);
  const [testingPointer, setTestingPointer] = useState(false);
  const [autostart, setAutostart] = useState(false);
  const [error, setError] = useState("");
  const loadedPointer = useRef(false);
  const savedPointer = useRef("");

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
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, []);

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

  const testPointer = async (): Promise<void> => {
    setPointerResult(null);
    setTestingPointer(true);
    try {
      const reply = await invoke<string>("pointer_model_test", { url: pointerUrl, model: pointerModel });
      setPointerResult({ text: reply, ok: true });
    } catch (error_) {
      setPointerResult({ text: String(error_), ok: false });
    } finally {
      setTestingPointer(false);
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

  const pointerNote = pointerResult
    ? pointerResult.ok
      ? { tone: "ok" as const, text: pointerResult.text, detail: undefined }
      : { tone: "warn" as const, ...plainError(pointerResult.text, "The pointer model is unavailable.") }
    : null;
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
            setPointerResult(null);
          }}
          placeholder="http://127.0.0.1:1234/v1"
          mono
        />
        <Field
          label="Model"
          value={pointerModel}
          onChange={(next) => {
            setPointerModel(next);
            setPointerResult(null);
          }}
          placeholder="google/gemma-4-e2b"
          mono
        />
        <Buttons label="Pointer model test">
          <Button onClick={() => void testPointer()} disabled={testingPointer}>
            Test
          </Button>
        </Buttons>
        {pointerNote && <Note tone={pointerNote.tone} detail={pointerNote.detail}>{pointerNote.text}</Note>}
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
