import { Note } from "./ink/Note";
import { Segmented } from "./ink/Segmented";
import { AUDIO_OUTPUT_OPTIONS, audioOutputNote, type DetectedOutput } from "./settingsModel";

export function AudioOutputControl({
  value,
  detected,
  onChange,
}: {
  value: string;
  detected: DetectedOutput | null;
  onChange: (next: string) => void;
}) {
  const note = audioOutputNote(value, detected);
  return (
    <>
      <Segmented label="Play through" value={value} options={AUDIO_OUTPUT_OPTIONS} onChange={onChange} />
      {note && <Note>{note}</Note>}
    </>
  );
}
