//! Silero voice activity detection through ONNX Runtime plus a pure hysteresis gate.

use super::ort_session;

pub(crate) const VAD_FRAME_SAMPLES: usize = 512;
pub(crate) const DEFAULT_VAD_SILENCE_MS: u32 = 600;
const VAD_SAMPLE_RATE: i64 = 16_000;
const VAD_STATE_SHAPE: [usize; 3] = [2, 1, 128];
const VAD_STATE_LEN: usize = 2 * 128;
const SPEECH_START_PROBABILITY: f32 = 0.5;
const SPEECH_END_PROBABILITY: f32 = 0.35;

pub(crate) fn installed() -> bool {
    crate::downloads::is_installed("silero-vad")
}

pub(crate) fn installed_view() -> bool {
    installed()
}

pub(crate) struct Vad {
    session: ort::session::Session,
    state: Vec<f32>,
}

impl Vad {
    pub(crate) fn load() -> Result<Self, String> {
        crate::downloads::verify_installed("silero-vad")?;
        let dir = crate::downloads::model_dir("silero-vad").ok_or_else(|| "Voice activity model folder is unavailable.".to_string())?;
        let env = crate::downloads::ort_environment()?;
        let session = ort_session(&env, &dir.join("onnx").join("model.onnx"), "voice activity")?;
        Ok(Self { session, state: vec![0.0; VAD_STATE_LEN] })
    }

    pub(crate) fn reset(&mut self) {
        self.state.fill(0.0);
    }

    pub(crate) fn probability(&mut self, frame: &[f32]) -> Result<f32, String> {
        if frame.len() != VAD_FRAME_SAMPLES {
            return Err(format!("voice activity frame must be {VAD_FRAME_SAMPLES} samples, got {}", frame.len()));
        }
        let input = ort::value::Tensor::from_array(([1usize, VAD_FRAME_SAMPLES], frame.to_vec()))
            .map_err(|error| format!("voice activity input failed: {error}"))?;
        let state = ort::value::Tensor::from_array((VAD_STATE_SHAPE, self.state.clone()))
            .map_err(|error| format!("voice activity state input failed: {error}"))?;
        let sr = ort::value::Tensor::from_array(((), vec![VAD_SAMPLE_RATE]))
            .map_err(|error| format!("voice activity sample rate input failed: {error}"))?;
        let (probability, next_state) = {
            let outputs = self
                .session
                .run(ort::inputs! { "input" => input, "state" => state, "sr" => sr })
                .map_err(|error| format!("voice activity inference failed: {error}"))?;
            let (_, output) = outputs
                .get("output")
                .ok_or("missing ONNX output output")?
                .try_extract_tensor::<f32>()
                .map_err(|error| format!("cannot read voice activity output: {error}"))?;
            let probability = output.first().copied().ok_or("voice activity output is empty")?;
            let (_, state) = outputs
                .get("stateN")
                .ok_or("missing ONNX output stateN")?
                .try_extract_tensor::<f32>()
                .map_err(|error| format!("cannot read voice activity state: {error}"))?;
            if state.len() != VAD_STATE_LEN {
                return Err(format!("unexpected voice activity state length {}", state.len()));
            }
            (probability, state.to_vec())
        };
        self.state = next_state;
        Ok(probability)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VadEvent {
    None,
    SpeechStart,
    SpeechEnd,
}

pub(crate) struct VadGate {
    speaking: bool,
    silence_limit_ms: u32,
    silence_elapsed_ms: u32,
}

impl Default for VadGate {
    fn default() -> Self {
        Self::new(DEFAULT_VAD_SILENCE_MS)
    }
}

impl VadGate {
    pub(crate) fn new(silence_limit_ms: u32) -> Self {
        Self { speaking: false, silence_limit_ms, silence_elapsed_ms: 0 }
    }

    pub(crate) fn speaking(&self) -> bool {
        self.speaking
    }

    pub(crate) fn feed(&mut self, prob: f32, frame_ms: u32) -> VadEvent {
        if !self.speaking {
            if prob >= SPEECH_START_PROBABILITY {
                self.speaking = true;
                self.silence_elapsed_ms = 0;
                return VadEvent::SpeechStart;
            }
            return VadEvent::None;
        }
        if prob >= SPEECH_END_PROBABILITY {
            self.silence_elapsed_ms = 0;
            return VadEvent::None;
        }
        self.silence_elapsed_ms = self.silence_elapsed_ms.saturating_add(frame_ms);
        if self.silence_elapsed_ms >= self.silence_limit_ms {
            self.speaking = false;
            self.silence_elapsed_ms = 0;
            VadEvent::SpeechEnd
        } else {
            VadEvent::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vad_ends_text_brain_turn() {
        let mut gate = VadGate::new(600);
        assert_eq!(gate.feed(0.8, 32), VadEvent::SpeechStart);
        assert!(gate.speaking());
        for _ in 0..5 {
            assert_eq!(gate.feed(0.9, 32), VadEvent::None);
        }
        // A pause under 600 ms and a low-confidence speech frame keep the turn open.
        for _ in 0..10 {
            assert_eq!(gate.feed(0.1, 32), VadEvent::None);
        }
        assert_eq!(gate.feed(0.4, 32), VadEvent::None);
        assert!(gate.speaking());
        for _ in 0..10 {
            assert_eq!(gate.feed(0.05, 32), VadEvent::None);
        }
        assert!(gate.speaking());
        // 18 silent 32 ms frames are 576 ms; the 19th crosses 600 ms and ends the turn.
        for _ in 0..8 {
            assert_eq!(gate.feed(0.05, 32), VadEvent::None);
        }
        assert_eq!(gate.feed(0.05, 32), VadEvent::SpeechEnd);
        assert!(!gate.speaking());
        assert_eq!(gate.feed(0.2, 32), VadEvent::None);
        assert_eq!(gate.feed(0.6, 32), VadEvent::SpeechStart);
    }
}
