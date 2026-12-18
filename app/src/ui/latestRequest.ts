/** Tracks one async list so only the response to its newest request may update the view. */
export interface RequestSequence {
  current: number;
}

/** Starts a new request for a sequence and returns the token to check when it settles. */
export function startRequest(sequence: RequestSequence): number {
  sequence.current += 1;
  return sequence.current;
}

/** Drops every in-flight response for a sequence, such as when the inputs that started it changed. */
export function invalidateRequest(sequence: RequestSequence): void {
  sequence.current += 1;
}

export function isLatestRequest(sequence: RequestSequence, token: number): boolean {
  return sequence.current === token;
}
