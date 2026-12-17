//! Chosen local speech models and voice, stored on this PC and resolved against the installed Downloads entries.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const FILE: &str = "voice-models.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct VoiceModels {
    pub stt_model: String,
    pub stt_clean: bool,
    pub tts_model: String,
    pub tts_voice: String,
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

pub(crate) fn load() -> VoiceModels {
    std::fs::read(path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save(prefs: &VoiceModels) -> Result<(), String> {
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(prefs).map_err(|error| error.to_string())?;
    std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &path).map_err(|error| error.to_string())
}

pub(crate) fn is_kind(id: &str, kind: &str) -> bool {
    crate::downloads::entry(id).is_some_and(|entry| entry.kind == kind)
}

pub(crate) fn installed_kind(kind: &str) -> Option<&'static str> {
    crate::downloads::catalog().iter().find(|entry| entry.kind == kind && crate::downloads::is_installed(entry.id)).map(|entry| entry.id)
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|value| value.trim().to_string()).filter(|value| !value.is_empty())
}

/// Catalog id of the active speech-to-text model, or the first installed one.
pub(crate) fn active_stt_id() -> Option<&'static str> {
    if let Some(id) = env_value("CHARLIE_STT_MODEL") {
        return crate::downloads::catalog().iter().find(|entry| entry.id == id && entry.kind == "stt" && crate::downloads::is_installed(entry.id)).map(|entry| entry.id);
    }
    let prefs = load();
    if is_kind(&prefs.stt_model, "stt") && crate::downloads::is_installed(&prefs.stt_model) {
        return crate::downloads::catalog().iter().find(|entry| entry.id == prefs.stt_model).map(|entry| entry.id);
    }
    installed_kind("stt")
}

/// Active speech-to-text model plus whether Fluid Speech Pro's Clean graphs should be used.
pub(crate) fn active_stt() -> (String, bool) {
    let id = active_stt_id().unwrap_or("stt");
    let clean = match env_value("CHARLIE_STT_CLEAN") {
        Some(value) => matches!(value.as_str(), "1" | "true" | "yes" | "on"),
        None => load().stt_clean,
    };
    (id.to_string(), clean && id == "stt")
}

pub(crate) fn tts_voices(id: &str) -> Vec<&'static str> {
    match id {
        "tts" | "tts-2" => vec!["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"],
        "tts-kokoro" => vec!["af_heart", "af_bella", "af_nicole", "af_sarah", "af_sky", "am_adam", "am_michael", "am_echo", "bf_emma", "bf_isabella", "bm_george"],
        "tts-piper-amy" => vec!["amy"],
        _ => Vec::new(),
    }
}

pub(crate) fn default_tts_voice(id: &str) -> String {
    match id {
        "tts-kokoro" => "af_heart".into(),
        "tts-piper-amy" => "amy".into(),
        _ => "F2".into(),
    }
}

#[cfg(test)]
pub(crate) fn valid_voice(id: &str, voice: &str) -> bool {
    tts_voices(id).iter().any(|v| v.eq_ignore_ascii_case(voice))
}

pub(crate) fn normalize_voice(id: &str, voice: &str) -> String {
    tts_voices(id).iter().find(|v| v.eq_ignore_ascii_case(voice.trim())).map(|v| (*v).to_string()).unwrap_or_else(|| default_tts_voice(id))
}

pub(crate) fn active_tts_id() -> Option<&'static str> {
    if let Some(id) = env_value("CHARLIE_TTS_MODEL") {
        return crate::downloads::catalog().iter().find(|entry| entry.id == id && entry.kind == "tts" && crate::downloads::is_installed(entry.id)).map(|entry| entry.id);
    }
    let prefs = load();
    if is_kind(&prefs.tts_model, "tts") && crate::downloads::is_installed(&prefs.tts_model) {
        return crate::downloads::catalog().iter().find(|entry| entry.id == prefs.tts_model).map(|entry| entry.id);
    }
    installed_kind("tts")
}

/// Active text-to-speech model and chosen voice.
pub(crate) fn active_tts() -> Option<(String, String)> {
    if let Some(id) = active_tts_id() {
        let prefs = load();
        let voice = env_value("CHARLIE_TTS_VOICE").unwrap_or(if is_kind(&prefs.tts_model, "tts") && prefs.tts_model == id { prefs.tts_voice.clone() } else { String::new() });
        let voice = normalize_voice(id, &voice);
        return Some((id.to_string(), voice));
    }
    // Legacy probe override: a Supertonic model folder with its license file.
    if std::env::var_os("CHARLIE_TTS_MODEL_ROOT").is_some_and(|root| PathBuf::from(root).join("LICENSE").is_file()) {
        return Some(("tts".into(), normalize_voice("tts", &load().tts_voice)));
    }
    None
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
    pub stt_installed: bool,
    pub tts_installed: bool,
}

fn choices(kind: &str) -> Vec<ModelChoiceView> {
    crate::downloads::catalog()
        .iter()
        .filter(|entry| entry.kind == kind)
        .map(|entry| ModelChoiceView { id: entry.id.into(), title: entry.title.into(), installed: crate::downloads::is_installed(entry.id) })
        .collect()
}

fn view(prefs: &VoiceModels) -> VoiceModelsView {
    let stt_installed = crate::downloads::installed_any("stt");
    let tts_installed = crate::downloads::installed_any("tts");
    let stt_model = if is_kind(&prefs.stt_model, "stt") && crate::downloads::is_installed(&prefs.stt_model) {
        prefs.stt_model.clone()
    } else {
        active_stt_id().unwrap_or(if is_kind(&prefs.stt_model, "stt") { prefs.stt_model.as_str() } else { "stt" }).to_string()
    };
    let tts_model = if is_kind(&prefs.tts_model, "tts") && crate::downloads::is_installed(&prefs.tts_model) {
        prefs.tts_model.clone()
    } else {
        active_tts_id().unwrap_or(if is_kind(&prefs.tts_model, "tts") { prefs.tts_model.as_str() } else { "tts" }).to_string()
    };
    let tts_voice = normalize_voice(&tts_model, &prefs.tts_voice);
    VoiceModelsView {
        voices: tts_voices(&tts_model).into_iter().map(str::to_string).collect(),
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
        return Err("Choose a speech-to-text model from Downloads.".into());
    }
    if !is_kind(&tts_model, "tts") {
        return Err("Choose a local voice model from Downloads.".into());
    }
    let clean = stt_clean && stt_model == "stt";
    let prefs = VoiceModels { stt_model, stt_clean: clean, tts_voice: normalize_voice(&tts_model, &tts_voice), tts_model };
    save(&prefs)?;
    Ok(view(&prefs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_are_checked_per_model() {
        assert!(valid_voice("tts", "f2"));
        assert!(!valid_voice("tts", "af_heart"));
        assert!(valid_voice("tts-kokoro", "AF_HEART"));
        assert!(valid_voice("tts-piper-amy", "amy"));
        assert_eq!(normalize_voice("tts-kokoro", "missing"), "af_heart");
        assert_eq!(normalize_voice("tts", "m5"), "M5");
    }
}
