import { CHECK_ICON, INFO_ICON, WARN_ICON } from "./icons";

export type NoteTone = "info" | "ok" | "warn";

export function Note({ children, tone = "info", detail }: { children: string; tone?: NoteTone; detail?: string }) {
  const icon = tone === "ok" ? CHECK_ICON : tone === "warn" ? WARN_ICON : INFO_ICON;
  return (
    <div className="ink-row ink-note-row">
      <p className={`ink-note${tone === "info" ? "" : ` ${tone}`}`} title={detail}>
        {icon}
        <span>{children}</span>
      </p>
    </div>
  );
}
