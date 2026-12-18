//! Piper (VITS) English voices with phoneme IDs and the OpenPhonemizer dictionary.

use std::collections::HashMap;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::tts::{caption_text, speech_units, SpokenUnit};
use crate::tts_phonemes::Phonemizer;
use crate::voice::speech_model;

const MODEL_HASH: &str = "cf9ccdec59f05adee47173f6fb4d89e8b0c5f30c178748d2572fe4efd1d2724c";
const CONFIG_HASH: &str = "27490c2197e3e7b566b051fc0b1dae21200e72b44c209731419effdbbe0789e5";
const DICT_HASH: &str = "10929ae8e27bac10853c88ce39867349be0793ae53e4514e7003626e45bde3e5";
const MODEL_FILE: &str = "en_US-amy-medium.onnx";
const CONFIG_FILE: &str = "en_US-amy-medium.onnx.json";

fn file_digest(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    use std::io::Read;
    loop {
        let read = file.read(&mut buffer).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn verify(path: &Path, expected: &str) -> Result<(), String> {
    if file_digest(path)? != expected {
        return Err(format!("pinned Piper file {} failed SHA-256 verification", path.display()));
    }
    Ok(())
}

pub(crate) struct PiperEngine {
    session: ort::session::Session,
    phonemes: HashMap<char, Vec<i64>>,
    phonemizer: Phonemizer,
    scales: [f32; 3],
    pub(crate) sample_rate: usize,
}

impl PiperEngine {
    pub(crate) fn load(env: &ort::environment::Environment, root: &Path) -> Result<Self, String> {
        Self::load_with(env, root, true)
    }

    pub(crate) fn load_user(env: &ort::environment::Environment, root: &Path) -> Result<Self, String> {
        Self::load_with(env, root, false)
    }

    fn load_with(env: &ort::environment::Environment, root: &Path, verify_pinned: bool) -> Result<Self, String> {
        let (model_path, config_path, dict_path) = if verify_pinned {
            (root.join(MODEL_FILE), root.join(CONFIG_FILE), root.join("phoneme_dict.json"))
        } else {
            let pair = speech_model::piper_model_pairs(root).into_iter().next().ok_or("No Piper voice file was found in that model folder.")?;
            (pair.onnx, pair.config, speech_model::auxiliary_dict(root))
        };
        if verify_pinned {
            verify(&model_path, MODEL_HASH)?;
            verify(&config_path, CONFIG_HASH)?;
            verify(&dict_path, DICT_HASH)?;
        } else {
            for path in [&model_path, &config_path, &dict_path] {
                if !path.is_file() {
                    return Err(format!("missing Piper file {}", path.display()));
                }
            }
        }
        let config_text = std::fs::read_to_string(&config_path).map_err(|error| format!("cannot read Piper config: {error}"))?;
        let config: serde_json::Value = serde_json::from_str(&config_text).map_err(|error| format!("invalid Piper config: {error}"))?;
        let mut phonemes = HashMap::new();
        let map = config.get("phoneme_id_map").and_then(|m| m.as_object()).ok_or("Piper config has no phoneme map")?;
        for (symbol, ids) in map {
            let mut chars = symbol.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                if let Some(ids) = ids.as_array() {
                    let ids: Vec<i64> = ids.iter().filter_map(|id| id.as_i64()).collect();
                    if !ids.is_empty() {
                        phonemes.insert(ch, ids);
                    }
                }
            }
        }
        let sample_rate = config.pointer("/audio/sample_rate").and_then(|v| v.as_u64()).unwrap_or(22_050) as usize;
        let inference = config.get("inference");
        let read_scale = |name: &str, default: f32| inference.and_then(|v| v.get(name)).and_then(|v| v.as_f64()).map(|v| v as f32).unwrap_or(default);
        let scales = [read_scale("noise_scale", 0.5), read_scale("length_scale", 1.0), read_scale("noise_w", 0.333)];
        let phonemizer = Phonemizer::load(&dict_path)?;
        let session = ort::session::Session::builder(env)
            .map_err(|error| format!("Piper session builder failed: {error}"))?
            .with_intra_threads(4)
            .map_err(|error| format!("Piper threads failed: {error}"))?
            .with_inter_threads(1)
            .map_err(|error| format!("Piper threads failed: {error}"))?
            .commit_from_file(&model_path)
            .map_err(|error| format!("cannot load Piper model: {error}"))?;
        Ok(Self { session, phonemes, phonemizer, scales, sample_rate })
    }

    fn phoneme_ids(&self, ipa: &str) -> Vec<i64> {
        let mut ids = Vec::new();
        let push = |symbol: char, ids: &mut Vec<i64>| {
            if let Some(mapped) = self.phonemes.get(&symbol) {
                ids.extend_from_slice(mapped);
            }
        };
        push('^', &mut ids);
        for ch in ipa.chars() {
            push(ch, &mut ids);
        }
        push('$', &mut ids);
        ids
    }

    pub(crate) fn synthesize_units(&mut self, text: &str, lang: &str) -> Result<Vec<SpokenUnit>, String> {
        if !lang.is_empty() && !lang.to_ascii_lowercase().starts_with("en") && lang != "auto" {
            return Err("Piper English voices speak English only. Choose another voice model in Settings → Voice.".into());
        }
        let units = speech_units(text, "en");
        if units.is_empty() {
            return Ok(Vec::new());
        }
        let mut spoken = Vec::with_capacity(units.len());
        for unit in &units {
            let ipa = self.phonemizer.phonemize(unit);
            let ids = self.phoneme_ids(&ipa);
            if ids.len() <= 2 {
                continue;
            }
            let length = ids.len();
            let input = ort::value::Tensor::from_array(([1usize, length], ids)).map_err(|error| format!("Piper input tensor failed: {error}"))?;
            let lengths = ort::value::Tensor::from_array(([1usize], vec![length as i64])).map_err(|error| format!("Piper lengths tensor failed: {error}"))?;
            let scales = ort::value::Tensor::from_array(([3usize], self.scales.to_vec())).map_err(|error| format!("Piper scales tensor failed: {error}"))?;
            let outputs = self
                .session
                .run(ort::inputs! { "input" => input, "input_lengths" => lengths, "scales" => scales })
                .map_err(|error| format!("Piper inference failed: {error}"))?;
            let (_, pcm) = outputs
                .get("output")
                .ok_or("missing Piper output")?
                .try_extract_tensor::<f32>()
                .map_err(|error| format!("cannot read Piper audio: {error}"))?;
            let pcm = pcm.to_vec();
            if pcm.is_empty() || !pcm.iter().all(|sample| sample.is_finite()) {
                return Err("Piper produced invalid audio".into());
            }
            spoken.push(SpokenUnit { caption: caption_text(unit), pcm });
        }
        eprintln!("Piper synthesized {} unit(s)", spoken.len());
        Ok(spoken)
    }
}
