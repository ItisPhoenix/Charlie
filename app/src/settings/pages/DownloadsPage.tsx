import { plainError } from "../../ui/plainError";
import { Group } from "../ink/Group";
import { ModelRow } from "../ink/ModelRow";
import { Note } from "../ink/Note";
import { sortModels } from "../ink/models";
import { useModels } from "../ink/useModels";

export function DownloadsPage() {
  const { models, loaded, error, download, stop, activateModel, remove } = useModels();
  const ordered = sortModels(models);
  const listening = ordered.filter((model) => model.kind === "listen");
  const clicking = ordered.filter((model) => model.kind === "click");
  const errorInfo = error ? plainError(error, "Couldn't load the models. Try again.") : null;
  return (
    <>
      <div className="ink-page-head">
        <h2>Downloads</h2>
        <p>Other models Charlie runs on this PC.</p>
      </div>
      {!loaded && (
        <Group>
          <Note>Loading models…</Note>
        </Group>
      )}
      {loaded && (
        <>
          <Group title="Listening">
            {listening.length === 0 && <Note>No models found.</Note>}
            {listening.map((model) => (
              <ModelRow key={model.id} model={model} onDownload={(id) => void download(id)} onStop={(id) => void stop(id)} onUse={(id) => void activateModel(id)} onRemove={(id) => void remove(id)} />
            ))}
          </Group>
          <Group title="Clicking">
            {clicking.length === 0 && <Note>No models found.</Note>}
            {clicking.map((model) => (
              <ModelRow key={model.id} model={model} onDownload={(id) => void download(id)} onStop={(id) => void stop(id)} onUse={(id) => void activateModel(id)} onRemove={(id) => void remove(id)} />
            ))}
          </Group>
          <Group>
            <Note>Speech and voice models are in Voice. Charlie is MIT, and each model keeps its own licence.</Note>
          </Group>
        </>
      )}
      {errorInfo && (
        <Group>
          <Note tone="warn" detail={errorInfo.detail}>{errorInfo.text}</Note>
        </Group>
      )}
    </>
  );
}
