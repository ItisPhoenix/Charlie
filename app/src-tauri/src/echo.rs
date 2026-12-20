//! Acoustic echo cancellation for speakers: WebRTC AEC3 (Sonora, BSD-3-Clause) on 10 ms 16 kHz frames.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use sonora::config::EchoCanceller as SonoraEchoCanceller;
use sonora::{AudioProcessing, Config, StreamConfig};

pub(crate) const SAMPLE_RATE: u32 = 16_000;
const FRAME_SAMPLES: usize = SAMPLE_RATE as usize / 100;
/// Never keep more than 100 ms of playback reference; stale echo reference misaligns the canceller.
const REFERENCE_MAX: usize = SAMPLE_RATE as usize / 10;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static REFERENCE: Mutex<VecDeque<f32>> = Mutex::new(VecDeque::new());

/// True while the continuous microphone runs through echo cancellation.
pub(crate) fn echo_cancellation_running() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

pub(crate) fn clear_reference() {
    crate::lock_recovering(&REFERENCE).clear();
}

/// Resamples played audio from the device rate to the 16 kHz mono echo reference.
pub(crate) struct PlaybackTap {
    rate: u32,
    phase: u64,
    sum: f32,
    count: u32,
}

impl PlaybackTap {
    pub(crate) fn new(rate: u32) -> Self {
        Self { rate, phase: 0, sum: 0.0, count: 0 }
    }

    /// Records one played frame (mono) at the device rate.
    pub(crate) fn push(&mut self, sample: f32) {
        if self.rate == 0 || !sample.is_finite() {
            return;
        }
        self.sum += sample;
        self.count += 1;
        self.phase += u64::from(SAMPLE_RATE);
        if self.phase >= u64::from(self.rate) {
            self.phase %= u64::from(self.rate);
            let average = self.sum / self.count.max(1) as f32;
            self.sum = 0.0;
            self.count = 0;
            push_reference(average);
        }
    }
}

fn push_reference(sample: f32) {
    let mut reference = crate::lock_recovering(&REFERENCE);
    if reference.len() >= REFERENCE_MAX {
        reference.pop_front();
    }
    reference.push_back(sample);
}

/// Next 10 ms of played audio; missing samples stay silent.
fn next_reference() -> Vec<f32> {
    let mut reference = crate::lock_recovering(&REFERENCE);
    let mut frame = vec![0.0f32; FRAME_SAMPLES];
    for slot in frame.iter_mut() {
        *slot = reference.pop_front().unwrap_or(0.0);
    }
    frame
}

/// Trims saved played audio so the reference stays close to the microphone chunk being processed.
fn trim_reference(max: usize) {
    let mut reference = crate::lock_recovering(&REFERENCE);
    while reference.len() > max {
        reference.pop_front();
    }
}

/// Processes the continuous microphone stream through AEC3.
pub(crate) struct EchoCanceller {
    apm: AudioProcessing,
    pending: Vec<f32>,
}

impl EchoCanceller {
    pub(crate) fn new() -> Self {
        let config = Config {
            echo_canceller: Some(SonoraEchoCanceller::default()),
            ..Default::default()
        };
        let stream = StreamConfig::new(SAMPLE_RATE, 1);
        let apm = AudioProcessing::builder()
            .config(config)
            .capture_config(stream)
            .render_config(stream)
            .build();
        clear_reference();
        ACTIVE.store(true, Ordering::Release);
        Self { apm, pending: Vec::with_capacity(FRAME_SAMPLES * 2) }
    }

    /// Echo-reduces one 16 kHz mono chunk and returns 10 ms frame-aligned samples.
    pub(crate) fn process(&mut self, input: &[i16]) -> Vec<i16> {
        self.pending.extend(input.iter().map(|&sample| f32::from(sample) / 32768.0));
        let frames = self.pending.len() / FRAME_SAMPLES;
        if frames == 0 {
            return Vec::new();
        }
        // Keep the reference to this chunk plus a little scheduling jitter; older audio is stale.
        trim_reference(frames * FRAME_SAMPLES + FRAME_SAMPLES);
        let mut output = Vec::with_capacity(frames * FRAME_SAMPLES);
        for _ in 0..frames {
            let capture: Vec<f32> = self.pending.drain(..FRAME_SAMPLES).collect();
            let render = next_reference();
            let mut render_out = vec![0.0f32; FRAME_SAMPLES];
            let mut cleaned = vec![0.0f32; FRAME_SAMPLES];
            let ok = self.apm.process_render_f32(&[&render], &mut [&mut render_out]).is_ok()
                && self.apm.process_capture_f32(&[&capture], &mut [&mut cleaned]).is_ok();
            if ok {
                output.extend(cleaned.into_iter().map(|sample| (sample.clamp(-1.0, 1.0) * 32767.0) as i16));
            } else {
                ACTIVE.store(false, Ordering::Release);
                output.extend(capture.into_iter().map(|sample| (sample.clamp(-1.0, 1.0) * 32767.0) as i16));
            }
        }
        output
    }
}

impl Drop for EchoCanceller {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
        clear_reference();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn playback_tap_resamples_to_16k_reference() {
        let _guard = crate::lock_recovering(&TEST_LOCK);
        clear_reference();
        let mut tap = PlaybackTap::new(48_000);
        for _ in 0..480 {
            tap.push(0.5);
        }
        let reference = crate::lock_recovering(&REFERENCE);
        assert_eq!(reference.len(), 160);
        assert!(reference.iter().all(|sample| (*sample - 0.5).abs() < 1e-6));
    }

    #[test]
    fn aec_runs_on_mic_chunks_and_reduces_direct_echo() {
        let _guard = crate::lock_recovering(&TEST_LOCK);
        clear_reference();
        let mut aec = EchoCanceller::new();
        assert!(echo_cancellation_running());
        let chunk = 640usize;
        let mut tap = PlaybackTap::new(16_000);
        let mut before = 0.0f64;
        let mut after = 0.0f64;
        for round in 0..120 {
            let mut input = vec![0i16; chunk];
            for (index, slot) in input.iter_mut().enumerate() {
                let n = round * chunk + index;
                let render = ((n as f32) * 0.043).sin() * 0.35;
                tap.push(render);
                *slot = ((render * 0.6).clamp(-1.0, 1.0) * 32767.0) as i16;
            }
            let output = aec.process(&input);
            assert_eq!(output.len(), input.len());
            if round >= 60 {
                before += input.iter().map(|sample| f64::from(*sample).powi(2)).sum::<f64>();
                after += output.iter().map(|sample| f64::from(*sample).powi(2)).sum::<f64>();
            }
        }
        assert!(before > 0.0);
        assert!(after < before * 0.5, "echo energy after {after:.0} should be well below {before:.0}");
        drop(aec);
        assert!(!echo_cancellation_running());
    }
}
