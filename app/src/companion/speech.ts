type Synth = Pick<SpeechSynthesis, "speak" | "cancel">;

/** Queues one sentence on the Windows voices; `onStart` fires as it begins (or as it fails, so the caption and marks still show). Resolves when it ends or is cancelled. */
export function speak(text: string, onStart: () => void, synth: Synth = speechSynthesis): Promise<void> {
  return new Promise((resolve) => {
    const utterance = new SpeechSynthesisUtterance(text);
    let started = false;
    const start = (): void => {
      if (!started) onStart();
      started = true;
    };
    utterance.onstart = start;
    utterance.onend = () => resolve();
    utterance.onerror = () => {
      start();
      resolve();
    };
    synth.speak(utterance);
  });
}

export function hush(synth: Synth = speechSynthesis): void {
  synth.cancel();
}
