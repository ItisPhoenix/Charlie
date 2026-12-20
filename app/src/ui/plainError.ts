export interface PlainError {
  /** Short, plain-language line safe to show in the interface. */
  text: string;
  /** Original detail, kept for hover titles and support reports. */
  detail: string;
}

const JARGON = /\b(?:api|http|https|url|uri|json|rpc|ipc|tauri|rust|panic|exception|traceback|stack|socket|status|endpoint|timeout|stt|tts|vad|onnx|classic|realtime|judge|invoke|plugin|null|undefined|nan|econn\w*|enotfound|eacces|eperm|errno)\b/i;
const TECHNICAL = /(?:^|\s)(?:typeerror|referenceerror|syntaxerror|rangeerror|error)\b|\(\s*\d{3,4}\s*\)|\b(?:[45]\d\d|\d{3,})\b|::|_|https?:\/\/|\bat\s+\S+\s*\(/i;

/** Raw error detail for a hover title or log line, never used as visible copy. */
export function errorDetail(error: unknown): string {
  if (error instanceof Error) return [error.name, error.message].filter(Boolean).join(": ") || "Unknown error";
  if (typeof error === "string") return error;
  if (error === null || error === undefined) return "";
  try {
    return String(error);
  } catch {
    return "";
  }
}

function classify(text: string): string | null {
  const lower = text.toLowerCase();
  if (/timed?\s*out|timeout|took too long/.test(lower)) return "That took too long. Try again.";
  if (/microphone|\bmic\b|input device|audio input/.test(lower)) return "Couldn't use the microphone. Check it and try again.";
  if (/\b(?:invalid|reject\w*|bad|expired|missing|wrong|unauthori[sz]ed|forbidden)\b.{0,20}\bkey\b|\bkey\b.{0,20}\b(?:invalid|reject\w*|expired|wrong|denied)\b|\b401\b|\b403\b/.test(lower)) return "That key was not accepted. Check it and try again.";
  if (/rate limit|too many requests|\bquota\b|\b429\b/.test(lower)) return "The service is busy. Try again in a moment.";
  if (/offline|network|failed to fetch|econn\w*|enotfound|dns|unreachable|connection/.test(lower)) return "Couldn't connect. Check the connection and try again.";
  if (/refused|rejected|invalid request|bad request|\b400\b/.test(lower)) return "The service did not accept that request. Check the settings and try again.";
  if (/permission|denied|not allowed|eacces|eperm/.test(lower)) return "Charlie does not have permission to do that.";
  if (/not found|\b404\b|no such|missing/.test(lower)) return "That item could not be found.";
  if (/server|service unavailable|bad gateway|\b50[0234]\b|endpoint/.test(lower)) return "The service had a problem. Try again.";
  return null;
}

/** Maps a thrown value to a short plain sentence while keeping the original detail. */
export function plainError(error: unknown, fallback = "Something went wrong. Try again."): PlainError {
  const detail = errorDetail(error).trim();
  const first = detail.split(/\r?\n/)[0]?.trim() ?? "";
  const clean = first.replace(/^[A-Za-z]*Error:\s*/i, "").replaceAll(/\s+/g, " ").trim();
  if (!clean) return { text: fallback, detail };
  const hasBraces = /[{}]/.test(clean) || clean.includes("[") || clean.includes("]");
  const technical = hasBraces || TECHNICAL.test(clean) || JARGON.test(clean) || clean.length > 180;
  if (technical) {
    return { text: classify(clean) ?? fallback, detail };
  }
  const terseFailure = !/^[A-Z]/.test(clean) || /\b(?:timed out|timeout|refused|failed to fetch|econn\w*|enotfound)\b/i.test(clean);
  if (terseFailure) {
    const mapped = classify(clean);
    if (mapped) return { text: mapped, detail };
  }
  const sentence = /^[A-Za-z]/.test(clean) ? clean.charAt(0).toUpperCase() + clean.slice(1) : clean;
  const text = sentence.length > 160 ? `${sentence.slice(0, 157).trimEnd()}…` : /[.!?]$/.test(sentence) ? sentence : `${sentence}.`;
  return { text, detail };
}
