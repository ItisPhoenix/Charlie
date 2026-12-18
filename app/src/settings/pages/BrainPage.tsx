import { BrainForm } from "../ink/BrainForm";

export function BrainPage() {
  return (
    <>
      <div className="ink-page-head">
        <h2>Brain</h2>
        <p>Which AI thinks and answers for Charlie.</p>
      </div>
      <BrainForm />
    </>
  );
}
