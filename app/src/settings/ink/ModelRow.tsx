import { useState } from "react";
import { Button } from "./Buttons";
import { CHECK_ICON, CHEVRON_ICON, CLOSE_ICON, DOWNLOAD_ICON, PLAY_ICON, TRASH_ICON } from "./icons";
import { modelRowView, removeQuestion, type ModelView } from "./models";

export interface ModelRowProps {
  model: ModelView;
  onDownload: (id: string) => void;
  onStop: (id: string) => void;
  onUse: (id: string) => void;
  onRemove: (id: string) => void;
  onPlaySample?: (id: string) => void;
}

/** One model: name, summary, the current action, details and a remove confirmation. */
export function ModelRow({ model, onDownload, onStop, onUse, onRemove, onPlaySample }: ModelRowProps) {
  const [open, setOpen] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const row = modelRowView(model);
  return (
    <div className="ink-model" data-model={model.id}>
      <div className="ink-model-head">
        <div className="ink-model-main">
          <span className="ink-model-name">
            {row.name}
            {row.inUse && (
              <span className="ink-badge-inuse">
                {CHECK_ICON}
                In use
              </span>
            )}
            {row.ready && <span className="ink-badge-ready">Ready</span>}
          </span>
          <span className="ink-model-short">{row.short}</span>
        </div>
        <div className="ink-model-acts">
          {row.rowState === "download" && (
            <button type="button" className="ink-model-download" aria-label={`Download ${row.name}, ${row.sizeLabel}`} onClick={() => onDownload(model.id)}>
              {DOWNLOAD_ICON}
              Download
              <span>{row.sizeLabel}</span>
            </button>
          )}
          {row.rowState === "downloading" && (
            <>
              <span
                className="ink-model-progress"
                role="progressbar"
                aria-label={`Downloading ${row.name}`}
                aria-valuenow={row.percent}
                aria-valuemin={0}
                aria-valuemax={100}
              >
                <span className="ink-model-progress-track">
                  <i style={{ width: `${row.percent}%` }} />
                </span>
                {row.percent}%
              </span>
              <button type="button" className="ink-model-stop" aria-label="Stop the download" onClick={() => onStop(model.id)}>
                {CLOSE_ICON}
              </button>
            </>
          )}
          {row.rowState === "use" && (
            <button type="button" className="ink-model-use" onClick={() => onUse(model.id)}>
              Use
            </button>
          )}
          {row.canRemove && (
            <button type="button" className="ink-model-bin" aria-label={`Remove ${row.name}`} title="Remove" onClick={() => setConfirming(true)}>
              {TRASH_ICON}
            </button>
          )}
          <button type="button" className="ink-model-toggle" aria-expanded={open} onClick={() => setOpen((current) => !current)}>
            {open ? "Hide" : "Details"}
            {CHEVRON_ICON}
          </button>
        </div>
      </div>
      {confirming && (
        <div
          className="ink-model-confirm"
          role="alertdialog"
          aria-label={`Remove ${row.name}`}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.stopPropagation();
              setConfirming(false);
            }
          }}
        >
          <p>{removeQuestion(row.name)}</p>
          <Button autoFocus onClick={() => setConfirming(false)}>Cancel</Button>
          <Button
            primary
            onClick={() => {
              setConfirming(false);
              onRemove(model.id);
            }}
          >
            Remove
          </Button>
        </div>
      )}
      {open && (
        <div className="ink-model-details">
          <dl className="ink-model-facts">
            {row.facts.map((fact) => (
              <div key={fact.key}>
                <dt>{fact.key}</dt>
                <dd>{fact.value}</dd>
              </div>
            ))}
          </dl>
          {row.note && <p className="ink-model-note">{row.note}</p>}
          {row.kind === "tts" && row.installed && (
            <button type="button" className="ink-model-sample" onClick={() => onPlaySample?.(model.id)}>
              {PLAY_ICON}
              Play a sample
            </button>
          )}
        </div>
      )}
    </div>
  );
}
