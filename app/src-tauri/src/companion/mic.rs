//! Hold-to-talk recording: a cpal input stream owned by its own thread (streams are not Send), mixed to mono and handed back as a 16-bit WAV.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::mpsc::Sender;

/// Most queued 40 ms microphone chunks kept while the consumer is busy; older audio is dropped instead of growing forever.
pub(crate) const MAX_PENDING_CHUNKS: usize = 50;

fn push_chunk(tx: &Sender<Vec<i16>>, pcm: Vec<i16>) -> bool {
    match tx.try_send(pcm) {
        Ok(()) | Err(TrySendError::Full(_)) => true,
        Err(TrySendError::Closed(_)) => false,
    }
}

type Samples = Result<(Vec<f32>, u32), String>;
/// Chunk size (ms) sent to the live audio stream while the chord is held.
const STREAM_CHUNK_MS: u64 = 40;
/// Sparse keepalive while the continuous mic is paused: 100 ms of 16 kHz zeros every 10 s instead of 25 Hz silence.
pub(crate) const KEEPALIVE_EVERY: Duration = Duration::from_secs(10);
pub(crate) const KEEPALIVE_SAMPLES: usize = 1_600;

pub(crate) struct SparseKeepalive {
    last: std::time::Instant,
}

impl SparseKeepalive {
    pub(crate) fn new(now: std::time::Instant) -> Self {
        Self { last: now }
    }

    pub(crate) fn due(&self, now: std::time::Instant) -> bool {
        now.duration_since(self.last) >= KEEPALIVE_EVERY
    }

    pub(crate) fn sent(&mut self, now: std::time::Instant) {
        self.last = now;
    }

    pub(crate) fn zeros() -> Vec<i16> {
        vec![0i16; KEEPALIVE_SAMPLES]
    }
}

/// Converts device-rate mono samples into 16 kHz 16-bit PCM chunks for a live voice session.
#[derive(Debug)]
pub(crate) struct StreamResampler {
    rate: u32,
    pending: Vec<f32>,
    phase: f64,
}

impl StreamResampler {
    pub(crate) fn new(rate: u32) -> Self {
        Self { rate: rate.max(1), pending: Vec::new(), phase: 0.0 }
    }

    pub(crate) fn push(&mut self, samples: &[f32]) -> Vec<i16> {
        if samples.is_empty() && self.pending.is_empty() {
            return Vec::new();
        }
        if self.rate == 16_000 {
            return samples.iter().map(|s| to_i16(*s)).collect();
        }
        self.pending.extend_from_slice(samples);
        let ratio = self.rate as f64 / 16_000.0;
        let mut out = Vec::new();
        let len = self.pending.len();
        while self.phase + 1.0 < len as f64 {
            let i = self.phase.floor() as usize;
            let frac = (self.phase - i as f64) as f32;
            let (a, b) = (self.pending[i], self.pending[i + 1]);
            out.push(to_i16(a + (b - a) * frac));
            self.phase += ratio;
        }
        let drop = (self.phase.floor() as usize).min(self.pending.len().saturating_sub(1));
        if drop > 0 {
            self.pending.drain(..drop);
            self.phase -= drop as f64;
        }
        out
    }
}

fn to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Longest single recording; a stuck chord never grows the buffer without bound.
const MAX_RECORDING: Duration = Duration::from_secs(120);
/// How long an ask waits for the mic thread to hand its samples over.
const HANDOVER: Duration = Duration::from_secs(3);

static RECORDING: Mutex<Option<(Arc<AtomicBool>, Receiver<Samples>)>> = Mutex::new(None);

/// A stopped recording whose samples the mic thread is still handing over.
pub(crate) struct Take(Receiver<Samples>);

impl Take {
    /// Waits briefly for the samples and returns them as WAV, or an error the user can act on.
    pub fn wav(self) -> Result<Vec<u8>, String> {
        let (samples, rate) = self.0.recv_timeout(HANDOVER).map_err(|_| "The microphone did not respond.".to_string())??;
        if samples.len() < rate as usize / 4 {
            return Err("I didn't hear anything.".into());
        }
        Ok(wav(&samples, rate))
    }
}

/// Runs a microphone attempt on the current thread, retrying once on a fresh std::thread when the
/// failure is `RPC_E_CHANGED_MODE` (a thread poisoned by an earlier COM apartment init).
fn run_with_changed_mode_retry<T: Send>(mut work: impl FnMut() -> Result<T, String> + Send) -> Result<T, String> {
    match work() {
        Err(error) if crate::platform::com::is_changed_mode_error(&error) => std::thread::scope(|scope| {
            let handle = std::thread::Builder::new()
                .name("charlie-mic-retry".into())
                .spawn_scoped(scope, &mut work)
                .map_err(|error| format!("The microphone could not start: {error}"))?;
            match handle.join() {
                Ok(result) => result,
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }),
        result => result,
    }
}

/// Opens the microphone on a fresh dedicated thread (never a runtime/blocking-pool thread), with
/// the same one-shot `RPC_E_CHANGED_MODE` retry on another fresh thread.
pub(crate) fn run_on_fresh_mic_thread<T: Send>(name: &'static str, mut work: impl FnMut() -> Result<T, String> + Send) -> Result<T, String> {
    for attempt in 0..2 {
        let result = std::thread::scope(|scope| {
            let handle = std::thread::Builder::new()
                .name(name.into())
                .spawn_scoped(scope, &mut work)
                .map_err(|error| format!("The microphone could not start: {error}"))?;
            match handle.join() {
                Ok(result) => result,
                Err(panic) => std::panic::resume_unwind(panic),
            }
        });
        match result {
            Err(error) if attempt == 0 && crate::platform::com::is_changed_mode_error(&error) => continue,
            result => return result,
        }
    }
    unreachable!("microphone open attempts finish on success, failure or retry")
}

/// Starts recording; when `stream` is given, 16 kHz PCM chunks are also pushed while the chord is held.
pub(crate) fn start_with_stream(stream: Option<Sender<Vec<i16>>>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (send, receive) = sync_channel(1);
    let thread = std::thread::Builder::new().name("charlie-mic".into()).spawn(move || {
        let result = run_with_changed_mode_retry(move || record(&flag, stream.clone()));
        let _ = send.send(result);
    });
    if thread.is_ok() {
        // A recording left over from an interrupted gesture is dropped; its thread ends on the stop flag.
        if let Some((old, _)) = crate::lock_recovering(&RECORDING).replace((stop, receive)) {
            old.store(true, Ordering::Release);
        }
    }
}

/// Signals the recording to stop without waiting, so the polling thread never blocks on audio hardware.
pub(crate) fn stop() -> Option<Take> {
    let (stop, receive) = crate::lock_recovering(&RECORDING).take()?;
    stop.store(true, Ordering::Release);
    Some(Take(receive))
}

pub(crate) fn cancel() {
    if let Some((stop, _)) = crate::lock_recovering(&RECORDING).take() {
        stop.store(true, Ordering::Release);
    }
}

fn open_input(push: Arc<dyn Fn(&[f32], usize) + Send + Sync>) -> Result<(cpal::Stream, u32), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_input_device().ok_or("No microphone was found.")?;
    let config = device.default_input_config().map_err(|e| format!("The microphone is unavailable: {e}"))?;
    let channels = config.channels().max(1) as usize;
    let rate = config.sample_rate();
    let error = |e| eprintln!("charlie mic: {e}");
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => {
            let push = push.clone();
            device.build_input_stream(config.config(), move |d: &[f32], _: &_| push(d, channels), error, None)
        }
        cpal::SampleFormat::I16 => {
            let push = push.clone();
            device.build_input_stream(
                config.config(),
                move |d: &[i16], _: &_| {
                    let samples: Vec<f32> = d.iter().map(|s| *s as f32 / 32768.0).collect();
                    push(&samples, channels);
                },
                error,
                None,
            )
        }
        format => return Err(format!("Unsupported microphone format {format:?}.")),
    }
    .map_err(|e| format!("The microphone could not start: {e}"))?;
    stream.play().map_err(|e| format!("The microphone could not start: {e}"))?;
    Ok((stream, rate))
}

fn mono_push(samples: Arc<Mutex<Vec<f32>>>) -> Arc<dyn Fn(&[f32], usize) + Send + Sync> {
    // One mono sample per frame keeps the length truthful (interleaved channels otherwise double it).
    Arc::new(move |data: &[f32], channels: usize| {
        let mono: Vec<f32> = data.chunks(channels).map(|f| f.iter().sum::<f32>() / f.len() as f32).collect();
        crate::lock_recovering(&samples).extend(mono);
    })
}

fn record(stop: &AtomicBool, stream_tx: Option<Sender<Vec<i16>>>) -> Samples {
    let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
    let (stream, rate) = open_input(mono_push(samples.clone()))?;
    let started = std::time::Instant::now();
    let mut resampler = StreamResampler::new(rate);
    let mut sent = 0usize;
    let mut last_chunk = std::time::Instant::now();
    let take_new = |sent: &mut usize| -> Vec<f32> {
        let lock = crate::lock_recovering(&samples);
        let fresh = if *sent < lock.len() { lock[*sent..].to_vec() } else { Vec::new() };
        *sent = lock.len();
        fresh
    };
    while !stop.load(Ordering::Acquire) && started.elapsed() < MAX_RECORDING {
        std::thread::sleep(std::time::Duration::from_millis(10));
        if stream_tx.is_some() && last_chunk.elapsed() >= Duration::from_millis(STREAM_CHUNK_MS) {
            let fresh = take_new(&mut sent);
            let pcm = resampler.push(&fresh);
            if !pcm.is_empty() {
                if let Some(tx) = &stream_tx {
                    let _ = push_chunk(tx, pcm);
                }
            }
            last_chunk = std::time::Instant::now();
        }
    }
    drop(stream);
    if let Some(tx) = &stream_tx {
        let fresh = take_new(&mut sent);
        let pcm = resampler.push(&fresh);
        if !pcm.is_empty() {
            let _ = push_chunk(tx, pcm);
        }
    }
    let samples = std::mem::take(&mut *crate::lock_recovering(&samples));
    Ok((samples, rate))
}

/// One owned continuous microphone stream; stopping joins its thread so a replacement never overlaps on the device.
pub(crate) struct ContinuousMic {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ContinuousMic {
    pub(crate) fn stop(mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ContinuousMic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Starts a continuous 16 kHz PCM stream for hands-free Realtime; `paused` drops audio while keeping the device open.
pub(crate) fn start_continuous(tx: Sender<Vec<i16>>, paused: Arc<AtomicBool>) -> Result<ContinuousMic, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (ready_tx, ready) = sync_channel::<Result<(), String>>(1);
    let thread = std::thread::Builder::new()
        .name("charlie-mic-live".into())
        .spawn(move || {
            let attempt_tx = tx.clone();
            let attempt_ready = ready_tx.clone();
            let result = run_with_changed_mode_retry(move || stream_continuous(&flag, &paused, &attempt_tx, &attempt_ready));
            if let Err(error) = result {
                eprintln!("charlie mic live: {error}");
                let _ = ready_tx.send(Err(error));
            }
        })
        .map_err(|e| e.to_string())?;
    match ready.recv_timeout(HANDOVER) {
        Ok(Ok(())) => Ok(ContinuousMic { stop, thread: Some(thread) }),
        Ok(Err(error)) => {
            stop.store(true, Ordering::Release);
            Err(error)
        }
        Err(_) => {
            // Abandon the opening thread: the stop flag makes it exit as soon as the device responds.
            stop.store(true, Ordering::Release);
            Err("The microphone did not respond.".into())
        }
    }
}

fn stream_continuous(stop: &AtomicBool, paused: &AtomicBool, tx: &Sender<Vec<i16>>, ready: &std::sync::mpsc::SyncSender<Result<(), String>>) -> Result<(), String> {
    let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
    let (stream, rate, mut echo) = match open_input(mono_push(samples.clone())) {
        Ok((opened, rate)) => {
            let echo = crate::echo::EchoCanceller::new();
            let _ = ready.send(Ok(()));
            (opened, rate, echo)
        }
        Err(error) => return Err(error),
    };
    let mut resampler = StreamResampler::new(rate);
    let mut last_chunk = std::time::Instant::now();
    let mut keepalive = SparseKeepalive::new(std::time::Instant::now());
    let mut was_paused = false;
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(std::time::Duration::from_millis(10));
        if last_chunk.elapsed() < Duration::from_millis(STREAM_CHUNK_MS) {
            continue;
        }
        let fresh = std::mem::take(&mut *crate::lock_recovering(&samples));
        let now = std::time::Instant::now();
        if paused.load(Ordering::Acquire) {
            if !was_paused {
                was_paused = true;
                keepalive = SparseKeepalive::new(now);
            }
            // Paused: drop captured audio and send 100 ms of zeros every 10 s so Live does not close the session as inactive.
            if keepalive.due(now) {
                if !push_chunk(tx, SparseKeepalive::zeros()) {
                    break;
                }
                keepalive.sent(now);
            }
        } else {
            was_paused = false;
            let raw = resampler.push(&fresh);
            let pcm = if raw.is_empty() { raw } else { echo.process(&raw) };
            if !pcm.is_empty() && !push_chunk(tx, pcm) {
                break;
            }
        }
        last_chunk = now;
    }
    drop(stream);
    drop(echo);
    Ok(())
}

/// 16-bit mono WAV, averaged down to 16 kHz when the device rate is an exact multiple (a third of the upload at 48 kHz).
pub(crate) fn wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let factor = if rate > 16_000 && rate % 16_000 == 0 { (rate / 16_000) as usize } else { 1 };
    let pcm: Vec<i16> = samples.chunks(factor).map(|c| (c.iter().sum::<f32>() / c.len() as f32).clamp(-1.0, 1.0)).map(|s| (s * 32767.0) as i16).collect();
    let rate = rate / factor as u32;
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    pcm.iter().for_each(|s| out.extend_from_slice(&s.to_le_bytes()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_downsamples_48k_to_16k_mono_pcm() {
        let out = wav(&[0.5; 48_000], 48_000);
        assert_eq!(&out[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(out[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(out[40..44].try_into().unwrap()), 32_000);
        assert_eq!(out.len(), 44 + 32_000);
        assert_eq!(i16::from_le_bytes([out[44], out[45]]), 16383);
    }

    #[test]
    fn wav_keeps_rates_that_do_not_divide_evenly() {
        let out = wav(&[0.0; 441], 44_100);
        assert_eq!(u32::from_le_bytes(out[24..28].try_into().unwrap()), 44_100);
        assert_eq!(out.len(), 44 + 882);
    }

    #[test]
    fn sparse_keepalive_sends_100ms_every_10s() {
        let t0 = std::time::Instant::now();
        let mut keep = SparseKeepalive::new(t0);
        assert!(!keep.due(t0 + Duration::from_secs(9)));
        assert!(keep.due(t0 + Duration::from_secs(10)));
        keep.sent(t0 + Duration::from_secs(10));
        assert!(!keep.due(t0 + Duration::from_secs(19)));
        assert!(keep.due(t0 + Duration::from_secs(20)));
        assert_eq!(SparseKeepalive::zeros(), vec![0i16; 1_600], "100 ms at 16 kHz mono");
    }

    #[test]
    fn audio_queue_caps_pending_chunks_while_consumer_is_busy() {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<i16>>(MAX_PENDING_CHUNKS);
        for _ in 0..(MAX_PENDING_CHUNKS + 20) {
            assert!(push_chunk(&tx, vec![1, 2, 3]));
        }
        let mut received = 0;
        while rx.try_recv().is_ok() {
            received += 1;
        }
        assert_eq!(received, MAX_PENDING_CHUNKS, "excess chunks are dropped instead of queued");
    }

    #[test]
    fn stream_resampler_makes_16k_pcm16_chunks_across_boundaries() {
        let mut same = StreamResampler::new(16_000);
        assert_eq!(same.push(&[0.5, -0.5]), vec![16383, -16383]);
        let mut down = StreamResampler::new(48_000);
        let first = down.push(&[0.5; 480]);
        let second = down.push(&[0.5; 480]);
        assert_eq!(first.len(), 160);
        assert_eq!(second.len(), 160);
        assert!(first.iter().chain(second.iter()).all(|s| (*s - 16383).abs() <= 2));
        let mut odd = StreamResampler::new(44_100);
        let out = odd.push(&[0.25; 4410]);
        assert!((out.len() as i32 - 1600).abs() <= 2, "{}", out.len());
        assert!(out.iter().all(|s| s.abs() < 9000));
    }

    #[test]
    fn mic_open_retries_changed_mode_once_on_a_fresh_thread() {
        let caller = std::thread::current().id();
        let mut threads = Vec::new();
        let result = run_with_changed_mode_retry(|| {
            let current = std::thread::current().id();
            threads.push(current);
            if threads.len() == 1 {
                Err("The microphone is unavailable: Failed to get audio client: Cannot change thread mode after it is set. (os error -2147417850)".to_string())
            } else {
                Ok(7)
            }
        });
        assert_eq!(result, Ok(7));
        assert_eq!(threads.len(), 2, "the retry runs exactly once");
        assert_eq!(threads[0], caller);
        assert_ne!(threads[1], caller, "the retry uses a fresh thread");
    }

    #[test]
    fn fresh_mic_thread_runs_off_caller_thread_and_retries_changed_mode() {
        let caller = std::thread::current().id();
        let mut attempts = 0u8;
        let (thread, value) = run_on_fresh_mic_thread("charlie-mic-test", || {
            let current = std::thread::current().id();
            attempts += 1;
            if attempts == 1 {
                Err("RPC_E_CHANGED_MODE".to_string())
            } else {
                Ok((current, 9))
            }
        })
        .expect("fresh mic attempt succeeds");
        assert_ne!(thread, caller);
        assert_eq!(value, 9);
        assert_eq!(attempts, 2);
    }
}
