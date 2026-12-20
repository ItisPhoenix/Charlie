//! Charlie V3 wake word: the openWakeWord ONNX pipeline (mel + embedding + classifier) with pinned files.

use std::path::{Path, PathBuf};

use super::{ort_session, verify_pinned_file};

pub(crate) const WAKE_THRESHOLD: f32 = 0.75;
pub(crate) const WAKE_RING_SAMPLES: usize = 32_000; // ~2 s at 16 kHz
pub(crate) const WAKE_CHECK_INTERVAL_MS: u64 = 128;
pub(crate) const WAKE_MEL_FRAMES: usize = 76;
pub(crate) const WAKE_EMBED_STRIDE: usize = 8;
pub(crate) const WAKE_TIMESTEPS: usize = 16;
pub(crate) const WAKE_CLASSIFIER_SHA256: &str = "a2d58ef8cd432c78da56e3a4ed0d3146cf5e21b1b0dce0fcfd317c4135c222ee";
pub(crate) const WAKE_MEL_SHA256: &str = "ba2b0e0f8b7b875369a2c89cb13360ff53bac436f2895cced9f479fa65eb176f";
pub(crate) const WAKE_EMBED_SHA256: &str = "70d164290c1d095d1d4ee149bc5e00543250a7316b59f31d056cff7bd3075c1f";

const WAKE_FILES: [(&str, &str); 3] = [
    ("melspectrogram.onnx", WAKE_MEL_SHA256),
    ("embedding_model.onnx", WAKE_EMBED_SHA256),
    ("charlie_v3.onnx", WAKE_CLASSIFIER_SHA256),
];

pub(crate) fn wake_triggered(score: f32, threshold: f32) -> bool {
    score.is_finite() && score >= threshold
}

pub(crate) fn mel_transform(mel: &mut [f32]) {
    for value in mel.iter_mut() {
        *value = *value / 10.0 + 2.0;
    }
}

pub(crate) fn wake_windows(frames: usize) -> Vec<(usize, usize)> {
    if frames < WAKE_MEL_FRAMES {
        return Vec::new();
    }
    (0..=frames - WAKE_MEL_FRAMES)
        .step_by(WAKE_EMBED_STRIDE)
        .map(|start| (start, start + WAKE_MEL_FRAMES))
        .collect()
}

/// Left-zero-pad embedding rows to exactly `timesteps`. Row-major [n, dim].
pub(crate) fn pad_embeddings(rows: &[f32], dim: usize, rows_count: usize, timesteps: usize) -> Vec<f32> {
    if dim == 0 || timesteps == 0 {
        return Vec::new();
    }
    let needed = rows_count * dim;
    if rows.len() < needed {
        return Vec::new();
    }
    let take = rows_count.min(timesteps);
    let mut out = vec![0.0f32; (timesteps - take) * dim];
    out.extend_from_slice(&rows[(rows_count - take) * dim..needed]);
    out
}

pub(crate) fn model_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CHARLIE_WAKE_DIR").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    crate::downloads::model_dir("wake")
}

pub(crate) fn installed() -> bool {
    model_dir().is_some_and(|dir| WAKE_FILES.iter().all(|(name, _)| dir.join(name).is_file()))
}

fn verify_files(dir: &Path) -> Result<(), String> {
    for (name, sha256) in WAKE_FILES {
        let path = dir.join(name);
        if !path.is_file() {
            return Err(format!("Wake word model file is missing: {}", path.display()));
        }
        verify_pinned_file(&path, sha256)?;
    }
    Ok(())
}

pub(crate) struct WakeDetector {
    mel: ort::session::Session,
    embed: ort::session::Session,
    classifier: ort::session::Session,
    classifier_input: String,
    classifier_output: String,
    threshold: f32,
}

impl WakeDetector {
    pub(crate) fn load() -> Result<Self, String> {
        let dir = model_dir().ok_or_else(|| "Wake word model folder is unavailable.".to_string())?;
        verify_files(&dir)?;
        let env = crate::downloads::ort_environment()?;
        let mel = ort_session(&env, &dir.join("melspectrogram.onnx"), "wake mel")?;
        let embed = ort_session(&env, &dir.join("embedding_model.onnx"), "wake embedding")?;
        let classifier = ort_session(&env, &dir.join("charlie_v3.onnx"), "wake classifier")?;
        let classifier_input = classifier
            .inputs()
            .first()
            .map(|input| input.name().to_string())
            .ok_or_else(|| "wake classifier has no input".to_string())?;
        let classifier_output = classifier
            .outputs()
            .first()
            .map(|output| output.name().to_string())
            .ok_or_else(|| "wake classifier has no output".to_string())?;
        Ok(Self { mel, embed, classifier, classifier_input, classifier_output, threshold: WAKE_THRESHOLD })
    }

    pub(crate) fn score(&mut self, samples: &[f32]) -> Result<f32, String> {
        if samples.len() < 1_600 {
            return Ok(0.0);
        }
        let (frames, mut mel) = {
            let input = ort::value::Tensor::from_array(([1usize, samples.len()], samples.to_vec()))
                .map_err(|error| format!("wake mel input failed: {error}"))?;
            let outputs = self
                .mel
                .run(ort::inputs! { "input" => input })
                .map_err(|error| format!("wake mel inference failed: {error}"))?;
            let (shape, data) = outputs
                .get("output")
                .ok_or("missing ONNX output output")?
                .try_extract_tensor::<f32>()
                .map_err(|error| format!("wake mel output failed: {error}"))?;
            // melspectrogram.onnx returns [batch, 1, frames, 32].
            if shape.len() != 4 || shape[3] != 32 {
                return Err("unexpected wake mel shape".into());
            }
            let frames = shape[2] as usize;
            let bins = 32usize;
            if data.len() < frames * bins {
                return Err("unexpected wake mel dimensions".into());
            }
            (frames, data[..frames * bins].to_vec())
        };
        let bins = 32usize;
        mel_transform(&mut mel);
        let windows = wake_windows(frames);
        if windows.is_empty() {
            return Ok(0.0);
        }
        let rows = windows.len();
        let mut batch = Vec::with_capacity(rows * WAKE_MEL_FRAMES * bins);
        for (start, end) in windows {
            for frame in start..end {
                batch.extend_from_slice(&mel[frame * bins..(frame + 1) * bins]);
            }
        }
        let (dim, features) = {
            let embed_input = ort::value::Tensor::from_array(([rows, WAKE_MEL_FRAMES, bins, 1usize], batch))
                .map_err(|error| format!("wake embedding input failed: {error}"))?;
            let embedded = self
                .embed
                .run(ort::inputs! { "input_1" => embed_input })
                .map_err(|error| format!("wake embedding inference failed: {error}"))?;
            let (shape, data) = embedded
                .get("conv2d_19")
                .ok_or("missing ONNX output conv2d_19")?
                .try_extract_tensor::<f32>()
                .map_err(|error| format!("wake embedding output failed: {error}"))?;
            let dim = *shape.last().unwrap_or(&96) as usize;
            if dim == 0 || data.len() < rows * dim {
                return Err("unexpected wake embedding dimensions".into());
            }
            (dim, pad_embeddings(data, dim, rows, WAKE_TIMESTEPS))
        };
        let classifier_input = ort::value::Tensor::from_array(([1usize, WAKE_TIMESTEPS, dim], features))
            .map_err(|error| format!("wake classifier input failed: {error}"))?;
        let scored = self
            .classifier
            .run(ort::inputs! { self.classifier_input.as_str() => classifier_input })
            .map_err(|error| format!("wake classifier inference failed: {error}"))?;
        let (_, score) = scored
            .get(self.classifier_output.as_str())
            .ok_or("missing wake classifier output")?
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("wake classifier output failed: {error}"))?;
        Ok(score.first().copied().unwrap_or(0.0))
    }

    pub(crate) fn is_triggered(&mut self, samples: &[f32]) -> Result<bool, String> {
        Ok(wake_triggered(self.score(samples)?, self.threshold))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_threshold_is_strict_and_finite() {
        assert!(wake_triggered(0.75, WAKE_THRESHOLD));
        assert!(wake_triggered(0.93, WAKE_THRESHOLD));
        assert!(!wake_triggered(0.7499, WAKE_THRESHOLD));
        assert!(!wake_triggered(f32::NAN, WAKE_THRESHOLD));
    }

    #[test]
    fn wake_windows_are_76_frames_stride_8() {
        let w = wake_windows(100);
        assert_eq!(w, vec![(0, 76), (8, 84), (16, 92), (24, 100)]);
        assert!(wake_windows(75).is_empty());
    }

    #[test]
    fn mel_transform_and_padding_follow_openwakeword() {
        let mut mel = vec![10.0, 20.0];
        mel_transform(&mut mel);
        assert_eq!(mel, vec![3.0, 4.0]);
        let rows = vec![1.0, 2.0, 3.0, 4.0]; // two rows, dim 2
        let padded = pad_embeddings(&rows, 2, 2, 4);
        assert_eq!(padded, vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn wake_files_fail_closed_when_missing_or_tampered() {
        let dir = std::env::temp_dir().join(format!("charlie-wake-verify-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(verify_files(&dir).unwrap_err().contains("missing"));
        for (name, _) in WAKE_FILES {
            std::fs::write(dir.join(name), b"not the model").unwrap();
        }
        assert!(verify_files(&dir).unwrap_err().contains("SHA-256"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
