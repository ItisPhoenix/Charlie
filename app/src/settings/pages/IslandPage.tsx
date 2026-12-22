import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { plainError } from "../../ui/plainError";
import type { UiPrefs } from "../../notch/model";
import { DEFAULT_PREFS } from "../../notch/model";
import { applyGlass, applyTheme } from "../../ui/themeMode";
import { Button } from "../ink/Buttons";
import { Dock } from "../ink/Dock";
import { Field } from "../ink/Field";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { Row } from "../ink/Row";
import { useSaved } from "../ink/saved";
import { Segmented } from "../ink/Segmented";
import { Toggle } from "../ink/Toggle";
import { CLOSED_STYLE_OPTIONS, PLACE_OPTIONS, THEME_OPTIONS } from "../settingsModel";
import { readCachedUiPrefs, writeCachedUiPrefs } from "../settingsCache";

const DOCK_MAX = 8;
const DOCK_RESULTS = 8;

export function IslandPage() {
  const markSaved = useSaved();
  const initialPrefs = (): UiPrefs => {
    const cached = readCachedUiPrefs();
    return cached ? { ...DEFAULT_PREFS, ...cached } : DEFAULT_PREFS;
  };
  const [prefs, setPrefs] = useState<UiPrefs>(initialPrefs);
  const current = useRef<UiPrefs>(prefs);
  const [pinned, setPinned] = useState<string[]>([]);
  const [installed, setInstalled] = useState<string[]>([]);
  const [query, setQuery] = useState("");
  const [error, setError] = useState("");
  const loaded = useRef(readCachedUiPrefs() !== null);

  useEffect(() => {
    let alive = true;
    void invoke<UiPrefs>("ui_prefs").then(
      (saved) => {
        if (!alive) return;
        const next = { ...DEFAULT_PREFS, ...saved };
        current.current = next;
        setPrefs(next);
        writeCachedUiPrefs(next);
        applyTheme(next.theme);
        applyGlass(next.glassNotch);
        loaded.current = true;
      },
      (error_: unknown) => {
        if (alive) setError(String(error_));
      },
    );
    void invoke<string[]>("dock_get").then(
      (list) => {
        if (alive) setPinned(list);
      },
      () => undefined,
    );
    void invoke<string[]>("dock_apps").then(
      (list) => {
        if (alive) setInstalled(list);
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, []);

  const changePrefs = (patch: Partial<UiPrefs>): void => {
    if (!loaded.current) return;
    const next = { ...current.current, ...patch };
    current.current = next;
    setPrefs(next);
    writeCachedUiPrefs(next);
    applyTheme(next.theme);
    applyGlass(next.glassNotch);
    setError("");
    void invoke("ui_prefs_save", { prefs: next }).then(
      () => markSaved(),
      (error_: unknown) => setError(String(error_)),
    );
  };

  const saveDock = (apps: string[]): void => {
    setError("");
    void invoke<string[]>("dock_set", { apps }).then(
      (saved) => {
        setPinned(saved);
        setQuery("");
        markSaved();
      },
      (error_: unknown) => setError(String(error_)),
    );
  };

  const matches = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const available = installed.filter((name) => !pinned.some((app) => app.toLowerCase() === name.toLowerCase()));
    if (words.length === 0) return available.slice(0, 3);
    return available.filter((name) => words.every((word) => name.toLowerCase().includes(word))).slice(0, DOCK_RESULTS);
  }, [installed, pinned, query]);

  const full = pinned.length >= DOCK_MAX;
  const errorInfo = error ? plainError(error, "Couldn't save that. Try again.") : null;
  return (
    <>
      <div className="ink-page-head">
        <h2>Island</h2>
      </div>
      <Group title="Look">
        <Segmented label="Closed style" value={prefs.closedStyle} options={CLOSED_STYLE_OPTIONS} onChange={(next) => changePrefs({ closedStyle: next as UiPrefs["closedStyle"] })} />
        <Toggle label="Glass" checked={prefs.glassNotch} onChange={(glassNotch) => changePrefs({ glassNotch })} />
        <Toggle label="Ambient mode" checked={prefs.ambientArt} onChange={(ambientArt) => changePrefs({ ambientArt })} />
        <Toggle label="Bigger player when music plays" checked={prefs.expandPlayer} onChange={(expandPlayer) => changePrefs({ expandPlayer })} />
      </Group>
      <Group title="Theme">
        <Segmented label="Theme" hint="Notch, island, Settings and cursor chat" value={prefs.theme} options={THEME_OPTIONS} onChange={(next) => changePrefs({ theme: next as UiPrefs["theme"] })} />
      </Group>
      <Group title="Where text shows">
        <Segmented label="Captions" value={prefs.captions} options={PLACE_OPTIONS} onChange={(next) => changePrefs({ captions: next as UiPrefs["captions"] })} />
        <Segmented label="Chat" hint="Ctrl+Alt+Space" value={prefs.chat} options={PLACE_OPTIONS} onChange={(next) => changePrefs({ chat: next as UiPrefs["chat"] })} />
      </Group>
      <Group title="Extras">
        <Toggle label="Comet trail" hint="The soft tail behind Charlie's cursor" checked={prefs.trail} onChange={(trail) => changePrefs({ trail })} />
        <Toggle label="Show Charlie in recordings" checked={prefs.showInRecordings} onChange={(showInRecordings) => changePrefs({ showInRecordings })} />
        <Toggle label="Keep answers for Rewind" hint="The last 50, on this PC" checked={prefs.rewind} onChange={(rewind) => changePrefs({ rewind })} />
      </Group>
      <Group title="Dock">
        <Row label="In the dock" hint={`${pinned.length} of ${DOCK_MAX}`} wide start className="ink-dock-row">
          <Dock items={pinned.map((name) => ({ name }))} onRemove={(name) => saveDock(pinned.filter((app) => app !== name))} />
        </Row>
        <Field label="Add to the dock" value={query} onChange={setQuery} placeholder="Search installed apps" width={220} />
        <Row>
          {matches.map((name) => (
            <Button key={name} disabled={full} onClick={() => saveDock([...pinned, name])}>
              Add {name}
            </Button>
          ))}
          {matches.length === 0 && query.trim() !== "" && !full && <Note>No apps match that search.</Note>}
          {full && matches.length > 0 && <span className="ink-row-hint">The dock is full</span>}
        </Row>
      </Group>
      {errorInfo && (
        <Group>
          <Note tone="warn" detail={errorInfo.detail}>{errorInfo.text}</Note>
        </Group>
      )}
    </>
  );
}
