//! Built-in Classic model provider catalog: curated OpenAI-compatible chat endpoints
//! with key/URL hints. Entries are defaults only; `base_url` stays authoritative for requests.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub base_url: &'static str,
    /// "cloud" or "local".
    pub group: &'static str,
    /// Environment variable other CLIs commonly use; shown as a hint only (never read silently here).
    pub env_key: &'static str,
    /// One short hint about suitable models / setup.
    pub note: &'static str,
    /// True for local servers that need no API key.
    pub keyless: bool,
}

pub(crate) const PROVIDERS: &[ProviderInfo] = &[
    ProviderInfo { id: "openai", name: "OpenAI", base_url: "https://api.openai.com/v1", group: "cloud", env_key: "OPENAI_API_KEY", note: "GPT-4o, GPT-4.1 and newer vision chat models", keyless: false },
    ProviderInfo { id: "gemini", name: "Google Gemini", base_url: "https://generativelanguage.googleapis.com/v1beta/openai", group: "cloud", env_key: "GEMINI_API_KEY", note: "Gemini chat models (Live models are picked separately in Realtime)", keyless: false },
    ProviderInfo { id: "openrouter", name: "OpenRouter", base_url: "https://openrouter.ai/api/v1", group: "cloud", env_key: "OPENROUTER_API_KEY", note: "Many providers and vision models through one key", keyless: false },
    ProviderInfo { id: "groq", name: "Groq", base_url: "https://api.groq.com/openai/v1", group: "cloud", env_key: "GROQ_API_KEY", note: "Fast hosted open models; pick a vision model for screen questions", keyless: false },
    ProviderInfo { id: "deepseek", name: "DeepSeek", base_url: "https://api.deepseek.com/v1", group: "cloud", env_key: "DEEPSEEK_API_KEY", note: "DeepSeek chat models; vision depends on the model", keyless: false },
    ProviderInfo { id: "xai", name: "xAI", base_url: "https://api.x.ai/v1", group: "cloud", env_key: "XAI_API_KEY", note: "Grok vision chat models", keyless: false },
    ProviderInfo { id: "mistral", name: "Mistral AI", base_url: "https://api.mistral.ai/v1", group: "cloud", env_key: "MISTRAL_API_KEY", note: "Mistral chat and Pixtral vision models", keyless: false },
    ProviderInfo { id: "together", name: "Together AI", base_url: "https://api.together.xyz/v1", group: "cloud", env_key: "TOGETHER_API_KEY", note: "Hosted open models, including vision models", keyless: false },
    ProviderInfo { id: "fireworks", name: "Fireworks AI", base_url: "https://api.fireworks.ai/inference/v1", group: "cloud", env_key: "FIREWORKS_API_KEY", note: "Hosted open models", keyless: false },
    ProviderInfo { id: "cerebras", name: "Cerebras", base_url: "https://api.cerebras.ai/v1", group: "cloud", env_key: "CEREBRAS_API_KEY", note: "Fast hosted open models; verify the model accepts images", keyless: false },
    ProviderInfo { id: "deepinfra", name: "DeepInfra", base_url: "https://api.deepinfra.com/v1/openai", group: "cloud", env_key: "DEEPINFRA_API_KEY", note: "Hosted open models", keyless: false },
    ProviderInfo { id: "huggingface", name: "Hugging Face", base_url: "https://router.huggingface.co/v1", group: "cloud", env_key: "HF_TOKEN", note: "Inference Providers router", keyless: false },
    ProviderInfo { id: "nvidia", name: "NVIDIA NIM", base_url: "https://integrate.api.nvidia.com/v1", group: "cloud", env_key: "NVIDIA_API_KEY", note: "Hosted models through NVIDIA NIM", keyless: false },
    ProviderInfo { id: "zai", name: "Z.AI (GLM)", base_url: "https://api.z.ai/api/paas/v4", group: "cloud", env_key: "ZAI_API_KEY", note: "GLM chat and vision models", keyless: false },
    ProviderInfo { id: "moonshot", name: "Moonshot (Kimi)", base_url: "https://api.moonshot.ai/v1", group: "cloud", env_key: "MOONSHOT_API_KEY", note: "Kimi chat models", keyless: false },
    ProviderInfo { id: "minimax", name: "MiniMax", base_url: "https://api.minimax.io/v1", group: "cloud", env_key: "MINIMAX_API_KEY", note: "MiniMax chat models", keyless: false },
    ProviderInfo { id: "opencode-zen", name: "OpenCode Zen", base_url: "https://opencode.ai/zen/v1", group: "cloud", env_key: "OPENCODE_API_KEY", note: "OpenAI-compatible models only; listing is best effort", keyless: false },
    ProviderInfo { id: "opencode-go", name: "OpenCode Go", base_url: "https://opencode.ai/inference/go/openai/v1", group: "cloud", env_key: "OPENCODE_API_KEY", note: "Go subscription coding models; choose a vision-capable model for screen questions", keyless: false },
    ProviderInfo { id: "vercel-gateway", name: "Vercel AI Gateway", base_url: "https://ai-gateway.vercel.sh/v1", group: "cloud", env_key: "AI_GATEWAY_API_KEY", note: "Many hosted models through one gateway", keyless: false },
    ProviderInfo { id: "dashscope", name: "Alibaba DashScope (Qwen)", base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1", group: "cloud", env_key: "DASHSCOPE_API_KEY", note: "Qwen models; international users can choose a custom endpoint", keyless: false },
    ProviderInfo { id: "lmstudio", name: "LM Studio", base_url: "http://127.0.0.1:1234/v1", group: "local", env_key: "", note: "Load a vision chat model, e.g. lfm3-omni-2b or gemma-4", keyless: true },
    ProviderInfo { id: "ollama", name: "Ollama", base_url: "http://127.0.0.1:11434/v1", group: "local", env_key: "", note: "Vision chat models pulled locally, e.g. qwen2.5vl or llava", keyless: true },
    ProviderInfo { id: "llamacpp", name: "llama.cpp server", base_url: "http://127.0.0.1:8080/v1", group: "local", env_key: "", note: "Any GGUF chat/vision model served locally", keyless: true },
    ProviderInfo { id: "vllm", name: "vLLM", base_url: "http://127.0.0.1:8000/v1", group: "local", env_key: "", note: "Self-hosted OpenAI-compatible models", keyless: true },
    ProviderInfo { id: "jan", name: "Jan", base_url: "http://127.0.0.1:1337/v1", group: "local", env_key: "", note: "Locally loaded chat models", keyless: true },
    ProviderInfo { id: "gpt4all", name: "GPT4All", base_url: "http://127.0.0.1:4891/v1", group: "local", env_key: "", note: "Locally loaded chat models", keyless: true },
];

pub(crate) fn find(id: &str) -> Option<&'static ProviderInfo> {
    PROVIDERS.iter().find(|provider| provider.id == id.trim())
}

pub(crate) fn by_base_url(url: &str) -> Option<&'static ProviderInfo> {
    let normalize = |value: &str| value.trim().trim_end_matches('/').to_ascii_lowercase();
    let wanted = normalize(url);
    (!wanted.is_empty()).then(|| PROVIDERS.iter().find(|provider| normalize(provider.base_url) == wanted)).flatten()
}

/// Catalog selection stored with Classic settings: a known provider id, or "custom" for any edited endpoint.
pub(crate) fn normalize_id(id: &str, base_url: &str) -> String {
    if let Some(provider) = find(id) {
        if base_url.trim().is_empty() || by_base_url(base_url).is_some_and(|matched| matched.id == provider.id) {
            return provider.id.to_string();
        }
        return "custom".to_string();
    }
    if id.trim() == "custom" {
        return "custom".to_string();
    }
    by_base_url(base_url).map_or_else(|| "custom".to_string(), |provider| provider.id.to_string())
}

#[tauri::command]
pub fn brain_providers() -> Vec<ProviderInfo> {
    PROVIDERS.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_ids_urls_and_env_hints_are_clean_and_endpoints_pass_the_gate() {
        use std::collections::HashSet;
        let mut ids = HashSet::new();
        let mut urls = HashSet::new();
        let mut names = HashSet::new();
        assert!(PROVIDERS.len() >= 20);
        for provider in PROVIDERS {
            assert!(ids.insert(provider.id), "duplicate id {}", provider.id);
            assert!(urls.insert(provider.base_url.to_ascii_lowercase()), "duplicate url {}", provider.base_url);
            assert!(names.insert(provider.name), "duplicate name {}", provider.name);
            assert!(!provider.note.trim().is_empty(), "{} needs a note", provider.id);
            assert!(crate::brain::endpoint(provider.base_url).is_ok(), "{} endpoint rejected", provider.base_url);
            if provider.group == "cloud" {
                assert!(provider.base_url.starts_with("https://"), "{} must be https", provider.id);
                assert!(!provider.keyless, "{} is not a local keyless server", provider.id);
                assert!(!provider.env_key.is_empty() && provider.env_key.chars().all(|c| c.is_ascii_uppercase() || c == '_'), "{} env hint", provider.id);
            } else {
                assert_eq!(provider.group, "local");
                assert!(provider.base_url.starts_with("http://127.0.0.1:"), "{} must be loopback", provider.id);
                assert!(provider.keyless, "{} should be keyless", provider.id);
                assert!(provider.env_key.is_empty(), "{} local env hint", provider.id);
            }
        }
    }

    #[test]
    fn lookup_and_normalization_keep_urls_authoritative() {
        assert_eq!(find("lmstudio").map(|p| p.base_url), Some("http://127.0.0.1:1234/v1"));
        assert_eq!(find("opencode-go").map(|p| p.base_url), Some("https://opencode.ai/inference/go/openai/v1"));
        assert_eq!(by_base_url("HTTPS://API.OPENAI.COM/v1/").map(|p| p.id), Some("openai"));
        assert_eq!(by_base_url("https://example.test/v1"), None);
        assert_eq!(normalize_id("", "http://127.0.0.1:1234/v1/"), "lmstudio");
        assert_eq!(normalize_id("", "https://example.test/v1"), "custom");
        assert_eq!(normalize_id("custom", "https://api.openai.com/v1"), "custom");
        assert_eq!(normalize_id("missing-id", "https://example.test/v1"), "custom");
        assert_eq!(normalize_id("gemini", ""), "gemini");
        assert_eq!(normalize_id("gemini", "https://api.openai.com/v1"), "custom");
        assert_eq!(normalize_id("gemini", "https://generativelanguage.googleapis.com/v1beta/openai/"), "gemini");
    }
}
