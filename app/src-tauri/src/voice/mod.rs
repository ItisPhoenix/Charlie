//! Local speech-to-text: Fluid Speech Pro ONNX int8 features and TDT decoding, verified against pinned SHA-256 files.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

mod nemo128_fb;
use nemo128_fb::NEMO128_FB;

use speech_model::{ModelSource, SpeechToText};

#[allow(dead_code)] pub(crate) mod vad;
#[allow(dead_code)] pub(crate) mod wake;
pub(crate) mod speech_model;
mod whisper;

pub(crate) const SAMPLE_RATE: usize = 16_000;
pub(crate) const FEATURE_SIZE: usize = 128;
const FFT_SIZE: usize = 512;
const WINDOW_SIZE: usize = 400;
const HOP_SIZE: usize = 160;
const PREEMPHASIS: f32 = 0.97;
const LOG_ZERO_GUARD: f32 = 5.960_464_5e-8;
const DURATION_LOGITS: usize = 5;
const MAX_TOKENS_PER_STEP: usize = 10;
const MAX_CAPTURE_S: f64 = 30.0;
const ENCODER_DIM: usize = 1024;
const STATE_LAYERS: usize = 2;
const STATE_DIM: usize = 640;

pub(crate) struct Features {
    /// Row-major [FEATURE_SIZE][frames].
    pub data: Vec<f32>,
    pub frames: usize,
}

pub(crate) fn preemphasis(input: &[f32], out_len: usize, coeff: f32) -> Vec<f32> {
    let len = input.len().max(out_len);
    let mut out = vec![0.0f32; len];
    for (i, value) in out.iter_mut().enumerate() {
        let current = input.get(i).copied().unwrap_or(0.0);
        let previous = if i == 0 { 0.0 } else { input.get(i - 1).copied().unwrap_or(0.0) };
        *value = if i >= out_len { 0.0 } else { current - coeff * previous };
    }
    out
}

pub(crate) fn hanning_padded(win: usize, fft: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; fft];
    if win == 0 || fft < win {
        return out;
    }
    let left = (fft - win) / 2;
    for i in 0..win {
        out[left + i] = (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (win - 1).max(1) as f32).cos()) as f32;
    }
    out
}

pub(crate) fn fft_power(frame: &[f32]) -> Vec<f32> {
    let n = frame.len();
    if !n.is_power_of_two() || n == 0 {
        return Vec::new();
    }
    let mut re: Vec<f64> = frame.iter().map(|v| *v as f64).collect();
    let mut im = vec![0.0f64; n];
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let angle = -std::f64::consts::TAU / len as f64;
        let (wr, wi) = (angle.cos(), angle.sin());
        let mut i = 0usize;
        while i < n {
            let (mut cr, mut ci) = (1.0f64, 0.0f64);
            for k in 0..(len / 2) {
                let a = i + k;
                let b = a + len / 2;
                let tr = cr * re[b] - ci * im[b];
                let ti = cr * im[b] + ci * re[b];
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let next_r = cr * wr - ci * wi;
                let next_i = cr * wi + ci * wr;
                cr = next_r;
                ci = next_i;
            }
            i += len;
        }
        len *= 2;
    }
    (0..=n / 2).map(|k| (re[k] * re[k] + im[k] * im[k]) as f32).collect()
}

pub(crate) fn log_mel(power: &[f32], filterbank: &[f32], mel_bands: usize) -> Vec<f32> {
    let bins = power.len();
    if mel_bands == 0 || filterbank.len() < bins * mel_bands {
        return Vec::new();
    }
    (0..mel_bands)
        .map(|band| {
            let mut energy = 0.0f32;
            for bin in 0..bins {
                energy += power[bin] * filterbank[bin * mel_bands + band];
            }
            (energy + LOG_ZERO_GUARD).ln()
        })
        .collect()
}

pub(crate) fn normalize_features(log_mel: &[f32], frames: usize, mel_bands: usize) -> Vec<f32> {
    if mel_bands == 0 || frames == 0 || log_mel.len() < frames * mel_bands {
        return Vec::new();
    }
    let mut out = vec![0.0f32; frames * mel_bands];
    for band in 0..mel_bands {
        let mut mean = 0.0f32;
        for frame in 0..frames {
            mean += log_mel[frame * mel_bands + band];
        }
        mean /= frames as f32;
        let mut var = 0.0f32;
        for frame in 0..frames {
            let d = log_mel[frame * mel_bands + band] - mean;
            var += d * d;
        }
        var /= (frames - 1).max(1) as f32;
        let denom = var.sqrt() + 1e-5;
        for frame in 0..frames {
            out[frame * mel_bands + band] = (log_mel[frame * mel_bands + band] - mean) / denom;
        }
    }
    out
}

pub(crate) fn nemo_features(waveform: &[f32], effective_len: usize) -> Result<Features, String> {
    if effective_len == 0 || effective_len > waveform.len() {
        return Err("invalid waveform length for NeMo features".into());
    }
    let frames = effective_len / HOP_SIZE;
    if frames == 0 {
        return Err("waveform shorter than one feature frame".into());
    }
    let emphasized = preemphasis(waveform, effective_len, PREEMPHASIS);
    let mut padded = vec![0.0f32; FFT_SIZE / 2];
    padded.extend_from_slice(&emphasized[..effective_len]);
    padded.extend_from_slice(&vec![0.0f32; FFT_SIZE / 2]);
    let window = hanning_padded(WINDOW_SIZE, FFT_SIZE);
    let mut log_mels = Vec::with_capacity(frames * FEATURE_SIZE);
    for frame in 0..frames {
        let start = frame * HOP_SIZE;
        let mut windowed = vec![0.0f32; FFT_SIZE];
        for i in 0..FFT_SIZE {
            windowed[i] = padded[start + i] * window[i];
        }
        let power = fft_power(&windowed);
        log_mels.extend_from_slice(&log_mel(&power, NEMO128_FB, FEATURE_SIZE));
    }
    let normalized = normalize_features(&log_mels, frames, FEATURE_SIZE);
    let mut data = vec![0.0f32; FEATURE_SIZE * frames];
    for frame in 0..frames {
        for band in 0..FEATURE_SIZE {
            data[band * frames + frame] = normalized[frame * FEATURE_SIZE + band];
        }
    }
    Ok(Features { data, frames })
}

pub(crate) fn argmax(values: &[f32]) -> Option<usize> {
    let mut best = None;
    for (i, value) in values.iter().enumerate() {
        if value.is_nan() {
            continue;
        }
        if best.map_or(true, |(best_i, best_v)| *value > best_v || (*value == best_v && i < best_i)) {
            best = Some((i, *value));
        }
    }
    best.map(|(i, _)| i)
}

pub(crate) fn greedy_tdt_decode<F>(
    enc_len: usize,
    vocab_size: usize,
    blank: usize,
    durations: usize,
    max_tokens_per_step: usize,
    mut decode: F,
) -> Result<Vec<usize>, String>
where
    F: FnMut(&[usize], usize) -> Result<(Vec<f32>, Vec<f32>), String>,
{
    if blank >= vocab_size || durations == 0 || max_tokens_per_step == 0 {
        return Err("invalid TDT configuration".into());
    }
    let mut tokens = Vec::new();
    let mut t = 0usize;
    let mut emitted = 0usize;
    while t < enc_len {
        let (logits, duration_logits) = decode(&tokens, t)?;
        if logits.len() < vocab_size || duration_logits.len() < durations {
            return Err(format!("decoder logits too short at frame {t}"));
        }
        let token = argmax(&logits[..vocab_size]).ok_or_else(|| "empty vocabulary logits".to_string())?;
        let duration = argmax(&duration_logits[..durations]).ok_or_else(|| "empty duration logits".to_string())?;
        if token != blank {
            tokens.push(token);
            emitted += 1;
        }
        if duration > 0 {
            t = (t + duration).min(enc_len);
            emitted = 0;
        } else if token == blank || emitted >= max_tokens_per_step {
            t += 1;
            emitted = 0;
        }
    }
    Ok(tokens)
}

pub(crate) fn parse_vocab(text: &str) -> Result<Vec<String>, String> {
    let mut entries: Vec<(usize, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() {
            continue;
        }
        let (token, id) = line.rsplit_once(' ').ok_or_else(|| format!("invalid vocab line: {line}"))?;
        let id: usize = id.trim().parse().map_err(|_| format!("invalid vocab id: {line}"))?;
        entries.push((id, token.replace('▁', " ")));
    }
    let size = entries.iter().map(|(id, _)| *id + 1).max().unwrap_or(0);
    let mut vocab = vec![String::new(); size];
    for (id, token) in entries {
        if id >= vocab.len() {
            return Err(format!("vocab id out of range: {id}"));
        }
        if !vocab[id].is_empty() {
            return Err(format!("duplicate vocab id: {id}"));
        }
        vocab[id] = token;
    }
    Ok(vocab)
}

pub(crate) fn join_tokens(ids: &[usize], vocab: &[String]) -> String {
    let mut joined = String::new();
    for id in ids {
        if let Some(token) = vocab.get(*id) {
            if token == "<blk>" || (token.starts_with("<|") && token.ends_with("|>")) {
                continue;
            }
            joined.push_str(token);
        }
    }
    let chars: Vec<char> = joined.chars().collect();
    let mut out = String::new();
    for (i, ch) in chars.iter().enumerate() {
        if ch.is_whitespace() {
            let next_is_word = chars.get(i + 1).is_some_and(|c| c.is_alphanumeric() || *c == '_');
            if i == 0 || !next_is_word || out.ends_with(' ') {
                continue;
            }
            out.push(' ');
        } else {
            out.push(*ch);
        }
    }
    out
}

fn file_digest(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|error| format!("cannot open pinned model file {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| format!("cannot read pinned model file {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) fn verify_pinned_file(path: &Path, expected: &str) -> Result<(), String> {
    if file_digest(path)? != expected {
        return Err(format!("SHA-256 mismatch for pinned model file {}", path.display()));
    }
    Ok(())
}

/// ONNX Runtime uses DirectML on Windows by default when a GPU is available, falling back to CPU
/// automatically. Set `CHARLIE_ORT_DIRECTML=0` (or false/off/no) to force CPU.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) const ORT_DIRECTML_ENV: &str = "CHARLIE_ORT_DIRECTML";

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn directml_opt_in(value: Option<&str>) -> bool {
    !value.is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
}

fn directml_opt_in_from_env() -> bool {
    #[cfg(target_os = "windows")]
    {
        directml_opt_in(std::env::var(ORT_DIRECTML_ENV).ok().as_deref())
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Opens a session with the shared thread settings, falling back to CPU if
/// DirectML was requested but cannot supply the session.
fn open_with_directml_fallback<T>(
    directml: bool,
    directml_attempt: impl FnOnce() -> Result<T, String>,
    cpu_fallback: impl FnOnce() -> Result<T, String>,
    mut report: impl FnMut(&str),
) -> Result<T, String> {
    if directml {
        match directml_attempt() {
            Ok(session) => return Ok(session),
            Err(error) => report(&format!(
                "charlie ort: DirectML unavailable, using CPU: {error}"
            )),
        }
    }
    cpu_fallback()
}

fn configure_ort_session(
    env: &ort::environment::Environment,
    label: &str,
    optimize: bool,
) -> Result<ort::session::builder::SessionBuilder, String> {
    let builder = ort::session::Session::builder(env)
        .map_err(|error| format!("{label} session builder failed: {error}"))?
        .with_intra_threads(4)
        .map_err(|error| format!("{label} thread configuration failed: {error}"))?
        .with_inter_threads(1)
        .map_err(|error| format!("{label} thread configuration failed: {error}"))?;
    if optimize {
        builder
            .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
            .map_err(|error| format!("{label} optimization configuration failed: {error}"))
    } else {
        Ok(builder)
    }
}

fn commit_ort_session(
    builder: &mut ort::session::builder::SessionBuilder,
    path: &Path,
    label: &str,
) -> Result<ort::session::Session, String> {
    builder
        .commit_from_file(path)
        .map_err(|error| format!("{label} model load failed at {}: {error}", path.display()))
}

fn register_directml(builder: &mut ort::session::builder::SessionBuilder) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use ort::ep::ExecutionProvider;
        ort::ep::DirectML::default()
            .register(builder)
            .map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = builder;
        Err("DirectML is only available on Windows".into())
    }
}

fn open_ort_session(
    env: &ort::environment::Environment,
    path: &Path,
    label: &str,
    optimize: bool,
) -> Result<ort::session::Session, String> {
    let build = |use_directml: bool| -> Result<ort::session::Session, String> {
        let mut builder = configure_ort_session(env, label, optimize)?;
        if use_directml {
            register_directml(&mut builder)?;
        }
        commit_ort_session(&mut builder, path, label)
    };
    open_with_directml_fallback(
        directml_opt_in_from_env(),
        || build(true),
        || build(false),
        |message| eprintln!("{message}"),
    )
}

pub(crate) fn ort_session(env: &ort::environment::Environment, path: &Path, label: &str) -> Result<ort::session::Session, String> {
    open_ort_session(env, path, label, false)
}

pub(crate) fn ort_session_optimized(env: &ort::environment::Environment, path: &Path, label: &str) -> Result<ort::session::Session, String> {
    open_ort_session(env, path, label, true)
}

/// Parses a mono or stereo 16-bit PCM WAV and resamples it to 16 kHz mono floats.
pub(crate) fn wav_to_mono_16k(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a RIFF WAV".into());
    }
    let mut offset = 12usize;
    let mut channels = 1usize;
    let mut rate = SAMPLE_RATE;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes([bytes[offset + 4], bytes[offset + 5], bytes[offset + 6], bytes[offset + 7]]) as usize;
        let body = offset + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            let format = u16::from_le_bytes([bytes[body], bytes[body + 1]]);
            if format != 1 {
                return Err("only 16-bit PCM WAV is supported".into());
            }
            channels = u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]).max(1) as usize;
            rate = u32::from_le_bytes([bytes[body + 4], bytes[body + 5], bytes[body + 6], bytes[body + 7]]) as usize;
        }
        if id == b"data" {
            let end = (body + size).min(bytes.len());
            let data = &bytes[body..end];
            let samples: Vec<f32> = data.chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0).collect();
            let mono: Vec<f32> = if channels > 1 {
                samples.chunks(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32).collect()
            } else {
                samples
            };
            if rate == SAMPLE_RATE {
                return Ok(mono);
            }
            let ratio = SAMPLE_RATE as f64 / rate as f64;
            let length = (mono.len() as f64 * ratio) as usize;
            let mut out = Vec::with_capacity(length);
            for index in 0..length {
                let position = index as f64 / ratio;
                let left = position.floor() as usize;
                let right = (left + 1).min(mono.len().saturating_sub(1));
                let fraction = (position - left as f64) as f32;
                out.push(mono[left] * (1.0 - fraction) + mono[right] * fraction);
            }
            return Ok(out);
        }
        offset = body + size + (size & 1);
    }
    Err("no data chunk".into())
}

pub(crate) fn stt_installed() -> bool {
    crate::voice_models::stt_installed()
}

struct AsrEngine {
    id: String,
    source: ModelSource,
    encoder: ort::session::Session,
    decoder_joint: ort::session::Session,
    vocab: Vec<String>,
    vocab_size: usize,
    blank_idx: usize,
    encoded_dim: usize,
    state_layers: usize,
    state_dim: usize,
}

impl AsrEngine {
    fn load(env: &ort::environment::Environment, dir: &Path, model_id: &str, clean: bool, source: ModelSource) -> Result<Self, String> {
        if source == ModelSource::Builtin {
            crate::downloads::verify_installed(model_id)?;
        }
        let vocab_text = std::fs::read_to_string(dir.join("vocab.txt")).map_err(|error| format!("cannot read ASR vocabulary: {error}"))?;
        let vocab = parse_vocab(&vocab_text)?;
        if vocab.is_empty() {
            return Err("ASR vocabulary is empty".into());
        }
        let vocab_size = vocab.len();
        let blank_idx = vocab.iter().rposition(|token| token.contains("<blk>")).unwrap_or(vocab_size - 1);
        let (encoder_name, decoder_name) = if clean {
            ("encoder-model.clean.int8.onnx", "decoder_joint-model.clean.int8.onnx")
        } else {
            ("encoder-model.int8.onnx", "decoder_joint-model.int8.onnx")
        };
        let session = |name: &str| -> Result<ort::session::Session, String> {
            let path = dir.join(name);
            ort_session(env, &path, "ASR")
        };
        Ok(Self {
            id: model_id.to_string(),
            source,
            encoder: session(encoder_name)?,
            decoder_joint: session(decoder_name)?,
            vocab,
            vocab_size,
            blank_idx,
            encoded_dim: ENCODER_DIM,
            state_layers: STATE_LAYERS,
            state_dim: STATE_DIM,
        })
    }

    fn decode_step(&mut self, frame: &[f32], last_token: usize, state1: &[f32], state2: &[f32]) -> Result<(Vec<f32>, Vec<f32>, Vec<f32>), String> {
        let encoder_outputs = ort::value::Tensor::from_array(([1usize, self.encoded_dim, 1usize], frame.to_vec())).map_err(|error| format!("decoder input failed: {error}"))?;
        let targets = ort::value::Tensor::from_array(([1usize, 1usize], vec![last_token as i32])).map_err(|error| format!("decoder target failed: {error}"))?;
        let target_length = ort::value::Tensor::from_array(([1usize], vec![1i32])).map_err(|error| format!("decoder length failed: {error}"))?;
        let s1 = ort::value::Tensor::from_array(([self.state_layers, 1usize, self.state_dim], state1.to_vec())).map_err(|error| format!("decoder state 1 failed: {error}"))?;
        let s2 = ort::value::Tensor::from_array(([self.state_layers, 1usize, self.state_dim], state2.to_vec())).map_err(|error| format!("decoder state 2 failed: {error}"))?;
        let outputs = self
            .decoder_joint
            .run(ort::inputs! {
                "encoder_outputs" => encoder_outputs,
                "targets" => targets,
                "target_length" => target_length,
                "input_states_1" => s1,
                "input_states_2" => s2,
            })
            .map_err(|error| format!("decoder inference failed: {error}"))?;
        let read = |name: &str| -> Result<Vec<f32>, String> {
            let (_, data) = outputs.get(name).ok_or_else(|| format!("missing ONNX output {name}"))?.try_extract_tensor::<f32>().map_err(|error| format!("cannot read ONNX output {name}: {error}"))?;
            Ok(data.to_vec())
        };
        Ok((read("outputs")?, read("output_states_1")?, read("output_states_2")?))
    }

    fn run(&mut self, samples: &[f32]) -> Result<String, String> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        if samples.len() > (MAX_CAPTURE_S * SAMPLE_RATE as f64) as usize {
            return Err("capture exceeded the hard duration cap".into());
        }
        let features = nemo_features(samples, samples.len())?;
        let audio_signal = ort::value::Tensor::from_array(([1usize, FEATURE_SIZE, features.frames], features.data)).map_err(|error| format!("encoder input failed: {error}"))?;
        let length = ort::value::Tensor::from_array(([1usize], vec![features.frames as i64])).map_err(|error| format!("encoder length failed: {error}"))?;
        let outputs = self.encoder.run(ort::inputs! { "audio_signal" => audio_signal, "length" => length }).map_err(|error| format!("encoder inference failed: {error}"))?;
        let encoded = {
            let (_, data) = outputs.get("outputs").ok_or("missing ONNX output outputs")?.try_extract_tensor::<f32>().map_err(|error| format!("cannot read encoder output: {error}"))?;
            data.to_vec()
        };
        let lengths = {
            let (_, data) = outputs.get("encoded_lengths").ok_or("missing ONNX output encoded_lengths")?.try_extract_tensor::<i64>().map_err(|error| format!("cannot read encoder lengths: {error}"))?;
            data.to_vec()
        };
        drop(outputs);
        let enc_len = lengths.first().copied().unwrap_or(0).max(0) as usize;
        if enc_len == 0 || encoded.len() < self.encoded_dim * enc_len {
            return Err("encoder output shorter than expected".into());
        }
        let timesteps = encoded.len() / self.encoded_dim;
        let frames: Vec<Vec<f32>> = (0..enc_len)
            .map(|t| (0..self.encoded_dim).map(|channel| encoded[channel * timesteps + t]).collect())
            .collect();
        let mut state1 = vec![0.0f32; self.state_layers * self.state_dim];
        let mut state2 = vec![0.0f32; self.state_layers * self.state_dim];
        let vocab_size = self.vocab_size;
        let blank_idx = self.blank_idx;
        let ids = greedy_tdt_decode(enc_len, vocab_size, blank_idx, DURATION_LOGITS, MAX_TOKENS_PER_STEP, |tokens, t| {
            let last_token = tokens.last().copied().unwrap_or(blank_idx);
            let (mut logits, next1, next2) = self.decode_step(&frames[t], last_token, &state1, &state2)?;
            if logits.len() > vocab_size + DURATION_LOGITS {
                logits = logits[logits.len() - (vocab_size + DURATION_LOGITS)..].to_vec();
            }
            let token = argmax(&logits[..vocab_size]).unwrap_or(blank_idx);
            if token != blank_idx {
                state1 = next1;
                state2 = next2;
            }
            Ok((logits[..vocab_size].to_vec(), logits[vocab_size..].to_vec()))
        })?;
        Ok(join_tokens(&ids, &self.vocab))
    }
}

impl SpeechToText for AsrEngine {
    fn model_id(&self) -> &str {
        &self.id
    }

    fn source(&self) -> ModelSource {
        self.source
    }

    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String> {
        self.run(samples)
    }
}

/// Unload cached ONNX models after this much inactivity so RAM returns when unused.
pub(crate) const MODEL_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

static ENGINE: std::sync::Mutex<Option<(String, std::time::Instant, Box<dyn SpeechToText>)>> = std::sync::Mutex::new(None);

/// Drops the cached STT session if it has not been used for at least `max_idle`.
pub(crate) fn unload_idle_stt(max_idle: std::time::Duration) -> bool {
    let Ok(mut guard) = ENGINE.try_lock() else { return false };
    let expired = guard.as_ref().is_some_and(|(_, last_used, _)| last_used.elapsed() >= max_idle);
    if expired {
        *guard = None;
        return true;
    }
    false
}

pub(crate) fn transcribe_samples(samples: &[f32]) -> Result<String, String> {
    if !stt_installed() {
        return Err("Local speech-to-text is not installed. Download it in Settings → Downloads.".into());
    }
    let spec = crate::voice_models::active_stt_spec().ok_or("Unknown speech-to-text model.")?;
    let key = format!("{}|{:?}|{}|{}", spec.id, spec.source, spec.clean, spec.root.display());
    let mut guard = crate::lock_recovering(&ENGINE);
    let reload = guard.as_ref().is_none_or(|(current, _, _)| current != &key);
    if reload {
        if spec.source == ModelSource::User {
            speech_model::validate_user_model("stt", &spec.root, &spec.hashes)?;
        }
        let engine: Box<dyn SpeechToText> = match spec.family {
            speech_model::ModelFamily::Parakeet => {
                let env = crate::downloads::ort_environment()?;
                Box::new(AsrEngine::load(&env, &spec.root, &spec.id, spec.clean, spec.source)?)
            }
            speech_model::ModelFamily::Whisper => Box::new(whisper::WhisperEngine::load(&spec)?),
            other => return Err(format!("Unknown speech-to-text model family {}.", other.label())),
        };
        if engine.model_id() != spec.id.as_str() || engine.source() != spec.source {
            return Err("Speech engine does not match the chosen model.".into());
        }
        *guard = Some((key, std::time::Instant::now(), engine));
    }
    let (_, last_used, engine) = guard.as_mut().ok_or("The speech engine could not be loaded.")?;
    *last_used = std::time::Instant::now();
    let text = engine.transcribe(samples)?;
    // Only the "stt" model has a cleaning variant; for every other model "Tidy my words" tidies the text itself.
    let tidy = !spec.clean && crate::voice_models::load().stt_clean;
    Ok(if tidy { tidy_words(&text) } else { text })
}

/// Pure: drops filler words (um, uh, er, ah, hmm) and a word repeated straight after itself ("the the"), keeping punctuation.
pub(crate) fn tidy_words(text: &str) -> String {
    const FILLERS: [&str; 7] = ["um", "umm", "uh", "uhh", "er", "ah", "hmm"];
    let bare = |word: &str| word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let mut kept: Vec<&str> = Vec::new();
    for word in text.split_whitespace() {
        let core = bare(word);
        if FILLERS.contains(&core.as_str()) {
            continue;
        }
        if kept.last().is_some_and(|last| !core.is_empty() && bare(last) == core && !last.ends_with(['.', '!', '?', ','])) {
            kept.pop();
        }
        kept.push(word);
    }
    kept.join(" ")
}

pub(crate) fn transcribe_wav(wav: &[u8]) -> Result<String, String> {
    let samples = wav_to_mono_16k(wav)?;
    transcribe_samples(&samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn directml_opt_in_parses_only_explicit_values() {
        for value in [None, Some(""), Some("1"), Some("true"), Some("TRUE"), Some(" true ")] {
            assert!(directml_opt_in(value), "DirectML should be attempted for {value:?}");
        }
        for value in [Some("0"), Some("false"), Some("off"), Some("no"), Some("NO"), Some(" off ")] {
            assert!(!directml_opt_in(value), "CPU was requested for {value:?}");
        }
    }

    #[test]
    fn directml_on_by_default() {
        assert!(directml_opt_in(None), "GPU is tried first on Windows");
        let mut attempted = false;
        let session = open_with_directml_fallback(
            directml_opt_in(None),
            || {
                attempted = true;
                Ok("directml session")
            },
            || Ok("cpu session"),
            |_| {},
        )
        .expect("directml session");
        assert_eq!(session, "directml session");
        assert!(attempted);
    }

    #[test]
    fn directml_falls_back_when_unavailable() {
        let mut directml_attempts = 0;
        let mut cpu_attempts = 0;
        let mut reports = Vec::new();
        let session = open_with_directml_fallback(
            true,
            || {
                directml_attempts += 1;
                Err::<&str, String>("DML device unavailable".into())
            },
            || {
                cpu_attempts += 1;
                Ok("cpu session")
            },
            |message| reports.push(message.to_string()),
        )
        .expect("CPU fallback");
        assert_eq!(session, "cpu session");
        assert_eq!(directml_attempts, 1);
        assert_eq!(cpu_attempts, 1);
        assert_eq!(reports.len(), 1);
        assert_eq!(
            reports[0],
            "charlie ort: DirectML unavailable, using CPU: DML device unavailable"
        );
    }

    #[test]
    fn nemo128_filterbank_matches_pinned_table() {
        let sum: f64 = NEMO128_FB.iter().map(|v| *v as f64).sum();
        assert_eq!(NEMO128_FB.len(), 32896);
        assert!((sum - 4.0904876270).abs() < 1e-9, "{sum:.10}");
    }

    #[test]
    fn pinned_file_verification_fails_closed() {
        let dir = std::env::temp_dir().join(format!("charlie-voice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("model.bin");
        std::fs::write(&file, b"abc").unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_pinned_file(&file, abc).is_ok());
        std::fs::write(&file, b"abd").unwrap();
        assert!(verify_pinned_file(&file, abc).unwrap_err().contains("SHA-256"));
        assert!(verify_pinned_file(&dir.join("missing.bin"), abc).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preemphasis_keeps_first_sample_and_zeroes_tail() {
        let out = preemphasis(&[1.0, 2.0, 3.0, 9.0], 3, 0.97);
        assert_eq!(out.len(), 4);
        assert!((out[0] - 1.0).abs() < 1e-6);
        assert!((out[1] - (2.0 - 0.97)).abs() < 1e-6);
        assert!((out[2] - (3.0 - 0.97 * 2.0)).abs() < 1e-6);
        assert_eq!(out[3], 0.0);
    }

    #[test]
    fn hanning_window_is_centered_in_fft_frame() {
        let w = hanning_padded(WINDOW_SIZE, FFT_SIZE);
        assert_eq!(w.len(), FFT_SIZE);
        assert_eq!(w[0], 0.0);
        assert_eq!(w[56], 0.0);
        assert!(w[57] > 0.0);
        assert!(w[255] > 0.99);
        assert_eq!(w[456], 0.0);
    }

    #[test]
    fn fft_power_of_constant_is_dc_only() {
        let frame = vec![1.0; FFT_SIZE];
        let p = fft_power(&frame);
        assert_eq!(p.len(), FFT_SIZE / 2 + 1);
        assert!((p[0] - (FFT_SIZE as f32).powi(2)).abs() < 1.0);
        assert!(p[1] < 1e-3);
    }

    #[test]
    fn log_mel_uses_log_zero_guard() {
        let power = vec![0.0, 1.0, 0.0];
        let fb = vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let mel = log_mel(&power, &fb, 2);
        assert!((mel[0] - LOG_ZERO_GUARD.ln()).abs() < 1e-4);
        assert!((mel[1] - 1.0f32.ln()).abs() < 1e-4);
    }

    #[test]
    fn normalization_zero_mean_unit_variance_per_band() {
        let logmel = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let out = normalize_features(&logmel, 3, 2);
        assert_eq!(out.len(), 6);
        for band in 0..2 {
            let col: Vec<f32> = (0..3).map(|f| out[f * 2 + band]).collect();
            let mean: f32 = col.iter().sum::<f32>() / 3.0;
            assert!(mean.abs() < 1e-5, "band {band} mean {mean}");
        }
        assert!(out[4] > out[2] && out[2] > out[0]);
    }

    #[test]
    fn nemo_features_shape_and_length() {
        let samples = vec![0.0f32; SAMPLE_RATE];
        let f = nemo_features(&samples, samples.len()).expect("features");
        assert_eq!(f.frames, SAMPLE_RATE / HOP_SIZE);
        assert_eq!(f.data.len(), FEATURE_SIZE * f.frames);
        assert!(f.data.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn argmax_is_first_maximum_and_rejects_empty() {
        assert_eq!(argmax(&[0.1, 0.5, 0.5, 0.2]), Some(1));
        assert_eq!(argmax(&[]), None);
        assert_eq!(argmax(&[f32::NAN, 1.0]), Some(1));
    }

    #[test]
    fn tdt_emits_on_blank_and_duration() {
        let vocab = 4usize;
        let mut calls = 0;
        let ids = greedy_tdt_decode(3, vocab, 3, 5, 10, |_, t| {
            calls += 1;
            let mut v = vec![0.0; vocab];
            v[3] = 1.0;
            let mut d = vec![0.0; 5];
            if t == 1 {
                v[1] = 2.0;
                d[2] = 1.0;
            } else {
                d[0] = 1.0;
            }
            Ok((v, d))
        })
        .expect("decode");
        assert_eq!(calls, 2);
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn tdt_advances_by_duration_and_respects_max_tokens() {
        let mut frames = Vec::new();
        let ids = greedy_tdt_decode(6, 3, 2, 5, 2, |_, t| {
            frames.push(t);
            let v = vec![0.0, 1.0, 0.0];
            let mut d = vec![0.0; 5];
            d[3] = 1.0;
            Ok((v, d))
        })
        .expect("decode");
        assert_eq!(frames, vec![0, 3]);
        assert_eq!(ids, vec![1, 1]);
    }

    #[test]
    fn tdt_rejects_bad_logits() {
        assert!(greedy_tdt_decode(1, 3, 2, 5, 10, |_, _| Ok((vec![0.0], vec![0.0; 5]))).is_err());
        assert_eq!(greedy_tdt_decode(1, 3, 2, 5, 10, |_, _| Err("boom".into())).unwrap_err(), "boom");
    }

    #[test]
    fn vocab_join_handles_sentencepiece_and_specials() {
        let vocab = parse_vocab("▁hello 0\n▁world 1\n<blk> 2\n<|end|> 3\n").expect("vocab");
        assert_eq!(vocab.len(), 4);
        assert_eq!(vocab[0], " hello");
        assert_eq!(join_tokens(&[0, 1, 2, 3], &vocab), "hello world");
    }

    #[test]
    fn wav_parser_downsamples_mono_and_mixes_stereo() {
        let wav = crate::companion::mic_wav(&[0.5; 48_000], 48_000);
        let samples = wav_to_mono_16k(&wav).expect("16k wav");
        assert_eq!(samples.len(), 16_000);
        assert!((samples[0] - 0.5).abs() < 0.01);
        let mut stereo = Vec::new();
        stereo.extend_from_slice(b"RIFF");
        stereo.extend_from_slice(&0u32.to_le_bytes());
        stereo.extend_from_slice(b"WAVEfmt ");
        stereo.extend_from_slice(&16u32.to_le_bytes());
        stereo.extend_from_slice(&1u16.to_le_bytes());
        stereo.extend_from_slice(&2u16.to_le_bytes());
        stereo.extend_from_slice(&16_000u32.to_le_bytes());
        stereo.extend_from_slice(&64_000u32.to_le_bytes());
        stereo.extend_from_slice(&4u16.to_le_bytes());
        stereo.extend_from_slice(&16u16.to_le_bytes());
        stereo.extend_from_slice(b"data");
        stereo.extend_from_slice(&8u32.to_le_bytes());
        stereo.extend_from_slice(&16384i16.to_le_bytes());
        stereo.extend_from_slice(&(-16384i16).to_le_bytes());
        stereo.extend_from_slice(&32767i16.to_le_bytes());
        stereo.extend_from_slice(&0i16.to_le_bytes());
        let mixed = wav_to_mono_16k(&stereo).expect("stereo");
        assert_eq!(mixed.len(), 2);
        assert!(mixed[0].abs() < 0.001);
        assert!((mixed[1] - 0.5).abs() < 0.01);
        assert!(wav_to_mono_16k(b"not a wav").is_err());
    }

    #[test]
    #[ignore = "loads the pinned local speech model over a SAPI WAV; set CHARLIE_STT_WAV, CHARLIE_MODELS_ROOT and CHARLIE_ORT_DLL"]
    fn probe_sapi_wav_transcribes() {
        let path = std::env::var_os("CHARLIE_STT_WAV")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("opencode").join("charlie-ask.wav"));
        let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        let text = transcribe_wav(&bytes).expect("transcribe");
        println!("charlie stt: {text:?}");
        assert!(text.to_lowercase().contains("screen"), "expected the spoken question to mention the screen, got {text:?}");
    }
}

#[cfg(test)]
mod tidy_tests {
    #[test]
    fn tidy_drops_fillers_and_stutters() {
        assert_eq!(super::tidy_words("um I want the the blue one, uh please"), "I want the blue one, please");
        assert_eq!(super::tidy_words("Stop. Stop the music"), "Stop. Stop the music");
    }
}
