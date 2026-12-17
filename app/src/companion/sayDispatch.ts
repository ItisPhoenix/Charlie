/** Routing rules for `companion://say` payloads shared by Classic and Realtime modes. */

export interface SayRouting {
  turn: number;
  say: string;
  voiced: boolean;
  hands_free?: boolean;
}

/** Classic lines belong to the active ask; hands-free Realtime lines carry their own turn and are always accepted. */
export function acceptsSay(payload: SayRouting, activeTurn: number): boolean {
  return payload.turn === activeTurn || Boolean(payload.hands_free);
}

/** Voiced lines are already heard in Gemini Live's voice; marks-only or draw-only lines show immediately without waiting for local speech. */
export function showsImmediately(payload: SayRouting): boolean {
  return payload.voiced || !payload.say;
}
