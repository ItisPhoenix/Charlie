import { useState } from "react";
import { Note } from "./Note";
import { Row } from "./Row";
import { CHEVRON_ICON } from "./icons";
import { flatVoices, oneVoiceLine, resolveVoice, voiceLabel, type VoiceGroupView } from "./models";

export interface VoicePickerProps {
  modelName: string;
  groups: readonly VoiceGroupView[];
  value: string;
  onChange: (voiceId: string) => void;
  disabled?: boolean;
}

/** Voice chips grouped as the model's own voice files group them. */
export function VoicePicker({ modelName, groups, value, onChange, disabled = false }: VoicePickerProps) {
  const [open, setOpen] = useState(false);
  const voices = flatVoices(groups);
  if (voices.length === 0) return null;
  if (voices.length === 1) return <Note>{oneVoiceLine(modelName)}</Note>;
  const selected = resolveVoice(groups, value);
  return (
    <Row label="Voice" hint={`${voices.length} voices in ${modelName}`}>
      <button
        type="button"
        className="ink-voice-trigger"
        aria-expanded={open}
        disabled={disabled}
        onClick={() => setOpen((current) => !current)}
      >
        <span>{voiceLabel(groups, selected)}</span>
        {CHEVRON_ICON}
      </button>
      {open && (
        <div className="ink-voice-panel" role="radiogroup" aria-label="Voice">
          {groups.map((group) => (
            <div className="ink-voice-group" key={`${group.language}-${group.name}`}>
              {group.name && <span className="ink-voice-group-name">{group.name}</span>}
              <div className="ink-voice-chips">
                {group.voices.map((voice) => (
                  <button
                    key={voice.id}
                    type="button"
                    role="radio"
                    aria-checked={voice.id.toLowerCase() === selected.toLowerCase()}
                    className="ink-voice-chip"
                    disabled={disabled}
                    onClick={() => {
                      onChange(voice.id);
                      setOpen(false);
                    }}
                  >
                    {voice.name}
                  </button>
                ))}
              </div>
            </div>
          ))}
        </div>
      )}
    </Row>
  );
}
