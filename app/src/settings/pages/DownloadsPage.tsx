import { Group } from "../ink/Group";
import { ModelRow } from "../ink/ModelRow";
import { Note } from "../ink/Note";
import { sortModels } from "../ink/models";
import { useModels } from "../ink/useModels";

export function DownloadsPage() {
  const { models, error, download, stop, activateModel, remove } = useModels();
  const ordered = sortModels(models);
  const listening = ordered.filter((model) => model.kind === "listen");
  const clicking = ordered.filter((model) => model.kind === "click");
  return (
    <>
      <div className="ink-page-head">
        <h2>Downloads</h2>
        <p>Other models Charlie runs on this PC.</p>
      </div>
      <Group title="Listening">
        {listening.map((model) => (
          <ModelRow key={model.id} model={model} onDownload={(id) => void download(id)} onStop={(id) => void stop(id)} onUse={(id) => void activateModel(id)} onRemove={(id) => void remove(id)} />
        ))}
      </Group>
      <Group title="Clicking">
        {clicking.map((model) => (
          <ModelRow key={model.id} model={model} onDownload={(id) => void download(id)} onStop={(id) => void stop(id)} onUse={(id) => void activateModel(id)} onRemove={(id) => void remove(id)} />
        ))}
      </Group>
      <Group>
        <Note>Speech and voice models are in Voice. Charlie is MIT, and each model keeps its own licence.</Note>
      </Group>
      {error && (
        <Group>
          <Note tone="warn">{error}</Note>
        </Group>
      )}
    </>
  );
}
