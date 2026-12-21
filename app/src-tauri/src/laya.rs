//! Optional local Laya decision reranker for the fast lane. The model is
//! gitignored and provisioned locally; when it is absent, fails its SHA-256
//! pins, or fails to load, callers keep the deterministic lexical result and
//! never block an auto-click on this tier.
//!
//! Laya is a non-autoregressive ModernBERT decision model. One `choice`
//! sequence is `[CLS] choice question: {instructions} [SEP] [MASK] option ...
//! [SEP] state [SEP]`; the graph returns one logit per `[MASK]` marker. This
//! module mirrors the reference `build_sequence` and calibrated temperatures
//! from the pinned `config.json`.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokenizers::Tokenizer;

/// Pinned hashes of the provisioned `onnx-community/laya-ONNX` fp16 assets.
pub(crate) const MODEL_SHA256: &str =
    "027403a80579f1546bac9831383c00ab9469a4e7c37aa8f68fdcecd85f8ef29e";
pub(crate) const DATA_SHA256: &str =
    "6631bd51ee258787336568fda528ae3534fb5a3e13386558e7502043cbff4828";
pub(crate) const TOKENIZER_SHA256: &str =
    "6c8aaa9a542084f2457eab775d4eeb51f92a70c0fd9de28d5edb0ddec3c08d30";
pub(crate) const CONFIG_SHA256: &str =
    "1a888f1373542026f6e09b4bdfa746eb6ed6cd0713187cf18c5602e92993bb0c";

const MODEL_ENV: &str = "CHARLIE_LAYA_MODEL";
const MODEL_FILE: &str = "model_fp16.onnx";
const DATA_FILE: &str = "model_fp16.onnx_data";
const TOKENIZER_FILE: &str = "tokenizer.json";
const CONFIG_FILE: &str = "config.json";
const MAX_CHOICE_OPTIONS: usize = 64;
const MAX_STATE_TOKENS: usize = 8192;
const CLS_TOKEN_ID: i64 = 50281;
const SEP_TOKEN_ID: i64 = 50282;
const MASK_TOKEN_ID: i64 = 50284;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChoiceOption {
    pub label: String,
    pub description: String,
}

impl ChoiceOption {
    fn rendered(&self) -> String {
        if self.description.trim().is_empty() {
            self.label.clone()
        } else {
            format!("{}: {}", self.label, self.description)
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct ConfigDocument {
    laya: LayaSection,
}

#[derive(Debug, Clone, Deserialize)]
struct LayaSection {
    max_len: usize,
    head_max_len: usize,
    max_option_tokens: usize,
    temperature: Vec<f32>,
    #[serde(default)]
    temperature_by_options: BTreeMap<String, f32>,
    #[serde(default = "default_temperature_clamp")]
    temperature_clamp: [f32; 2],
}

fn default_temperature_clamp() -> [f32; 2] {
    [0.5, 5.0]
}

#[derive(Debug, Clone, PartialEq)]
struct ChoiceSequence {
    ids: Vec<i64>,
    markers: Vec<usize>,
}

// ---------------------------------------------------------------------------
// Model files / availability
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
struct ModelFiles {
    model: PathBuf,
    data: PathBuf,
    tokenizer: PathBuf,
    config: PathBuf,
}

fn files_from_model_path(model: PathBuf, root: PathBuf) -> ModelFiles {
    let data = model.with_file_name(DATA_FILE);
    ModelFiles {
        model,
        data,
        tokenizer: root.join(TOKENIZER_FILE),
        config: root.join(CONFIG_FILE),
    }
}

fn default_root() -> PathBuf {
    crate::downloads::models_root().join("laya-onnx")
}

fn resolve_model_files(override_path: Option<PathBuf>, default_root: PathBuf) -> ModelFiles {
    let Some(path) = override_path.filter(|value| !value.as_os_str().is_empty()) else {
        let model = default_root.join("onnx").join(MODEL_FILE);
        return files_from_model_path(model, default_root);
    };
    if path.extension().is_some_and(|ext| ext == "onnx") || path.is_file() {
        let root = match path.parent() {
            Some(parent) if parent.file_name().is_some_and(|name| name == "onnx") => {
                parent.parent().unwrap_or(parent).to_path_buf()
            }
            Some(parent) => parent.to_path_buf(),
            None => default_root,
        };
        return files_from_model_path(path, root);
    }
    // A directory override: either the model root (containing `onnx/`) or the
    // `onnx/` directory itself.
    if path.join("onnx").join(MODEL_FILE).is_file() || path.join("onnx").is_dir() {
        return files_from_model_path(path.join("onnx").join(MODEL_FILE), path);
    }
    if path.join(MODEL_FILE).is_file()
        || path.file_name().is_some_and(|name| name == "onnx")
    {
        let root = path.parent().unwrap_or(&default_root).to_path_buf();
        return files_from_model_path(path.join(MODEL_FILE), root);
    }
    files_from_model_path(path.join("onnx").join(MODEL_FILE), path)
}

fn model_files() -> ModelFiles {
    resolve_model_files(
        std::env::var_os(MODEL_ENV).map(PathBuf::from),
        default_root(),
    )
}

fn is_nonempty_file(path: &Path) -> bool {
    path.is_file() && std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0)
}

fn files_present(files: &ModelFiles) -> bool {
    is_nonempty_file(&files.model)
        && is_nonempty_file(&files.data)
        && is_nonempty_file(&files.tokenizer)
        && is_nonempty_file(&files.config)
}

/// True when all pinned model files exist and no earlier load attempt in this
/// process has failed. A failed load is cached so a corrupt model is not
/// re-hashed on every fast-lane call.
pub(crate) fn available() -> bool {
    files_present(&model_files())
        && !matches!(&*crate::lock_recovering(&STATE), State::Failed(_))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("Laya file open failed at {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Laya file read failed at {}: {error}", path.display()))?;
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

fn verify_pin(path: &Path, expected: &str, label: &str) -> Result<(), String> {
    let actual = sha256_file(path)?;
    if actual != expected {
        return Err(format!(
            "Laya {label} SHA-256 mismatch at {}: got {actual}, expected {expected}",
            path.display()
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Session (loaded once; inference serialized under the state lock)
// ---------------------------------------------------------------------------

struct Model {
    // Kept alive for the session's lifetime.
    _env: ort::environment::Environment,
    session: ort::session::Session,
    tokenizer: Tokenizer,
    config: LayaSection,
}

enum State {
    Unloaded,
    Ready(Model, std::time::Instant),
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Unloaded);

/// Drops the cached Laya reranker session if it has been unused for at least `max_idle`.
pub(crate) fn unload_idle(max_idle: std::time::Duration) -> bool {
    let Ok(mut guard) = STATE.try_lock() else { return false };
    let expired = matches!(&*guard, State::Ready(_, last_used) if last_used.elapsed() >= max_idle);
    if expired {
        *guard = State::Unloaded;
        return true;
    }
    false
}

fn load_model(env: ort::environment::Environment, files: &ModelFiles) -> Result<Model, String> {
    verify_pin(&files.config, CONFIG_SHA256, "config")?;
    verify_pin(&files.tokenizer, TOKENIZER_SHA256, "tokenizer")?;
    verify_pin(&files.model, MODEL_SHA256, "model")?;
    verify_pin(&files.data, DATA_SHA256, "weights")?;

    let config_text = std::fs::read_to_string(&files.config)
        .map_err(|error| format!("Laya config read failed: {error}"))?;
    let parsed: ConfigDocument = serde_json::from_str(&config_text)
        .map_err(|error| format!("Laya config parse failed: {error}"))?;
    let config = parsed.laya;
    if config.max_len < 16
        || config.head_max_len < 16
        || config.max_option_tokens < 4
        || config.temperature.len() < 3
        || config.temperature_clamp[0] <= 0.0
        || config.temperature_clamp[0] > config.temperature_clamp[1]
    {
        return Err("Laya config has invalid sequence or temperature limits".into());
    }

    let tokenizer = Tokenizer::from_file(&files.tokenizer)
        .map_err(|error| format!("Laya tokenizer load failed: {error}"))?;
    let session = crate::voice::ort_session_optimized(&env, &files.model, "Laya")?;
    Ok(Model {
        _env: env,
        session,
        tokenizer,
        config,
    })
}

fn with_model<T>(run: impl FnOnce(&mut Model) -> Result<T, String>) -> Result<T, String> {
    {
        let mut guard = crate::lock_recovering(&STATE);
        match &mut *guard {
            State::Ready(model, last_used) => {
                *last_used = std::time::Instant::now();
                return run(model);
            }
            State::Failed(error) => return Err(error.clone()),
            State::Unloaded => {}
        }
    }
    // Environment acquisition happens outside STATE so a transient runtime
    // error does not latch the reranker as failed.
    let env = crate::downloads::ort_environment()?;
    let files = model_files();
    // Re-check after waiting for the environment: another caller may have
    // completed the load or claimed the failure.
    {
        let mut guard = crate::lock_recovering(&STATE);
        match &mut *guard {
            State::Ready(model, last_used) => {
                *last_used = std::time::Instant::now();
                return run(model);
            }
            State::Failed(error) => return Err(error.clone()),
            State::Unloaded => match load_model(env, &files) {
                Ok(model) => {
                    *guard = State::Ready(model, std::time::Instant::now());
                    match &mut *guard {
                        State::Ready(model, last_used) => {
                            *last_used = std::time::Instant::now();
                            run(model)
                        }
                        State::Failed(error) => Err(error.clone()),
                        State::Unloaded => Err("Laya model state inconsistent".into()),
                    }
                }
                Err(error) => {
                    *guard = State::Failed(error.clone());
                    Err(error)
                }
            },
        }
    }
}

// ---------------------------------------------------------------------------
// Reference sequence builder / decoding (pure)
// ---------------------------------------------------------------------------

fn encode_text(tokenizer: &Tokenizer, text: &str) -> Result<Vec<i64>, String> {
    let sanitized = text.replace("[MASK]", " ");
    if sanitized.is_empty() {
        return Ok(Vec::new());
    }
    let encoding = tokenizer
        .encode(sanitized.as_str(), false)
        .map_err(|error| format!("Laya tokenizer encode failed: {error}"))?;
    Ok(encoding.get_ids().iter().map(|&id| i64::from(id)).collect())
}

fn build_choice_sequence(
    config: &LayaSection,
    encode: &impl Fn(&str) -> Result<Vec<i64>, String>,
    instructions: &str,
    options: &[ChoiceOption],
    state: &str,
) -> Result<ChoiceSequence, String> {
    if options.len() < 2 {
        return Err("Laya choice needs at least two options".into());
    }
    if options.len() > MAX_CHOICE_OPTIONS {
        return Err(format!(
            "Laya choice accepts at most {MAX_CHOICE_OPTIONS} options"
        ));
    }
    if instructions.trim().is_empty() || state.trim().is_empty() {
        return Err("Laya choice needs instructions and state".into());
    }
    let mut option_ids: Vec<Vec<i64>> = Vec::with_capacity(options.len());
    for option in options {
        let mut ids = vec![MASK_TOKEN_ID];
        let text = format!(" {}", option.rendered());
        ids.extend(
            encode(&text)?
                .into_iter()
                .take(config.max_option_tokens),
        );
        option_ids.push(ids);
    }
    let total_options = |options: &[Vec<i64>]| -> usize { options.iter().map(Vec::len).sum() };
    let mut budget = config.head_max_len as isize - total_options(&option_ids) as isize;
    if budget < 16 {
        let per = ((config.head_max_len.saturating_sub(16)) / option_ids.len().max(1)).max(4);
        for ids in &mut option_ids {
            ids.truncate(per);
        }
        budget = config.head_max_len as isize - total_options(&option_ids) as isize;
    }
    let head_keep = budget.max(8) as usize;
    let mut head = encode(&format!("choice question: {instructions}"))?;
    head.truncate(head_keep);

    let mut ids = Vec::with_capacity(config.max_len);
    ids.push(CLS_TOKEN_ID);
    ids.extend(head);
    ids.push(SEP_TOKEN_ID);
    let mut markers = Vec::with_capacity(option_ids.len());
    for option in option_ids {
        markers.push(ids.len());
        ids.extend(option);
    }
    ids.push(SEP_TOKEN_ID);

    let state_ids = encode(state)?;
    let room = config
        .max_len
        .saturating_sub(ids.len() + 1)
        .min(MAX_STATE_TOKENS);
    let kept = state_ids.len().min(room);
    ids.extend_from_slice(&state_ids[..kept]);
    ids.push(SEP_TOKEN_ID);
    ids.truncate(config.max_len);

    let option_count = markers.len();
    markers.retain(|position| *position < config.max_len);
    if markers.len() < option_count {
        return Err("Laya question and options do not fit within max_len".into());
    }
    Ok(ChoiceSequence { ids, markers })
}

fn temperature_bucket(option_count: usize) -> &'static str {
    match option_count {
        0..=2 => "2",
        3..=5 => "3-5",
        6..=10 => "6-10",
        _ => "11+",
    }
}

fn clamp_temperature(raw: f32, clamp: [f32; 2]) -> f32 {
    if !raw.is_finite() {
        return 1.0;
    }
    raw.clamp(clamp[0], clamp[1])
}

fn choice_temperature(config: &LayaSection, option_count: usize) -> f32 {
    let key = format!("choice:{}", temperature_bucket(option_count));
    let raw = config
        .temperature_by_options
        .get(&key)
        .copied()
        .or_else(|| config.temperature.first().copied())
        .unwrap_or(1.0);
    clamp_temperature(raw, config.temperature_clamp)
}

fn scaled_softmax(logits: &[f32], temperature: f32) -> Result<Vec<f32>, String> {
    if logits.is_empty() || !temperature.is_finite() || temperature <= 0.0 {
        return Err("Laya logits or temperature invalid".into());
    }
    if logits.iter().any(|value| !value.is_finite()) {
        return Err("Laya returned non-finite logits".into());
    }
    let scaled: Vec<f64> = logits
        .iter()
        .map(|value| f64::from(*value) / f64::from(temperature))
        .collect();
    let max = scaled
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let exps: Vec<f64> = scaled.iter().map(|value| (value - max).exp()).collect();
    let sum: f64 = exps.iter().sum();
    if !sum.is_finite() || sum <= 0.0 {
        return Err("Laya softmax failed".into());
    }
    Ok(exps.into_iter().map(|value| (value / sum) as f32).collect())
}

impl Model {
    fn predict(&mut self, instructions: &str, options: &[ChoiceOption], state: &str) -> Result<Vec<f32>, String> {
        let Model {
            session,
            tokenizer,
            config,
            ..
        } = self;
        let sequence = build_choice_sequence(
            config,
            &|text| encode_text(tokenizer, text),
            instructions,
            options,
            state,
        )?;
        let length = sequence.ids.len();
        let markers = sequence.markers.len();
        if length == 0 || markers == 0 {
            return Err("Laya sequence is empty".into());
        }
        let input_ids = ort::value::Tensor::from_array((
            [1usize, length],
            sequence.ids.clone(),
        ))
        .map_err(|error| format!("Laya input_ids tensor failed: {error}"))?;
        let attention_mask = ort::value::Tensor::from_array((
            [1usize, length],
            vec![1i64; length],
        ))
        .map_err(|error| format!("Laya attention_mask tensor failed: {error}"))?;
        let marker_positions: Vec<i64> = sequence.markers.iter().map(|&pos| pos as i64).collect();
        let marker_pos = ort::value::Tensor::from_array((
            [1usize, markers],
            marker_positions,
        ))
        .map_err(|error| format!("Laya marker_pos tensor failed: {error}"))?;
        let marker_mask = ort::value::Tensor::from_array((
            [1usize, markers],
            vec![true; markers],
        ))
        .map_err(|error| format!("Laya marker_mask tensor failed: {error}"))?;
        let qtype = ort::value::Tensor::from_array((
            [1usize],
            vec![0i64],
        ))
        .map_err(|error| format!("Laya qtype tensor failed: {error}"))?;
        let outputs = session
            .run(ort::inputs! {
                "input_ids" => input_ids,
                "attention_mask" => attention_mask,
                "marker_pos" => marker_pos,
                "marker_mask" => marker_mask,
                "qtype" => qtype
            })
            .map_err(|error| format!("Laya inference failed: {error}"))?;
        let (_, data) = outputs["logits"]
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("Laya logits extraction failed: {error}"))?;
        if data.len() < markers {
            return Err(format!(
                "Laya logits shorter than markers ({}, {})",
                data.len(),
                markers
            ));
        }
        let temperature = choice_temperature(config, markers);
        scaled_softmax(&data[..markers], temperature)
    }
}

/// Score a single `choice` question; returns one probability per option.
pub(crate) fn choose(
    instructions: &str,
    options: &[ChoiceOption],
    state: &str,
) -> Result<Vec<f32>, String> {
    if !available() {
        return Err(format!(
            "Laya model files are missing at {}",
            model_files().model.display()
        ));
    }
    with_model(|model| model.predict(instructions, options, state))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> LayaSection {
        LayaSection {
            max_len: 512,
            head_max_len: 192,
            max_option_tokens: 48,
            temperature: vec![1.636903, 1.251430, 1.983400],
            temperature_by_options: BTreeMap::from([
                ("choice:2".to_string(), 1.906356),
                ("choice:3-5".to_string(), 1.760152),
                ("choice:6-10".to_string(), 1.000016),
                ("choice:11+".to_string(), 0.100583),
            ]),
            temperature_clamp: [0.5, 5.0],
        }
    }

    fn char_tokens(text: &str) -> Vec<i64> {
        text.chars().map(|c| c as i64).collect()
    }

    fn option(label: &str, description: &str) -> ChoiceOption {
        ChoiceOption {
            label: label.into(),
            description: description.into(),
        }
    }

    #[test]
    fn temperature_buckets_clamp_and_fallback_match_reference() {
        let config = test_config();
        assert_eq!(temperature_bucket(2), "2");
        assert_eq!(temperature_bucket(3), "3-5");
        assert_eq!(temperature_bucket(5), "3-5");
        assert_eq!(temperature_bucket(6), "6-10");
        assert_eq!(temperature_bucket(10), "6-10");
        assert_eq!(temperature_bucket(11), "11+");
        assert!((choice_temperature(&config, 4) - 1.760152).abs() < 1e-6);
        // choice:11+ is fitted at 0.1006 but the reference refuses to
        // over-sharpen below 0.5.
        assert_eq!(choice_temperature(&config, 12), 0.5);
        let mut fallback = config;
        fallback.temperature_by_options.clear();
        assert!((choice_temperature(&fallback, 4) - 1.636903).abs() < 1e-6);
        assert_eq!(clamp_temperature(f32::NAN, [0.5, 5.0]), 1.0);
        assert_eq!(clamp_temperature(9.0, [0.5, 5.0]), 5.0);
    }

    #[test]
    fn sequence_builder_places_markers_caps_options_and_clips_state() {
        let mut config = test_config();
        config.max_len = 30;
        config.head_max_len = 24;
        config.max_option_tokens = 8;
        let options = vec![
            option("0", "button Save"),
            option("none", "no match"),
        ];
        let sequence =
            build_choice_sequence(&config, &|text| Ok(char_tokens(text)), "Pick.", &options, "find save")
                .unwrap();
        assert_eq!(sequence.ids[0], CLS_TOKEN_ID);
        assert_eq!(sequence.ids[sequence.markers[0]], MASK_TOKEN_ID);
        assert_eq!(sequence.ids[sequence.markers[1]], MASK_TOKEN_ID);
        assert!(sequence.markers[0] < sequence.markers[1]);
        assert_eq!(sequence.markers, vec![18, 22]);
        // The state is clipped to whatever room remains after the head and
        // the closing separators; the sequence still ends with SEP.
        assert_eq!(sequence.ids.len(), config.max_len);
        assert_eq!(
            &sequence.ids[27..],
            &['f' as i64, 'i' as i64, SEP_TOKEN_ID]
        );
    }

    #[test]
    fn sequence_builder_caps_long_options_and_rejects_invalid_shapes() {
        let mut config = test_config();
        config.max_option_tokens = 4;
        let options = vec![
            option("0", "a very long option description"),
            option("1", "another long option description"),
        ];
        let sequence =
            build_choice_sequence(&config, &|text| Ok(char_tokens(text)), "Pick.", &options, "state")
                .unwrap();
        assert_eq!(sequence.markers.len(), 2);
        assert_eq!(sequence.markers[1] - sequence.markers[0], 5);
        assert!(build_choice_sequence(&config, &|text| Ok(char_tokens(text)), "Pick.", &[option("only", "")], "state")
            .is_err());
        let too_many: Vec<ChoiceOption> = (0..65).map(|i| option(&i.to_string(), "")).collect();
        assert!(build_choice_sequence(&config, &|text| Ok(char_tokens(text)), "Pick.", &too_many, "state")
            .is_err());
        assert!(build_choice_sequence(&config, &|text| Ok(char_tokens(text)), " ", &options, "state")
            .is_err());
        assert!(build_choice_sequence(&config, &|text| Ok(char_tokens(text)), "Pick.", &options, " ")
            .is_err());
    }

    #[test]
    fn scaled_softmax_matches_reference_probe() {
        let logits = [2.1967645f32, -0.7689781, -1.0324997, 0.01413789];
        let probs = scaled_softmax(&logits, 1.760152).unwrap();
        let expected = [0.6118066f32, 0.11346342, 0.0976867, 0.1770433];
        for (actual, want) in probs.iter().zip(expected) {
            assert!((actual - want).abs() < 1e-5, "{actual} vs {want}");
        }
        assert!(scaled_softmax(&[f32::NAN], 1.0).is_err());
        assert!(scaled_softmax(&[], 1.0).is_err());
        assert!(scaled_softmax(&[1.0], 0.0).is_err());
    }

    #[test]
    fn override_resolution_accepts_root_onnx_dir_and_model_file() {
        let root = PathBuf::from("models").join("laya-onnx");
        let default_files = resolve_model_files(None, root.clone());
        assert_eq!(default_files.model, root.join("onnx").join(MODEL_FILE));
        assert_eq!(default_files.data, root.join("onnx").join(DATA_FILE));
        assert_eq!(default_files.tokenizer, root.join(TOKENIZER_FILE));

        let from_root = resolve_model_files(Some(root.clone()), PathBuf::from("unused"));
        assert_eq!(from_root, default_files);
        let from_onnx_dir = resolve_model_files(Some(root.join("onnx")), PathBuf::from("unused"));
        assert_eq!(from_onnx_dir.model, default_files.model);
        assert_eq!(from_onnx_dir.tokenizer, default_files.tokenizer);
        let from_file = resolve_model_files(
            Some(root.join("onnx").join(MODEL_FILE)),
            PathBuf::from("unused"),
        );
        assert_eq!(from_file, default_files);
    }

    #[test]
    fn wrong_sha_refuses_to_load() {
        let path = std::env::temp_dir().join(format!("charlie-laya-wrong-{}.bin", std::process::id()));
        std::fs::write(&path, b"not the pinned model").unwrap();
        let error = verify_pin(&path, MODEL_SHA256, "model").unwrap_err();
        assert!(error.contains("SHA-256 mismatch"), "{error}");
        let expected = sha256_file(&path).unwrap();
        assert!(verify_pin(&path, &expected, "model").is_ok());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    #[ignore = "loads the 842 MB Laya ONNX model and tokenizer from disk"]
    fn probe_live_laya_choice() {
        let tokenizer_path = model_files().tokenizer;
        let tokenizer = Tokenizer::from_file(&tokenizer_path).expect("tokenizer");
        let ids = encode_text(&tokenizer, "choice question: Which button should I click?")
            .expect("encode");
        assert_eq!(
            ids,
            vec![22122, 1953, 27, 6758, 6409, 943, 309, 5532, 32]
        );
        assert_eq!(
            encode_text(&tokenizer, "hello  world").expect("encode spaces"),
            vec![25521, 50276, 10186]
        );
        assert_eq!(encode_text(&tokenizer, " Save").expect("encode save"), vec![23017]);
        let options = vec![
            option("0", "button named \"Save\""),
            option("1", "button named \"Cancel\""),
            option("2", "button named \"Delete\""),
            option("none", "no element matches the request"),
        ];
        let instructions = "Which of these UI elements should be clicked for the request?";
        let started = std::time::Instant::now();
        let load_and_run = choose(instructions, &options, "click Save").expect("laya choose");
        println!(
            "laya probe load+run: {:?} in {:?}",
            load_and_run,
            started.elapsed()
        );
        let warm_started = std::time::Instant::now();
        let warm_run = choose(instructions, &options, "click Save").expect("laya warm choose");
        println!("laya probe warm run: {:?} in {:?}", warm_run, warm_started.elapsed());
        let best = load_and_run
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap()
            .0;
        assert_eq!(best, 0);
        assert!(load_and_run[0] > 0.85);
        assert_eq!(
            load_and_run
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                .unwrap()
                .0,
            warm_run
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                .unwrap()
                .0
        );
    }
}
