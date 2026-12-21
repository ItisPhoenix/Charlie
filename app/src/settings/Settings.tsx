import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import type { UiPrefs } from "../notch/model";
import { applyGlass, applyTheme } from "../ui/themeMode";
import "../ui/theme.css";
import "./ink/ink.css";
import "./settings.css";
import { SavedContext } from "./ink/saved";
import { CHECK_ICON } from "./ink/icons";
import { AdvancedPage } from "./pages/AdvancedPage";
import { AboutPage } from "./pages/AboutPage";
import { BrainPage } from "./pages/BrainPage";
import { ConnectionsPage } from "./pages/ConnectionsPage";
import { ControlPage } from "./pages/ControlPage";
import { DiagnosticsPage } from "./pages/DiagnosticsPage";
import { DownloadsPage } from "./pages/DownloadsPage";
import { IslandPage } from "./pages/IslandPage";
import { ShortcutsPage } from "./pages/ShortcutsPage";
import { VoicePage } from "./pages/VoicePage";
import { PAGES, type PageId } from "./settingsModel";
import { readCachedUiPrefs, writeCachedUiPrefs } from "./settingsCache";

const BODY: Record<PageId, () => ReactNode> = {
  brain: BrainPage,
  voice: VoicePage,
  control: ControlPage,
  island: IslandPage,
  downloads: DownloadsPage,
  shortcuts: ShortcutsPage,
  connections: ConnectionsPage,
  advanced: AdvancedPage,
  diagnostics: DiagnosticsPage,
  about: AboutPage,
};

const MARK = (
  <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><defs><linearGradient id="charlie-aurora" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stopColor="#c4b5fd" /><stop offset="1" stopColor="#a5f3d0" /></linearGradient></defs>
    <path d="M6.2 3.6c0-.9 1-1.4 1.7-.8l11 9.4c.7.6.3 1.7-.6 1.8l-4.6.4c-.4 0-.7.2-.9.5l-2.6 3.9c-.5.8-1.7.4-1.8-.5z" fill="url(#charlie-aurora)" stroke="var(--brand-highlightInk)" strokeWidth="1.5" strokeLinejoin="round" vectorEffect="non-scaling-stroke" />
  </svg>
);

const LAST_PAGE_KEY = "charlie.settings.page";

function readLastPage(fallback: PageId): PageId {
  try {
    const saved = window.localStorage.getItem(LAST_PAGE_KEY);
    if (saved && PAGES.some((item) => item.id === saved)) return saved as PageId;
  } catch {
    // Ignore storage errors in restricted environments.
  }
  return fallback;
}

export function Settings({ onClose, initialPage }: { onClose?: () => void; initialPage?: PageId }) {
  const [page, setPage] = useState<PageId>(() => initialPage ?? readLastPage("brain"));
  const [saved, setSaved] = useState(false);
  const [version, setVersion] = useState("");
  const timer = useRef(0);

  const selectPage = useCallback((next: PageId) => {
    setPage(next);
    try {
      window.localStorage.setItem(LAST_PAGE_KEY, next);
    } catch {
      // Ignore storage errors in restricted environments.
    }
  }, []);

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

  useEffect(() => {
    let alive = true;
    const cached = readCachedUiPrefs();
    if (cached) {
      applyTheme(cached.theme);
      applyGlass(cached.glassNotch);
    }
    void invoke<UiPrefs>("ui_prefs").then(
      (prefs) => {
        if (!alive) return;
        writeCachedUiPrefs(prefs);
        applyTheme(prefs.theme);
        applyGlass(prefs.glassNotch);
      },
      () => undefined,
    );
    const stop = listen<UiPrefs>("ui://prefs", ({ payload }) => {
      writeCachedUiPrefs(payload);
      applyTheme(payload.theme);
      applyGlass(payload.glassNotch);
    });
    return () => {
      alive = false;
      void stop.then((unlisten) => unlisten());
    };
  }, []);

  useEffect(
    () => () => {
      window.clearTimeout(timer.current);
    },
    [],
  );

  const markSaved = useCallback(() => {
    setSaved(true);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setSaved(false), 1500);
  }, []);

  const Body = BODY[page];
  return (
    <SavedContext.Provider value={markSaved}>
      <div className="settings">
        <header className="settings-bar">
          <span className="settings-mark" aria-hidden="true">{MARK}</span>
          <b className="settings-title">Settings</b>
          {saved && (
            <span className="settings-saved" role="status">
              {CHECK_ICON}
              Saved
            </span>
          )}
          <span className="settings-esc">
            Esc closes <kbd>Esc</kbd>
          </span>
          <button type="button" className="shell-btn cbtn" data-shell="fold" aria-label="Fold Settings back into the notch" title="Fold Settings back into the notch" onClick={onClose}>
            <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M6 15l6-6 6 6" />
            </svg>
          </button>
          <button type="button" className="shell-btn cbtn" data-shell="close" aria-label="Close Settings" title="Close Settings" onClick={onClose}>
            <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
              <path d="M6 6l12 12M18 6L6 18" />
            </svg>
          </button>
        </header>
        <nav className="side" aria-label="Settings sections">
          {PAGES.map((item) => (
            <button key={item.id} type="button" className={page === item.id ? "on" : ""} aria-current={page === item.id ? "page" : undefined} onClick={() => selectPage(item.id)}>
              <svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d={item.icon} />
              </svg>
              {item.name}
            </button>
          ))}
          <span className="side-version">Charlie {version}</span>
        </nav>
        <main className="main" key={page}>
          <Body />
        </main>
      </div>
    </SavedContext.Provider>
  );
}
