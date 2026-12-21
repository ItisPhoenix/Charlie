import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { plainError } from "../../ui/plainError";
import { brainSaveArgs, type BrainSettingsView } from "../brainApi";
import { Button, Buttons } from "../ink/Buttons";
import { Field } from "../ink/Field";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { Row } from "../ink/Row";
import { useSaved } from "../ink/saved";
import { Segmented } from "../ink/Segmented";
import { StatusChip, type ConnectionState } from "../ink/StatusChip";
import { Toggle } from "../ink/Toggle";
import {
  HINDSIGHT_BUDGET_OPTIONS,
  HINDSIGHT_MEMORY_MODE_OPTIONS,
  formatLatency,
  hindsightStatusLine,
  joinTags,
  savedKeyPlaceholder,
  splitTags,
} from "../settingsModel";

type TinyfishStatus = { connected: boolean; key_tail?: string | null };
type TinyfishTest = { ok: boolean; ms: number; error?: string };
type HermesStatus = { configured: boolean; url: string | null; state: string; message: string | null; ms?: number; key_tail?: string | null };
type HindsightCounts = { facts: number; chats: number; prefs: number; skills: number; timeline: number };
type HindsightSettings = {
  memory_mode: string;
  auto_retain: boolean;
  auto_recall: boolean;
  recall_sync: boolean;
  retain_tags: string[];
  retain_context: string;
  recall_tags: string[];
  recall_tags_match: string;
  recall_exclude_tags: string[];
  recall_types: string[];
  recall_budget: string;
  recall_max_tokens: number;
  recall_max_items: number;
  upload_on_connect: string;
  timeline_sync: boolean;
};
type HindsightStatus = {
  connected: boolean;
  endpoint: string | null;
  bank: string | null;
  pending: number;
  ms?: number;
  saved?: boolean;
  key_saved?: boolean;
  key_tail?: string | null;
  upload_prompt?: boolean;
  upload_counts?: HindsightCounts;
  settings?: HindsightSettings;
};

const HINDSIGHT_DEFAULTS: HindsightSettings = {
  memory_mode: "hybrid",
  auto_retain: true,
  auto_recall: true,
  recall_sync: false,
  retain_tags: ["charlie"],
  retain_context: "conversation between Charlie and the user",
  recall_tags: [],
  recall_tags_match: "any",
  recall_exclude_tags: ["private"],
  recall_types: ["observation", "world", "experience"],
  recall_budget: "low",
  recall_max_tokens: 1024,
  recall_max_items: 8,
  upload_on_connect: "ask",
  timeline_sync: true,
};

const okNote = (note: string): boolean => note.startsWith("Works ·") || note === "Saved." || note === "Disconnected.";

function errorText(raw: unknown, fallback: string): string {
  return plainError(String(raw), fallback).text;
}

function ConnectionNote({ note }: { note: string }) {
  if (!note) return null;
  if (okNote(note)) return <Note tone="ok">{note}</Note>;
  const info = plainError(note, "That didn't work. Check the connection and try again.");
  return <Note tone="warn" detail={info.detail}>{info.text}</Note>;
}

export function ConnectionsPage() {
  const markSaved = useSaved();
  const [brain, setBrain] = useState<BrainSettingsView | null>(null);
  const [delegate, setDelegate] = useState(false);
  const [tinyfish, setTinyfish] = useState<TinyfishStatus | null>(null);
  const [tinyfishKey, setTinyfishKey] = useState("");
  const [tinyfishNote, setTinyfishNote] = useState("");
  const [tinyfishChip, setTinyfishChip] = useState<ConnectionState>({ kind: "not_set" });
  const [hermes, setHermes] = useState<HermesStatus | null>(null);
  const [hermesUrl, setHermesUrl] = useState("");
  const [hermesKey, setHermesKey] = useState("");
  const [hermesNote, setHermesNote] = useState("");
  const [hermesChip, setHermesChip] = useState<ConnectionState>({ kind: "not_set" });
  const [hindsight, setHindsight] = useState<HindsightStatus | null>(null);
  const [hindsightEndpoint, setHindsightEndpoint] = useState("");
  const [hindsightBank, setHindsightBank] = useState("");
  const [hindsightKey, setHindsightKey] = useState("");
  const [hindsightNote, setHindsightNote] = useState("");
  const [hindsightChip, setHindsightChip] = useState<ConnectionState>({ kind: "not_set" });
  const [hindsightSettings, setHindsightSettings] = useState<HindsightSettings>(HINDSIGHT_DEFAULTS);
  const [hindsightRetainTags, setHindsightRetainTags] = useState(joinTags(HINDSIGHT_DEFAULTS.retain_tags));
  const [hindsightRecallTags, setHindsightRecallTags] = useState(joinTags(HINDSIGHT_DEFAULTS.recall_tags));
  const [hindsightExcludeTags, setHindsightExcludeTags] = useState(joinTags(HINDSIGHT_DEFAULTS.recall_exclude_tags));
  const [hindsightTypes, setHindsightTypes] = useState(joinTags(HINDSIGHT_DEFAULTS.recall_types));
  const [hindsightMaxTokens, setHindsightMaxTokens] = useState(String(HINDSIGHT_DEFAULTS.recall_max_tokens));
  const [hindsightMaxItems, setHindsightMaxItems] = useState(String(HINDSIGHT_DEFAULTS.recall_max_items));
  const [error, setError] = useState("");

  function applyHindsight(saved: HindsightStatus): void {
    const settings = { ...HINDSIGHT_DEFAULTS, ...(saved.settings ?? {}) };
    setHindsight(saved);
    setHindsightEndpoint(saved.endpoint ?? "");
    setHindsightBank(saved.bank ?? "");
    setHindsightSettings(settings);
    setHindsightRetainTags(joinTags(settings.retain_tags));
    setHindsightRecallTags(joinTags(settings.recall_tags));
    setHindsightExcludeTags(joinTags(settings.recall_exclude_tags));
    setHindsightTypes(joinTags(settings.recall_types));
    setHindsightMaxTokens(String(settings.recall_max_tokens));
    setHindsightMaxItems(String(settings.recall_max_items));
  }

  useEffect(() => {
    let alive = true;
    void invoke<BrainSettingsView>("brain_settings").then(
      (saved) => {
        if (!alive) return;
        setBrain(saved);
        setDelegate(Boolean(saved.delegate_hermes));
      },
      () => undefined,
    );
    void invoke<TinyfishStatus>("tinyfish_status").then(
      (saved) => {
        if (!alive) return;
        setTinyfish(saved);
        if (saved.connected) {
          setTinyfishChip({ kind: "checking" });
          void invoke<TinyfishTest>("tinyfish_test", { key: null }).then(
            (result) => {
              if (!alive) return;
              setTinyfishChip(result.ok ? { kind: "connected" } : { kind: "error", message: errorText(result.error ?? "Test failed.", "Couldn't reach TinyFish.") });
            },
            (error_: unknown) => {
              if (alive) setTinyfishChip({ kind: "error", message: errorText(error_, "Couldn't reach TinyFish.") });
            },
          );
        } else {
          setTinyfishChip({ kind: "not_set" });
        }
      },
      () => undefined,
    );
    void invoke<HermesStatus>("hermes_status").then(
      (saved) => {
        if (!alive) return;
        setHermes(saved);
        setHermesUrl(saved.url ?? "");
        if (saved.configured) {
          setHermesChip({ kind: "checking" });
          void invoke<HermesStatus>("hermes_test").then(
            (tested) => {
              if (!alive) return;
              setHermes(tested);
              setHermesChip({ kind: "connected" });
            },
            (error_: unknown) => {
              if (alive) setHermesChip({ kind: "error", message: errorText(error_, "Couldn't reach Hermes.") });
            },
          );
        } else {
          setHermesChip({ kind: "not_set" });
        }
      },
      () => undefined,
    );
    void invoke<HindsightStatus>("hindsight_status").then(
      (saved) => {
        if (!alive) return;
        applyHindsight(saved);
        if (saved.connected || saved.key_saved) {
          setHindsightChip({ kind: "checking" });
          void invoke<HindsightStatus>("hindsight_test").then(
            (tested) => {
              if (!alive) return;
              applyHindsight(tested);
              setHindsightChip({ kind: "connected" });
            },
            (error_: unknown) => {
              if (alive) setHindsightChip({ kind: "error", message: errorText(error_, "Couldn't reach Hindsight.") });
            },
          );
        } else {
          setHindsightChip({ kind: "not_set" });
        }
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, []);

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

  const testTinyfish = async (keyOverride?: string | null): Promise<void> => {
    setTinyfishNote("");
    setTinyfishChip({ kind: "checking" });
    try {
      const result = await invoke<TinyfishTest>("tinyfish_test", { key: keyOverride ?? (tinyfishKey.trim() || null) });
      setTinyfishNote(result.ok ? `Works · ${formatLatency(result.ms)}` : result.error ?? "Test failed.");
      setTinyfishChip(result.ok ? { kind: "connected" } : { kind: "error", message: errorText(result.error ?? "Test failed.", "Couldn't reach TinyFish.") });
    } catch (error) {
      setTinyfishNote(String(error));
      setTinyfishChip({ kind: "error", message: errorText(error, "Couldn't reach TinyFish.") });
    }
  };

  const saveTinyfish = async (): Promise<void> => {
    const key = tinyfishKey.trim();
    if (!key) return;
    setTinyfishNote("");
    try {
      setTinyfish(await invoke<TinyfishStatus>("tinyfish_save", { key }));
      setTinyfishKey("");
      markSaved();
      await testTinyfish(null);
    } catch (error) {
      setTinyfishNote(String(error));
      setTinyfishChip({ kind: "error", message: errorText(error, "Couldn't save the TinyFish key.") });
    }
  };

  const disconnectTinyfish = async (): Promise<void> => {
    setTinyfishNote("");
    try {
      setTinyfish(await invoke<TinyfishStatus>("tinyfish_disconnect"));
      setTinyfishKey("");
      setTinyfishChip({ kind: "not_set" });
    } catch (error) {
      setTinyfishNote(String(error));
    }
  };

  const testHermes = async (): Promise<void> => {
    setHermesNote("");
    setHermesChip({ kind: "checking" });
    try {
      const saved = await invoke<HermesStatus>("hermes_test");
      setHermes(saved);
      setHermesNote(`Works · ${formatLatency(saved.ms ?? 0)}`);
      setHermesChip({ kind: "connected" });
    } catch (error) {
      setHermesNote(String(error));
      setHermesChip({ kind: "error", message: errorText(error, "Couldn't reach Hermes.") });
    }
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
      await testHermes();
    } catch (error) {
      setHermesNote(String(error));
      setHermesChip({ kind: "error", message: errorText(error, "Couldn't save Hermes.") });
    }
  };

  const saveHermesOnBlur = (): void => {
    if (hermesUrl.trim() && (hermesKey.trim() || hermes?.configured)) void saveHermes();
  };

  const disconnectHermes = async (): Promise<void> => {
    try {
      const saved = await invoke<HermesStatus>("hermes_disconnect");
      setHermes(saved);
      setHermesKey("");
      setHermesNote("Disconnected.");
      setHermesChip({ kind: "not_set" });
    } catch (error) {
      setHermesNote(String(error));
    }
  };

  const testHindsight = async (): Promise<void> => {
    setHindsightNote("");
    setHindsightChip({ kind: "checking" });
    try {
      const saved = await invoke<HindsightStatus>("hindsight_test");
      applyHindsight(saved);
      setHindsightNote(`Works · ${formatLatency(saved.ms ?? 0)}`);
      setHindsightChip({ kind: "connected" });
    } catch (error) {
      setHindsightNote(String(error));
      setHindsightChip({ kind: "error", message: errorText(error, "Couldn't reach Hindsight.") });
    }
  };

  const connectHindsight = async (): Promise<void> => {
    setHindsightNote("");
    try {
      const saved = await invoke<HindsightStatus>("hindsight_connect", { endpoint: hindsightEndpoint, bank: hindsightBank, key: hindsightKey });
      applyHindsight(saved);
      setHindsightKey("");
      markSaved();
      await testHindsight();
    } catch (error) {
      setHindsightNote(String(error));
      setHindsightChip({ kind: "error", message: errorText(error, "Couldn't connect Hindsight.") });
    }
  };

  const disconnectHindsight = async (): Promise<void> => {
    setHindsightNote("");
    try {
      applyHindsight(await invoke<HindsightStatus>("hindsight_disconnect"));
      setHindsightKey("");
      setHindsightChip({ kind: "not_set" });
    } catch (error) {
      setHindsightNote(String(error));
    }
  };

  const removeHindsightKey = async (): Promise<void> => {
    setHindsightNote("");
    try {
      applyHindsight(await invoke<HindsightStatus>("hindsight_remove_key"));
      setHindsightKey("");
      setHindsightChip({ kind: "not_set" });
      markSaved();
    } catch (error) {
      setHindsightNote(String(error));
    }
  };

  const uploadHindsight = async (choice: "all" | "facts_prefs" | "nothing"): Promise<void> => {
    setHindsightNote("");
    try {
      applyHindsight(await invoke<HindsightStatus>("hindsight_upload", { choice }));
      markSaved();
    } catch (error) {
      setHindsightNote(String(error));
    }
  };

  const saveHindsightSettings = async (patch: Partial<HindsightSettings>): Promise<void> => {
    if (!hindsight?.saved) return;
    setHindsightSettings((previous) => ({ ...previous, ...patch }));
    setHindsightNote("");
    try {
      applyHindsight(await invoke<HindsightStatus>("hindsight_save_settings", { settings: patch }));
      markSaved();
    } catch (error) {
      setHindsightNote(String(error));
    }
  };

  const saveHindsightMaxTokens = (): void => {
    const parsed = Number.parseInt(hindsightMaxTokens, 10);
    if (Number.isFinite(parsed) && parsed > 0) {
      void saveHindsightSettings({ recall_max_tokens: parsed });
    } else {
      setHindsightMaxTokens(String(hindsightSettings.recall_max_tokens));
    }
  };

  const saveHindsightMaxItems = (): void => {
    const parsed = Number.parseInt(hindsightMaxItems, 10);
    if (Number.isFinite(parsed) && parsed > 0) {
      void saveHindsightSettings({ recall_max_items: parsed });
    } else {
      setHindsightMaxItems(String(hindsightSettings.recall_max_items));
    }
  };

  const hindsightLocked = !hindsight?.saved;
  const counts = hindsight?.upload_counts ?? { facts: 0, chats: 0, prefs: 0, skills: 0, timeline: 0 };
  const errorInfo = error ? plainError(error, "Couldn't save that. Try again.") : null;

  return (
    <>
      <div className="ink-page-head">
        <h2>Connections</h2>
        <p>Web search, Hermes and Hindsight memory.</p>
      </div>
      <Group title="Web search">
        <Field
          label="TinyFish key"
          type="password"
          mono
          value={tinyfishKey}
          onChange={setTinyfishKey}
          onBlur={() => void saveTinyfish()}
          placeholder={tinyfish?.connected ? savedKeyPlaceholder(tinyfish.key_tail) : ""}
        />
        <Buttons label="TinyFish connection">
          <StatusChip state={tinyfishChip} />
          <Button onClick={() => void testTinyfish()}>Test</Button>
          {tinyfish?.connected && <Button onClick={() => void disconnectTinyfish()}>Disconnect</Button>}
        </Buttons>
        <ConnectionNote note={tinyfishNote} />
      </Group>
      <Group title="Hermes">
        <Toggle label="Hand long tasks to Hermes" hint="Off by default. Without it, Charlie stops after a few steps and tells you what is left." checked={delegate} onChange={saveDelegate} />
        {errorInfo && <Note tone="warn" detail={errorInfo.detail}>{errorInfo.text}</Note>}
        {delegate && (
          <>
            <Field
              label="Hermes address"
              hint="Address of the Hermes server"
              value={hermesUrl}
              onChange={setHermesUrl}
              onBlur={saveHermesOnBlur}
              placeholder="http://127.0.0.1:8080"
            />
            <Field
              label="Hermes key"
              type="password"
              mono
              value={hermesKey}
              onChange={setHermesKey}
              onBlur={saveHermesOnBlur}
              placeholder={hermes?.configured ? savedKeyPlaceholder(hermes.key_tail) : ""}
            />
            <Buttons label="Hermes connection">
              <StatusChip state={hermesChip} />
              <Button onClick={() => void testHermes()} disabled={!hermes?.configured}>
                Test
              </Button>
              <Button onClick={() => void disconnectHermes()} disabled={!hermes?.configured}>
                Disconnect
              </Button>
            </Buttons>
            <ConnectionNote note={hermesNote} />
          </>
        )}
      </Group>
      <Group title="Hindsight memory">
        <Field label="Hindsight address" hint="Address of the Hindsight server" value={hindsightEndpoint} onChange={setHindsightEndpoint} placeholder="https://your-hindsight-server" />
        <Field label="Hindsight bank" hint="Bank name from Hindsight" value={hindsightBank} onChange={setHindsightBank} placeholder="my-bank" />
        <Row label="Hindsight key">
          <input
            className="ink-input mono"
            aria-label="Hindsight key"
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={hindsightKey}
            placeholder={hindsight?.key_saved ? savedKeyPlaceholder(hindsight.key_tail) : ""}
            onChange={(event) => setHindsightKey(event.target.value)}
          />
          {hindsight?.key_saved && <Button onClick={() => void removeHindsightKey()}>Remove</Button>}
        </Row>
        <Buttons label="Hindsight connection" hint={hindsightStatusLine(hindsight?.connected, hindsight?.bank, hindsight?.pending)}>
          <StatusChip state={hindsightChip} />
          <Button primary disabled={!hindsightEndpoint.trim() || !hindsightBank.trim() || !hindsightKey.trim()} onClick={() => void connectHindsight()}>
            Connect
          </Button>
          <Button onClick={() => void testHindsight()} disabled={!hindsight?.connected}>
            Test
          </Button>
          <Button onClick={() => void disconnectHindsight()} disabled={!hindsight?.connected}>
            Disconnect
          </Button>
        </Buttons>
        <ConnectionNote note={hindsightNote} />
      </Group>
      {hindsight?.upload_prompt && (
        <Group title="Upload local memory">
          <Row label="On this PC">
            <span className="ink-row-text">{`Facts ${counts.facts} · Chats ${counts.chats} · Prefs ${counts.prefs} · Skills ${counts.skills} · Timeline ${counts.timeline}`}</span>
          </Row>
          <Buttons label="Upload choice">
            <Button onClick={() => void uploadHindsight("all")}>Upload all</Button>
            <Button onClick={() => void uploadHindsight("facts_prefs")}>Facts + prefs only</Button>
            <Button primary onClick={() => void uploadHindsight("nothing")}>Nothing</Button>
          </Buttons>
        </Group>
      )}
      <Group title="Hindsight advanced">
        <Segmented label="Memory mode" value={hindsightSettings.memory_mode} options={HINDSIGHT_MEMORY_MODE_OPTIONS} onChange={(next) => void saveHindsightSettings({ memory_mode: next })} disabled={hindsightLocked} />
        <Toggle label="Auto retain" checked={hindsightSettings.auto_retain} onChange={(next) => void saveHindsightSettings({ auto_retain: next })} disabled={hindsightLocked} />
        <Toggle label="Auto recall" checked={hindsightSettings.auto_recall} onChange={(next) => void saveHindsightSettings({ auto_recall: next })} disabled={hindsightLocked} />
        <Toggle label="Sync recall" checked={hindsightSettings.recall_sync} onChange={(next) => void saveHindsightSettings({ recall_sync: next })} disabled={hindsightLocked} />
        <Toggle label="Timeline sync" checked={hindsightSettings.timeline_sync} onChange={(next) => void saveHindsightSettings({ timeline_sync: next })} disabled={hindsightLocked} />
        <Field label="Retain tags" value={hindsightRetainTags} disabled={hindsightLocked} onChange={setHindsightRetainTags} onBlur={() => void saveHindsightSettings({ retain_tags: splitTags(hindsightRetainTags) })} />
        <Field label="Recall tags" value={hindsightRecallTags} disabled={hindsightLocked} onChange={setHindsightRecallTags} onBlur={() => void saveHindsightSettings({ recall_tags: splitTags(hindsightRecallTags) })} />
        <Field label="Exclude tags" value={hindsightExcludeTags} disabled={hindsightLocked} onChange={setHindsightExcludeTags} onBlur={() => void saveHindsightSettings({ recall_exclude_tags: splitTags(hindsightExcludeTags) })} />
        <Field label="Types" value={hindsightTypes} disabled={hindsightLocked} onChange={setHindsightTypes} onBlur={() => void saveHindsightSettings({ recall_types: splitTags(hindsightTypes) })} />
        <Segmented label="Budget" value={hindsightSettings.recall_budget} options={HINDSIGHT_BUDGET_OPTIONS} onChange={(next) => void saveHindsightSettings({ recall_budget: next })} disabled={hindsightLocked} />
        <Field label="Max tokens" value={hindsightMaxTokens} disabled={hindsightLocked} onChange={setHindsightMaxTokens} onBlur={saveHindsightMaxTokens} />
        <Field label="Max items" value={hindsightMaxItems} disabled={hindsightLocked} onChange={setHindsightMaxItems} onBlur={saveHindsightMaxItems} />
      </Group>
    </>
  );
}
