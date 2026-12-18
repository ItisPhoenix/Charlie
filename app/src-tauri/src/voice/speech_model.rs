//! Model sources, families, validation, voice discovery and engine traits shared by local speech-to-text and voice.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub(crate) const USER_MODEL_NOTE: &str = "Added by you, not checked by Charlie.";
/// Built by `sherpa-onnx`; tests assert the catalogue row is hidden when this is false.
pub(crate) const WHISPER_LOADER_AVAILABLE: bool = true;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ModelSource {
    #[default]
    Builtin,
    User,
}

impl ModelSource {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 2] = [Self::Builtin, Self::User];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Builtin => "Built-in",
            Self::User => "Model you add",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ModelFamily {
    Parakeet,
    Supertonic,
    Kokoro,
    Piper,
    Whisper,
}

impl ModelFamily {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Parakeet => "Parakeet-style",
            Self::Supertonic => "Supertonic",
            Self::Kokoro => "Kokoro",
            Self::Piper => "Piper",
            Self::Whisper => "Whisper",
        }
    }

    pub(crate) const fn kind(self) -> &'static str {
        match self {
            Self::Parakeet | Self::Whisper => "stt",
            Self::Supertonic | Self::Kokoro | Self::Piper => "tts",
        }
    }
}

/// One speech-to-text engine: built-in catalogue entries and user-provided files.
pub(crate) trait SpeechToText: Send {
    fn model_id(&self) -> &str;
    fn source(&self) -> ModelSource;
    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String>;
}

/// One text-to-speech engine: built-in catalogue entries and user-provided files.
pub(crate) trait TextToSpeech {
    fn model_id(&self) -> &str;
    fn source(&self) -> ModelSource;
    fn sample_rate(&self) -> usize;
    fn synthesize_units(&mut self, text: &str, lang: &str) -> Result<Vec<crate::tts::SpokenUnit>, String>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct VoiceView {
    pub id: String,
    pub name: String,
    pub language: String,
    pub language_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct VoiceGroupView {
    pub name: String,
    pub language: String,
    pub language_name: String,
    pub voices: Vec<VoiceView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UserHash {
    pub file: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatedUserModel {
    pub family: ModelFamily,
    pub root: PathBuf,
    pub title: String,
}

#[derive(Clone, Debug)]
pub(crate) struct PiperPair {
    pub onnx: PathBuf,
    pub config: PathBuf,
}

#[derive(Clone, Debug)]
pub(crate) struct WhisperFiles {
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub tokens: PathBuf,
}

pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn root_files(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries.filter_map(|entry| entry.ok()).map(|entry| entry.path()).filter(|path| path.is_file()).collect();
    files.sort();
    files
}

pub(crate) fn piper_model_pairs(root: &Path) -> Vec<PiperPair> {
    root_files(root)
        .into_iter()
        .filter(|path| path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("onnx")))
        .filter_map(|onnx| {
            let mut config_name = onnx.file_name()?.to_os_string();
            config_name.push(".json");
            let config = root.join(config_name);
            config.is_file().then_some(PiperPair { onnx, config })
        })
        .collect()
}

pub(crate) fn whisper_files(root: &Path) -> Option<WhisperFiles> {
    let files = root_files(root);
    let find = |needle: &str, ext: &str| {
        files.iter().find(|path| {
            let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("").to_ascii_lowercase();
            name.contains(needle) && name.ends_with(ext)
        }).cloned()
    };
    Some(WhisperFiles {
        encoder: find("encoder", ".onnx")?,
        decoder: find("decoder", ".onnx")?,
        tokens: find("tokens", ".txt").or_else(|| find("token", ".txt"))?,
    })
}

/// Phoneme dictionary beside a model folder, falling back to a downloaded Charlie dictionary.
pub(crate) fn auxiliary_dict(root: &Path) -> PathBuf {
    let local = root.join("phoneme_dict.json");
    if local.is_file() {
        return local;
    }
    for id in ["tts-kokoro", "tts-piper-amy"] {
        if let Some(dir) = crate::downloads::model_dir(id) {
            let candidate = dir.join("phoneme_dict.json");
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    local
}

fn detect_family(root: &Path) -> Option<ModelFamily> {
    if root.join("voices").is_dir() || (root.join("onnx/model_quantized.onnx").is_file() && root.join("tokenizer.json").is_file()) {
        return Some(ModelFamily::Kokoro);
    }
    if root.join("voice_styles").is_dir() || root.join("onnx/tts.json").is_file() || root.join("onnx/text_encoder.onnx").is_file() && root.join("onnx/vector_estimator.onnx").is_file() {
        return Some(ModelFamily::Supertonic);
    }
    if !piper_model_pairs(root).is_empty() {
        return Some(ModelFamily::Piper);
    }
    if WHISPER_LOADER_AVAILABLE && whisper_files(root).is_some() {
        return Some(ModelFamily::Whisper);
    }
    if root.join("vocab.txt").is_file() && root_files(root).iter().any(|path| path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("onnx"))) {
        return Some(ModelFamily::Parakeet);
    }
    None
}

fn require_file(root: &Path, relative: &str, family: ModelFamily) -> Result<(), String> {
    if root.join(relative).is_file() {
        Ok(())
    } else {
        Err(format!("Incomplete {} model: missing {relative}.", family.label()))
    }
}

fn ensure_required(root: &Path, family: ModelFamily) -> Result<(), String> {
    match family {
        ModelFamily::Kokoro => {
            require_file(root, "onnx/model_quantized.onnx", family)?;
            require_file(root, "tokenizer.json", family)?;
            if voices_from_files(family, root).is_empty() {
                return Err("Incomplete Kokoro model: add its voices folder with .bin voice files.".into());
            }
        }
        ModelFamily::Supertonic => {
            for relative in ["onnx/duration_predictor.onnx", "onnx/text_encoder.onnx", "onnx/vector_estimator.onnx", "onnx/vocoder.onnx", "onnx/unicode_indexer.json", "onnx/tts.json"] {
                require_file(root, relative, family)?;
            }
            if voices_from_files(family, root).is_empty() {
                return Err("Incomplete Supertonic model: add its voice_styles folder with F/M voice JSON files.".into());
            }
        }
        ModelFamily::Piper => {
            if piper_model_pairs(root).is_empty() {
                return Err("Incomplete Piper model: need an .onnx voice file and its .onnx.json config.".into());
            }
        }
        ModelFamily::Parakeet => {
            for relative in ["vocab.txt", "encoder-model.int8.onnx", "decoder_joint-model.int8.onnx"] {
                require_file(root, relative, family)?;
            }
        }
        ModelFamily::Whisper => {
            if !WHISPER_LOADER_AVAILABLE {
                return Err("Whisper models are not available in this build.".into());
            }
            if whisper_files(root).is_none() {
                return Err("Incomplete Whisper model: need encoder, decoder and tokens files.".into());
            }
        }
    }
    Ok(())
}

fn resolve_root(path: &Path) -> Result<PathBuf, String> {
    if !path.exists() {
        return Err(format!("Model path does not exist: {}", path.display()));
    }
    if path.is_dir() {
        return Ok(path.to_path_buf());
    }
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err(format!("Model folder does not exist: {}", parent.display()));
    }
    Ok(parent.to_path_buf())
}

pub(crate) fn validate_user_model(kind: &str, path: &Path, hashes: &[UserHash]) -> Result<ValidatedUserModel, String> {
    let root = resolve_root(path)?;
    let family = detect_family(&root).ok_or_else(|| {
        "Unknown model family: Charlie can only load Parakeet-style speech-to-text models, Kokoro voices, Piper voices, and Supertonic voices.".to_string()
    })?;
    if family.kind() != kind {
        return Err(format!("Unknown {} model family: {} is a {} model.", kind, family.label(), family.kind()));
    }
    if family == ModelFamily::Whisper && !WHISPER_LOADER_AVAILABLE {
        return Err("Whisper models are not available in this build.".into());
    }
    ensure_required(&root, family)?;
    verify_user_hashes(&root, hashes)?;
    let title = root.file_name().and_then(|name| name.to_str()).map(str::trim).filter(|name| !name.is_empty()).unwrap_or(family.label()).to_string();
    Ok(ValidatedUserModel { family, root, title })
}

pub(crate) fn verify_user_hashes(root: &Path, hashes: &[UserHash]) -> Result<(), String> {
    for hash in hashes {
        let relative = Path::new(hash.file.trim());
        if hash.file.trim().is_empty() || relative.is_absolute() || relative.components().any(|component| !matches!(component, Component::Normal(_))) {
            return Err("Hash entries must name a file inside the model folder.".into());
        }
        let expected = hash.sha256.trim().to_ascii_lowercase();
        if expected.len() != 64 || !expected.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(format!("SHA-256 hash for {} must be 64 hexadecimal characters.", hash.file));
        }
        let path = root.join(relative);
        if !path.is_file() {
            return Err(format!("Cannot verify {}: model file is missing.", hash.file));
        }
        if sha256_file(&path)? != expected {
            return Err(format!("SHA-256 mismatch for {}; refused to use this model.", hash.file));
        }
    }
    Ok(())
}

pub(crate) fn folder_size(root: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                folder_size(&path)
            } else {
                entry.metadata().map(|meta| meta.len()).unwrap_or(0)
            }
        })
        .sum()
}

fn title_words(text: &str) -> String {
    text.split(|ch: char| ch == '_' || ch == '-' || ch.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn supertonic_groups(root: &Path) -> Vec<VoiceGroupView> {
    let mut entries: Vec<(char, u32, String)> = Vec::new();
    if let Ok(dir) = std::fs::read_dir(root.join("voice_styles")) {
        for entry in dir.filter_map(Result::ok) {
            let path = entry.path();
            if !path.is_file() || !path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
                continue;
            }
            let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("").trim().to_ascii_uppercase();
            let mut chars = stem.chars();
            let Some(kind) = chars.next() else { continue };
            if !matches!(kind, 'F' | 'M') {
                continue;
            }
            let digits: String = chars.collect();
            if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit()) {
                continue;
            }
            let Ok(number) = digits.parse::<u32>() else { continue };
            entries.push((kind, number, stem));
        }
    }
    entries.sort_by_key(|(kind, number, _)| (if *kind == 'F' { 0 } else { 1 }, *number));
    let mut women = Vec::new();
    let mut men = Vec::new();
    for (kind, number, stem) in entries {
        let gender = if kind == 'F' { "Female" } else { "Male" };
        let voice = VoiceView {
            id: stem.clone(),
            name: format!("{gender} {number} ({stem})"),
            language: "multi".into(),
            language_name: "31 languages".into(),
        };
        if kind == 'F' {
            women.push(voice);
        } else {
            men.push(voice);
        }
    }
    let mut groups = Vec::new();
    if !women.is_empty() {
        groups.push(VoiceGroupView { name: "Women".into(), language: "multi".into(), language_name: "31 languages".into(), voices: women });
    }
    if !men.is_empty() {
        groups.push(VoiceGroupView { name: "Men".into(), language: "multi".into(), language_name: "31 languages".into(), voices: men });
    }
    groups
}

fn kokoro_language(prefix: char) -> (&'static str, &'static str) {
    match prefix {
        'a' => ("en-US", "English (US)"),
        'b' => ("en-GB", "English (UK)"),
        'e' => ("es", "Spanish"),
        'f' => ("fr", "French"),
        'h' => ("hi", "Hindi"),
        'i' => ("it", "Italian"),
        'j' => ("ja", "Japanese"),
        'p' => ("pt-BR", "Portuguese (Brazil)"),
        'z' => ("zh", "Chinese"),
        _ => ("und", "Other"),
    }
}

fn language_order(language: &str) -> u8 {
    match language {
        "en-US" => 0,
        "en-GB" => 1,
        "es" => 2,
        "fr" => 3,
        "hi" => 4,
        "it" => 5,
        "ja" => 6,
        "pt-BR" => 7,
        "zh" => 8,
        _ => 9,
    }
}

fn kokoro_groups(root: &Path) -> Vec<VoiceGroupView> {
    let mut ids: Vec<String> = std::fs::read_dir(root.join("voices"))
        .map(|dir| {
            dir.filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_file() && path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("bin")))
                .filter_map(|path| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    ids.dedup();
    let mut groups: BTreeMap<(u8, u8, String), VoiceGroupView> = BTreeMap::new();
    for id in ids {
        let lower = id.to_ascii_lowercase();
        let (prefix, tail) = lower.split_once('_').unwrap_or((lower.as_str(), ""));
        let mut chars = prefix.chars();
        let language_key = chars.next().unwrap_or('?');
        let gender_key = chars.next().unwrap_or('?');
        let (language, language_name) = kokoro_language(language_key);
        let (gender_order, gender_name) = match gender_key {
            'f' => (0u8, "Women"),
            'm' => (1u8, "Men"),
            _ => (2u8, "Voices"),
        };
        let group_name = format!("{language_name} — {gender_name}");
        let name = if tail.is_empty() { title_words(&id) } else { title_words(tail) };
        let voice = VoiceView { id: id.clone(), name, language: language.into(), language_name: language_name.into() };
        let key = (language_order(language), gender_order, group_name.clone());
        groups
            .entry(key)
            .or_insert_with(|| VoiceGroupView { name: group_name, language: language.into(), language_name: language_name.into(), voices: Vec::new() })
            .voices
            .push(voice);
    }
    groups.into_values().collect()
}

fn locale_language(locale: &str) -> (String, String) {
    let normalized = locale.replace('_', "-");
    let name = match normalized.as_str() {
        "en-US" => "English (US)",
        "en-GB" => "English (UK)",
        "de-DE" => "German",
        "es-ES" => "Spanish",
        "fr-FR" => "French",
        "it-IT" => "Italian",
        "pt-BR" => "Portuguese (Brazil)",
        "pt-PT" => "Portuguese (Portugal)",
        "ru-RU" => "Russian",
        "nl-NL" => "Dutch",
        "pl-PL" => "Polish",
        "zh-CN" => "Chinese",
        "ja-JP" => "Japanese",
        "ko-KR" => "Korean",
        _ => return (normalized.clone(), normalized),
    };
    (normalized, name.to_string())
}

fn piper_voice_identity(stem: &str) -> (String, String, String, String) {
    let parts: Vec<&str> = stem.split('-').collect();
    if parts.len() >= 3 {
        let id = parts[1].trim().to_ascii_lowercase();
        let name = title_words(parts[1]);
        let (language, language_name) = locale_language(parts[0]);
        if !id.is_empty() && !name.is_empty() {
            return (id, name, language, language_name);
        }
    }
    (stem.to_string(), title_words(stem), "und".into(), "Other".into())
}

fn piper_groups(root: &Path) -> Vec<VoiceGroupView> {
    let mut groups: BTreeMap<(u8, String), VoiceGroupView> = BTreeMap::new();
    for pair in piper_model_pairs(root) {
        let stem = pair.onnx.file_stem().and_then(|stem| stem.to_str()).unwrap_or("");
        let (id, name, language, language_name) = piper_voice_identity(stem);
        let key = (language_order(&language), language.clone());
        let voice = VoiceView { id, name, language: language.clone(), language_name: language_name.clone() };
        let group = groups
            .entry(key)
            .or_insert_with(|| VoiceGroupView { name: language_name.clone(), language, language_name, voices: Vec::new() });
        if !group.voices.iter().any(|existing| existing.id == voice.id) {
            group.voices.push(voice);
        }
    }
    for group in groups.values_mut() {
        group.voices.sort_by(|a, b| a.id.cmp(&b.id));
    }
    groups.into_values().collect()
}

/// Voices are always discovered from the model files; no fixed voice list is consulted.
pub(crate) fn voices_from_files(family: ModelFamily, root: &Path) -> Vec<VoiceGroupView> {
    if !root.is_dir() {
        return Vec::new();
    }
    match family {
        ModelFamily::Supertonic => supertonic_groups(root),
        ModelFamily::Kokoro => kokoro_groups(root),
        ModelFamily::Piper => piper_groups(root),
        ModelFamily::Parakeet | ModelFamily::Whisper => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_voice_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("charlie-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn voices_read_from_kokoro_files() {
        let dir = temp_voice_dir("kokoro-voices");
        let voices = dir.join("voices");
        std::fs::create_dir_all(&voices).unwrap();
        for name in ["af_bella.bin", "af_heart.bin", "am_adam.bin", "bf_emma.bin", "bm_george.bin"] {
            std::fs::write(voices.join(name), b"voice").unwrap();
        }
        let groups = voices_from_files(ModelFamily::Kokoro, &dir);
        let names: Vec<&str> = groups.iter().map(|group| group.name.as_str()).collect();
        assert_eq!(names, vec!["English (US) — Women", "English (US) — Men", "English (UK) — Women", "English (UK) — Men"]);
        assert_eq!(groups[0].language, "en-US");
        assert_eq!(groups[0].language_name, "English (US)");
        let ids: Vec<&str> = groups[0].voices.iter().map(|voice| voice.id.as_str()).collect();
        assert_eq!(ids, vec!["af_bella", "af_heart"], "voices come from the files that exist");
        assert_eq!(groups[0].voices[0].name, "Bella");
        assert_eq!(groups[0].voices[1].name, "Heart");
        assert_eq!(groups[1].voices[0].name, "Adam");
        assert_eq!(groups[2].language, "en-GB");
        assert_eq!(groups[2].voices[0].name, "Emma");
        assert_eq!(groups[3].voices[0].name, "George");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn voices_read_from_supertonic() {
        let dir = temp_voice_dir("supertonic-voices");
        let styles = dir.join("voice_styles");
        std::fs::create_dir_all(&styles).unwrap();
        for name in ["F2.json", "F1.json", "M2.json", "M1.json"] {
            std::fs::write(styles.join(name), b"{}").unwrap();
        }
        let groups = voices_from_files(ModelFamily::Supertonic, &dir);
        assert_eq!(groups.len(), 2);
        assert_eq!((groups[0].name.as_str(), groups[0].language.as_str()), ("Women", "multi"));
        assert_eq!((groups[1].name.as_str(), groups[1].language.as_str()), ("Men", "multi"));
        let women: Vec<(&str, &str)> = groups[0].voices.iter().map(|voice| (voice.id.as_str(), voice.name.as_str())).collect();
        assert_eq!(women, vec![("F1", "Female 1 (F1)"), ("F2", "Female 2 (F2)")]);
        let men: Vec<(&str, &str)> = groups[1].voices.iter().map(|voice| (voice.id.as_str(), voice.name.as_str())).collect();
        assert_eq!(men, vec![("M1", "Male 1 (M1)"), ("M2", "Male 2 (M2)")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_voice_model_reports_single() {
        let dir = temp_voice_dir("piper-single");
        std::fs::write(dir.join("en_US-amy-medium.onnx"), b"model").unwrap();
        std::fs::write(dir.join("en_US-amy-medium.onnx.json"), b"{}").unwrap();
        let groups = voices_from_files(ModelFamily::Piper, &dir);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].voices.len(), 1, "a Piper model reports its single speaker");
        let voice = &groups[0].voices[0];
        assert_eq!((voice.id.as_str(), voice.name.as_str()), ("amy", "Amy"));
        assert_eq!((voice.language.as_str(), voice.language_name.as_str()), ("en-US", "English (US)"));
        assert_eq!(groups[0].name, "English (US)");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
