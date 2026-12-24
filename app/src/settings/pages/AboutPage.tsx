import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import { plainError } from "../../ui/plainError";
import { Button, Buttons } from "../ink/Buttons";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { TextRow } from "../ink/Row";
import { Segmented } from "../ink/Segmented";
import { useSaved } from "../ink/saved";
import { Toggle } from "../ink/Toggle";

type UpdateInfo = { available: boolean; current_version: string; version: string; notes: string; url: string; sha256: string; published_at: string };
type UpdateChannel = "stable" | "beta";
type UpdateConfigView = {
  manifest_url: string;
  public_key: string;
  current_version: string;
  automatic?: boolean;
  channel?: UpdateChannel;
  ready?: UpdateInfo | null;
};

export const UPDATE_CHANNEL_OPTIONS = [
  { value: "stable", label: "Stable" },
  { value: "beta", label: "Beta" },
] as const;

/** The first non-empty line of the update notes, clipped to fit a row hint. */
export function shortUpdateNotes(notes: string): string {
  const line = notes.split(/\r?\n/).map((part) => part.trim()).find(Boolean) ?? "";
  return line.length > 160 ? `${line.slice(0, 159).trimEnd()}…` : line;
}

export function AboutPage() {
  const markSaved = useSaved();
  const [version, setVersion] = useState("");
  const [hasUpdateSettings, setHasUpdateSettings] = useState(false);
  const [automatic, setAutomatic] = useState(true);
  const [channel, setChannel] = useState<UpdateChannel>("stable");
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [installing, setInstalling] = useState(false);
  const [note, setNote] = useState<{ text: string; tone: "info" | "ok" } | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let alive = true;
    void getVersion().then(
      (found) => {
        if (alive && found) setVersion(found);
      },
      () => undefined,
    );
    void invoke<UpdateConfigView>("update_get").then(
      (config) => {
        if (!alive) return;
        setVersion((current) => current || config.current_version);
        setHasUpdateSettings(config.automatic !== undefined || config.channel !== undefined);
        setAutomatic(config.automatic !== false);
        setChannel(config.channel === "beta" ? "beta" : "stable");
        if (config.ready?.available) setUpdate(config.ready);
      },
      () => undefined,
    );
    const stop = listen<UpdateInfo>("update://available", ({ payload }) => {
      if (alive) setUpdate(payload.available ? payload : null);
    });
    return () => {
      alive = false;
      void stop.then((unlisten) => unlisten());
    };
  }, []);

  const saveUpdateSettings = (next: { automatic?: boolean; channel?: UpdateChannel }): void => {
    const automaticNext = next.automatic ?? automatic;
    const channelNext = next.channel ?? channel;
    setAutomatic(automaticNext);
    setChannel(channelNext);
    setError("");
    void invoke<UpdateConfigView>("update_save", { automatic: automaticNext, channel: channelNext }).then(
      (config) => {
        setAutomatic(config.automatic !== false);
        setChannel(config.channel === "beta" ? "beta" : "stable");
        setUpdate(config.ready?.available ? config.ready : null);
        markSaved();
      },
      (error_: unknown) => {
        setAutomatic(automatic);
        setChannel(channel);
        setError(String(error_));
      },
    );
  };

  const check = (): void => {
    setError("");
    setNote(null);
    void invoke<UpdateInfo>("update_check").then(
      (info) => {
        setUpdate(info.available ? info : null);
        setNote(info.available ? { text: `Version ${info.version} is ready to install.`, tone: "info" } : { text: "Charlie is up to date.", tone: "ok" });
      },
      (error_: unknown) => setError(String(error_)),
    );
  };

  const install = (): void => {
    setError("");
    setNote({ text: "Downloading and verifying the update…", tone: "info" });
    setInstalling(true);
    void invoke<string>("update_install").then(
      (installed) => setNote({ text: `Installing ${installed}…`, tone: "info" }),
      (error_: unknown) => {
        setInstalling(false);
        setError(String(error_));
      },
    );
  };

  const openTour = (): void => {
    void emit("notch://welcome").catch((error_: unknown) => setError(String(error_)));
  };

  const errorInfo = error ? plainError(error, "That didn't work. Try again.") : null;
  return (
    <>
      <div className="ink-page-head">
        <h2>About</h2>
        <p>Version, updates and the welcome tour.</p>
      </div>
      <Group>
        <TextRow label="Charlie" hint="Free and open source (MIT)" value={`Version ${version || "—"}`} />
        {hasUpdateSettings && (
          <>
            <Toggle label="Automatic updates" hint="Check after Charlie starts and once a day" checked={automatic} onChange={(next) => saveUpdateSettings({ automatic: next })} />
            <Segmented
              label="Channel"
              hint="Stable gets finished releases; Beta adds test builds"
              value={channel}
              options={UPDATE_CHANNEL_OPTIONS}
              onChange={(next) => saveUpdateSettings({ channel: next === "beta" ? "beta" : "stable" })}
            />
          </>
        )}
        <Buttons label="Updates" hint="Each update is checked before it installs">
          <Button onClick={check}>Check now</Button>
        </Buttons>
        {update?.available && (
          <Buttons label="Update ready" hint={`Version ${update.version}${update.notes ? ` · ${shortUpdateNotes(update.notes)}` : ""}`}>
            <Button primary disabled={installing} onClick={install}>{"Install & restart"}</Button>
          </Buttons>
        )}
        <Buttons label="Welcome tour" hint="See the first steps again">
          <Button onClick={openTour}>Open</Button>
        </Buttons>
        {note && <Note tone={note.tone}>{note.text}</Note>}
        {errorInfo && <Note tone="warn" detail={errorInfo.detail}>{errorInfo.text}</Note>}
      </Group>
    </>
  );
}
