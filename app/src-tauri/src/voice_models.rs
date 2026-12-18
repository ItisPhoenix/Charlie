//! Chosen local speech models and voices: built-in catalogue entries, models the user adds, and the model state API.

use crate::downloads::{self, ModelEntry};
use crate::voice::speech_model::{self, ModelFamily, ModelSource, UserHash, VoiceGroupView, USER_MODEL_NOTE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FILE: &str = "voice-models.json";
const USER_MODELS_FILE: &str = "user-models.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct VoiceModels {
    pub stt_model: String,
    pub stt_clean: bool,
    pub tts_model: String,
    pub tts_voice: String,
    #[serde(alias = "voice_by_model")]
    pub voice_by_model: BTreeMap<String, String>,
}

fn path() -> PathBuf {
    downloads::app_data_dir().join(FILE)
}

fn user_models_path() -> PathBuf {
    downloads::app_data_dir().join(USER_MODELS_FILE)
}

pub(crate) fn load_from(path: &Path) -> VoiceModels {
    std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub(crate) fn save_to(path: &Path, prefs: &VoiceModels) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(prefs).map_err(|error| error.to_string())?;
    std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, path).map_err(|error| error.to_string())
}

pub(crate) fn load() -> VoiceModels {
    load_from(&path())
}

fn save(prefs: &VoiceModels) -> Result<(), String> {
    save_to(&path(), prefs)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UserModel {
    pub id: String,
    pub kind: String,
    pub family: ModelFamily,
    pub root: PathBuf,
    pub title: String,
    pub hashes: Vec<UserHash>,
}

pub(crate) fn load_user_models_from(path: &Path) -> Vec<UserModel> {
    std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub(crate) fn save_user_models_to(path: &Path, models: &[UserModel]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(models).map_err(|error| error.to_string())?;
    std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, path).map_err(|error| error.to_string())
}

pub(crate) fn user_models() -> Vec<UserModel> {
    load_user_models_from(&user_models_path())
}

fn user_model_by_id(id: &str) -> Option<UserModel> {
    user_models().into_iter().find(|model| model.id == id)
}

pub(crate) fn is_kind(id: &str, kind: &str) -> bool {
    downloads::entry(id).is_some_and(|entry| entry.kind == kind)
        || user_models().iter().any(|model| model.id == id && model.kind == kind)
}

pub(crate) fn model_installed(id: &str) -> bool {
    if downloads::entry(id).is_some() {
        return downloads::is_installed(id);
    }
    user_model_by_id(id).is_some_and(|model| model.root.is_dir())
}

pub(crate) fn stt_installed() -> bool {
    downloads::visible_catalog().any(|entry| entry.kind == "stt" && downloads::is_installed(entry.id))
        || user_models().iter().any(|model| model.kind == "stt" && model.root.is_dir())
}

pub(crate) fn tts_installed() -> bool {
    downloads::visible_catalog().any(|entry| entry.kind == "tts" && downloads::is_installed(entry.id))
        || user_models().iter().any(|model| model.kind == "tts" && model.root.is_dir())
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|value| value.trim().to_string()).filter(|value| !value.is_empty())
}

fn env_flag(name: &str, fallback: bool) -> bool {
    match env_value(name) {
        Some(value) => matches!(value.as_str(), "1" | "true" | "yes" | "on"),
        None => fallback,
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveModelSpec {
    pub id: String,
    pub source: ModelSource,
    pub family: ModelFamily,
    pub root: PathBuf,
    pub clean: bool,
    pub hashes: Vec<UserHash>,
}

fn builtin_spec(entry: &ModelEntry, clean: bool) -> Option<ActiveModelSpec> {
    Some(ActiveModelSpec {
        id: entry.id.into(),
        source: ModelSource::Builtin,
        family: entry.family?,
        root: downloads::model_dir(entry.id)?,
        clean,
        hashes: Vec::new(),
    })
}

fn user_spec(model: &UserModel) -> ActiveModelSpec {
    ActiveModelSpec {
        id: model.id.clone(),
        source: ModelSource::User,
        family: model.family,
        root: model.root.clone(),
        clean: false,
        hashes: model.hashes.clone(),
    }
}

fn first_installed_builtin(kind: &str) -> Option<&'static ModelEntry> {
    downloads::visible_catalog().find(|entry| entry.kind == kind && downloads::is_installed(entry.id))
}

fn selected_spec(id: &str, kind: &str) -> Option<ActiveModelSpec> {
    if let Some(entry) = downloads::entry(id).filter(|entry| entry.kind == kind) {
        if downloads::is_installed(entry.id) {
            let clean = kind == "stt" && env_flag("CHARLIE_STT_CLEAN", load().stt_clean) && entry.id == "stt";
            return builtin_spec(entry, clean);
        }
    } else if let Some(model) = user_model_by_id(id).filter(|model| model.kind == kind && model.root.is_dir()) {
        return Some(user_spec(&model));
    }
    None
}

pub(crate) fn active_stt_spec() -> Option<ActiveModelSpec> {
    let prefs = load();
    let mut candidates = Vec::new();
    if let Some(id) = env_value("CHARLIE_STT_MODEL") {
        candidates.push(id);
    }
    if !prefs.stt_model.is_empty() {
        candidates.push(prefs.stt_model.clone());
    }
    for id in candidates {
        if let Some(spec) = selected_spec(&id, "stt") {
            return Some(spec);
        }
    }
    if let Some(entry) = first_installed_builtin("stt") {
        let clean = entry.id == "stt" && env_flag("CHARLIE_STT_CLEAN", prefs.stt_clean);
        return builtin_spec(entry, clean);
    }
    user_models()
        .into_iter()
        .find(|model| model.kind == "stt" && model.root.is_dir())
        .map(|model| user_spec(&model))
}

pub(crate) fn active_stt_id() -> Option<String> {
    active_stt_spec().map(|spec| spec.id)
}

#[allow(dead_code)]
pub(crate) fn active_stt() -> (String, bool) {
    if let Some(spec) = active_stt_spec() {
        return (spec.id, spec.clean);
    }
    let clean = env_flag("CHARLIE_STT_CLEAN", load().stt_clean);
    (default_stt_selection(&[]).id, clean)
}

pub(crate) fn active_tts_spec() -> Option<ActiveModelSpec> {
    let prefs = load();
    let mut candidates = Vec::new();
    if let Some(id) = env_value("CHARLIE_TTS_MODEL") {
        candidates.push(id);
    }
    if !prefs.tts_model.is_empty() {
        candidates.push(prefs.tts_model.clone());
    }
    for id in candidates {
        if let Some(spec) = selected_spec(&id, "tts") {
            return Some(spec);
        }
    }
    if let Some(entry) = first_installed_builtin("tts") {
        return builtin_spec(entry, false);
    }
    if let Some(model) = user_models().into_iter().find(|model| model.kind == "tts" && model.root.is_dir()) {
        return Some(user_spec(&model));
    }
    let legacy_root = std::env::var_os("CHARLIE_TTS_MODEL_ROOT")
        .map(PathBuf::from)
        .filter(|root| root.join("LICENSE").is_file())?;
    let entry = downloads::entry("tts")?;
    let mut spec = builtin_spec(entry, false)?;
    spec.root = legacy_root;
    Some(spec)
}

pub(crate) fn tts_spec_for(id: &str) -> Option<ActiveModelSpec> {
    selected_spec(id, "tts")
}

pub(crate) fn active_tts_id() -> Option<String> {
    active_tts_spec().map(|spec| spec.id)
}

pub(crate) fn remembered_voice(prefs: &VoiceModels, id: &str) -> Option<String> {
    prefs
        .voice_by_model
        .get(id)
        .cloned()
        .or_else(|| (prefs.tts_model == id && !prefs.tts_voice.is_empty()).then(|| prefs.tts_voice.clone()))
}

pub(crate) fn remember_voice(prefs: &mut VoiceModels, id: &str, voice: &str) -> String {
    let canonical = normalize_voice(id, voice);
    prefs.voice_by_model.insert(id.to_string(), canonical.clone());
    if prefs.tts_model.is_empty() || prefs.tts_model == id {
        prefs.tts_voice = canonical.clone();
    }
    canonical
}

/// The chosen voice for one model, without environment overrides; used for previews.
pub(crate) fn voice_for_spec(spec: &ActiveModelSpec) -> String {
    let prefs = load();
    let raw = remembered_voice(&prefs, &spec.id).unwrap_or_default();
    normalize_voice(&spec.id, &raw)
}

pub(crate) fn active_voice_for_spec(spec: &ActiveModelSpec) -> String {
    let raw = env_value("CHARLIE_TTS_VOICE").unwrap_or_else(|| voice_for_spec(spec));
    normalize_voice(&spec.id, &raw)
}

/// Active text-to-speech model and its remembered voice.
#[allow(dead_code)]
pub(crate) fn active_tts() -> Option<(String, String)> {
    let spec = active_tts_spec()?;
    let voice = active_voice_for_spec(&spec);
    Some((spec.id, voice))
}

fn legacy_voice_ids(id: &str) -> &'static [&'static str] {
    match id {
        "tts" | "tts-2" => &["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"],
        "tts-kokoro" => &["af_heart", "af_bella", "af_nicole", "af_sarah", "af_sky", "am_adam", "am_michael", "am_echo", "bf_emma", "bf_isabella", "bm_george"],
        "tts-piper-amy" => &["amy"],
        _ => &[],
    }
}

fn legacy_default_voice(id: &str) -> Option<&'static str> {
    match id {
        "tts-kokoro" => Some("af_heart"),
        "tts-piper-amy" => Some("amy"),
        "tts" | "tts-2" => Some("F2"),
        _ => None,
    }
}

/// Voices read from the model's own files. Built-in voices fall back to validation defaults only before the model is on disk.
pub(crate) fn voice_groups_for(id: &str) -> Vec<VoiceGroupView> {
    if let Some(entry) = downloads::entry(id) {
        if entry.kind == "tts" {
            if let (Some(family), Some(root)) = (entry.family, downloads::model_dir(entry.id)) {
                if root.exists() {
                    return speech_model::voices_from_files(family, &root);
                }
            }
        }
    } else if let Some(model) = user_model_by_id(id) {
        if model.kind == "tts" {
            return speech_model::voices_from_files(model.family, &model.root);
        }
    }
    Vec::new()
}

fn voice_ids(groups: &[VoiceGroupView]) -> Vec<String> {
    groups.iter().flat_map(|group| group.voices.iter().map(|voice| voice.id.clone())).collect()
}

pub(crate) fn tts_voices(id: &str) -> Vec<String> {
    let groups = voice_groups_for(id);
    if !groups.is_empty() {
        return voice_ids(&groups);
    }
    let absent = downloads::entry(id).is_some_and(|entry| entry.kind == "tts") && !downloads::is_installed(id);
    if absent {
        return legacy_voice_ids(id).iter().map(|voice| (*voice).to_string()).collect();
    }
    Vec::new()
}

pub(crate) fn default_tts_voice(id: &str) -> String {
    let ids = tts_voices(id);
    if let Some(preferred) = legacy_default_voice(id) {
        if let Some(found) = ids.iter().find(|voice| voice.eq_ignore_ascii_case(preferred)) {
            return found.clone();
        }
    }
    ids.first().cloned().unwrap_or_else(|| legacy_default_voice(id).unwrap_or("F2").to_string())
}

#[cfg(test)]
pub(crate) fn valid_voice(id: &str, voice: &str) -> bool {
    tts_voices(id).iter().any(|candidate| candidate.eq_ignore_ascii_case(voice))
}

pub(crate) fn normalize_voice(id: &str, voice: &str) -> String {
    tts_voices(id)
        .iter()
        .find(|candidate| candidate.eq_ignore_ascii_case(voice.trim()))
        .cloned()
        .unwrap_or_else(|| default_tts_voice(id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModelState {
    NotDownloaded,
    Downloading(u8),
    Downloaded,
    InUse,
}

impl ModelState {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::NotDownloaded => "not_downloaded",
            Self::Downloading(_) => "downloading",
            Self::Downloaded => "downloaded",
            Self::InUse => "in_use",
        }
    }

    pub(crate) const fn pct(self) -> Option<u8> {
        match self {
            Self::Downloading(pct) => Some(pct),
            _ => None,
        }
    }
}

pub(crate) fn model_state(installed: bool, needed: bool, in_use: bool, downloading: Option<u8>) -> ModelState {
    if let Some(pct) = downloading {
        return ModelState::Downloading(pct.min(100));
    }
    if !installed {
        return ModelState::NotDownloaded;
    }
    if needed || in_use {
        return ModelState::InUse;
    }
    ModelState::Downloaded
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModelSelection {
    pub id: String,
    pub title: String,
    pub family: ModelFamily,
    pub source: ModelSource,
}

fn builtin_selection(entry: &ModelEntry) -> ModelSelection {
    ModelSelection {
        id: entry.id.into(),
        title: entry.title.into(),
        family: entry.family.unwrap_or(ModelFamily::Parakeet),
        source: ModelSource::Builtin,
    }
}

pub(crate) fn default_stt_selection(installed: &[&str]) -> ModelSelection {
    let entry = downloads::visible_catalog()
        .find(|entry| entry.kind == "stt" && installed.contains(&entry.id))
        .or_else(|| downloads::entry("stt"))
        .expect("built-in speech-to-text catalogue entry");
    builtin_selection(entry)
}

pub(crate) fn default_tts_selection(installed: &[&str]) -> ModelSelection {
    let entry = downloads::visible_catalog()
        .find(|entry| entry.kind == "tts" && installed.contains(&entry.id))
        .or_else(|| downloads::entry("tts"))
        .expect("built-in voice catalogue entry");
    builtin_selection(entry)
}

#[derive(Clone, Serialize)]
pub struct ModelChoiceView {
    pub id: String,
    pub title: String,
    pub installed: bool,
}

#[derive(Clone, Serialize)]
pub struct VoiceModelsView {
    pub stt_model: String,
    pub stt_clean: bool,
    pub tts_model: String,
    pub tts_voice: String,
    pub stt_choices: Vec<ModelChoiceView>,
    pub tts_choices: Vec<ModelChoiceView>,
    pub voices: Vec<String>,
    pub voice_groups: Vec<VoiceGroupView>,
    pub stt_installed: bool,
    pub tts_installed: bool,
}

#[derive(Clone, Serialize)]
pub struct ModelView {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub description: String,
    pub size: u64,
    pub languages: String,
    pub speed: String,
    pub quality: String,
    pub license: String,
    pub license_note: String,
    pub source: ModelSource,
    pub source_label: String,
    pub note: String,
    pub needed: bool,
    pub state: String,
    pub pct: Option<u8>,
    pub voices: Vec<VoiceGroupView>,
}

fn ui_kind(kind: &str) -> &str {
    match kind {
        "vision" => "click",
        other => other,
    }
}

fn choices(kind: &str) -> Vec<ModelChoiceView> {
    let mut choices: Vec<ModelChoiceView> = downloads::visible_catalog()
        .filter(|entry| entry.kind == kind)
        .map(|entry| ModelChoiceView { id: entry.id.into(), title: entry.title.into(), installed: downloads::is_installed(entry.id) })
        .collect();
    for model in user_models().into_iter().filter(|model| model.kind == kind) {
        choices.push(ModelChoiceView { id: model.id, title: model.title, installed: model.root.is_dir() });
    }
    choices
}

fn view(prefs: &VoiceModels) -> VoiceModelsView {
    let stt_installed = stt_installed();
    let tts_installed = tts_installed();
    let stt_model = if is_kind(&prefs.stt_model, "stt") && model_installed(&prefs.stt_model) {
        prefs.stt_model.clone()
    } else {
        active_stt_id().unwrap_or_else(|| {
            if is_kind(&prefs.stt_model, "stt") {
                prefs.stt_model.clone()
            } else {
                default_stt_selection(&[]).id
            }
        })
    };
    let tts_model = if is_kind(&prefs.tts_model, "tts") && model_installed(&prefs.tts_model) {
        prefs.tts_model.clone()
    } else {
        active_tts_id().unwrap_or_else(|| {
            if is_kind(&prefs.tts_model, "tts") {
                prefs.tts_model.clone()
            } else {
                default_tts_selection(&[]).id
            }
        })
    };
    let tts_voice = normalize_voice(&tts_model, &remembered_voice(prefs, &tts_model).unwrap_or_default());
    let voice_groups = voice_groups_for(&tts_model);
    VoiceModelsView {
        voices: tts_voices(&tts_model),
        voice_groups,
        stt_model,
        stt_clean: prefs.stt_clean,
        tts_model,
        tts_voice,
        stt_choices: choices("stt"),
        tts_choices: choices("tts"),
        stt_installed,
        tts_installed,
    }
}

#[tauri::command]
pub fn voice_models_get() -> VoiceModelsView {
    view(&load())
}

#[tauri::command]
pub fn voice_models_set(stt_model: String, stt_clean: bool, tts_model: String, tts_voice: String) -> Result<VoiceModelsView, String> {
    if !is_kind(&stt_model, "stt") {
        return Err("Choose a speech-to-text model from Downloads or a model you added.".into());
    }
    if !is_kind(&tts_model, "tts") {
        return Err("Choose a local voice model from Downloads or a model you added.".into());
    }
    let mut prefs = load();
    let remembered = prefs.voice_by_model.get(&tts_model).cloned().unwrap_or_default();
    let requested = if tts_voice.trim().is_empty() && !remembered.is_empty() { remembered } else { tts_voice };
    prefs.stt_model = stt_model;
    prefs.stt_clean = stt_clean && prefs.stt_model == "stt";
    prefs.tts_model = tts_model;
    let model_id = prefs.tts_model.clone();
    remember_voice(&mut prefs, &model_id, &requested);
    save(&prefs)?;
    Ok(view(&prefs))
}

fn unique_languages(groups: &[VoiceGroupView]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for group in groups {
        let name = group.language_name.as_str();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    if names.is_empty() {
        "Unknown".into()
    } else {
        names.join(", ")
    }
}

#[tauri::command]
pub fn models_list() -> Vec<ModelView> {
    let active_stt = active_stt_id();
    let active_tts = active_tts_id();
    let mut views = Vec::new();
    for entry in downloads::visible_catalog() {
        let installed = downloads::is_installed(entry.id);
        let active = match entry.kind {
            "stt" => active_stt.as_deref() == Some(entry.id),
            "tts" => active_tts.as_deref() == Some(entry.id),
            _ => false,
        };
        let needed = downloads::is_needed(entry.id);
        let state = model_state(installed, needed, active, downloads::download_percent(entry.id));
        let voices = if entry.kind == "tts" { voice_groups_for(entry.id) } else { Vec::new() };
        views.push(ModelView {
            id: entry.id.into(),
            kind: ui_kind(entry.kind).into(),
            title: entry.title.into(),
            description: entry.description.into(),
            size: entry.files.iter().map(|file| file.size).sum(),
            languages: entry.languages.into(),
            speed: entry.speed.into(),
            quality: entry.quality.into(),
            license: entry.license.into(),
            license_note: entry.license_note.into(),
            source: ModelSource::Builtin,
            source_label: ModelSource::Builtin.label().into(),
            note: String::new(),
            needed,
            state: state.name().into(),
            pct: state.pct(),
            voices,
        });
    }
    for model in user_models() {
        let installed = model.root.is_dir();
        let active = match model.kind.as_str() {
            "stt" => active_stt.as_deref() == Some(model.id.as_str()),
            "tts" => active_tts.as_deref() == Some(model.id.as_str()),
            _ => false,
        };
        let state = model_state(installed, false, active, None);
        let voices = if model.kind == "tts" { speech_model::voices_from_files(model.family, &model.root) } else { Vec::new() };
        let languages = unique_languages(&voices);
        views.push(ModelView {
            id: model.id.clone(),
            kind: model.kind.clone(),
            title: model.title,
            description: format!("{} model you added from this PC.", model.family.label()),
            size: speech_model::folder_size(&model.root),
            languages,
            speed: "Unknown".into(),
            quality: "Unknown".into(),
            license: "See model files".into(),
            license_note: USER_MODEL_NOTE.into(),
            source: ModelSource::User,
            source_label: ModelSource::User.label().into(),
            note: USER_MODEL_NOTE.into(),
            needed: false,
            state: state.name().into(),
            pct: state.pct(),
            voices,
        });
    }
    views
}

#[tauri::command]
pub fn voice_groups(model_id: String) -> Result<Vec<VoiceGroupView>, String> {
    let known = downloads::entry(&model_id).is_some_and(|entry| entry.kind == "tts")
        || user_models().iter().any(|model| model.id == model_id && model.kind == "tts");
    if known {
        Ok(voice_groups_for(&model_id))
    } else {
        Err("Unknown voice model.".into())
    }
}

pub(crate) fn add_user_model_at(store: &Path, kind: &str, path: &Path, hashes: &[UserHash]) -> Result<UserModel, String> {
    let validated = speech_model::validate_user_model(kind, path, hashes)?;
    let canonical = validated.root.canonicalize().unwrap_or_else(|_| validated.root.clone());
    let mut hasher = Sha256::new();
    hasher.update(kind.as_bytes());
    hasher.update([0]);
    hasher.update(format!("{:?}", validated.family).as_bytes());
    hasher.update([0]);
    hasher.update(canonical.to_string_lossy().as_bytes());
    let digest: String = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    let model = UserModel {
        id: format!("user-{kind}-{}", &digest[..12]),
        kind: kind.into(),
        family: validated.family,
        root: validated.root,
        title: validated.title,
        hashes: hashes.to_vec(),
    };
    let mut models = load_user_models_from(store);
    if let Some(existing) = models.iter_mut().find(|existing| existing.id == model.id) {
        *existing = model.clone();
    } else {
        models.push(model.clone());
    }
    save_user_models_to(store, &models)?;
    Ok(model)
}

pub(crate) fn remove_user_model_at(store: &Path, id: &str, in_use: bool) -> Result<(), String> {
    if in_use {
        return Err("That model is in use. Choose another model before removing it.".into());
    }
    let mut models = load_user_models_from(store);
    let before = models.len();
    models.retain(|model| model.id != id);
    if models.len() == before {
        return Err("Unknown model.".into());
    }
    save_user_models_to(store, &models)
}

pub(crate) fn remove_model(id: &str) -> Result<(), String> {
    if user_model_by_id(id).is_some() {
        let in_use = active_stt_id().as_deref() == Some(id) || active_tts_id().as_deref() == Some(id);
        return remove_user_model_at(&user_models_path(), id, in_use);
    }
    let entry = downloads::entry(id).ok_or("Unknown model.")?;
    let in_use = match entry.kind {
        "stt" => active_stt_id().as_deref() == Some(id),
        "tts" => active_tts_id().as_deref() == Some(id),
        _ => false,
    };
    downloads::remove_downloaded_under(&downloads::models_root(), id, in_use)
}

pub(crate) fn use_model(id: &str) -> Result<(), String> {
    if let Some(entry) = downloads::entry(id) {
        if !downloads::is_installed(entry.id) {
            return Err("Download that model before using it.".into());
        }
        match entry.kind {
            "stt" => {
                let mut prefs = load();
                prefs.stt_model = id.into();
                prefs.stt_clean = prefs.stt_clean && id == "stt";
                save(&prefs)
            }
            "tts" => {
                let mut prefs = load();
                prefs.tts_model = id.into();
                let remembered = remembered_voice(&prefs, id).unwrap_or_default();
                remember_voice(&mut prefs, id, &remembered);
                save(&prefs)
            }
            _ => Ok(()),
        }
    } else if let Some(model) = user_model_by_id(id) {
        if !model.root.is_dir() {
            return Err("The model you added is no longer at its folder.".into());
        }
        let mut prefs = load();
        match model.kind.as_str() {
            "stt" => {
                prefs.stt_model = id.into();
                prefs.stt_clean = false;
            }
            "tts" => {
                prefs.tts_model = id.into();
                let remembered = remembered_voice(&prefs, id).unwrap_or_default();
                remember_voice(&mut prefs, id, &remembered);
            }
            _ => return Err("Unknown model kind.".into()),
        }
        save(&prefs)
    } else {
        Err("Unknown model.".into())
    }
}

#[tauri::command]
pub fn models_download(window: tauri::WebviewWindow, app: tauri::AppHandle, id: String) -> Result<Vec<ModelView>, String> {
    crate::require_window(&window, &["island"])?;
    if user_model_by_id(&id).is_some() {
        return Err("Models you add are already on this PC.".into());
    }
    downloads::start_download(&app, &id)?;
    Ok(models_list())
}

#[tauri::command]
pub fn models_stop(window: tauri::WebviewWindow, id: String) -> Result<Vec<ModelView>, String> {
    crate::require_window(&window, &["island"])?;
    downloads::stop_download(&id)?;
    Ok(models_list())
}

#[tauri::command]
pub fn models_use(window: tauri::WebviewWindow, id: String) -> Result<Vec<ModelView>, String> {
    crate::require_window(&window, &["island"])?;
    use_model(&id)?;
    Ok(models_list())
}

#[tauri::command]
pub fn models_remove(window: tauri::WebviewWindow, id: String) -> Result<Vec<ModelView>, String> {
    crate::require_window(&window, &["island"])?;
    remove_model(&id)?;
    Ok(models_list())
}

#[tauri::command]
pub async fn models_add_user(window: tauri::WebviewWindow, kind: String, path: String, hashes: Option<Vec<UserHash>>) -> Result<ModelView, String> {
    crate::require_window(&window, &["island"])?;
    let hashes = hashes.unwrap_or_default();
    let store = user_models_path();
    let model = tauri::async_runtime::spawn_blocking(move || add_user_model_at(&store, &kind, Path::new(&path), &hashes))
        .await
        .map_err(|error| error.to_string())??;
    models_list().into_iter().find(|view| view.id == model.id).ok_or_else(|| "The model was added but its list entry is unavailable.".into())
}

#[cfg(windows)]
fn choose_path(folder: bool) -> Result<Option<String>, String> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
            .map_err(|error| format!("File picker unavailable: {error}"))?;
        let mut options = dialog.GetOptions().map_err(|error| format!("File picker unavailable: {error}"))?;
        options |= FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST;
        if folder {
            options |= FOS_PICKFOLDERS;
        }
        dialog.SetOptions(options).map_err(|error| format!("File picker unavailable: {error}"))?;
        if let Err(error) = dialog.Show(None) {
            if error.code().0 as u32 == 0x8007_04C7 {
                return Ok(None);
            }
            return Err(format!("File picker failed: {error}"));
        }
        let item = dialog.GetResult().map_err(|error| format!("File picker failed: {error}"))?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(|error| format!("File picker failed: {error}"))?;
        let text = path.to_string().unwrap_or_default();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(text).filter(|value| !value.is_empty()))
    }
}

#[cfg(not(windows))]
fn choose_path(_folder: bool) -> Result<Option<String>, String> {
    Err("Choosing a model path is available on Windows only.".into())
}

#[tauri::command]
pub fn models_choose_file(window: tauri::WebviewWindow, folder: bool) -> Result<Option<String>, String> {
    crate::require_window(&window, &["island"])?;
    choose_path(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("charlie-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn voices_are_checked_per_model() {
        assert!(valid_voice("tts", "f2"));
        assert!(!valid_voice("tts", "af_heart"));
        assert!(valid_voice("tts-kokoro", "AF_HEART"));
        assert!(valid_voice("tts-piper-amy", "amy"));
        assert_eq!(normalize_voice("tts-kokoro", "missing"), "af_heart");
        assert_eq!(normalize_voice("tts", "m5"), "M5");
    }

    #[test]
    fn stt_trait_builtin_fluid_default() {
        let selected = default_stt_selection(&["stt-parakeet-v2", "stt"]);
        assert_eq!(selected.id, "stt");
        assert_eq!(selected.source, ModelSource::Builtin);
        assert_eq!(selected.family, ModelFamily::Parakeet);
        assert!(selected.title.starts_with("Fluid Speech Pro"));
        assert_eq!(default_stt_selection(&[]).id, "stt");
        assert_eq!(default_stt_selection(&["stt-parakeet-v2"]).id, "stt-parakeet-v2");
    }

    #[test]
    fn tts_trait_builtin_supertonic3_default() {
        let selected = default_tts_selection(&["tts-kokoro", "tts"]);
        assert_eq!(selected.id, "tts");
        assert_eq!(selected.source, ModelSource::Builtin);
        assert_eq!(selected.family, ModelFamily::Supertonic);
        assert!(selected.title.starts_with("Supertonic 3"));
        assert_eq!(default_tts_voice("tts"), "F2");
    }

    #[test]
    fn sources_are_builtin_and_user_only() {
        assert_eq!(ModelSource::ALL.len(), 2);
        assert_eq!(ModelSource::ALL.map(ModelSource::label), ["Built-in", "Model you add"]);
        assert_ne!(ModelSource::Builtin, ModelSource::User);
        assert_eq!(serde_json::to_string(&ModelSource::Builtin).unwrap(), "\"builtin\"");
        assert_eq!(serde_json::to_string(&ModelSource::User).unwrap(), "\"user\"");
    }

    #[test]
    fn user_model_unknown_family_refused() {
        let dir = temp_dir("user-unknown-family");
        let model_dir = dir.join("mystery-model");
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::write(model_dir.join("weights.bin"), b"not a known model").unwrap();
        let store = dir.join("user-models.json");
        let error = add_user_model_at(&store, "tts", &model_dir, &[]).unwrap_err();
        assert!(error.contains("Unknown model family"), "{error}");
        assert!(!store.exists(), "a refused model must not be saved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_model_hash_mismatch_fails_closed() {
        let dir = temp_dir("user-hash-mismatch");
        let model_dir = dir.join("my-piper");
        std::fs::create_dir_all(&model_dir).unwrap();
        let onnx = model_dir.join("en_US-test-medium.onnx");
        std::fs::write(&onnx, b"abc").unwrap();
        std::fs::write(model_dir.join("en_US-test-medium.onnx.json"), b"{}").unwrap();
        let store = dir.join("user-models.json");
        let bad = UserHash { file: "en_US-test-medium.onnx".into(), sha256: "0".repeat(64) };
        let error = add_user_model_at(&store, "tts", &model_dir, &[bad]).unwrap_err();
        assert!(error.contains("SHA-256"), "{error}");
        assert!(!store.exists(), "a model with a mismatched hash must not be saved");

        let good = UserHash { file: "en_US-test-medium.onnx".into(), sha256: speech_model::sha256_file(&onnx).unwrap() };
        let saved = add_user_model_at(&store, "tts", &model_dir, &[good]).unwrap();
        assert!(saved.id.starts_with("user-tts-"));
        assert!(store.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn model_state_transitions() {
        assert_eq!(model_state(false, false, false, None), ModelState::NotDownloaded);
        assert_eq!(model_state(false, false, false, Some(0)), ModelState::Downloading(0));
        assert_eq!(model_state(false, false, false, Some(37)), ModelState::Downloading(37));
        assert_eq!(model_state(true, false, false, None), ModelState::Downloaded);
        assert_eq!(model_state(true, false, true, None), ModelState::InUse);
        assert_eq!(model_state(true, true, false, None), ModelState::InUse);
        assert_eq!(ModelState::Downloading(50).name(), "downloading");
        assert_eq!(ModelState::Downloading(50).pct(), Some(50));
        assert_eq!(ModelState::NotDownloaded.name(), "not_downloaded");
        assert_eq!(ModelState::Downloaded.name(), "downloaded");
        assert_eq!(ModelState::InUse.name(), "in_use");
        assert_eq!(model_state(false, false, false, None), ModelState::NotDownloaded, "a stopped download returns to not downloaded");
        assert_eq!(model_state(true, false, false, None), ModelState::Downloaded, "a downloaded model stays until removed");
    }

    #[test]
    fn voice_remembered_per_model() {
        let mut prefs = VoiceModels { tts_model: "tts".into(), ..Default::default() };
        assert_eq!(remember_voice(&mut prefs, "tts", "f3"), "F3");
        assert_eq!(remember_voice(&mut prefs, "tts-kokoro", "af_bella"), "af_bella");
        assert_eq!(remembered_voice(&prefs, "tts").as_deref(), Some("F3"));
        assert_eq!(remembered_voice(&prefs, "tts-kokoro").as_deref(), Some("af_bella"));
        assert_eq!(prefs.tts_voice, "F3", "the legacy field keeps the current model's voice");

        let dir = temp_dir("voice-remembered");
        let path = dir.join("voice-models.json");
        save_to(&path, &prefs).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.voice_by_model.get("tts").map(String::as_str), Some("F3"));
        assert_eq!(loaded.voice_by_model.get("tts-kokoro").map(String::as_str), Some("af_bella"));
        assert_eq!(remembered_voice(&loaded, "tts-kokoro").as_deref(), Some("af_bella"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
