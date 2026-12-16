import type { Place } from "../notch/model";

/** One exchange in a cursor chat; `reply` fills in as Charlie speaks. */
export type Exchange = { ask: string; reply: string };

export const CHAT_WIDTH = 300;
/** Room the card keeps from the screen edges and below the notch. */
const EDGE = 12;
const UNDER_NOTCH = 46;

/** Where the chat card opens: beside the comet, kept on screen, or centred at the top of the screen it opens on. It holds still there while the chat is open. */
export function chatPosition(place: Place, comet: { x: number; y: number }, viewport: { width: number; height: number }, height: number): { left: number; top: number } {
  if (place === "notch") return { left: Math.round((viewport.width - CHAT_WIDTH) / 2), top: UNDER_NOTCH };
  const left = Math.min(Math.max(EDGE, comet.x + 18), viewport.width - CHAT_WIDTH - EDGE);
  const top = Math.min(Math.max(EDGE, comet.y + 22), viewport.height - height - EDGE);
  return { left, top };
}

/** The exchanges a follow-up sends back: those with something said; one cut short by the follow-up goes back as far as it was spoken. */
export function chatHistory(chat: readonly Exchange[]): Exchange[] {
  return chat.filter((exchange) => exchange.reply.trim() !== "");
}
