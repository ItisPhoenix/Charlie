//! Kokoro 82M (quantized ONNX) English voices with the OpenPhonemizer dictionary.

use std::collections::HashMap;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::tts::{caption_text, speech_units, SpokenUnit};
use crate::tts_phonemes::Phonemizer;
use crate::voice::speech_model;

pub(crate) const SAMPLE_RATE: usize = 24_000;
const MODEL_HASH: &str = "fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478";
const TOKENIZER_HASH: &str = "77a02c8e164413299b4b4c403b14f8e0e1c1b727db4d46a09d6327b861060a34";
const DICT_HASH: &str = "10929ae8e27bac10853c88ce39867349be0793ae53e4514e7003626e45bde3e5";

const VOICES: &[(&str, &str)] = &[
    ("af_heart", "d583ccff3cdca2f7fae535cb998ac07e9fcb90f09737b9a41fa2734ec44a8f0b"),
    ("af_bella", "f69d836209b78eb8c66e75e3cda491e26ea838a3674257e9d4e5703cbaf55c8b"),
    ("af_nicole", "cd2191ab31b914ed7b318416b0e4440fdf392ddad9106a060819aa600a64f59a"),
    ("af_sarah", "4409fbc125afabacc615d94db5398d847006a737b0247d6892b7a9a0007a2f0a"),
    ("af_sky", "4435255c9744f3f31659e0d714ab7689bf65d9e77ec1cce060f083912614f0b9"),
    ("am_adam", "162b035ed91cfc48b6046982184c645f72edcdd1b82843347f605d7bf7b15716"),
    ("am_michael", "1d1f21dd8da39c30705cd4c75d039d265e9bc4a2a93ed09bc9e1b1225eb95ba1"),
    ("am_echo", "3968b92c3c4cd1c4416dbded36c13eaa388a90d5788d02a13e4d781f5f8cf3c3"),
    ("bf_emma", "669fe0647f9dd04fcab92f1439a40eeb4c8b4ab1f82e4996fe3d918ce4a63b73"),
    ("bf_isabella", "3754352c4aaa46d17f27654ab7518d65b62ad6163a0f55a5f4330c2da2c4e94f"),
    ("bm_george", "c4b235a4c1f2cd3b939fed08b899ce9385638b763f7b73a59616c4fc9bd6c9bc"),
];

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
        return Err(format!("pinned Kokoro file {} failed SHA-256 verification", path.display()));
    }
    Ok(())
}

fn voice_hash(voice: &str) -> Option<&'static str> {
    VOICES.iter().find(|(id, _)| id.eq_ignore_ascii_case(voice)).map(|(_, hash)| *hash)
}

pub(crate) fn tokenizer_from_json(text: &str) -> Result<HashMap<char, i64>, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|error| format!("invalid Kokoro tokenizer: {error}"))?;
    let vocab = value.get("model").and_then(|m| m.get("vocab")).and_then(|v| v.as_object()).ok_or("Kokoro tokenizer has no vocab")?;
    let mut map = HashMap::new();
    for (token, id) in vocab {
        let mut chars = token.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            if let Some(id) = id.as_i64() {
                map.insert(ch, id);
            }
        }
    }
    if map.is_empty() {
        return Err("Kokoro tokenizer is empty".into());
    }
    Ok(map)
}

pub(crate) struct KokoroEngine {
    session: ort::session::Session,
    tokens: HashMap<char, i64>,
    phonemizer: Phonemizer,
    voice: Vec<f32>,
    voice_id: String,
    pub(crate) sample_rate: usize,
}

impl KokoroEngine {
    pub(crate) fn load(env: &ort::environment::Environment, root: &Path, voice: &str) -> Result<Self, String> {
        Self::load_with(env, root, voice, true)
    }

    pub(crate) fn load_user(env: &ort::environment::Environment, root: &Path, voice: &str) -> Result<Self, String> {
        Self::load_with(env, root, voice, false)
    }

    fn load_with(env: &ort::environment::Environment, root: &Path, voice: &str, verify_pinned: bool) -> Result<Self, String> {
        let voice = voice.to_ascii_lowercase();
        let model_path = root.join("onnx/model_quantized.onnx");
        let tokenizer_path = root.join("tokenizer.json");
        let dict_path = if verify_pinned { root.join("phoneme_dict.json") } else { speech_model::auxiliary_dict(root) };
        let voice_path = root.join("voices").join(format!("{voice}.bin"));
        if !voice_path.is_file() {
            return Err(format!("unknown Kokoro voice {voice}"));
        }
        if verify_pinned {
            let hash = voice_hash(&voice).ok_or_else(|| format!("unknown Kokoro voice {voice}"))?;
            verify(&model_path, MODEL_HASH)?;
            verify(&tokenizer_path, TOKENIZER_HASH)?;
            verify(&dict_path, DICT_HASH)?;
            verify(&voice_path, hash)?;
        } else {
            for path in [&model_path, &tokenizer_path, &dict_path, &voice_path] {
                if !path.is_file() {
                    return Err(format!("missing Kokoro file {}", path.display()));
                }
            }
        }
        let tokenizer_text = std::fs::read_to_string(&tokenizer_path).map_err(|error| format!("cannot read Kokoro tokenizer: {error}"))?;
        let tokens = tokenizer_from_json(&tokenizer_text)?;
        let phonemizer = Phonemizer::load(&dict_path)?;
        let voice_bytes = std::fs::read(&voice_path).map_err(|error| format!("cannot read Kokoro voice: {error}"))?;
        if voice_bytes.len() % (256 * 4) != 0 {
            return Err("Kokoro voice file has the wrong shape".into());
        }
        let mut voice_data = Vec::with_capacity(voice_bytes.len() / 4);
        for chunk in voice_bytes.chunks_exact(4) {
            voice_data.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        let session = crate::voice::ort_session(env, &model_path, "Kokoro")?;
        Ok(Self { session, tokens, phonemizer, voice: voice_data, voice_id: voice, sample_rate: SAMPLE_RATE })
    }

    fn tokenize_phonemes(&self, ipa: &str) -> Vec<i64> {
        ipa.chars().filter_map(|ch| self.tokens.get(&ch).copied()).collect()
    }

    fn synthesize_tokens(&mut self, tokens: &[i64]) -> Result<Vec<f32>, String> {
        // Kokoro's style table has 510 slots, indexed by the unpadded token count.
        let style_index = tokens.len().min(self.voice.len() / 256 - 1);
        let start = style_index * 256;
        let style = self.voice[start..start + 256].to_vec();
        let mut ids = Vec::with_capacity(tokens.len() + 2);
        ids.push(0);
        ids.extend_from_slice(tokens);
        ids.push(0);
        let seq = ids.len();
        let input = ort::value::Tensor::from_array(([1usize, seq], ids)).map_err(|error| format!("Kokoro ids tensor failed: {error}"))?;
        let style_tensor = ort::value::Tensor::from_array(([1usize, 256usize], style)).map_err(|error| format!("Kokoro style tensor failed: {error}"))?;
        let speed = ort::value::Tensor::from_array(([1usize], vec![1.0f32])).map_err(|error| format!("Kokoro speed tensor failed: {error}"))?;
        let outputs = self
            .session
            .run(ort::inputs! { "input_ids" => input, "style" => style_tensor, "speed" => speed })
            .map_err(|error| format!("Kokoro inference failed: {error}"))?;
        let (_, pcm) = outputs
            .get("waveform")
            .ok_or("missing Kokoro waveform output")?
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("cannot read Kokoro waveform: {error}"))?;
        let pcm = pcm.to_vec();
        if pcm.is_empty() || !pcm.iter().all(|sample| sample.is_finite()) {
            return Err("Kokoro produced invalid audio".into());
        }
        Ok(pcm)
    }

    pub(crate) fn synthesize_units(&mut self, text: &str, _lang: &str) -> Result<Vec<SpokenUnit>, String> {
        let units = speech_units(text, "en");
        if units.is_empty() {
            return Ok(Vec::new());
        }
        let mut spoken = Vec::with_capacity(units.len());
        for unit in &units {
            let ipa = self.phonemizer.phonemize(unit);
            let tokens = self.tokenize_phonemes(&ipa);
            if tokens.is_empty() {
                continue;
            }
            let mut pcm = Vec::new();
            for chunk in split_token_chunks(&tokens, KOKORO_MAX_TOKENS) {
                if chunk.is_empty() {
                    continue;
                }
                pcm.extend(self.synthesize_tokens(chunk)?);
            }
            if !pcm.is_empty() {
                spoken.push(SpokenUnit { caption: caption_text(unit), pcm });
            }
        }
        eprintln!("Kokoro {} synthesized {} unit(s)", self.voice_id, spoken.len());
        Ok(spoken)
    }
}

const KOKORO_MAX_TOKENS: usize = 509;

fn split_token_chunks(tokens: &[i64], max_len: usize) -> Vec<&[i64]> {
    if max_len == 0 || tokens.is_empty() {
        return Vec::new();
    }
    tokens.chunks(max_len).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_reads_single_character_phoneme_ids() {
        let map = tokenizer_from_json(r#"{"model":{"vocab":{"a":43," ":16,"ˈ":156}}}"#).unwrap();
        assert_eq!(map.get(&'a'), Some(&43));
        assert_eq!(map.get(&' '), Some(&16));
        assert_eq!(map.get(&'ˈ'), Some(&156));
    }

    #[test]
    fn long_token_sequences_split_within_style_table_limit() {
        let tokens: Vec<i64> = (0..1100).collect();
        let chunks = split_token_chunks(&tokens, KOKORO_MAX_TOKENS);
        assert_eq!(chunks.len(), 3);
        assert!(chunks.iter().all(|chunk| chunk.len() <= KOKORO_MAX_TOKENS));
        assert_eq!(chunks.iter().map(|chunk| chunk.len()).sum::<usize>(), 1100);
        assert!(split_token_chunks(&[], KOKORO_MAX_TOKENS).is_empty());
    }
}
