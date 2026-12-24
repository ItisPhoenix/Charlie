import type { ModelView } from "../settings/ink/models";
import type { VoiceGroupView } from "../settings/ink/voiceTypes";

type PreviewValue = object | string | number | boolean | null;
type Handler = (args: Record<string, unknown>) => PreviewValue;

const MB = 1024 * 1024;

function provider(id: string, name: string, baseUrl: string, group: "cloud" | "local") {
  return { id, name, baseUrl, group, envKey: group === "cloud" ? `${id.toUpperCase()}_API_KEY` : "", note: "", keyless: group === "local" };
}

export function installMock(params: URLSearchParams): void {
  const supertonic: VoiceGroupView[] = [
    {
      name: "Women",
      language: "multi",
      language_name: "31 languages",
      voices: Array.from({ length: 5 }, (_, index) => ({ id: `F${index + 1}`, name: `Female ${index + 1}`, language: "multi", language_name: "31 languages" })),
    },
    {
      name: "Men",
      language: "multi",
      language_name: "31 languages",
      voices: Array.from({ length: 5 }, (_, index) => ({ id: `M${index + 1}`, name: `Male ${index + 1}`, language: "multi", language_name: "31 languages" })),
    },
  ];
  const kokoro: VoiceGroupView[] = [
    {
      name: "American English, women",
      language: "en-US",
      language_name: "English (US)",
      voices: ["af_heart", "af_bella", "af_nicole", "af_sarah"].map((id) => ({ id, name: id.slice(3).replace(/^./, (c) => c.toUpperCase()), language: "en-US", language_name: "English (US)" })),
    },
    {
      name: "American English, men",
      language: "en-US",
      language_name: "English (US)",
      voices: [{ id: "am_adam", name: "Adam", language: "en-US", language_name: "English (US)" }],
    },
  ];
  const piper: VoiceGroupView[] = [{ name: "", language: "en", language_name: "English", voices: [{ id: "amy", name: "Amy", language: "en", language_name: "English" }] }];

  const model = (
    id: string,
    kind: string,
    title: string,
    description: string,
    sizeMb: number,
    license: string,
    state: string,
    options: { needed?: boolean; languages?: string; speed?: string; quality?: string; voices?: VoiceGroupView[] } = {},
  ): ModelView => ({
    id,
    kind,
    title,
    description,
    size: Math.round(sizeMb * MB),
    languages: options.languages ?? "",
    speed: options.speed ?? "",
    quality: options.quality ?? "",
    license,
    license_note: "",
    source: "builtin",
    source_label: "Built-in",
    note: "",
    needed: Boolean(options.needed),
    state,
    pct: null,
    voices: options.voices ?? [],
  });

  let models: ModelView[] = [
    model("stt", "stt", "Fluid Speech Pro — 25 European languages", "Transcribes voice questions and dictation on this PC.", 765, "CC-BY-4.0", "in_use", { languages: "25 European languages", speed: "Fast", quality: "High" }),
    model("stt-parakeet-v2", "stt", "Parakeet TDT v2 — English", "Transcribes English.", 631, "CC-BY-4.0", "not_downloaded", { languages: "English", speed: "Fast", quality: "High" }),
    model("stt-whisper-large-v3-turbo", "stt", "Whisper Large v3 Turbo — 99 languages", "Transcribes many languages.", 1.6 * 1024, "MIT", "not_downloaded", { languages: "99 languages", speed: "Fast", quality: "High" }),
    model("tts", "tts", "Supertonic 3 — 31 languages", "Speaks text answers on this PC.", 383, "OpenRAIL-M", "in_use", { languages: "31 languages", speed: "Fast", quality: "High", voices: supertonic }),
    model("tts-kokoro", "tts", "Kokoro 82M — English", "Natural English voices.", 94, "Apache-2.0", "downloaded", { languages: "English", speed: "Fast", quality: "High", voices: kokoro }),
    model("tts-2", "tts", "Supertonic 2 — compact", "Smaller voice model.", 255, "OpenRAIL-M", "not_downloaded", { languages: "English", speed: "Fast", quality: "Good", voices: supertonic }),
    model("tts-piper-amy", "tts", "Piper English — Amy", "Offline Piper voice.", 60, "See model card", "not_downloaded", { languages: "English", speed: "Fast", quality: "Medium", voices: piper }),
    model("silero-vad", "listen", "Silero VAD", "Ends your spoken turns when you pause on this PC.", 2, "MIT", "in_use", { needed: true, languages: "Speech detection", speed: "Fast", quality: "High" }),
    model("wake", "listen", "Wake word", 'Listens for your voice saying "Hey Charlie" on this PC.', 3, "Apache-2.0 code, check the model card", "in_use", { needed: true, languages: "English" }),
    model("laya", "click", "Laya decision model", "Checks the target before a click.", 811, "Apache-2.0", "in_use", { needed: true, languages: "Screen labels", speed: "Fast", quality: "High" }),
    model("icons", "click", "Icon detector", "Optional. Finds icons other tools miss.", 12, "AGPL-3.0", "not_downloaded", { languages: "Screen icons", speed: "Fast", quality: "High" }),
  ];

  let prefs = {
    captions: "cursor",
    chat: "notch",
    trail: true,
    rewind: true,
    theme: params.get("theme") ?? "dark",
    closedStyle: "clock",
    expandPlayer: true,
    ambientArt: true,
    debugBoxes: false,
    glassNotch: params.get("glass") === "true",
    livePillPos: null as [number, number] | null,
    listeningStopped: false,
    showInRecordings: false,
  };
  let autostart = true;
  let voice = {
    stt_model: "stt",
    stt_clean: true,
    tts_model: "tts",
    tts_voice: "F1",
    voices: ["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"],
    voice_groups: supertonic,
    stt_choices: [{ id: "stt", title: "Fluid Speech Pro", installed: true }],
    tts_choices: [{ id: "tts", title: "Supertonic 3", installed: true }],
    stt_installed: true,
    tts_installed: true,
  };
  let brain = {
    base_url: "http://127.0.0.1:1234/v1",
    model: "LFM3 Omni 2B",
    has_key: false,
    key_tail: null as string | null,
    has_live_key: false,
    live_key_tail: null as string | null,
    brain_kind: params.get("brain") === "cloud" ? "cloud" : params.get("brain") === "gemini_live" ? "gemini_live" : "local",
    live_model: "Gemini 2.5 Flash Live",
    provider: "compatible",
    cli_model: "",
    provider_id: "lmstudio",
    backup_brain: null as string | null,
    listen: params.get("listen") ?? "wake",
    live_voice: "",
    live_echo_tail_ms: 600,
    live_silence_ms: 700,
    live_sensitivity: "low",
    live_screen: "frames",
    audio_output: "auto",
    delegate_hermes: false,
    pointer_url: "",
    pointer_model: "",
  };
  let behavior = {
    mode: "drive",
    judge_enabled: true,
    ask_first: true,
    quiet_full_screen: true,
  };
  const dictation = {
    language: "en",
    dictionary: [] as [string, string][],
    learned: Array.from({ length: 12 }, (_, index) => [`word${index}`, `Word${index}`] as [string, string]),
    stt_installed: true,
    tts_installed: true,
  };
  let dock = ["Chrome", "Discord", "File Explorer", "Terminal"];
  const providers = [
    provider("openrouter", "OpenRouter", "https://openrouter.ai/api/v1", "cloud"),
    provider("openai", "OpenAI", "https://api.openai.com/v1", "cloud"),
    provider("gemini", "Google Gemini", "https://generativelanguage.googleapis.com/v1beta/openai", "cloud"),
    provider("groq", "Groq", "https://api.groq.com/openai/v1", "cloud"),
    provider("deepseek", "DeepSeek", "https://api.deepseek.com/v1", "cloud"),
    provider("xai", "xAI", "https://api.x.ai/v1", "cloud"),
    provider("mistral", "Mistral AI", "https://api.mistral.ai/v1", "cloud"),
    provider("together", "Together AI", "https://api.together.xyz/v1", "cloud"),
    provider("fireworks", "Fireworks AI", "https://api.fireworks.ai/inference/v1", "cloud"),
    provider("cerebras", "Cerebras", "https://api.cerebras.ai/v1", "cloud"),
    provider("deepinfra", "DeepInfra", "https://api.deepinfra.com/v1/openai", "cloud"),
    provider("huggingface", "Hugging Face", "https://router.huggingface.co/v1", "cloud"),
    provider("nvidia", "NVIDIA NIM", "https://integrate.api.nvidia.com/v1", "cloud"),
    provider("zai", "Z.AI (GLM)", "https://api.z.ai/api/paas/v4", "cloud"),
    provider("moonshot", "Moonshot (Kimi)", "https://api.moonshot.ai/v1", "cloud"),
    provider("minimax", "MiniMax", "https://api.minimax.io/v1", "cloud"),
    provider("opencode-zen", "OpenCode Zen", "https://opencode.ai/zen/v1", "cloud"),
    provider("opencode-go", "OpenCode Go", "https://opencode.ai/inference/go/openai/v1", "cloud"),
    provider("vercel-gateway", "Vercel AI Gateway", "https://ai-gateway.vercel.sh/v1", "cloud"),
    provider("dashscope", "Alibaba DashScope (Qwen)", "https://dashscope.aliyuncs.com/compatible-mode/v1", "cloud"),
    provider("lmstudio", "LM Studio", "http://127.0.0.1:1234/v1", "local"),
    provider("ollama", "Ollama", "http://127.0.0.1:11434/v1", "local"),
    provider("llamacpp", "llama.cpp server", "http://127.0.0.1:8080/v1", "local"),
    provider("vllm", "vLLM", "http://127.0.0.1:8000/v1", "local"),
    provider("jan", "Jan", "http://127.0.0.1:1337/v1", "local"),
    provider("gpt4all", "GPT4All", "http://127.0.0.1:4891/v1", "local"),
  ];

  const mockHindsightSettings = {
    memory_mode: "hybrid",
    auto_retain: true,
    auto_recall: true,
    recall_sync: false,
    retain_tags: ["charlie"],
    retain_context: "conversation between Charlie and the user",
    recall_tags: [],
    recall_tags_match: "any",
    recall_exclude_tags: ["private"],
    recall_types: ["observation", "world", "experience"],
    recall_budget: "low",
    recall_max_tokens: 1024,
    recall_max_items: 8,
    upload_on_connect: "ask",
    timeline_sync: true,
  };
  const mockHindsightCounts = { facts: 12, chats: 4, prefs: 3, skills: 2, timeline: 8 };
  let mockHindsight: Record<string, unknown> = {
    connected: false,
    endpoint: null,
    bank: null,
    pending: 0,
    saved: false,
    key_saved: false,
    key_tail: null,
    upload_prompt: false,
    upload_counts: mockHindsightCounts,
    settings: mockHindsightSettings,
  };
  let mockTinyfish = { connected: false, key_tail: null as string | null };
  let mockHermes = { configured: false, url: null as string | null, state: "unconfigured", message: null as string | null, key_tail: null as string | null };
  const cliAccounts: Record<string, { installed: boolean; signed_in: boolean; connected: boolean; who: string }> = {
    codex: { installed: true, signed_in: true, connected: false, who: "user@example.com" },
    claude: { installed: true, signed_in: false, connected: false, who: "" },
    antigravity: { installed: true, signed_in: true, connected: false, who: "demo@example.com (Google OAuth)" },
    grok: { installed: false, signed_in: false, connected: false, who: "" },
    copilot: { installed: false, signed_in: false, connected: false, who: "" },
  };
  const keyTail = (raw: unknown): string | null => {
    const trimmed = typeof raw === "string" ? raw.trim() : "";
    return trimmed ? trimmed.slice(-3) : null;
  };
  let update = { automatic: true, channel: "stable" };

  let nextCallback = 1;
  const callbacks = new Map<number, unknown>();
  const internals = {
    invoke: (cmd: string, args: Record<string, unknown> = {}) => {
      const handlers: Record<string, Handler> = {
        "plugin:app|version": () => "0.1.0",
        "plugin:event|listen": () => nextCallback++,
        "plugin:event|unlisten": () => null,
        autostart_get: () => autostart,
        autostart_set: (input) => {
          autostart = Boolean(input.enabled);
          return autostart;
        },
        brain_providers: () => providers,
        brain_settings: () => brain,
        brain_save: (input) => {
          const next = { ...input } as Partial<typeof brain> & { key?: string | null; liveKey?: string | null };
          const typedKey = keyTail(next.key);
          const typedLive = keyTail(next.liveKey);
          brain = {
            ...brain,
            ...next,
            has_key: typedKey ? true : brain.has_key,
            key_tail: typedKey ?? brain.key_tail,
            has_live_key: typedLive ? true : brain.has_live_key,
            live_key_tail: typedLive ?? brain.live_key_tail,
          };
          return null;
        },
        brain_models: () => ["LFM3 Omni 2B"],
        brain_ping: () => ({ ok: true, ms: 840 }),
        pointer_model_test: () => ({ ok: true, ms: 42 }),
        cli_ping: () => ({ ok: true, ms: 840 }),
        cli_models: (input) =>
          input.provider === "antigravity"
            ? [
                { value: "gemini-helium-high", label: "Gemini Helium (High)" },
                { value: "gemini-helium-medium", label: "Gemini Helium (Medium)" },
              ]
            : [],
        live_models: () => ["Gemini 2.5 Flash Live"],
        brain_cli_account: (input) => {
          const id = String(input.provider ?? "codex");
          return cliAccounts[id] ?? { installed: false, signed_in: false, connected: false, who: "" };
        },
        brain_cli_connect: (input) => {
          const id = String(input.provider ?? "codex");
          const current = cliAccounts[id] ?? { installed: true, signed_in: true, connected: false, who: "" };
          const next = { ...current, installed: true, signed_in: true, connected: true, who: current.who || "user@example.com" };
          cliAccounts[id] = next;
          return next;
        },
        brain_cli_disconnect: (input) => {
          const id = String(input.provider ?? "codex");
          const current = cliAccounts[id] ?? { installed: true, signed_in: true, connected: false, who: "" };
          const next = { ...current, connected: false, who: "" };
          cliAccounts[id] = next;
          return next;
        },
        voice_models_get: () => voice,
        voice_models_set: (input) => {
          voice = { ...voice, ...input };
          return voice;
        },
        voice_groups: (input) => {
          const id = String(input.modelId ?? "");
          if (id === "tts") return supertonic;
          if (id === "tts-kokoro") return kokoro;
          if (id === "tts-piper-amy") return piper;
          if (id === "tts-2") return supertonic;
          return [];
        },
        models_list: () => models,
        models_download: (input) => {
          models = models.map((item) => (item.id === input.id ? { ...item, state: "downloading", pct: 0 } : item));
          return models;
        },
        models_stop: (input) => {
          models = models.map((item) => (item.id === input.id ? { ...item, state: "not_downloaded", pct: null } : item));
          return models;
        },
        models_use: (input) => {
          models = models.map((item) => {
            if (item.kind === "stt" && item.source === "builtin") return { ...item, state: item.id === input.id ? "in_use" : item.state === "in_use" ? "downloaded" : item.state };
            if (item.kind === "tts" && item.source === "builtin") return { ...item, state: item.id === input.id ? "in_use" : item.state === "in_use" ? "downloaded" : item.state };
            return item;
          });
          if (typeof input.id === "string") {
            const picked = models.find((item) => item.id === input.id);
            if (picked?.kind === "stt") voice = { ...voice, stt_model: picked.id };
            if (picked?.kind === "tts") voice = { ...voice, tts_model: picked.id, tts_voice: picked.voices[0]?.voices[0]?.id ?? voice.tts_voice, voice_groups: picked.voices };
          }
          return models;
        },
        models_remove: (input) => {
          models = models.map((item) => (item.id === input.id ? { ...item, state: "not_downloaded", pct: null } : item));
          return models;
        },
        voice_preview: () => null,
        live_voice_preview: () => null,
        audio_output_state: () => ({ kind: "earphones", name: "Headphones (Bluetooth)", bluetooth: true }),
        models_choose_file: () => null,
        models_add_user: () => models[0] ?? null,
        dictation_view: () => dictation,
        dictation_save: (input) => ({ ...dictation, language: String(input.language ?? "en"), dictionary: (input.dictionary as [string, string][]) ?? [] }),
        dictation_clear_learned: () => ({ ...dictation, learned: [] }),
        behavior_get: () => behavior,
        behavior_save: (input) => {
          behavior = {
            mode: String(input.mode ?? "drive"),
            ask_first: input.askFirst === undefined ? behavior.ask_first : Boolean(input.askFirst),
            quiet_full_screen: input.quietFullScreen === undefined ? behavior.quiet_full_screen : Boolean(input.quietFullScreen),
            judge_enabled: input.judgeEnabled === undefined ? behavior.judge_enabled : Boolean(input.judgeEnabled),
          };
          return behavior;
        },
        ui_prefs: () => prefs,
        ui_prefs_save: (input) => {
          prefs = { ...prefs, ...(input.prefs as typeof prefs) };
          return null;
        },
        dock_get: () => dock,
        dock_set: (input) => {
          dock = (input.apps as string[]) ?? [];
          return dock;
        },
        dock_apps: () => ["Notepad", "Chrome", "Discord", "File Explorer", "Terminal", "Calculator"],
        frames_stats: () => ({ considered: 260, sent: 48, skipped: 212, bytes_not_sent: 4096, skipped_share: 212 / 260 }),
        diagnostics_copy_logs: () => "Charlie logs",
        diagnostics_open_folder: () => null,
        update_get: () => ({ manifest_url: "", public_key: "", current_version: "0.1.0", ...update, ready: null }),
        update_save: (input) => {
          update = { automatic: input.automatic === undefined ? update.automatic : Boolean(input.automatic), channel: input.channel === "beta" ? "beta" : "stable" };
          return { manifest_url: "", public_key: "", current_version: "0.1.0", ...update, ready: null };
        },
        update_check: () => ({ available: false, current_version: "0.1.0", version: "0.1.0", notes: "", url: "", sha256: "", published_at: "" }),
        user_name: () => params.get("name") ?? "",
        user_name_save: () => null,
        onboarding_due: () => false,
        onboarding_finish: () => null,
        onboarding_mic_level: () => 0.2,
        onboarding_mic_name: () => "Headset Microphone (USB)",
        onboarding_screen_check: () => ({ width: 1920, height: 1080, ms: 42, image: "" }),
        tinyfish_status: () => mockTinyfish,
        tinyfish_save: (input) => {
          mockTinyfish = { connected: true, key_tail: keyTail(input.key) ?? mockTinyfish.key_tail };
          return mockTinyfish;
        },
        tinyfish_test: () => ({ ok: true, ms: 840 }),
        tinyfish_disconnect: () => {
          mockTinyfish = { connected: false, key_tail: null };
          return mockTinyfish;
        },
        hermes_status: () => mockHermes,
        hermes_save: (input) => {
          const tail = keyTail(input.key);
          mockHermes = { configured: true, url: String(input.url ?? "http://127.0.0.1:8080"), state: "unverified", message: null, key_tail: tail ?? mockHermes.key_tail };
          return mockHermes;
        },
        hermes_test: () => {
          mockHermes = { ...mockHermes, state: "connected" };
          return { ...mockHermes, ms: 840 };
        },
        hermes_disconnect: () => {
          mockHermes = { configured: false, url: null, state: "unconfigured", message: null, key_tail: null };
          return mockHermes;
        },
        hindsight_status: () => mockHindsight,
        hindsight_connect: (input) => {
          mockHindsight = {
            ...mockHindsight,
            connected: true,
            endpoint: String(input.endpoint ?? "https://your-hindsight-server"),
            bank: String(input.bank ?? "my-bank"),
            pending: 0,
            saved: true,
            key_saved: true,
            key_tail: keyTail(input.key) ?? mockHindsight.key_tail,
            upload_prompt: true,
          };
          return mockHindsight;
        },
        hindsight_test: () => ({ ...mockHindsight, connected: true, endpoint: "https://your-hindsight-server", bank: "my-bank", pending: 0, ms: 840 }),
        hindsight_disconnect: () => {
          mockHindsight = { ...mockHindsight, connected: false, endpoint: null, bank: null, pending: 0, saved: false, key_saved: false, key_tail: null, upload_prompt: false };
          return mockHindsight;
        },
        hindsight_remove_key: () => {
          mockHindsight = { ...mockHindsight, key_saved: false, key_tail: null };
          return mockHindsight;
        },
        hindsight_save_settings: (input) => {
          const patch = typeof input.settings === "object" && input.settings !== null ? input.settings : {};
          const settings = (mockHindsight.settings as Record<string, unknown>) ?? mockHindsightSettings;
          mockHindsight = { ...mockHindsight, settings: { ...settings, ...patch } };
          return mockHindsight;
        },
        hindsight_upload: (input) => {
          const settings = (mockHindsight.settings as Record<string, unknown>) ?? mockHindsightSettings;
          mockHindsight = { ...mockHindsight, upload_prompt: false, settings: { ...settings, upload_on_connect: input.choice } };
          return mockHindsight;
        },
        jobs_list: () => [],
        jobs_cancel: () => [],
        live_pill_state: () => ({ visible: false, state: null }),
        live_pill_moved: () => null,
        live_set_paused: () => true,
        live_set_screen_paused: () => true,
        live_stop_now: () => null,
        listening_stop: () => {
          prefs = { ...prefs, listeningStopped: true };
          return null;
        },
        listening_start: () => {
          prefs = { ...prefs, listeningStopped: false };
          return null;
        },
      };
      const handler = handlers[cmd];
      if (!handler) return Promise.reject(new Error(`Unavailable in preview: ${cmd}`));
      return Promise.resolve(handler(args));
    },
    transformCallback: (callback: unknown) => {
      const id = nextCallback++;
      callbacks.set(id, callback);
      return id;
    },
    unregisterCallback: (id: number) => {
      callbacks.delete(id);
    },
  };
  (window as unknown as { __TAURI_INTERNALS__: typeof internals }).__TAURI_INTERNALS__ = internals;
  (window as unknown as { __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => void } }).__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => undefined };
  (window as unknown as { __previewModels: () => ModelView[] }).__previewModels = () => models;
}
