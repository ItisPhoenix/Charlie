import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { ModelView } from "./models";

const POLL_MS = 450;

/** The model state list and its one-click actions, backed by the existing model commands. */
export function useModels() {
  const [models, setModels] = useState<ModelView[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");
  const alive = useRef(true);

  const accept = useCallback((list: ModelView[]) => {
    if (alive.current) setModels(list);
  }, []);

  const fail = useCallback((error_: unknown) => {
    if (alive.current) setError(String(error_));
  }, []);

  useEffect(() => {
    alive.current = true;
    void invoke<ModelView[]>("models_list").then(
      (list) => {
        if (!alive.current) return;
        setModels(list);
        setError("");
        setLoaded(true);
      },
      (error_: unknown) => {
        if (!alive.current) return;
        setError(String(error_));
        setLoaded(true);
      },
    );
    return () => {
      alive.current = false;
    };
  }, []);

  const refresh = useCallback(async (): Promise<ModelView[]> => {
    try {
      const list = await invoke<ModelView[]>("models_list");
      accept(list);
      if (alive.current) setError("");
      return list;
    } catch (error) {
      fail(error);
      return [];
    }
  }, [accept, fail]);

  const downloading = models.some((model) => model.state === "downloading" || model.pct !== null);
  useEffect(() => {
    if (!downloading) return;
    const timer = window.setInterval(() => {
      void invoke<ModelView[]>("models_list").then(accept, () => undefined);
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [downloading, accept]);

  const run = useCallback(async (command: string, id: string): Promise<void> => {
    if (alive.current) setError("");
    try {
      const list = await invoke<ModelView[]>(command, { id });
      accept(list);
    } catch (error) {
      fail(error);
    }
  }, [accept, fail]);

  const download = useCallback((id: string) => run("models_download", id), [run]);
  const stop = useCallback((id: string) => run("models_stop", id), [run]);
  const activateModel = useCallback((id: string) => run("models_use", id), [run]);
  const remove = useCallback((id: string) => run("models_remove", id), [run]);
  const playSample = useCallback(async (id: string): Promise<void> => {
    if (alive.current) setError("");
    try {
      await invoke("voice_preview", { modelId: id });
    } catch (error) {
      fail(error);
    }
  }, [fail]);

  const addUser = useCallback(async (kind: string, path: string): Promise<ModelView | null> => {
    if (alive.current) setError("");
    try {
      const added = await invoke<ModelView>("models_add_user", { kind, path, hashes: null });
      await refresh();
      return added;
    } catch (error) {
      fail(error);
      return null;
    }
  }, [refresh, fail]);

  const chooseFile = useCallback(async (kind: string): Promise<ModelView | null> => {
    if (alive.current) setError("");
    try {
      const path = await invoke<string | null>("models_choose_file", { folder: false });
      if (!path) return null;
      const added = await invoke<ModelView>("models_add_user", { kind, path, hashes: null });
      await refresh();
      return added;
    } catch (error) {
      fail(error);
      return null;
    }
  }, [refresh, fail]);

  return { models, loaded, error, refresh, download, stop, activateModel, remove, playSample, addUser, chooseFile, setError };
}
