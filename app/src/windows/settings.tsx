import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { mount } from "./mount";
import "./settings.css";

type BrainView = { base_url: string; model: string; has_key: boolean };

const PRESETS: ReadonlyArray<{ name: string; url: string }> = [
  { name: "Gemini", url: "https://generativelanguage.googleapis.com/v1beta/openai" },
  { name: "OpenRouter", url: "https://openrouter.ai/api/v1" },
  { name: "Ollama", url: "http://127.0.0.1:11434/v1" },
  { name: "LM Studio", url: "http://127.0.0.1:1234/v1" },
];

function Settings() {
  const [url, setUrl] = useState("");
  const [key, setKey] = useState("");
  const [hasKey, setHasKey] = useState(false);
  const [model, setModel] = useState("");
  const [models, setModels] = useState<string[]>([]);
  const [status, setStatus] = useState("");

  useEffect(() => {
    void invoke<BrainView>("brain_settings").then((view) => {
      setUrl(view.base_url);
      setModel(view.model);
      setHasKey(view.has_key);
      if (view.model) setModels([view.model]);
    });
  }, []);

  const loadModels = async (): Promise<void> => {
    setStatus("Loading models…");
    try {
      const list = await invoke<string[]>("brain_models", { baseUrl: url, key: key || null });
      setModels(list);
      if (!list.includes(model)) setModel(list[0] ?? "");
      setStatus(list.length ? "" : "This endpoint lists no models.");
    } catch (error) {
      setStatus(String(error));
    }
  };

  const save = async (): Promise<void> => {
    try {
      await invoke("brain_save", { baseUrl: url, model, key: key || null });
      if (key) setHasKey(true);
      setKey("");
      setStatus("Saved.");
    } catch (error) {
      setStatus(String(error));
    }
  };

  return (
    <div className="panel">
      <header data-tauri-drag-region>
        <h1 data-tauri-drag-region>Settings</h1>
        <button type="button" className="close" aria-label="Close" onClick={() => void getCurrentWindow().hide()}>
          ×
        </button>
      </header>
      <section className="card">
        <h2>Brain</h2>
        <div className="presets">
          {PRESETS.map((preset) => (
            <button type="button" key={preset.name} className={url === preset.url ? "on" : ""} onClick={() => setUrl(preset.url)}>
              {preset.name}
            </button>
          ))}
        </div>
        <label>
          Endpoint
          <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://host/v1" spellCheck={false} />
        </label>
        <label>
          API key
          <input type="password" value={key} onChange={(e) => setKey(e.target.value)} placeholder={hasKey ? "Saved on this PC" : "Not needed for local servers"} />
        </label>
        <label>
          Model
          <div className="row">
            <select value={model} onChange={(e) => setModel(e.target.value)}>
              {models.map((m) => (
                <option key={m}>{m}</option>
              ))}
            </select>
            <button type="button" onClick={() => void loadModels()} disabled={!url}>
              Refresh
            </button>
          </div>
        </label>
        <div className="row end">
          <span className="status" role="status">
            {status}
          </span>
          <button type="button" className="primary" onClick={() => void save()} disabled={!url || !model}>
            Save
          </button>
        </div>
      </section>
    </div>
  );
}

mount(<Settings />);
