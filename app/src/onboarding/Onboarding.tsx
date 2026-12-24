import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { ListenStyle, NotchState, UiPrefs } from "../notch/model";
import { DEFAULT_PREFS } from "../notch/model";
import { applyGlass, applyTheme } from "../ui/themeMode";
import { plainError } from "../ui/plainError";
import "../ui/theme.css";
import { brainSaveArgs, type BrainSettingsView } from "../settings/brainApi";
import { BrainForm } from "../settings/ink/BrainForm";
import { CHECK_ICON } from "../settings/ink/icons";
import { Group } from "../settings/ink/Group";
import { Keys } from "../settings/ink/Keys";
import { ModelRow } from "../settings/ink/ModelRow";
import { Note } from "../settings/ink/Note";
import { Segmented } from "../settings/ink/Segmented";
import { Toggle } from "../settings/ink/Toggle";
import { useModels } from "../settings/ink/useModels";
import { LISTEN_OPTIONS, THEME_OPTIONS, tryCopy, WELCOME_STEPS } from "../settings/settingsModel";
import "./onboarding.css";

type ScreenCheck = { width: number; height: number; ms: number; image: string };

const MARK = (
  <svg viewBox="0 0 24 24" className="ob-pointer" aria-hidden="true"><defs><linearGradient id="charlie-aurora" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stopColor="#c4b5fd" /><stop offset="1" stopColor="#a5f3d0" /></linearGradient></defs>
    <path d="M6.2 3.6c0-.9 1-1.4 1.7-.8l11 9.4c.7.6.3 1.7-.6 1.8l-4.6.4c-.4 0-.7.2-.9.5l-2.6 3.9c-.5.8-1.7.4-1.8-.5z" fill="url(#charlie-aurora)" stroke="var(--brand-highlightInk)" strokeWidth="1.5" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
  </svg>
);

const NAME_HINT = "Your name";

/** How long listening may take to start before the last step offers the hold keys instead. */
const START_WAIT_MS = 10_000;
const IDLE: NotchState = { kind: "idle" };

/** How much each bar of the microphone meter moves with the voice. */
const BARS = [0.55, 0.85, 1, 0.75, 0.5];

const MIC_ICON = (
  <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true">
    <path d="M12 3a3 3 0 0 0-3 3v6a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5 11a7 7 0 0 0 14 0M12 18v3" />
  </svg>
);

const SCREEN_ICON = (
  <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M3 5h18v12H3zM8 21h8M12 17v4" />
  </svg>
);

/** The pointer rests beside the last letter, as it does beside the real cursor. */
function NameStep({ name, onName, onEnter }: { name: string; onName: (next: string) => void; onEnter: () => void }) {
  const called = name.trim();
  return (
    <div className="ob-hello">
      <label className="ob-name">
        <span className="ob-name-ghost" aria-hidden="true">{name || NAME_HINT}</span>
        <span className="ob-name-mark" aria-hidden="true">{MARK}</span>
        <input
          autoFocus
          aria-label="Your name"
          value={name}
          placeholder={NAME_HINT}
          maxLength={40}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => onName(event.target.value)}
          onKeyDown={(event) => event.key === "Enter" && onEnter()}
        />
      </label>
      <p className="ob-greeting" aria-live="polite">
        {called && <>Nice to meet you, <span className="hl">{called}</span></>}
      </p>
    </div>
  );
}

function MicScreenStep({ listen, onListen }: { listen: ListenStyle; onListen: (next: ListenStyle) => void }) {
  const [level, setLevel] = useState(0.2);
  const [micName, setMicName] = useState("Your microphone");
  const [screen, setScreen] = useState<ScreenCheck | null>(null);
  const [screenError, setScreenError] = useState("");

  useEffect(() => {
    let alive = true;
    void invoke<string>("onboarding_mic_name").then(
      (name) => {
        if (alive && name) setMicName(name);
      },
      () => undefined,
    );
    void invoke<ScreenCheck>("onboarding_screen_check").then(
      (shot) => {
        if (alive) setScreen(shot);
      },
      (error_: unknown) => {
        if (alive) setScreenError(String(error_));
      },
    );
    let timer = 0;
    const poll = async (): Promise<void> => {
      try {
        const next = await invoke<number>("onboarding_mic_level");
        if (alive && Number.isFinite(next)) setLevel(next);
      } catch {
        // Keep showing the last level.
      }
      if (alive) timer = window.setTimeout(() => void poll(), 300);
    };
    void poll();
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, []);

  const percent = Math.min(100, Math.round(level * 160));
  const micStatus = percent > 55 ? "Loud and clear" : percent > 8 ? "Hearing you" : "Try speaking";
  const screenErrorInfo = screenError ? plainError(screenError, "The screen check did not finish. Try again.") : null;
  return (
    <>
      <div className="ob-check-card">
        <div className="ob-check-row">
          <span className="ob-check-icon" aria-hidden="true">{MIC_ICON}</span>
          <span className="ob-check-copy">
            <b>Microphone</b>
            <span title={micName}>{micName}</span>
          </span>
          <span className="ob-meter" aria-hidden="true">
            {BARS.map((reach) => (
              <i key={reach} style={{ height: `${4 + Math.min(1, percent / 100) * reach * 18}px` }} />
            ))}
          </span>
          <span className="ob-check-status" role="status">{micStatus}</span>
        </div>
        <div className="ob-check-divider" />
        <div className="ob-check-row">
          {screen?.image ? <img className="ob-check-shot" src={screen.image} alt="" /> : <span className="ob-check-icon" aria-hidden="true">{SCREEN_ICON}</span>}
          <span className="ob-check-copy">
            <b>Screen</b>
            <span title={screen ? `Ready in ${screen.ms} ms` : screenErrorInfo?.detail || undefined}>
              {screen ? `${screen.width} × ${screen.height}` : screenErrorInfo ? screenErrorInfo.text : "Checking…"}
            </span>
          </span>
          {screen && (
            <span className="ob-check-works" role="status">
              {CHECK_ICON}
              Works
            </span>
          )}
        </div>
      </div>
      <Group title="How should Charlie listen?">
        <Segmented label="Listening style" value={listen} options={LISTEN_OPTIONS} onChange={(next) => onListen(next as ListenStyle)} wide />
        <Keys label="Talk any time" keys={["Ctrl", "Alt"]} hold />
      </Group>
    </>
  );
}

function TryStep({ listen, state }: { listen: ListenStyle; state: NotchState }) {
  const [waited, setWaited] = useState(false);

  // Trying it means Charlie must hear you, even when listening was stopped earlier.
  useEffect(() => {
    if (listen === "hold") return;
    void invoke("listening_start").catch(() => setWaited(true));
    const timer = window.setTimeout(() => setWaited(true), START_WAIT_MS);
    return () => window.clearTimeout(timer);
  }, [listen]);

  const copy = tryCopy(listen, state, waited);
  return (
    <div className="ob-try-card">
      <div className="ob-try-pill" role="status">
        <span className={copy.active ? "cb ob-try-bars" : "cb ob-try-bars is-still"} aria-hidden="true">
          <i /><i /><i /><i />
        </span>
        <span>{copy.pill}</span>
      </div>
      <p className="ob-try-line">{copy.line}</p>
    </div>
  );
}

/** The small icon detector downloads here so the installer stays small; it is SHA-256 pinned like every model. */
const ICON_MODEL_ID = "icons";

function ExtrasStep({ prefs, onPrefs }: { prefs: UiPrefs; onPrefs: (next: UiPrefs) => void }) {
  const { models, loaded, error, download, stop, activateModel, remove } = useModels();
  const icons = models.find((model) => model.id === ICON_MODEL_ID);
  const errorInfo = error ? plainError(error, "Couldn't load the models. Try again.") : null;
  return (
    <Group>
      {!loaded && <Note>Loading models…</Note>}
      {loaded && icons && <ModelRow model={icons} onDownload={(id) => void download(id)} onStop={(id) => void stop(id)} onUse={(id) => void activateModel(id)} onRemove={(id) => void remove(id)} />}
      {errorInfo && <Note tone="warn" detail={errorInfo.detail}>{errorInfo.text}</Note>}
      <Toggle label="Keep answers for Rewind" hint="Ctrl+Alt+Z steps back through the last 50" checked={prefs.rewind} onChange={(rewind) => onPrefs({ ...prefs, rewind })} />
      <Segmented label="Theme" value={prefs.theme} options={THEME_OPTIONS} onChange={(next) => onPrefs({ ...prefs, theme: next as UiPrefs["theme"] })} />
      <Keys label="Dictate anywhere" keys={["Ctrl", "Win"]} hold />
    </Group>
  );
}

const LAST_STEP = WELCOME_STEPS.length - 1;

export function Onboarding({ initialStep = 0, state = IDLE, onClose }: { initialStep?: number; state?: NotchState; onClose?: () => void }) {
  const [step, setStep] = useState(() => Math.min(LAST_STEP, Math.max(0, Math.round(initialStep))));
  const [listen, setListen] = useState<ListenStyle>("wake");
  const [brain, setBrain] = useState<BrainSettingsView | null>(null);
  const [prefs, setPrefs] = useState<UiPrefs>(DEFAULT_PREFS);
  const [name, setName] = useState("");
  const [savedName, setSavedName] = useState("");
  const [error, setError] = useState("");
  const closeButton = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    let alive = true;
    void invoke<UiPrefs>("ui_prefs").then(
      (saved) => {
        if (!alive) return;
        const next = { ...DEFAULT_PREFS, ...saved };
        setPrefs(next);
        applyTheme(next.theme);
        applyGlass(next.glassNotch);
      },
      () => undefined,
    );
    void invoke<BrainSettingsView>("brain_settings").then(
      (saved) => {
        if (!alive) return;
        setBrain(saved);
        setListen(saved.listen ?? "hold");
      },
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    void invoke<string>("user_name").then(
      (saved) => {
        setName(saved);
        setSavedName(saved);
      },
      () => undefined,
    );
  }, []);

  const updatePrefs = (next: UiPrefs): void => {
    setPrefs(next);
    applyTheme(next.theme);
    applyGlass(next.glassNotch);
    void invoke("ui_prefs_save", { prefs: next }).catch(() => undefined);
  };

  const updateListen = (next: ListenStyle): void => {
    setListen(next);
    if (!brain) return;
    setError("");
    void invoke("brain_save", brainSaveArgs(brain, { listen: next })).then(
      () => {
        setBrain({ ...brain, listen: next });
        setError("");
      },
      (error_: unknown) => setError(String(error_)),
    );
  };

  /** Untouched names are left alone, so one that could not be read is never erased. */
  const saveName = async (): Promise<void> => {
    if (name === savedName) return;
    await invoke("user_name_save", { name });
    setSavedName(name);
  };

  const next = async (): Promise<void> => {
    setError("");
    try {
      if (step === 0) await saveName();
      setStep(step + 1);
    } catch (error) {
      setError(String(error));
    }
  };

  const finish = async (): Promise<void> => {
    setError("");
    try {
      await saveName();
      await invoke("onboarding_finish");
      onClose?.();
    } catch (error) {
      setError(String(error));
    }
  };

  useEffect(() => {
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === "Escape" && !event.defaultPrevented) closeButton.current?.click();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const current = WELCOME_STEPS[step] ?? WELCOME_STEPS[0];
  const errorInfo = error ? plainError(error, "Something went wrong. Try again.") : null;
  return (
    <main className="ob">
      <header className="ob-head">
        <span className="ob-mark" aria-hidden="true">{MARK}</span>
        <span className="ob-title">Welcome to Charlie</span>
        <span className="ob-head-acts">
          <button ref={closeButton} type="button" className="ob-close" aria-label="Close the welcome" title="Close" onClick={() => void finish()}>
            <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
              <path d="M6 6l12 12M18 6L6 18" />
            </svg>
          </button>
        </span>
      </header>
      <div className="ob-body">
        <ol className="ob-steps" aria-label="Steps">
          {WELCOME_STEPS.map((item, index) => (
            <li key={item.label} className={index <= step ? "done" : ""} aria-label={item.label} aria-current={index === step ? "step" : undefined} />
          ))}
        </ol>
        <div className="ob-step" key={step}>
          <div className="ob-title-block">
            {step === 0 ? <span className="ob-eyebrow">{"Hi, I'm Charlie."}</span> : <span className="ob-eyebrow hl hl-low">{current.label}</span>}
            <h2>{step === LAST_STEP && name.trim() ? `Go ahead, ${name.trim()}` : current.title}</h2>
          </div>
          {step === 0 && <NameStep name={name} onName={setName} onEnter={() => void next()} />}
          {step === 1 && <BrainForm variant="welcome" />}
          {step === 2 && <MicScreenStep listen={listen} onListen={updateListen} />}
          {step === 3 && <ExtrasStep prefs={prefs} onPrefs={updatePrefs} />}
          {step === 4 && <TryStep listen={listen} state={state} />}
        </div>
        {errorInfo && <p className="ob-error" role="alert" title={errorInfo.detail}>{errorInfo.text}</p>}
      </div>
      <footer className="ob-foot">
        <span className="ob-count">{step + 1} of {WELCOME_STEPS.length}</span>
        <span className="ob-gap" />
        {(step === 1 || (step === 0 && !name.trim())) && (
          <button type="button" className="ob-skip cbtn" onClick={() => void next()}>
            Skip for now
          </button>
        )}
        {step > 0 && (
          <button type="button" className="ob-back cbtn" onClick={() => setStep(Math.max(0, step - 1))}>
            Back
          </button>
        )}
        <button type="button" className="ob-next cbtn" disabled={step === 0 && !name.trim()} onClick={() => void (step < LAST_STEP ? next() : finish())}>
          {step < LAST_STEP ? "Next" : "Finish"}
        </button>
      </footer>
    </main>
  );
}
