/** Routing rules for `companion://say` payloads shared by Classic and Realtime modes. */

interface SayRouting {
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

/** A box around shown words with room for their shadow and one frame of movement, on a coarse grid so small moves do not send a new one. */
export function wordBox(rect: { left: number; top: number; right: number; bottom: number }): { x: number; y: number; width: number; height: number }[] {
  if (rect.right <= rect.left || rect.bottom <= rect.top) return [];
  const [x, y] = [rect.left, rect.top].map((edge) => Math.floor((edge - 16) / 16) * 16);
  return [{ x, y, width: Math.ceil((rect.right + 16) / 16) * 16 - x, height: Math.ceil((rect.bottom + 16) / 16) * 16 - y }];
}
