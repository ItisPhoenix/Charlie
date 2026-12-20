//! System playback loopback capture (WASAPI render endpoint, never the microphone) and a pure
//! onset/beat detector: energy flux with an adaptive threshold and tempo from inter-onset intervals.

const HOP_MS: f64 = 10.0;
const MIN_ENERGY: f32 = 0.002;
const MIN_FLUX: f32 = 0.001;
const THRESHOLD_FACTOR: f32 = 1.6;
const MIN_ONSET_INTERVAL_MS: f64 = 120.0;
const MIN_IOI_MS: f64 = 200.0;
const MAX_IOI_MS: f64 = 2000.0;
const MAX_INTERVALS: usize = 8;

/// Pure streaming onset detector over mono samples, timestamped by its own sample clock.
pub(crate) struct BeatDetector {
    sample_rate: u32,
    hop_samples: usize,
    total_samples: u64,
    frame_samples: usize,
    frame_sum_sq: f64,
    prev_energy: f32,
    flux_avg: f32,
    last_onset_ms: Option<f64>,
    intervals_ms: Vec<f64>,
}

impl BeatDetector {
    pub(crate) fn new(sample_rate: u32) -> Self {
        let sample_rate = sample_rate.max(1);
        let hop_samples = ((f64::from(sample_rate) * HOP_MS / 1000.0).round() as usize).max(1);
        Self {
            sample_rate,
            hop_samples,
            total_samples: 0,
            frame_samples: 0,
            frame_sum_sq: 0.0,
            prev_energy: 0.0,
            flux_avg: 0.0,
            last_onset_ms: None,
            intervals_ms: Vec::new(),
        }
    }

    /// Timestamp of the current sample clock position in stream milliseconds.
    pub(crate) fn elapsed_ms(&self) -> f64 {
        self.total_samples as f64 / f64::from(self.sample_rate) * 1000.0
    }

    pub(crate) fn last_onset_ms(&self) -> Option<f64> {
        self.last_onset_ms
    }

    pub(crate) fn period_ms(&self) -> Option<f64> {
        if self.intervals_ms.is_empty() {
            return None;
        }
        let mut sorted = self.intervals_ms.clone();
        sorted.sort_by(f64::total_cmp);
        let middle = sorted.len() / 2;
        Some(if sorted.len() % 2 == 0 {
            (sorted[middle - 1] + sorted[middle]) / 2.0
        } else {
            sorted[middle]
        })
    }

    pub(crate) fn tempo_bpm(&self) -> Option<f32> {
        self.period_ms().map(|period| (60_000.0 / period) as f32)
    }

    /// Feeds mono samples and returns onset timestamps (stream ms) found in this call.
    pub(crate) fn push(&mut self, samples: &[f32]) -> Vec<f64> {
        let mut onsets = Vec::new();
        for &sample in samples {
            self.total_samples += 1;
            let value = if sample.is_finite() { sample } else { 0.0 };
            self.frame_sum_sq += f64::from(value) * f64::from(value);
            self.frame_samples += 1;
            if self.frame_samples < self.hop_samples {
                continue;
            }
            let frame_start = self.total_samples - self.hop_samples as u64;
            let frame_ms = frame_start as f64 / f64::from(self.sample_rate) * 1000.0;
            let energy = (self.frame_sum_sq / self.hop_samples as f64) as f32;
            let flux = (energy - self.prev_energy).max(0.0);
            let threshold = (self.flux_avg * THRESHOLD_FACTOR).max(self.prev_energy * 0.3) + MIN_FLUX;
            let refractory = self
                .last_onset_ms
                .is_none_or(|last| frame_ms - last >= MIN_ONSET_INTERVAL_MS);
            if energy > MIN_ENERGY && flux > threshold && refractory {
                if let Some(last) = self.last_onset_ms {
                    let interval = frame_ms - last;
                    if (MIN_IOI_MS..=MAX_IOI_MS).contains(&interval) {
                        if self.intervals_ms.len() == MAX_INTERVALS {
                            self.intervals_ms.remove(0);
                        }
                        self.intervals_ms.push(interval);
                    }
                }
                self.last_onset_ms = Some(frame_ms);
                onsets.push(frame_ms);
            }
            self.flux_avg = self.flux_avg * 0.95 + flux * 0.05;
            self.prev_energy = energy;
            self.frame_samples = 0;
            self.frame_sum_sq = 0.0;
        }
        onsets
    }
}

#[cfg(windows)]
struct ComInitGuard(bool);

#[cfg(windows)]
impl ComInitGuard {
    fn new() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}

#[cfg(windows)]
impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// Read-only WASAPI loopback of the default playback endpoint (never the microphone).
#[cfg(windows)]
pub(crate) struct LoopbackStream {
    client: windows::Win32::Media::Audio::IAudioClient,
    capture: windows::Win32::Media::Audio::IAudioCaptureClient,
    channels: usize,
    sample_rate: u32,
    block_align: usize,
    bytes_per_sample: usize,
    float_samples: bool,
    com: ComInitGuard,
}

#[cfg(windows)]
impl LoopbackStream {
    pub(crate) fn open() -> Result<Self, String> {
        use windows::Win32::Media::Audio::{
            eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
            AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        };
        use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
        let com = ComInitGuard::new();
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|error| format!("audio loopback unavailable: {error}"))?;
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .map_err(|error| format!("audio loopback endpoint failed: {error}"))?;
        let client: IAudioClient = unsafe { device.Activate::<IAudioClient>(CLSCTX_ALL, None) }
            .map_err(|error| format!("audio loopback activate failed: {error}"))?;
        let format_ptr = unsafe { client.GetMixFormat() }
            .map_err(|error| format!("audio loopback format failed: {error}"))?;
        let format = unsafe { *format_ptr };
        let initialized = unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                1_000_000,
                0,
                format_ptr,
                None,
            )
        };
        unsafe { CoTaskMemFree(Some(format_ptr.cast())) };
        initialized.map_err(|error| format!("audio loopback initialize failed: {error}"))?;
        let channels = usize::from(format.nChannels.max(1));
        let sample_rate = format.nSamplesPerSec;
        if sample_rate == 0 {
            return Err("audio loopback sample rate is unavailable".into());
        }
        let bits = format.wBitsPerSample;
        let tag = format.wFormatTag;
        let float_samples = tag == 3 || (tag == 0xFFFE && bits == 32);
        let bytes_per_sample = match (float_samples, bits) {
            (true, 32) => 4usize,
            (false, 16) => 2usize,
            _ => return Err(format!("audio loopback format not supported ({tag}, {bits} bit)")),
        };
        let block_align = usize::from(format.nBlockAlign).max(channels * bytes_per_sample);
        let capture: IAudioCaptureClient = unsafe { client.GetService::<IAudioCaptureClient>() }
            .map_err(|error| format!("audio loopback capture client failed: {error}"))?;
        unsafe { client.Start() }.map_err(|error| format!("audio loopback start failed: {error}"))?;
        Ok(Self {
            client,
            capture,
            channels,
            sample_rate,
            block_align,
            bytes_per_sample,
            float_samples,
            com,
        })
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Drains available loopback packets into `out`, one mono sample per audio frame.
    pub(crate) fn read_mono(&mut self, out: &mut Vec<f32>, max_frames: u32) -> Result<usize, String> {
        use windows::Win32::Media::Audio::{AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_S_BUFFER_EMPTY};
        out.clear();
        let mut total_frames = 0usize;
        while total_frames < max_frames as usize {
            let next = unsafe { self.capture.GetNextPacketSize() };
            let packet_frames = match next {
                Ok(frames) => frames,
                Err(error) if error.code() == AUDCLNT_S_BUFFER_EMPTY => 0,
                Err(error) => return Err(format!("audio loopback read failed: {error}")),
            };
            if packet_frames == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            let buffer = unsafe { self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) };
            if let Err(error) = buffer {
                if error.code() == AUDCLNT_S_BUFFER_EMPTY {
                    break;
                }
                return Err(format!("audio loopback buffer failed: {error}"));
            }
            if frames > 0 {
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
                if silent {
                    out.resize(out.len() + frames as usize, 0.0);
                } else {
                    let bytes = frames as usize * self.block_align;
                    let raw = unsafe { std::slice::from_raw_parts(data, bytes) };
                    for frame in 0..frames as usize {
                        let base = frame * self.block_align;
                        let mut sum = 0.0f32;
                        for channel in 0..self.channels {
                            let offset = base + channel * self.bytes_per_sample;
                            let value = if self.float_samples {
                                let bytes = [raw[offset], raw[offset + 1], raw[offset + 2], raw[offset + 3]];
                                f32::from_le_bytes(bytes)
                            } else {
                                let bytes = [raw[offset], raw[offset + 1]];
                                f32::from(i16::from_le_bytes(bytes)) / 32768.0
                            };
                            sum += value;
                        }
                        out.push(sum / self.channels as f32);
                    }
                }
                total_frames += frames as usize;
            }
            let release = unsafe { self.capture.ReleaseBuffer(frames) };
            if let Err(error) = release {
                return Err(format!("audio loopback release failed: {error}"));
            }
            if frames == 0 {
                break;
            }
        }
        Ok(total_frames)
    }
}

#[cfg(windows)]
impl Drop for LoopbackStream {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

#[cfg(not(windows))]
pub(crate) struct LoopbackStream;

#[cfg(not(windows))]
impl LoopbackStream {
    pub(crate) fn open() -> Result<Self, String> {
        Err("system audio loopback is only available on Windows".into())
    }

    pub(crate) fn sample_rate(&self) -> u32 {
        48_000
    }

    pub(crate) fn read_mono(&mut self, _out: &mut Vec<f32>, _max_frames: u32) -> Result<usize, String> {
        Err("system audio loopback is only available on Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beep_buffer(sample_rate: u32, seconds: f64, onset_seconds: &[f64]) -> Vec<f32> {
        let total = (sample_rate as f64 * seconds) as usize;
        let mut samples = vec![0.0f32; total];
        let burst_frames = (sample_rate as f64 * 0.06) as usize;
        for &start in onset_seconds {
            let start_frame = (sample_rate as f64 * start) as usize;
            for index in 0..burst_frames {
                let at = start_frame + index;
                if at >= total {
                    break;
                }
                let phase = 2.0 * std::f64::consts::PI * 440.0 * index as f64 / f64::from(sample_rate);
                samples[at] = (phase.sin() * 0.4) as f32;
            }
        }
        samples
    }

    #[test]
    fn synthetic_beeps_produce_onsets_and_tempo_estimate() {
        let rate = 16_000;
        let beats = [0.5, 1.0, 1.5, 2.0, 2.5];
        let samples = beep_buffer(rate, 3.0, &beats);
        let mut detector = BeatDetector::new(rate);
        let mut onsets = Vec::new();
        for chunk in samples.chunks(480) {
            onsets.extend(detector.push(chunk));
        }
        assert_eq!(onsets.len(), beats.len(), "{onsets:?}");
        for (found, expected) in onsets.iter().zip(beats) {
            assert!((found - expected * 1000.0).abs() < 25.0, "onset {found} expected {}", expected * 1000.0);
        }
        let bpm = detector.tempo_bpm().expect("tempo");
        assert!((bpm - 120.0).abs() < 8.0, "bpm {bpm}");
        assert!(detector.period_ms().is_some_and(|period| (period - 500.0).abs() < 50.0));
        assert!(detector.elapsed_ms() >= 2999.0);
    }

    #[test]
    fn silence_produces_no_onsets() {
        let mut detector = BeatDetector::new(16_000);
        let silence = vec![0.0f32; 16_000 * 2];
        assert!(detector.push(&silence).is_empty());
        assert!(detector.tempo_bpm().is_none());
        assert!(detector.last_onset_ms().is_none());
    }

    #[test]
    fn steady_tone_does_not_retrigger_after_its_first_frame() {
        let rate = 16_000;
        let samples: Vec<f32> = (0..rate * 2)
            .map(|index| {
                let phase = 2.0 * std::f64::consts::PI * 220.0 * index as f64 / f64::from(rate);
                (phase.sin() * 0.3) as f32
            })
            .collect();
        let mut detector = BeatDetector::new(rate);
        let mut onsets = Vec::new();
        for chunk in samples.chunks(320) {
            onsets.extend(detector.push(chunk));
        }
        assert_eq!(onsets.len(), 1, "only the start of a steady tone is an onset: {onsets:?}");
    }

    #[test]
    fn tiny_noise_below_the_energy_floor_is_ignored() {
        let mut detector = BeatDetector::new(8_000);
        let faint: Vec<f32> = (0..8_000).map(|index| ((index * 7919) % 101) as f32 / 101.0 * 0.01 - 0.005).collect();
        let onsets = detector.push(&faint);
        assert!(onsets.is_empty(), "{onsets:?}");
    }

    #[test]
    #[ignore = "reads the live system playback loopback"]
    fn probe_loopback_open() {
        let mut stream = LoopbackStream::open().expect("loopback open");
        let mut mono = Vec::new();
        let started = std::time::Instant::now();
        let mut frames = 0usize;
        while started.elapsed() < std::time::Duration::from_millis(150) {
            frames += stream.read_mono(&mut mono, 4096).expect("loopback read");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        println!(
            "loopback open at {} Hz, read {} frame(s) in {} ms",
            stream.sample_rate(),
            frames,
            started.elapsed().as_millis()
        );
    }

    #[test]
    fn irregular_beats_use_median_interval_for_tempo() {
        let rate = 8_000;
        let samples = beep_buffer(rate, 5.0, &[0.5, 0.9, 1.5, 2.1, 2.7]);
        let mut detector = BeatDetector::new(rate);
        let mut onsets = Vec::new();
        for chunk in samples.chunks(240) {
            onsets.extend(detector.push(chunk));
        }
        assert!(onsets.len() >= 4, "{onsets:?}");
        let period = detector.period_ms().expect("period");
        assert!((period - 600.0).abs() < 40.0, "median interval {period}");
        assert!(detector.tempo_bpm().is_some_and(|bpm| (bpm - 100.0).abs() < 8.0));
    }

    #[test]
    fn detector_handles_tiny_rates_non_finite_samples_and_odd_medians() {
        let mut detector = BeatDetector::new(0);
        let onsets = detector.push(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 2.0, -2.0]);
        assert!(detector.elapsed_ms().is_finite(), "tiny sample rate does not divide by zero");
        assert!(onsets.is_empty() || onsets.iter().all(|ms| ms.is_finite()));
        assert!(detector.period_ms().is_none() && detector.tempo_bpm().is_none());
        let mut odd = BeatDetector::new(16_000);
        odd.intervals_ms = vec![500.0, 300.0, 700.0];
        assert_eq!(odd.period_ms(), Some(500.0));
        assert!((odd.tempo_bpm().unwrap() - 120.0).abs() < 0.01);
        let mut even = BeatDetector::new(16_000);
        even.intervals_ms = vec![400.0, 600.0];
        assert_eq!(even.period_ms(), Some(500.0));
        let mut capped = BeatDetector::new(16_000);
        let beats: Vec<f64> = (0..12).map(|index| 0.2 + index as f64 * 0.3).collect();
        let samples = beep_buffer(16_000, 4.0, &beats);
        for chunk in samples.chunks(320) {
            capped.push(chunk);
        }
        assert!(capped.intervals_ms.len() <= MAX_INTERVALS);
    }
}
