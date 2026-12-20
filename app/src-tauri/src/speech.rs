//! One speech owner per response. Playback-driven captions, bounded FIFO,
//! generation fencing, clean interruption/mute. No Python, no watchdog.

use std::collections::VecDeque;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{Device, Sample, SampleFormat, Stream, StreamConfig};

use crate::tts;

pub const MAX_SEGMENTS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeechEvent {
    /// Caption text became audible now (not when it was generated).
    CaptionStarted {
        text: String,
        generation: u64,
    },
    CaptionFinished {
        generation: u64,
    },
    Stopped {
        generation: u64,
    },
}

#[derive(Debug, Clone)]
pub struct SpeechSegment {
    pub pcm: Vec<f32>,
    pub caption: String,
    pub generation: u64,
    /// Source-rate step per device frame; None keeps the caller's fallback step (pure queue tests).
    pub step: Option<f64>,
}

#[derive(Debug, Default)]
struct QueueState {
    segments: VecDeque<SpeechSegment>,
    current: Option<SpeechSegment>,
    position: f64,
    generation: u64,
    muted: bool,
    was_speaking: bool,
    level: f32,
    producer_open: bool,
}

impl QueueState {
    /// Advance one output frame. All decisions are local and deterministic;
    /// the audio callback only writes the returned sample.
    fn next_frame(&mut self, events: &mut Vec<SpeechEvent>, fallback_step: f64) -> f32 {
        if self.muted {
            if self.was_speaking || !self.segments.is_empty() || self.current.is_some() {
                self.segments.clear();
                self.current = None;
                self.position = 0.0;
                self.was_speaking = false;
                events.push(SpeechEvent::Stopped {
                    generation: self.generation,
                });
            }
            return 0.0;
        }
        loop {
            if let Some(segment) = self.current.as_ref() {
                if segment.generation != self.generation {
                    self.current = None;
                    self.position = 0.0;
                    continue;
                }
                let index = self.position.floor() as usize;
                if index < segment.pcm.len() {
                    let fraction = self.position - index as f64;
                    let left = segment.pcm[index] as f64;
                    let right = segment
                        .pcm
                        .get(index + 1)
                        .map(|value| *value as f64)
                        .unwrap_or(left);
                    let sample = left * (1.0 - fraction) + right * fraction;
                    let step = segment.step.unwrap_or(fallback_step);
                    self.position += step;
                    self.was_speaking = true;
                    return sample as f32;
                }
                self.current = None;
                self.position = 0.0;
                continue;
            }
            while let Some(segment) = self.segments.pop_front() {
                if segment.generation == self.generation && !segment.pcm.is_empty() {
                    let text = segment.caption.clone();
                    let generation = segment.generation;
                    self.current = Some(segment);
                    self.was_speaking = true;
                    events.push(SpeechEvent::CaptionStarted { text, generation });
                    break;
                }
            }
            if self.current.is_none() {
                if self.was_speaking && !self.producer_open {
                    self.was_speaking = false;
                    events.push(SpeechEvent::CaptionFinished {
                        generation: self.generation,
                    });
                }
                return 0.0;
            }
        }
    }

    fn is_speaking(&self) -> bool {
        !self.muted && (self.current.is_some() || !self.segments.is_empty())
    }

    fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.segments.clear();
        self.current = None;
        self.position = 0.0;
        self.was_speaking = false;
        self.level = 0.0;
        self.producer_open = false;
    }
}

/// Resampling ratio from the 44.1 kHz synthesis rate to the actual device rate.
/// Linear interpolation at the device boundary — the device rate is never
/// assumed to equal the synthesis rate.
fn ratio(synthesis_rate: usize, device_rate: u32) -> f64 {
    if device_rate == 0 {
        return 1.0;
    }
    synthesis_rate as f64 / device_rate as f64
}

fn select_output(device: &Device) -> Result<(StreamConfig, SampleFormat), String> {
    let config = device
        .default_output_config()
        .map_err(|error| format!("no default output format: {error}"))?;
    let sample_format = match config.sample_format() {
        SampleFormat::F32 => SampleFormat::F32,
        SampleFormat::I16 => SampleFormat::I16,
        other => return Err(format!("unsupported output sample format: {other:?}")),
    };
    Ok((config.config(), sample_format))
}

pub struct SpeechPlayer {
    state: Arc<Mutex<QueueState>>,
    device_rate: u32,
    _stream: Stream,
}

impl SpeechPlayer {
    /// Open exactly one output stream. Failure is returned; no silent fallback.
    pub fn open(events: Sender<SpeechEvent>) -> Result<Arc<Self>, String> {
        let host = cpal::default_host();
        let device = crate::platform::audio_device::default_output_device(&host)
            .ok_or_else(|| "no Windows output device available".to_string())?;
        let (config, format) = select_output(&device)?;
        let device_rate = config.sample_rate;
        let state = Arc::new(Mutex::new(QueueState::default()));
        let callback_state = state.clone();
        let synth_rate = tts::SAMPLE_RATE;
        let step = ratio(synth_rate, device_rate);
        // The callback receives interleaved *samples*, one per channel. Advancing
        // the source once per sample made stereo devices play at 2x speed (the
        // "fast, cartoonish" voice). One source step per frame is correct.
        let channels = (config.channels as usize).max(1);
        let build = |config: StreamConfig| -> Result<Stream, String> {
            match format {
                SampleFormat::F32 => device
                    .build_output_stream(
                        config.clone(),
                        move |data: &mut [f32], _| {
                            let mut local = Vec::new();
                            if let Ok(mut queue) = callback_state.try_lock() {
                                let mut peak = 0.0f32;
                                for frame in data.chunks_mut(channels) {
                                    let sample = queue.next_frame(&mut local, step);
                                    peak = peak.max(sample.abs());
                                    frame.fill(sample);
                                }
                                queue.level = peak.clamp(0.0, 1.0);
                            } else {
                                data.fill(0.0);
                            }
                            for event in local {
                                let _ = events.send(event);
                            }
                        },
                        |error| eprintln!("speech output error: {error}"),
                        None,
                    )
                    .map_err(|error| format!("cannot build F32 output stream: {error}")),
                SampleFormat::I16 => device
                    .build_output_stream(
                        config.clone(),
                        move |data: &mut [i16], _| {
                            let mut local = Vec::new();
                            if let Ok(mut queue) = callback_state.try_lock() {
                                let mut peak = 0.0f32;
                                for frame in data.chunks_mut(channels) {
                                    let source = queue.next_frame(&mut local, step);
                                    peak = peak.max(source.abs());
                                    frame.fill(i16::from_sample(source));
                                }
                                queue.level = peak.clamp(0.0, 1.0);
                            } else {
                                data.fill(0);
                            }
                            for event in local {
                                let _ = events.send(event);
                            }
                        },
                        |error| eprintln!("speech output error: {error}"),
                        None,
                    )
                    .map_err(|error| format!("cannot build I16 output stream: {error}")),
                _ => unreachable!("format selected above"),
            }
        };
        let stream =
            build(config.clone()).map_err(|error| format!("cannot open speech output: {error}"))?;
        stream
            .play()
            .map_err(|error| format!("cannot start speech output: {error}"))?;
        Ok(Arc::new(Self {
            state,
            device_rate,
            _stream: stream,
        }))
    }

    /// Fence older responses. Call once at the start of each new turn.
    pub fn new_turn(&self) -> u64 {
        let mut state = crate::lock_recovering(&self.state);
        state.cancel();
        let generation = state.generation;
        generation
    }

    pub fn begin_stream(&self) -> u64 {
        let mut state = crate::lock_recovering(&self.state);
        state.cancel();
        state.producer_open = true;
        state.generation
    }
    pub fn finish_stream(&self, generation: u64) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "speech state unavailable")?;
        if state.generation != generation {
            return Err("stale speech generation refused".into());
        }
        state.producer_open = false;
        Ok(())
    }
    pub fn has_room(&self, generation: u64) -> Result<bool, String> {
        let state = self.state.lock().map_err(|_| "speech state unavailable")?;
        if state.generation != generation {
            return Err("stale speech generation refused".into());
        }
        Ok(state.segments.len() < MAX_SEGMENTS)
    }
    /// Enqueue exact synthesis units. Caption boundaries are the real spoken
    /// boundaries; no even-split guess can drift mid-sentence.
    pub fn submit_exact(
        &self,
        rate: usize,
        units: Vec<(Vec<f32>, String)>,
        generation: u64,
    ) -> Result<(), String> {
        if units.is_empty() || units.len() > MAX_SEGMENTS {
            return Err("response exceeds the bounded speech queue".into());
        }
        let step = Some(ratio(rate.max(1), self.device_rate));
        let segments: Vec<SpeechSegment> = units
            .into_iter()
            .filter(|(pcm, _)| !pcm.is_empty())
            .map(|(pcm, caption)| SpeechSegment {
                pcm,
                caption,
                generation,
                step,
            })
            .collect();
        if segments.is_empty() {
            return Err("no speech segments produced".into());
        }
        self.push(segments, generation)
    }

    fn push(&self, segments: Vec<SpeechSegment>, generation: u64) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "speech state poisoned".to_string())?;
        if state.generation != generation {
            return Err("stale speech generation refused".into());
        }
        if state.segments.len() + segments.len() > MAX_SEGMENTS {
            return Err("speech queue is full".into());
        }
        state.segments.extend(segments);
        Ok(())
    }

    /// Explicit interruption or mute stops playback now and drops all queued
    /// audio. No generation may resurrect an old response.
    pub fn stop(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.cancel();
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.state
            .lock()
            .map(|state| state.is_speaking())
            .unwrap_or(false)
    }

    /// Peak from the most recent real PCM output block, not a simulated meter.
    pub fn level(&self) -> f32 {
        self.state
            .try_lock()
            .map(|s| if s.is_speaking() { s.level } else { 0.0 })
            .unwrap_or(0.0)
    }
    pub fn device_rate(&self) -> u32 {
        self.device_rate
    }
}

// ---------------------------------------------------------------------------
// Pure queue tests — no audio device, no model, no microphone.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_gap_is_not_turn_completion() {
        let mut q = QueueState::default();
        q.generation = 1;
        q.producer_open = true;
        q.segments.push_back(SpeechSegment {
            pcm: vec![0.2],
            caption: "first".into(),
            generation: 1,
            step: None,
        });
        let mut events = vec![];
        q.next_frame(&mut events, 1.0);
        q.next_frame(&mut events, 1.0);
        assert_eq!(events.len(), 1);
        assert!(q.was_speaking);
        q.segments.push_back(SpeechSegment {
            pcm: vec![0.3],
            caption: "second".into(),
            generation: 1,
            step: None,
        });
        q.next_frame(&mut events, 1.0);
        q.next_frame(&mut events, 1.0);
        assert_eq!(events.len(), 2);
        q.producer_open = false;
        q.next_frame(&mut events, 1.0);
        assert!(matches!(
            events.last(),
            Some(SpeechEvent::CaptionFinished { generation: 1 })
        ));
    }
    #[test]
    fn segments_play_sequentially_with_playback_captions() {
        let mut queue = QueueState::default();
        queue.generation = 1;
        queue.segments.extend([
            SpeechSegment {
                pcm: vec![0.1, 0.2],
                caption: "one".into(),
                generation: 1,
                step: None,
            },
            SpeechSegment {
                pcm: vec![0.3, 0.4],
                caption: "two".into(),
                generation: 1,
                step: None,
            },
        ]);
        let mut events = Vec::new();
        let mut samples = Vec::new();
        for _ in 0..8 {
            samples.push(queue.next_frame(&mut events, 1.0));
        }
        assert_eq!(samples, [0.1, 0.2, 0.3, 0.4, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            events,
            vec![
                SpeechEvent::CaptionStarted {
                    text: "one".into(),
                    generation: 1
                },
                SpeechEvent::CaptionStarted {
                    text: "two".into(),
                    generation: 1
                },
                SpeechEvent::CaptionFinished { generation: 1 },
            ]
        );
    }

    #[test]
    fn new_generation_discards_old_audio() {
        let mut queue = QueueState::default();
        queue.generation = 1;
        queue.segments.push_back(SpeechSegment {
            pcm: vec![0.9; 8],
            caption: "old".into(),
            generation: 1,
            step: None,
        });
        queue.cancel();
        queue.generation = 2;
        let mut events = Vec::new();
        for _ in 0..4 {
            assert_eq!(queue.next_frame(&mut events, 1.0), 0.0);
        }
        assert!(events
            .iter()
            .all(|event| !matches!(event, SpeechEvent::CaptionStarted { .. })));
    }

    #[test]
    fn mute_stops_and_clears_immediately() {
        let mut queue = QueueState::default();
        queue.generation = 7;
        queue.current = Some(SpeechSegment {
            pcm: vec![0.5; 4],
            caption: "hi".into(),
            generation: 7,
            step: None,
        });
        queue.was_speaking = true;
        queue.muted = true;
        let mut events = Vec::new();
        assert_eq!(queue.next_frame(&mut events, 1.0), 0.0);
        assert!(!queue.is_speaking());
        assert!(matches!(
            events.first(),
            Some(SpeechEvent::Stopped { generation: 7 })
        ));
    }

    #[test]
    fn device_rate_is_used_for_resampling_ratio() {
        assert!((ratio(44_100, 48_000) - 0.91875).abs() < 1e-6);
        assert_eq!(ratio(44_100, 44_100), 1.0);
    }
}
