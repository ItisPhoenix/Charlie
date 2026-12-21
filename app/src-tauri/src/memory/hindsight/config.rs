//! Hindsight config, DPAPI/env loading and non-secret Settings views.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::app_data;

const HINDSIGHT_FILE: &str = "hindsight.dpapi";
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const RETAIN_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const SYNC_TIMEOUT: Duration = Duration::from_secs(15);
pub(crate) const TEST_TIMEOUT: Duration = Duration::from_secs(8);
pub(crate) const FLUSH_IDLE_DELAY: Duration = Duration::from_secs(30);
pub(crate) const FLUSH_RETRY_BASE: Duration = Duration::from_secs(5);
pub(crate) const FLUSH_RETRY_MAX: Duration = Duration::from_secs(300);
pub(crate) const MAX_RECALL_TOKENS_MIN: usize = 64;
pub(crate) const MAX_RECALL_TOKENS_MAX: usize = 8192;
pub(crate) const MAX_RECALL_ITEMS_MIN: usize = 1;
pub(crate) const MAX_RECALL_ITEMS_MAX: usize = 50;
pub(crate) const MAX_TEXT_CHARS: usize = 4000;

fn default_memory_mode() -> String {
    "hybrid".into()
}
fn default_true() -> bool {
    true
}
fn default_retain_tags() -> Vec<String> {
    vec!["charlie".into()]
}
fn default_retain_context() -> String {
    "conversation between Charlie and the user".into()
}
fn default_tags_match() -> String {
    "any".into()
}
fn default_recall_exclude_tags() -> Vec<String> {
    vec!["private".into()]
}
fn default_recall_types() -> Vec<String> {
    vec!["observation".into(), "world".into(), "experience".into()]
}
fn default_budget() -> String {
    "low".into()
}
fn default_recall_max_tokens() -> usize {
    1024
}
fn default_recall_max_items() -> usize {
    8
}
fn default_upload_on_connect() -> String {
    "ask".into()
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct HindsightConfig {
    #[serde(default, alias = "api_url")]
    pub(super) endpoint: String,
    #[serde(default, alias = "bank_id")]
    pub(super) bank: String,
    #[serde(default, alias = "api_key")]
    pub(super) key: String,
    #[serde(default = "default_memory_mode")]
    pub(super) memory_mode: String,
    #[serde(default = "default_true")]
    pub(super) auto_retain: bool,
    #[serde(default = "default_true")]
    pub(super) auto_recall: bool,
    #[serde(default)]
    pub(super) recall_sync: bool,
    #[serde(default = "default_retain_tags")]
    pub(super) retain_tags: Vec<String>,
    #[serde(default = "default_retain_context")]
    pub(super) retain_context: String,
    #[serde(default)]
    pub(super) recall_tags: Vec<String>,
    #[serde(default = "default_tags_match")]
    pub(super) recall_tags_match: String,
    #[serde(default = "default_recall_exclude_tags")]
    pub(super) recall_exclude_tags: Vec<String>,
    #[serde(default = "default_recall_types")]
    pub(super) recall_types: Vec<String>,
    #[serde(default = "default_budget")]
    pub(super) recall_budget: String,
    #[serde(default = "default_recall_max_tokens")]
    pub(super) recall_max_tokens: usize,
    #[serde(default = "default_recall_max_items")]
    pub(super) recall_max_items: usize,
    #[serde(default = "default_upload_on_connect")]
    pub(super) upload_on_connect: String,
    #[serde(default = "default_true")]
    pub(super) timeline_sync: bool,
    #[serde(default)]
    pub(super) recall_filter_mode: String,
}

impl std::fmt::Debug for HindsightConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HindsightConfig")
            .field("endpoint", &self.endpoint)
            .field("bank", &self.bank)
            .field("key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for tag in tags {
        let tag: String = tag.trim().chars().filter(|c| !c.is_control()).take(64).collect();
        if !tag.is_empty() && !out.iter().any(|existing| existing == &tag) {
            out.push(tag);
            if out.len() >= 50 {
                break;
            }
        }
    }
    out
}

impl HindsightConfig {
    pub(crate) fn new(endpoint: String, bank: String, key: String) -> Self {
        Self {
            endpoint,
            bank,
            key,
            memory_mode: default_memory_mode(),
            auto_retain: true,
            auto_recall: true,
            recall_sync: false,
            retain_tags: default_retain_tags(),
            retain_context: default_retain_context(),
            recall_tags: Vec::new(),
            recall_tags_match: default_tags_match(),
            recall_exclude_tags: default_recall_exclude_tags(),
            recall_types: default_recall_types(),
            recall_budget: default_budget(),
            recall_max_tokens: default_recall_max_tokens(),
            recall_max_items: default_recall_max_items(),
            upload_on_connect: default_upload_on_connect(),
            timeline_sync: true,
            recall_filter_mode: String::new(),
        }
    }

    pub(crate) fn normalize(mut self) -> Self {
        self.endpoint = self.endpoint.trim().trim_end_matches('/').to_string();
        self.bank = self.bank.trim().to_string();
        self.key = self.key.trim().to_string();
        self.memory_mode = match self.memory_mode.trim().to_ascii_lowercase().as_str() {
            "context" => "context".into(),
            "tools" => "tools".into(),
            _ => "hybrid".into(),
        };
        self.retain_tags = normalize_tags(self.retain_tags);
        self.retain_context = self.retain_context.trim().chars().take(200).collect();
        if self.retain_context.is_empty() {
            self.retain_context = default_retain_context();
        }
        self.recall_tags = normalize_tags(self.recall_tags);
        self.recall_tags_match = match self.recall_tags_match.trim().to_ascii_lowercase().as_str() {
            "all" => "all".into(),
            "any_strict" => "any_strict".into(),
            "all_strict" => "all_strict".into(),
            "exact" => "exact".into(),
            _ => "any".into(),
        };
        self.recall_exclude_tags = normalize_tags(self.recall_exclude_tags);
        self.recall_types = normalize_tags(self.recall_types)
            .into_iter()
            .map(|value| value.to_ascii_lowercase())
            .filter(|value| matches!(value.as_str(), "observation" | "world" | "experience"))
            .collect();
        self.recall_types.dedup();
        self.recall_budget = match self.recall_budget.trim().to_ascii_lowercase().as_str() {
            "mid" => "mid".into(),
            "high" => "high".into(),
            _ => "low".into(),
        };
        self.recall_max_tokens = if self.recall_max_tokens == 0 {
            default_recall_max_tokens()
        } else {
            self.recall_max_tokens.clamp(MAX_RECALL_TOKENS_MIN, MAX_RECALL_TOKENS_MAX)
        };
        self.recall_max_items = if self.recall_max_items == 0 {
            default_recall_max_items()
        } else {
            self.recall_max_items.clamp(MAX_RECALL_ITEMS_MIN, MAX_RECALL_ITEMS_MAX)
        };
        self.upload_on_connect = match self.upload_on_connect.trim().to_ascii_lowercase().as_str() {
            "all" => "all".into(),
            "facts_prefs" => "facts_prefs".into(),
            "nothing" => "nothing".into(),
            _ => "ask".into(),
        };
        self.recall_filter_mode = RecallFilterMode::parse(&self.recall_filter_mode).as_str().to_string();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecallFilterMode {
    TagsAndTagGroups,
    TagGroups,
    Client,
}

impl RecallFilterMode {
    pub(crate) fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "tags_and_tag_groups" => Self::TagsAndTagGroups,
            "tag_groups" => Self::TagGroups,
            _ => Self::Client,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::TagsAndTagGroups => "tags_and_tag_groups",
            Self::TagGroups => "tag_groups",
            Self::Client => "client",
        }
    }
}

impl HindsightConfig {
    pub(crate) fn filter_mode(&self) -> RecallFilterMode {
        RecallFilterMode::parse(&self.recall_filter_mode)
    }

    pub(crate) fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub(crate) fn bank_name(&self) -> &str {
        &self.bank
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HindsightSettingsView {
    pub memory_mode: String,
    pub auto_retain: bool,
    pub auto_recall: bool,
    pub recall_sync: bool,
    pub retain_tags: Vec<String>,
    pub retain_context: String,
    pub recall_tags: Vec<String>,
    pub recall_tags_match: String,
    pub recall_exclude_tags: Vec<String>,
    pub recall_types: Vec<String>,
    pub recall_budget: String,
    pub recall_max_tokens: usize,
    pub recall_max_items: usize,
    pub upload_on_connect: String,
    pub timeline_sync: bool,
}

impl From<&HindsightConfig> for HindsightSettingsView {
    fn from(config: &HindsightConfig) -> Self {
        Self {
            memory_mode: config.memory_mode.clone(),
            auto_retain: config.auto_retain,
            auto_recall: config.auto_recall,
            recall_sync: config.recall_sync,
            retain_tags: config.retain_tags.clone(),
            retain_context: config.retain_context.clone(),
            recall_tags: config.recall_tags.clone(),
            recall_tags_match: config.recall_tags_match.clone(),
            recall_exclude_tags: config.recall_exclude_tags.clone(),
            recall_types: config.recall_types.clone(),
            recall_budget: config.recall_budget.clone(),
            recall_max_tokens: config.recall_max_tokens,
            recall_max_items: config.recall_max_items,
            upload_on_connect: config.upload_on_connect.clone(),
            timeline_sync: config.timeline_sync,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HindsightSettingsPatch {
    #[serde(default)]
    pub memory_mode: Option<String>,
    #[serde(default)]
    pub auto_retain: Option<bool>,
    #[serde(default)]
    pub auto_recall: Option<bool>,
    #[serde(default)]
    pub recall_sync: Option<bool>,
    #[serde(default)]
    pub retain_tags: Option<Vec<String>>,
    #[serde(default)]
    pub retain_context: Option<String>,
    #[serde(default)]
    pub recall_tags: Option<Vec<String>>,
    #[serde(default)]
    pub recall_tags_match: Option<String>,
    #[serde(default)]
    pub recall_exclude_tags: Option<Vec<String>>,
    #[serde(default)]
    pub recall_types: Option<Vec<String>>,
    #[serde(default)]
    pub recall_budget: Option<String>,
    #[serde(default)]
    pub recall_max_tokens: Option<usize>,
    #[serde(default)]
    pub recall_max_items: Option<usize>,
    #[serde(default)]
    pub upload_on_connect: Option<String>,
    #[serde(default)]
    pub timeline_sync: Option<bool>,
}

impl HindsightSettingsPatch {
    pub(crate) fn apply(self, config: &mut HindsightConfig) {
        if let Some(value) = self.memory_mode {
            config.memory_mode = value;
        }
        if let Some(value) = self.auto_retain {
            config.auto_retain = value;
        }
        if let Some(value) = self.auto_recall {
            config.auto_recall = value;
        }
        if let Some(value) = self.recall_sync {
            config.recall_sync = value;
        }
        if let Some(value) = self.retain_tags {
            config.retain_tags = value;
        }
        if let Some(value) = self.retain_context {
            config.retain_context = value;
        }
        if let Some(value) = self.recall_tags {
            config.recall_tags = value;
        }
        if let Some(value) = self.recall_tags_match {
            config.recall_tags_match = value;
        }
        if let Some(value) = self.recall_exclude_tags {
            config.recall_exclude_tags = value;
        }
        if let Some(value) = self.recall_types {
            config.recall_types = value;
        }
        if let Some(value) = self.recall_budget {
            config.recall_budget = value;
        }
        if let Some(value) = self.recall_max_tokens {
            config.recall_max_tokens = value;
        }
        if let Some(value) = self.recall_max_items {
            config.recall_max_items = value;
        }
        if let Some(value) = self.upload_on_connect {
            config.upload_on_connect = value;
        }
        if let Some(value) = self.timeline_sync {
            config.timeline_sync = value;
        }
        *config = config.clone().normalize();
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct UploadCounts {
    pub facts: u64,
    pub chats: u64,
    pub prefs: u64,
    pub skills: u64,
    pub timeline: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HindsightStatus {
    pub connected: bool,
    pub endpoint: Option<String>,
    pub bank: Option<String>,
    pub pending: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
    pub saved: bool,
    pub key_saved: bool,
    pub key_tail: Option<String>,
    pub upload_prompt: bool,
    pub upload_counts: UploadCounts,
    pub settings: HindsightSettingsView,
}

pub(crate) fn hindsight_path() -> PathBuf {
    app_data().join(HINDSIGHT_FILE)
}

pub(crate) fn parse_config_json(text: &str) -> Option<HindsightConfig> {
    let config: HindsightConfig = serde_json::from_str(text).ok()?;
    let config = config.normalize();
    if config.endpoint.is_empty() || config.bank.is_empty() {
        return None;
    }
    Some(config)
}

pub(crate) fn env_config_from(get: impl Fn(&str) -> Option<String>) -> Option<HindsightConfig> {
    let endpoint = get("HINDSIGHT_API_URL")?.trim().to_string();
    let bank = get("HINDSIGHT_BANK_ID")?.trim().to_string();
    if endpoint.is_empty() || bank.is_empty() {
        return None;
    }
    let key = get("HINDSIGHT_API_KEY").unwrap_or_default().trim().to_string();
    Some(HindsightConfig::new(endpoint, bank, key).normalize())
}

pub(crate) fn resolve_config(saved: Option<HindsightConfig>, env: Option<HindsightConfig>) -> Option<HindsightConfig> {
    saved.or(env)
}

pub(crate) fn load_saved_config_at(path: &Path) -> Option<HindsightConfig> {
    let raw = std::fs::read(path).ok()?;
    let plain = crate::platform::keystore::dpapi_unprotect(&raw).ok()?;
    let text = String::from_utf8(plain).ok()?;
    parse_config_json(&text)
}

pub(crate) fn load_config_at(path: &Path, get_env: impl Fn(&str) -> Option<String>) -> (Option<HindsightConfig>, bool) {
    let saved = load_saved_config_at(path);
    let found_saved = saved.is_some();
    let env = if found_saved || path.exists() { None } else { env_config_from(get_env) };
    (resolve_config(saved, env), found_saved)
}

pub(crate) fn load_saved_config() -> Option<HindsightConfig> {
    load_saved_config_at(&hindsight_path())
}

pub(crate) fn config_snapshot() -> (Option<HindsightConfig>, bool) {
    load_config_at(&hindsight_path(), |name| std::env::var(name).ok())
}

pub(crate) fn load_hindsight() -> Option<HindsightConfig> {
    // Tests never retain to the user's real Hindsight server.
    if cfg!(test) {
        return None;
    }
    let (config, _) = config_snapshot();
    config
}

/// The connected Hindsight bank name, if configured; never exposes the endpoint or key.
pub(crate) fn hindsight_bank() -> Option<String> {
    load_hindsight().map(|config| config.bank)
}

pub(crate) fn memory_tools_enabled() -> bool {
    !load_hindsight().is_some_and(|config| config.memory_mode == "context")
}

pub(crate) fn save_hindsight(config: &HindsightConfig) -> Result<(), String> {
    use crate::platform::keystore::{atomic_write, dpapi_protect, restrict_file_acl};
    let config = config.clone().normalize();
    let plain = serde_json::to_vec(&config).map_err(|error| error.to_string())?;
    let sealed = dpapi_protect(&plain).map_err(|error| error.to_string())?;
    let path = hindsight_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    atomic_write(&path, &sealed).map_err(|error| error.to_string())?;
    restrict_file_acl(&path)?;
    Ok(())
}

pub(crate) fn validate_bank(bank: &str) -> Result<String, String> {
    let bank = bank.trim();
    if bank.is_empty() || bank.len() > 128 || !bank.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err("Enter a bank name of letters, numbers, dots, dashes or underscores.".into());
    }
    Ok(bank.to_string())
}

pub(crate) fn validate_key(key: &str) -> Result<String, String> {
    let key = key.trim();
    if key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Enter the Hindsight bank key.".into());
    }
    Ok(key.to_string())
}

