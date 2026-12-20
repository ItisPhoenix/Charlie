//! Whisper Large v3 Turbo offline recognition through sherpa-onnx; installed files are verified before the recognizer opens.

use crate::voice::speech_model::{self, ModelSource, SpeechToText};
use crate::voice_models::ActiveModelSpec;
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineWhisperModelConfig};

pub(crate) struct WhisperEngine {
    id: String,
    source: ModelSource,
    recognizer: OfflineRecognizer,
}

impl WhisperEngine {
    pub(crate) fn load(spec: &ActiveModelSpec) -> Result<Self, String> {
        if spec.source == ModelSource::Builtin {
            crate::downloads::verify_installed(&spec.id)?;
        }
        let files = speech_model::whisper_files(&spec.root).ok_or("Whisper model files are incomplete.")?;
        for path in [&files.encoder, &files.decoder, &files.tokens] {
            if !path.is_file() {
                return Err(format!("Missing Whisper model file {}.", path.display()));
            }
        }
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.num_threads = 4;
        config.model_config.tokens = Some(files.tokens.to_string_lossy().into_owned());
        config.model_config.whisper = OfflineWhisperModelConfig {
            encoder: Some(files.encoder.to_string_lossy().into_owned()),
            decoder: Some(files.decoder.to_string_lossy().into_owned()),
            language: Some(String::new()),
            task: Some("transcribe".into()),
            ..Default::default()
        };
        let recognizer = OfflineRecognizer::create(&config).ok_or("Whisper model could not be loaded by sherpa-onnx.")?;
        Ok(Self { id: spec.id.clone(), source: spec.source, recognizer })
    }
}

impl SpeechToText for WhisperEngine {
    fn model_id(&self) -> &str {
        &self.id
    }

    fn source(&self) -> ModelSource {
        self.source
    }

    fn transcribe(&mut self, samples: &[f32]) -> Result<String, String> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        let stream = self.recognizer.create_stream();
        stream.accept_waveform(crate::voice::SAMPLE_RATE as i32, samples);
        self.recognizer.decode(&stream);
        let result = stream.get_result().ok_or("Whisper returned no result.")?;
        Ok(result.text.trim().to_string())
    }
}
