import type { BrainKind, CliProviderId } from "./brainUrl";

export interface BrainSettingsView {
  base_url: string;
  model: string;
  has_key: boolean;
  key_tail?: string | null;
  key_tails?: Record<string, string>;
  has_live_key: boolean;
  live_key_tail?: string | null;
  brain_kind: BrainKind;
  live_model: string;
  provider: "compatible" | CliProviderId;
  cli_model: string;
  provider_id?: string;
  backup_brain?: string | null;
  listen?: "hold" | "wake" | "always";
  live_voice?: string;
  live_echo_tail_ms?: number;
  live_silence_ms: number;
  live_sensitivity: string;
  live_screen: string;
  audio_output?: string;
  delegate_hermes?: boolean;
  pointer_url?: string;
  pointer_model?: string;
}

/** Full brain_save payload so a page changing one field keeps every other saved brain choice. */
export function brainSaveArgs(view: BrainSettingsView, overrides: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    baseUrl: view.base_url,
    model: view.model,
    key: null,
    liveKey: null,
    brainKind: view.brain_kind,
    liveModel: view.live_model,
    provider: view.provider,
    cliModel: view.cli_model,
    providerId: view.provider_id ?? "",
    backupBrain: view.backup_brain ?? null,
    listen: view.listen ?? "hold",
    liveVoice: view.live_voice ?? "",
    liveEchoTailMs: view.live_echo_tail_ms ?? 600,
    liveSilenceMs: view.live_silence_ms,
    liveSensitivity: view.live_sensitivity,
    liveScreen: view.live_screen,
    audioOutput: view.audio_output ?? "auto",
    delegateHermes: Boolean(view.delegate_hermes),
    pointerUrl: view.pointer_url ?? "",
    pointerModel: view.pointer_model ?? "",
    ...overrides,
  };
}
