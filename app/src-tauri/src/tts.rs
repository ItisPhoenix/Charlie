//! Supertonic 3 local text-to-speech over the shared ONNX Runtime; every asset is SHA-256 verified before a session opens.


use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

pub const SAMPLE_RATE: usize = 44_100;
/// More denoising steps and natural (1.0) speed than the reference CLI demo.
/// Measured first-audio stays within the approved budget; owner found the
/// faster 8-step sample cartoonish.
pub const DEFAULT_TOTAL_STEP: usize = 16;
pub const DEFAULT_SPEED: f32 = 0.9;
pub const DEFAULT_SILENCE_S: f32 = 0.3;
pub const MAX_UNIT_CHARS: usize = 300;

/// Official Supertonic 3 language codes. `hi` (Hindi) is supported; `na` is the
/// documented neutral fallback and is never used to mislabel a known language.
pub const AVAILABLE_LANGS: &[&str] = &[
    "en", "ko", "ja", "ar", "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hi", "hr", "hu",
    "id", "it", "lt", "lv", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi", "na",
];

pub fn is_valid_lang(lang: &str) -> bool {
    AVAILABLE_LANGS.contains(&lang)
}

/// Documented experimental tags only. They are rendered as natural pauses in
/// captions and may be ignored by the model; no emotional control is claimed.
pub const EXPERIMENTAL_TAGS: [&str; 3] = ["<laugh>", "<sigh>", "<breath>"];

// ---------------------------------------------------------------------------
// Pinned assets. Digests come from ASSETS-SHA256.txt; F2 and the unused presets
// were computed from the same pinned files and recorded here (the handoff
// manifest lists only M1/F1). A mismatch is a hard failure, never a fallback.
// ---------------------------------------------------------------------------

const HASH_TEXT_ENCODER: &str = "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff";
const HASH_DURATION_PREDICTOR: &str =
    "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db";
const HASH_VECTOR_ESTIMATOR: &str =
    "883ac868ea0275ef0e991524dc64f16b3c0376efd7c320af6b53f5b780d7c61c";
const HASH_VOCODER: &str = "085de76dd8e8d5836d6ca66826601f615939218f90e519f70ee8a36ed2a4c4ba";
const HASH_INDEXER: &str = "9bf7346e43883a81f8645c81224f786d43c5b57f3641f6e7671a7d6c493cb24f";
const HASH_TTS_JSON: &str = "42078d3aef1cd43ab43021f3c54f47d2d75ceb4e75f627f118890128b06a0d09";
const HASH_LICENSE: &str = "0d944a9110fed9a9602d60e0423a272903e7bd21ab060490774efc77c2275e9f";

// Supertonic 2 (compact) pinned assets.
const HASH2_DURATION: &str = "6d556b3691165c364be91dc0bd894656b5949f5acd2750d8ec2f954010845011";
const HASH2_TEXT_ENCODER: &str = "dd5f535ed629f7df86071043e15f541ce1b2ab7f1bdbce4c7892b307bca79fa3";
const HASH2_VECTOR: &str = "105e9d66fd8756876b210a6b4aa03fc393b1eaca3a8dadcc8d9a3bc785c86a35";
const HASH2_VOCODER: &str = "19bd51f47a186069c752403518a40f7ea4c647455056d2511f7249691ecddf7c";
const HASH2_INDEXER: &str = "b7662a73a0703f43b97c0f2e089f8e8325e26f5d841aca393b5a54c509c92df1";
const HASH2_TTS_JSON: &str = "ee531d9af9b80438a2ed703e22155ee6c83b12595ab22fd3bb6de94c7502fe96";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupertonicFamily {
    V3,
    V2,
}

impl SupertonicFamily {
    fn model_id(self) -> &'static str {
        match self {
            Self::V3 => "tts",
            Self::V2 => "tts-2",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoicePreset {
    F1,
    F2,
    F3,
    F4,
    F5,
    M1,
    M2,
    M3,
    M4,
    M5,
}

impl VoicePreset {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_uppercase().as_str() {
            "F1" => Ok(Self::F1),
            "F2" => Ok(Self::F2),
            "F3" => Ok(Self::F3),
            "F4" => Ok(Self::F4),
            "F5" => Ok(Self::F5),
            "M1" => Ok(Self::M1),
            "M2" => Ok(Self::M2),
            "M3" => Ok(Self::M3),
            "M4" => Ok(Self::M4),
            "M5" => Ok(Self::M5),
            other => Err(format!("unknown Supertonic voice preset: {other}")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::M1 => "M1",
            Self::M2 => "M2",
            Self::M3 => "M3",
            Self::M4 => "M4",
            Self::M5 => "M5",
        }
    }

    pub fn sha256(self) -> &'static str {
        match self {
            Self::F1 => "bbdec6ee00231c2c742ad05483df5334cab3b52fda3ba38e6a07059c4563dbc2",
            Self::F2 => "7c722c6a72707b1a77f035d67f0d1351ba187738e06f7683e8c72b1df3477fc6",
            Self::F3 => "12f6ef2573baa2defa1128069cb59f203e3ab67c92af77b42df8a0e3a2f7c6ab",
            Self::F4 => "c2fa764c1225a76dfc3e2c73e8aa4f70d9ee48793860eb34c295fff01c2e032b",
            Self::F5 => "45966e73316415626cf41a7d1c6f3b4c70dbc1ba2bee5c1978ef0ce33244fc8d",
            Self::M1 => "e35604687f5d23694b8e91593a93eec0e4eca6c0b02bb8ed69139ab2ea6b0a5b",
            Self::M2 => "b76cbf62bac707c710cf0ae5aba5e31eea1a6339a9734bfae33ab98499534a50",
            Self::M3 => "ea1ac35ccb91b0d7ecad533a2fbd0eec10c91513d8951e3b25fbba99954e159b",
            Self::M4 => "ca8eefad4fcd989c9379032ff3e50738adc547eeb5e221b82593a6d7b3bac303",
            Self::M5 => "dd22b92740314321f8ae11c5e87f8dd60d060f15dd3a632b5adf77f471f77af2",
        }
    }
}

impl Default for VoicePreset {
    fn default() -> Self {
        Self::F2
    }
}

fn file_digest(path: &Path) -> Result<String, String> {
    let mut file =
        File::open(path).map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn voice_sha256_v2(voice: VoicePreset) -> &'static str {
    match voice {
        VoicePreset::F1 => "6106950ebeb8a5da29ea22075f605db659cd07dbc288a68292543d9129aa250f",
        VoicePreset::F2 => "8b97feb16d79ac0447136796708feac5f83dbabe92a5be1168212653c38729ae",
        VoicePreset::F3 => "7eda5bccb4e6eb7f228fa182462d5fcf982d77628234603599027f0734d70c29",
        VoicePreset::F4 => "e056fc2bee393edc8bff761eb28f33fb461e8dad828c3b05348a010ac1b7bb79",
        VoicePreset::F5 => "ce7645ad7e3c13cca04e0d62bf890ef9ac401988005ba8f5e9c9b59257bc6931",
        VoicePreset::M1 => "a04c823cbda6dd1c7de131ec68fea83bbb70d7f29d61623304eb871e3b83b5a1",
        VoicePreset::M2 => "7ddd07bf873a3fd67d09ef4e8293b486beb658158b47e371166198e4c6926072",
        VoicePreset::M3 => "e8e77a56459e4dc8cdfeb88e6f778dc9a0adf22e1184414f4b0e82a5d1edbe72",
        VoicePreset::M4 => "95322725e4d25d9ed4e7dcccbf0f3726b0e9a2471d876b7942373218dbd30174",
        VoicePreset::M5 => "be52f82327da63ff18481ce2dd8060c7df432e0168d748745ef3e21b92d706a5",
    }
}

/// Verify every consumed asset before a session is created. Any mismatch or
/// missing file is fatal: no download, no alternate asset, no silent substitution.
pub fn verify_assets(root: &Path, voice: VoicePreset) -> Result<(), String> {
    verify_assets_for("tts", root, voice)
}

pub fn verify_assets_for(model_id: &str, root: &Path, voice: VoicePreset) -> Result<(), String> {
    let v2 = model_id == "tts-2";
    let checks: [(&str, &str); 7] = if v2 {
        [
            ("onnx/text_encoder.onnx", HASH2_TEXT_ENCODER),
            ("onnx/duration_predictor.onnx", HASH2_DURATION),
            ("onnx/vector_estimator.onnx", HASH2_VECTOR),
            ("onnx/vocoder.onnx", HASH2_VOCODER),
            ("onnx/unicode_indexer.json", HASH2_INDEXER),
            ("onnx/tts.json", HASH2_TTS_JSON),
            ("LICENSE", HASH_LICENSE),
        ]
    } else {
        [
            ("onnx/text_encoder.onnx", HASH_TEXT_ENCODER),
            ("onnx/duration_predictor.onnx", HASH_DURATION_PREDICTOR),
            ("onnx/vector_estimator.onnx", HASH_VECTOR_ESTIMATOR),
            ("onnx/vocoder.onnx", HASH_VOCODER),
            ("onnx/unicode_indexer.json", HASH_INDEXER),
            ("onnx/tts.json", HASH_TTS_JSON),
            ("LICENSE", HASH_LICENSE),
        ]
    };
    for (relative, expected) in checks {
        let actual = file_digest(&root.join(relative))?;
        if actual != expected {
            return Err(format!(
                "pinned Supertonic asset {relative} failed SHA-256 verification"
            ));
        }
    }
    let voice_file = format!("voice_styles/{}.json", voice.as_str());
    let actual = file_digest(&root.join(&voice_file))?;
    let expected = if v2 { voice_sha256_v2(voice) } else { voice.sha256() };
    if actual != expected {
        return Err(format!(
            "pinned Supertonic voice {voice_file} failed SHA-256 verification"
        ));
    }
    Ok(())
}

pub fn presets_at(root: &Path) -> Vec<String> {
    [
        VoicePreset::F1,
        VoicePreset::F2,
        VoicePreset::F3,
        VoicePreset::F4,
        VoicePreset::F5,
        VoicePreset::M1,
        VoicePreset::M2,
        VoicePreset::M3,
        VoicePreset::M4,
        VoicePreset::M5,
    ]
    .into_iter()
    .filter(|voice| {
        file_digest(&root.join(format!("voice_styles/{}.json", voice.as_str())))
            .is_ok_and(|digest| digest == voice.sha256())
    })
    .map(|voice| voice.as_str().to_owned())
    .collect()
}

/// Model folder: env override when set, else the Downloads install folder.
pub fn model_root() -> PathBuf {
    std::env::var_os("CHARLIE_TTS_MODEL_ROOT")
        .map(PathBuf::from)
        .filter(|root| root.join("LICENSE").is_file())
        .unwrap_or_else(|| crate::downloads::model_dir("tts").unwrap_or_default())
}

pub(crate) fn ready() -> bool {
    crate::voice_models::active_tts().is_some()
}

#[derive(Debug, Clone)]
pub struct SynthesizedSpeech {
    pub rate: usize,
    pub units: Vec<SpokenUnit>,
}

enum Engine {
    Supertonic(SupertonicEngine),
    Kokoro(crate::tts_kokoro::KokoroEngine),
    Piper(crate::tts_piper::PiperEngine),
}

impl Engine {
    fn synthesize_units(&mut self, text: &str, lang: &str) -> Result<Vec<SpokenUnit>, String> {
        match self {
            Self::Supertonic(engine) => engine.synthesize_units(text, lang),
            Self::Kokoro(engine) => engine.synthesize_units(text, lang),
            Self::Piper(engine) => engine.synthesize_units(text, lang),
        }
    }

    fn rate(&self) -> usize {
        match self {
            Self::Supertonic(engine) => engine.sample_rate,
            Self::Kokoro(engine) => engine.sample_rate,
            Self::Piper(engine) => engine.sample_rate,
        }
    }
}

static ENGINE: std::sync::Mutex<Option<(String, Engine)>> = std::sync::Mutex::new(None);

/// Loads the chosen verified engine once per process and synthesizes one reply's units.
pub(crate) fn synthesize_units(text: &str, lang: &str) -> Result<SynthesizedSpeech, String> {
    let (model_id, voice) = crate::voice_models::active_tts().ok_or("Local voice is not installed. Download a voice model in Settings → Downloads.")?;
    let legacy_root = std::env::var_os("CHARLIE_TTS_MODEL_ROOT").map(PathBuf::from).filter(|root| root.join("LICENSE").is_file());
    let root = match (&legacy_root, model_id.as_str()) {
        (Some(root), "tts") => root.clone(),
        _ => crate::downloads::model_dir(&model_id).ok_or("Unknown local voice model.")?,
    };
    let key = format!("{model_id}|{voice}|{}|{}", root.display(), legacy_root.is_some());
    let mut guard = crate::lock_recovering(&ENGINE);
    let reload = guard.as_ref().is_none_or(|(current, _)| current != &key);
    if reload {
        let env = crate::downloads::ort_environment()?;
        let engine = match model_id.as_str() {
            "tts" | "tts-2" => {
                let family = if model_id == "tts-2" { SupertonicFamily::V2 } else { SupertonicFamily::V3 };
                let preset = VoicePreset::parse(&voice)?;
                let mut config = TtsConfig::new(root, preset);
                config.family = family;
                Engine::Supertonic(SupertonicEngine::load(&env, config)?)
            }
            "tts-kokoro" => Engine::Kokoro(crate::tts_kokoro::KokoroEngine::load(&env, &root, &voice)?),
            "tts-piper-amy" => Engine::Piper(crate::tts_piper::PiperEngine::load(&env, &root)?),
            other => return Err(format!("Unknown local voice model {other}.")),
        };
        *guard = Some((key, engine));
    }
    let (_, engine) = guard.as_mut().expect("engine loaded");
    let units = engine.synthesize_units(text, lang)?;
    Ok(SynthesizedSpeech { rate: engine.rate(), units })
}

// ---------------------------------------------------------------------------
// Config / style / text processing
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Config {
    ae: AeConfig,
    ttl: TtlConfig,
}

#[derive(Debug, Deserialize)]
struct AeConfig {
    sample_rate: i32,
    base_chunk_size: i32,
}

#[derive(Debug, Deserialize)]
struct TtlConfig {
    #[serde(rename = "chunk_compress_factor")]
    chunk_compress: i32,
    latent_dim: i32,
}

#[derive(Debug, Deserialize)]
struct VoiceStyleData {
    #[serde(rename = "style_ttl")]
    style_ttl: StyleComponent,
    #[serde(rename = "style_dp")]
    style_dp: StyleComponent,
}

#[derive(Debug, Deserialize)]
struct StyleComponent {
    data: Vec<Vec<Vec<f32>>>,
    dims: Vec<usize>,
}

#[derive(Clone, Debug)]
struct Style {
    ttl: (Vec<usize>, Vec<f32>),
    dp: (Vec<usize>, Vec<f32>),
}

fn load_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("invalid JSON at {}: {error}", path.display()))
}

fn flatten_component(
    component: &StyleComponent,
    name: &str,
) -> Result<(Vec<usize>, Vec<f32>), String> {
    if component.dims.len() != 3 {
        return Err(format!("{name} style dims must be rank 3"));
    }
    let mut flat = Vec::new();
    for batch in &component.data {
        for row in batch {
            flat.extend_from_slice(row);
        }
    }
    if flat.len() != component.dims[0] * component.dims[1] * component.dims[2] {
        return Err(format!("{name} style data does not match dims"));
    }
    Ok((component.dims.clone(), flat))
}

fn load_style(root: &Path, voice: VoicePreset) -> Result<Style, String> {
    let path = root.join(format!("voice_styles/{}.json", voice.as_str()));
    let data: VoiceStyleData = load_json(&path)?;
    Ok(Style {
        ttl: flatten_component(&data.style_ttl, "style_ttl")?,
        dp: flatten_component(&data.style_dp, "style_dp")?,
    })
}

/// Deterministic normal noise (Box-Muller over a xorshift64 state). The model
/// denoises from random latents; a reproducible seed keeps tests and first-audio
/// measurements stable without adding a random-number dependency.
struct Noise {
    state: u64,
}

impl Noise {
    fn new() -> Self {
        Self {
            state: 0x243F_6A88_85A3_08D3,
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    fn normal(&mut self) -> f32 {
        let u1 = ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64);
        let u2 = ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64);
        let u1 = u1.max(f64::MIN_POSITIVE);
        ((-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()) as f32
    }
}

fn length_mask(lengths: &[usize], max_len: usize) -> Vec<f32> {
    let mut mask = vec![0.0f32; lengths.len() * max_len];
    for (row, &len) in lengths.iter().enumerate() {
        for column in 0..len.min(max_len) {
            mask[row * max_len + column] = 1.0;
        }
    }
    mask
}

#[derive(Debug)]
struct Latent {
    shape: Vec<usize>,
    data: Vec<f32>,
    mask: Vec<f32>,
}

fn sample_latent(
    duration: &[f32],
    sample_rate: i32,
    base_chunk: i32,
    compress: i32,
    latent_dim: i32,
) -> Latent {
    let bsz = duration.len();
    let chunk = (base_chunk * compress).max(1) as usize;
    let dim = (latent_dim * compress).max(1) as usize;
    let wav_lengths: Vec<usize> = duration
        .iter()
        .map(|&seconds| (seconds.max(0.0) * sample_rate as f32) as usize)
        .collect();
    let max_wav = wav_lengths.iter().copied().max().unwrap_or(0);
    let latent_len = max_wav.div_ceil(chunk).max(1);
    let mut noise = Noise::new();
    let mut data = vec![0.0f32; bsz * dim * latent_len];
    for value in data.iter_mut() {
        *value = noise.normal();
    }
    let lengths: Vec<usize> = wav_lengths.iter().map(|&len| len.div_ceil(chunk)).collect();
    let mask = length_mask(&lengths, latent_len);
    for batch in 0..bsz {
        for d in 0..dim {
            for t in 0..latent_len {
                data[batch * dim * latent_len + d * latent_len + t] *= mask[batch * latent_len + t];
            }
        }
    }
    Latent {
        shape: vec![bsz, dim, latent_len],
        data,
        mask,
    }
}

/// Fold documented experimental tags into natural caption text. The model may
/// ignore them; captions never expose raw tags.
pub fn caption_text(text: &str) -> String {
    let mut cleaned = text.to_string();
    for tag in EXPERIMENTAL_TAGS {
        let label = match tag {
            "<laugh>" => "laughing",
            "<sigh>" => "sighing",
            _ => "taking a breath",
        };
        cleaned = cleaned.replace(tag, &format!(" ({label}) "));
    }
    collapse_whitespace(&cleaned)
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// Official reference preprocessing, ported without the regex dependency.
pub fn preprocess_text(text: &str, lang: &str) -> Result<String, String> {
    if !is_valid_lang(lang) {
        return Err(format!("invalid language: {lang}"));
    }
    let normalized: String = text.nfkd().collect();
    let mut out = String::new();
    for ch in normalized.chars() {
        let code = ch as u32;
        let emoji = (0x1F600..=0x1F64F).contains(&code)
            || (0x1F300..=0x1F5FF).contains(&code)
            || (0x1F680..=0x1F6FF).contains(&code)
            || (0x1F700..=0x1F77F).contains(&code)
            || (0x1F780..=0x1F7FF).contains(&code)
            || (0x1F800..=0x1F8FF).contains(&code)
            || (0x1F900..=0x1F9FF).contains(&code)
            || (0x1FA00..=0x1FA6F).contains(&code)
            || (0x1FA70..=0x1FAFF).contains(&code)
            || (0x2600..=0x26FF).contains(&code)
            || (0x2700..=0x27BF).contains(&code)
            || (0x1F1E6..=0x1F1FF).contains(&code)
            || matches!(ch, '♥' | '☆' | '♡' | '©' | '\\');
        if emoji {
            continue;
        }
        let mapped = match ch {
            '–' | '‑' | '—' => '-',
            '_' | '[' | ']' | '|' | '/' | '#' | '→' | '←' => ' ',
            '\u{201C}' | '\u{201D}' | '\u{2018}' | '\u{2019}' | '´' | '`' => '\'',
            _ => ch,
        };
        out.push(mapped);
    }
    let replacements = [
        ("@", " at "),
        ("e.g.,", "for example, "),
        ("i.e.,", "that is, "),
    ];
    for (from, to) in replacements {
        out = out.replace(from, to);
    }
    for punctuation in [',', '.', '!', '?', ';', ':', '\''] {
        out = out.replace(&format!(" {punctuation}"), &punctuation.to_string());
    }
    while out.contains("''") {
        out = out.replace("''", "'");
    }
    out = collapse_whitespace(&out);
    if !out.is_empty() {
        let last = out.chars().last().unwrap_or(' ');
        if !matches!(
            last,
            '.' | '!' | '?' | ';' | ':' | ',' | '\'' | '"' | ')' | ']' | '}' | '…' | '»'
        ) {
            out.push('.');
        }
    }
    Ok(format!("<{lang}>{out}</{lang}>"))
}

fn is_abbreviation(candidate: &str) -> bool {
    const ABBREVIATIONS: [&str; 21] = [
        "Dr.", "Mr.", "Mrs.", "Ms.", "Prof.", "Sr.", "Jr.", "St.", "Ave.", "Rd.", "Blvd.", "Dept.",
        "Inc.", "Ltd.", "Co.", "Corp.", "etc.", "vs.", "i.e.", "e.g.", "Ph.D.",
    ];
    ABBREVIATIONS
        .iter()
        .any(|abbrev| candidate.trim_end().ends_with(abbrev))
}

/// Split one paragraph into spoken units at real sentence boundaries. Every
/// character is preserved, in order; abbreviations do not split.
pub fn split_sentences(paragraph: &str) -> Vec<String> {
    let chars: Vec<char> = paragraph.chars().collect();
    let mut units = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        if matches!(chars[index], '.' | '!' | '?') {
            let mut boundary = index + 1;
            while boundary < chars.len() && chars[boundary].is_whitespace() {
                boundary += 1;
            }
            let candidate: String = chars[start..=index].iter().collect();
            if boundary < chars.len() && !is_abbreviation(&candidate) {
                units.push(candidate.trim().to_string());
                start = boundary;
            }
            index = boundary;
        } else {
            index += 1;
        }
    }
    let tail: String = chars[start..].iter().collect();
    if !tail.trim().is_empty() {
        units.push(tail.trim().to_string());
    }
    if units.is_empty() && !paragraph.trim().is_empty() {
        units.push(paragraph.trim().to_string());
    }
    units
}

/// Speech units are exactly what will be synthesized and captioned, one at a
/// time. Long units are split on commas then spaces; no text is dropped.
pub fn speech_units(text: &str, lang: &str) -> Vec<String> {
    let max_len = if lang == "ko" || lang == "ja" {
        120
    } else {
        MAX_UNIT_CHARS
    };
    let mut units = Vec::new();
    for paragraph in text.split("\n\n") {
        let paragraph = paragraph.trim();
        if paragraph.is_empty() {
            continue;
        }
        for sentence in split_sentences(paragraph) {
            if sentence.chars().count() <= max_len {
                units.push(sentence);
                continue;
            }
            let mut current = String::new();
            for word in sentence.split_whitespace() {
                let candidate = if current.is_empty() {
                    word.to_string()
                } else {
                    format!("{current} {word}")
                };
                if !current.is_empty() && candidate.chars().count() > max_len {
                    units.push(std::mem::take(&mut current));
                    current = word.to_string();
                } else {
                    current = candidate;
                }
            }
            if !current.is_empty() {
                units.push(current);
            }
        }
    }
    if units.is_empty() && !text.trim().is_empty() {
        units.push(text.trim().to_string());
    }
    units
}

// ---------------------------------------------------------------------------
// ONNX engine
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct TtsConfig {
    pub model_root: PathBuf,
    pub voice: VoicePreset,
    pub family: SupertonicFamily,
    pub total_step: usize,
    pub speed: f32,
    pub silence_seconds: f32,
}

impl TtsConfig {
    pub fn new(model_root: PathBuf, voice: VoicePreset) -> Self {
        Self {
            model_root,
            voice,
            family: SupertonicFamily::V3,
            total_step: DEFAULT_TOTAL_STEP,
            speed: DEFAULT_SPEED,
            silence_seconds: DEFAULT_SILENCE_S,
        }
    }
}

pub struct SupertonicEngine {
    dp: ort::session::Session,
    text_encoder: ort::session::Session,
    vector_estimator: ort::session::Session,
    vocoder: ort::session::Session,
    indexer: Vec<i64>,
    style: Style,
    config: TtsConfig,
    sample_rate: usize,
    base_chunk_size: usize,
    chunk_compress: usize,
    latent_dim: usize,
}

impl SupertonicEngine {
    /// Load into an existing ORT environment (one per process). Assets are
    /// verified first; failure returns an error and creates no session.
    pub fn load(env: &ort::environment::Environment, config: TtsConfig) -> Result<Self, String> {
        verify_assets_for(config.family.model_id(), &config.model_root, config.voice)?;
        let session = |name: &str| -> Result<ort::session::Session, String> {
            let path = config.model_root.join("onnx").join(name);
            ort::session::Session::builder(env)
                .map_err(|error| format!("session builder failed: {error}"))?
                .with_intra_threads(4)
                .map_err(|error| format!("thread configuration failed: {error}"))?
                .with_inter_threads(1)
                .map_err(|error| format!("thread configuration failed: {error}"))?
                .commit_from_file(&path)
                .map_err(|error| format!("cannot load {}: {error}", path.display()))
        };
        let dp = session("duration_predictor.onnx")?;
        let text_encoder = session("text_encoder.onnx")?;
        let vector_estimator = session("vector_estimator.onnx")?;
        let vocoder = session("vocoder.onnx")?;
        let raw: Vec<i64> = load_json(&config.model_root.join("onnx/unicode_indexer.json"))?;
        let cfg: Config = load_json(&config.model_root.join("onnx/tts.json"))?;
        let style = load_style(&config.model_root, config.voice)?;
        if raw.is_empty()
            || cfg.ae.sample_rate <= 0
            || cfg.ae.base_chunk_size <= 0
            || cfg.ttl.chunk_compress <= 0
            || cfg.ttl.latent_dim <= 0
        {
            return Err("invalid pinned Supertonic configuration".into());
        }
        Ok(Self {
            dp,
            text_encoder,
            vector_estimator,
            vocoder,
            indexer: raw,
            style,
            config,
            sample_rate: cfg.ae.sample_rate as usize,
            base_chunk_size: cfg.ae.base_chunk_size as usize,
            chunk_compress: cfg.ttl.chunk_compress as usize,
            latent_dim: cfg.ttl.latent_dim as usize,
        })
    }

    #[cfg(test)]
    pub fn sample_rate(&self) -> usize {
        self.sample_rate
    }
    /// Returns (shape, token ids, mask) for the exact processed text.
    fn text_ids(&self, text: &str, lang: &str) -> Result<(Vec<usize>, Vec<i64>, Vec<f32>), String> {
        let processed = preprocess_text(text, lang)?;
        let values: Vec<usize> = processed.chars().map(|ch| ch as usize).collect();
        let seq = values.len().max(1);
        let mut ids = vec![0i64; seq];
        for (index, &value) in values.iter().enumerate() {
            ids[index] = if value < self.indexer.len() {
                self.indexer[value]
            } else {
                -1
            };
        }
        Ok((vec![1, seq], ids, length_mask(&[values.len()], seq)))
    }

    fn infer_unit(&mut self, text: &str, lang: &str) -> Result<Vec<f32>, String> {
        let (ids_shape, ids, mask) = self.text_ids(text, lang)?;
        let seq = ids_shape[1];
        let text_ids = ort::value::Tensor::from_array((ids_shape, ids))
            .map_err(|error| format!("text ids tensor failed: {error}"))?;
        let text_mask = ort::value::Tensor::from_array(([1usize, 1usize, seq], mask.clone()))
            .map_err(|error| format!("text mask tensor failed: {error}"))?;
        let dp_shape = self.style.dp.0.clone();
        let style_dp = ort::value::Tensor::from_array((dp_shape, self.style.dp.1.clone()))
            .map_err(|error| format!("style dp tensor failed: {error}"))?;

        let duration_outputs = self
            .dp
            .run(ort::inputs! {
                "text_ids" => text_ids,
                "style_dp" => style_dp,
                "text_mask" => text_mask,
            })
            .map_err(|error| format!("duration predictor failed: {error}"))?;
        let mut duration = read_f32(&duration_outputs, "duration")?;
        drop(duration_outputs);
        if duration.is_empty()
            || !duration
                .iter()
                .all(|value| value.is_finite() && *value >= 0.0)
        {
            return Err("duration predictor returned invalid durations".into());
        }
        for value in duration.iter_mut() {
            *value /= self.config.speed.max(0.1);
        }

        let (ids_shape, ids, mask) = self.text_ids(text, lang)?;
        let text_ids = ort::value::Tensor::from_array((ids_shape, ids))
            .map_err(|error| format!("text ids tensor failed: {error}"))?;
        let text_mask = ort::value::Tensor::from_array(([1usize, 1usize, seq], mask.clone()))
            .map_err(|error| format!("text mask tensor failed: {error}"))?;
        let ttl_shape = self.style.ttl.0.clone();
        let style_ttl = ort::value::Tensor::from_array((ttl_shape, self.style.ttl.1.clone()))
            .map_err(|error| format!("style ttl tensor failed: {error}"))?;
        let encoder_outputs = self
            .text_encoder
            .run(ort::inputs! {
                "text_ids" => text_ids,
                "style_ttl" => style_ttl,
                "text_mask" => text_mask,
            })
            .map_err(|error| format!("text encoder failed: {error}"))?;
        let (emb_shape, emb) = read_tensor_f32(&encoder_outputs, "text_emb")?;
        drop(encoder_outputs);
        if emb_shape.len() != 3 {
            return Err("text encoder returned a non-sequence embedding".into());
        }

        let latent = sample_latent(
            &duration,
            self.sample_rate as i32,
            self.base_chunk_size as i32,
            self.chunk_compress as i32,
            self.latent_dim as i32,
        );
        let steps = self.config.total_step.max(1).min(64);
        let mut xt = latent;
        for step in 0..steps {
            let noisy = ort::value::Tensor::from_array((xt.shape.clone(), xt.data.clone()))
                .map_err(|error| format!("latent tensor failed: {error}"))?;
            let emb_value = ort::value::Tensor::from_array((emb_shape.clone(), emb.clone()))
                .map_err(|error| format!("embedding tensor failed: {error}"))?;
            let latent_mask =
                ort::value::Tensor::from_array(([1usize, 1usize, xt.shape[2]], xt.mask.clone()))
                    .map_err(|error| format!("latent mask tensor failed: {error}"))?;
            let text_mask2 = ort::value::Tensor::from_array(([1usize, 1usize, seq], mask.clone()))
                .map_err(|error| format!("text mask tensor failed: {error}"))?;
            let current = ort::value::Tensor::from_array(([1usize], vec![step as f32]))
                .map_err(|error| format!("step tensor failed: {error}"))?;
            let total = ort::value::Tensor::from_array(([1usize], vec![steps as f32]))
                .map_err(|error| format!("total step tensor failed: {error}"))?;
            let style_ttl = ort::value::Tensor::from_array((
                self.style.ttl.0.clone(),
                self.style.ttl.1.clone(),
            ))
            .map_err(|error| format!("style ttl tensor failed: {error}"))?;
            let outputs = self
                .vector_estimator
                .run(ort::inputs! {
                    "noisy_latent" => noisy,
                    "text_emb" => emb_value,
                    "style_ttl" => style_ttl,
                    "latent_mask" => latent_mask,
                    "text_mask" => text_mask2,
                    "current_step" => current,
                    "total_step" => total,
                })
                .map_err(|error| format!("vector estimator failed: {error}"))?;
            let (shape, data) = read_tensor_f32(&outputs, "denoised_latent")?;
            if shape != xt.shape || data.len() != xt.data.len() {
                return Err("vector estimator changed latent shape".into());
            }
            xt.data = data;
        }
        let final_latent = ort::value::Tensor::from_array((xt.shape, xt.data))
            .map_err(|error| format!("final latent tensor failed: {error}"))?;
        let wav_outputs = self
            .vocoder
            .run(ort::inputs! { "latent" => final_latent })
            .map_err(|error| format!("vocoder failed: {error}"))?;
        let wav = read_f32(&wav_outputs, "wav_tts")?;
        let wanted = (duration[0].max(0.0) * self.sample_rate as f32) as usize;
        Ok(wav.into_iter().take(wanted).collect())
    }

    /// Synthesize one complete response as exact spoken units. Each unit owns
    /// its own audio and caption; no sentence is skipped or truncated.
    pub fn synthesize_units(&mut self, text: &str, lang: &str) -> Result<Vec<SpokenUnit>, String> {
        let language = if is_valid_lang(lang) { lang } else { "en" };
        let units = speech_units(text, language);
        if units.is_empty() {
            return Ok(Vec::new());
        }
        let started = Instant::now();
        let silence = (self.config.silence_seconds.max(0.0) * self.sample_rate as f32) as usize;
        let mut spoken: Vec<SpokenUnit> = Vec::with_capacity(units.len());
        for (index, text) in units.iter().enumerate() {
            let chunk = self.infer_unit(text, language)?;
            if chunk.is_empty() {
                return Err(format!(
                    "synthesis produced no audio for unit {}",
                    index + 1
                ));
            }
            let mut pcm = Vec::new();
            if index > 0 {
                // Trailing silence belongs to the previous unit so a caption
                // starts exactly when its own speech becomes audible.
                if let Some(previous) = spoken.last_mut() {
                    previous.pcm.extend(std::iter::repeat(0.0f32).take(silence));
                }
            }
            pcm.extend_from_slice(&chunk);
            spoken.push(SpokenUnit {
                caption: caption_text(text),
                pcm,
            });
        }
        eprintln!(
            "Supertonic {} synthesized {} unit(s) in {:.2}s",
            self.config.voice.as_str(),
            spoken.len(),
            started.elapsed().as_secs_f64()
        );
        Ok(spoken)
    }

    /// Flat audio for tests and file evidence.
    pub fn synthesize(&mut self, text: &str, lang: &str) -> Result<Vec<f32>, String> {
        let mut audio = Vec::new();
        for unit in self.synthesize_units(text, lang)? {
            audio.extend_from_slice(&unit.pcm);
        }
        Ok(audio)
    }
}

#[derive(Debug, Clone)]
pub struct SpokenUnit {
    pub caption: String,
    pub pcm: Vec<f32>,
}

fn read_f32(outputs: &ort::session::SessionOutputs<'_>, name: &str) -> Result<Vec<f32>, String> {
    Ok(read_tensor_f32(outputs, name)?.1)
}

fn read_tensor_f32(
    outputs: &ort::session::SessionOutputs<'_>,
    name: &str,
) -> Result<(Vec<usize>, Vec<f32>), String> {
    let (shape, data) = outputs
        .get(name)
        .ok_or_else(|| format!("missing ONNX output {name}"))?
        .try_extract_tensor::<f32>()
        .map_err(|error| format!("cannot read ONNX output {name}: {error}"))?;
    Ok((
        shape.iter().map(|&dimension| dimension as usize).collect(),
        data.to_vec(),
    ))
}

/// Minimal PCM16 WAV writer for isolated verification; playback uses cpal.
pub fn write_wav(path: &Path, samples: &[f32], sample_rate: usize) -> Result<(), String> {
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    bytes.extend_from_slice(b"RIFF");
    let data_bytes = (samples.len() * 2) as u32;
    bytes.extend_from_slice(&(36u32 + data_bytes).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate as u32).to_le_bytes());
    bytes.extend_from_slice(&((sample_rate * 2) as u32).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for &sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        bytes.extend_from_slice(&((clamped * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, bytes).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_voice_is_owner_selected_f2() {
        assert_eq!(VoicePreset::default(), VoicePreset::F2);
        assert_eq!(VoicePreset::parse("f2").unwrap(), VoicePreset::F2);
        assert!(VoicePreset::parse("X9").is_err());
    }

    #[test]
    fn language_validation_and_hindi_support() {
        assert!(is_valid_lang("en"));
        assert!(is_valid_lang("hi"));
        assert!(!is_valid_lang("xx"));
        assert!(preprocess_text("Hello.", "xx").is_err());
        assert!(preprocess_text("नमस्ते दुनिया", "hi")
            .unwrap()
            .contains("<hi>"));
    }

    #[test]
    fn preprocessing_preserves_sentence_and_wraps_language() {
        let processed = preprocess_text("Hello—world  |  it's fine", "en").unwrap();
        assert_eq!(processed, "<en>Hello-world it's fine.</en>");
    }

    #[test]
    fn speech_units_cover_all_text_in_order() {
        let text = "First sentence. Second sentence! Third question? Final thought.";
        let units = speech_units(text, "en");
        assert_eq!(units.len(), 4);
        assert_eq!(units.join(" "), text);
    }

    #[test]
    fn long_units_are_split_without_loss() {
        let words: Vec<String> = (0..400).map(|i| format!("w{i}")).collect();
        let text = words.join(" ");
        let units = speech_units(&text, "en");
        assert!(units.len() > 1);
        assert!(units
            .iter()
            .all(|unit| unit.chars().count() <= MAX_UNIT_CHARS));
        assert_eq!(units.join(" "), text);
    }

    #[test]
    fn experimental_tags_are_hidden_from_captions() {
        let caption = caption_text("That made me laugh! <laugh> <sigh> Well.");
        assert!(!caption.contains("<laugh>") && !caption.contains("<sigh>"));
        assert!(caption.contains("laughing") && caption.contains("sighing"));
    }

    #[test]
    fn pinned_assets_verify_when_installed() {
        let root = model_root();
        if root.join("LICENSE").is_file() {
            verify_assets(&root, VoicePreset::F2).expect("pinned Supertonic assets must match");
        }
    }

    fn pinned_dll() -> PathBuf {
        crate::downloads::ort_dll().expect("ONNX Runtime DLL not found; set CHARLIE_ORT_DLL")
    }

    #[test]
    #[ignore = "loads the pinned Supertonic ONNX graphs through the shared ORT environment"]
    fn pinned_engine_loads() {
        let env = ort::init_from(pinned_dll()).expect("ORT load").build().expect("ORT environment");
        let engine = SupertonicEngine::load(&env, TtsConfig::new(model_root(), VoicePreset::F2));
        assert!(engine.is_ok(), "load failed: {}", engine.err().unwrap_or_default());
        assert_eq!(engine.unwrap().sample_rate(), 44_100);
    }

    #[test]
    #[ignore = "synthesizes through the selected downloaded voice model; set CHARLIE_MODELS_ROOT, CHARLIE_TTS_MODEL, CHARLIE_TTS_VOICE and CHARLIE_ORT_DLL"]
    fn probe_selected_tts_model_synthesizes() {
        let started = Instant::now();
        let speech = crate::tts::synthesize_units("Hello, I'm Charlie. This is a voice test.", "en").expect("synthesis");
        assert!(!speech.units.is_empty(), "no speech units");
        let audio: Vec<f32> = speech.units.iter().flat_map(|unit| unit.pcm.iter().copied()).collect();
        assert!(!audio.is_empty() && audio.iter().all(|sample| sample.is_finite()));
        let out = std::env::temp_dir().join(format!("charlie-tts-probe-{}.wav", std::process::id()));
        write_wav(&out, &audio, speech.rate).expect("wav");
        eprintln!("tts probe: {} samples at {} Hz in {:.2}s -> {}", audio.len(), speech.rate, started.elapsed().as_secs_f64(), out.display());
    }

    #[test]
    #[ignore = "synthesizes short F2 English audio from pinned assets"]
    fn pinned_engine_synthesizes_english() {
        let env = ort::init_from(pinned_dll()).expect("ORT load").build().expect("ORT environment");
        let mut engine = SupertonicEngine::load(&env, TtsConfig::new(model_root(), VoicePreset::F2)).expect("pinned engine");
        let started = Instant::now();
        let audio = engine.synthesize("Hello, I'm Charlie.", "en").expect("synthesis");
        assert!(!audio.is_empty());
        assert!(audio.iter().all(|sample| sample.is_finite()));
        let out = std::env::temp_dir().join("charlie-tts-en.wav");
        write_wav(&out, &audio, SAMPLE_RATE).expect("wav");
        eprintln!("en: {} samples in {:.2}s -> {}", audio.len(), started.elapsed().as_secs_f64(), out.display());
    }
}
