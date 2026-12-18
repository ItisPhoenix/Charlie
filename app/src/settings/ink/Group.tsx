import type { ReactNode } from "react";
import { INFO_ICON } from "./icons";
import "./ink.css";

export function Group({ title, note, dim = false, children }: { title?: string; note?: string; dim?: boolean; children: ReactNode }) {
  return (
    <section className="ink-group">
      {title && <h3 className="ink-group-title">{title}</h3>}
      {note && (
        <p className="ink-group-note">
          {INFO_ICON}
          {note}
        </p>
      )}
      <div className={`ink-card${dim ? " dim" : ""}`}>{children}</div>
    </section>
  );
}
