import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { plainError } from "../../ui/plainError";
import { Button, Buttons } from "../ink/Buttons";
import { Group } from "../ink/Group";
import { Note } from "../ink/Note";
import { TextRow } from "../ink/Row";

type UpdateInfo = { available: boolean; current_version: string; version: string; notes: string; url: string; sha256: string; published_at: string };

export function AboutPage() {
  const [version, setVersion] = useState("");
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [note, setNote] = useState<{ text: string; tone: "info" | "ok" } | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let alive = true;
    void getVersion().then(
      (found) => {
        if (alive && found) setVersion(found);
      },
      () => {
        void invoke<{ current_version: string }>("update_get").then(
          (config) => {
            if (alive) setVersion(config.current_version);
          },
          () => undefined,
        );
      },
    );
    return () => {
      alive = false;
    };
  }, []);

  const check = (): void => {
    setError("");
    setNote(null);
    void invoke<UpdateInfo>("update_check").then(
      (info) => {
        setUpdate(info);
        setNote(info.available ? { text: `Version ${info.version} is available.`, tone: "info" } : { text: "Charlie is up to date.", tone: "ok" });
      },
      (error_: unknown) => setError(String(error_)),
    );
  };

  const install = (): void => {
    setError("");
    setNote({ text: "Downloading and verifying the update…", tone: "info" });
    void invoke<string>("update_install").then(
      (installed) => setNote({ text: `Installing ${installed}…`, tone: "info" }),
      (error_: unknown) => setError(String(error_)),
    );
  };

  const openTour = (): void => {
    void invoke("onboarding_open").catch((error_: unknown) => setError(String(error_)));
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
        <Buttons label="Updates" hint="Each update is checked before it installs">
          <Button onClick={check}>Check now</Button>
        </Buttons>
        <Buttons label="Welcome tour" hint="See the first steps again">
          <Button onClick={openTour}>Open</Button>
        </Buttons>
        {update?.available && (
          <Buttons label={`Version ${update.version}`} hint={update.notes || "A new version is ready"}>
            <Button primary onClick={install}>Install</Button>
          </Buttons>
        )}
        {note && <Note tone={note.tone}>{note.text}</Note>}
        {errorInfo && <Note tone="warn" detail={errorInfo.detail}>{errorInfo.text}</Note>}
      </Group>
    </>
  );
}
