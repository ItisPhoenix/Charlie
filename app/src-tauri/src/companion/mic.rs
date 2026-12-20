//! Hold-to-talk recording and the continuous microphone stream share one dedicated audio thread;
//! every cpal input stream is created, run and dropped on it, and start/stop/reconnect send
//! commands over a channel so runtime and blocking-pool threads never open audio devices.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, Sender as StdSender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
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

static RECORDING: Mutex<Option<(u64, Receiver<Samples>)>> = Mutex::new(None);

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

/// Opens, runs and drops one cpal input stream on the mic thread.
trait MicBackend: Send + 'static {
    type Stream: 'static;

    fn open(&self, push: Arc<dyn Fn(&[f32], usize) + Send + Sync>) -> Result<(Self::Stream, u32), String>;
    fn name(&self) -> String;
}

struct CpalBackend;

impl MicBackend for CpalBackend {
    type Stream = cpal::Stream;

    fn open(&self, push: Arc<dyn Fn(&[f32], usize) + Send + Sync>) -> Result<(Self::Stream, u32), String> {
        open_input(push)
    }

    fn name(&self) -> String {
        use cpal::traits::DeviceTrait;
        let host = cpal::default_host();
        if let Some(device) = crate::platform::audio_device::default_input_device(&host) {
            if let Ok(description) = device.description() {
                let trimmed = description.name().trim();
                if !trimmed.is_empty() {
                    return trimmed.chars().take(80).collect();
                }
            }
        }
        "Your microphone".into()
    }
}

enum Command {
    StartContinuous {
        id: u64,
        tx: Sender<Vec<i16>>,
        paused: Arc<AtomicBool>,
        ready: SyncSender<Result<(), String>>,
    },
    StopContinuous {
        id: u64,
        done: SyncSender<()>,
    },
    StartRecording {
        id: u64,
        stream: Option<Sender<Vec<i16>>>,
        reply: SyncSender<Samples>,
    },
    StopRecording {
        id: u64,
    },
    Peak {
        ms: u64,
        reply: SyncSender<Result<f32, String>>,
    },
    DeviceName {
        reply: SyncSender<String>,
    },
    Shutdown,
}

struct ContinuousState<Stream> {
    id: u64,
    stream: Stream,
    tx: Sender<Vec<i16>>,
    paused: Arc<AtomicBool>,
    samples: Arc<Mutex<Vec<f32>>>,
    resampler: StreamResampler,
    echo: crate::echo::EchoCanceller,
    last_chunk: Instant,
    keepalive: SparseKeepalive,
    was_paused: bool,
}

struct RecordingState<Stream> {
    id: u64,
    stream: Stream,
    rate: u32,
    samples: Arc<Mutex<Vec<f32>>>,
    stream_tx: Option<Sender<Vec<i16>>>,
    resampler: StreamResampler,
    sent: usize,
    started: Instant,
    last_chunk: Instant,
    reply: SyncSender<Samples>,
}

struct PeakState<Stream> {
    stream: Stream,
    peak: Arc<Mutex<f32>>,
    deadline: Instant,
    reply: SyncSender<Result<f32, String>>,
}

struct AudioThread {
    tx: Mutex<StdSender<Command>>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
}

static AUDIO: OnceLock<Result<AudioThread, String>> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

fn audio() -> Result<&'static AudioThread, String> {
    match AUDIO.get_or_init(|| AudioThread::spawn(CpalBackend)) {
        Ok(worker) => Ok(worker),
        Err(error) => Err(error.clone()),
    }
}

impl AudioThread {
    fn spawn<B: MicBackend>(backend: B) -> Result<Self, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let join = std::thread::Builder::new()
            .name("charlie-mic-audio".into())
            .spawn(move || run_audio_loop(backend, rx))
            .map_err(|error| format!("The microphone could not start: {error}"))?;
        Ok(Self { tx: Mutex::new(tx), join: Mutex::new(Some(join)) })
    }

    fn send(&self, command: Command) -> bool {
        self.tx.lock().map(|tx| tx.send(command).is_ok()).unwrap_or(false)
    }

    fn sender(&self) -> Option<StdSender<Command>> {
        self.tx.lock().ok().map(|tx| tx.clone())
    }

    fn stop_recording(&self, id: u64) {
        let _ = self.send(Command::StopRecording { id });
    }

    fn start_continuous(&self, tx: Sender<Vec<i16>>, paused: Arc<AtomicBool>) -> Result<ContinuousMic, String> {
        let id = next_id();
        let (ready_tx, ready_rx) = sync_channel(1);
        let stop_tx = self.sender().ok_or("The microphone is unavailable.")?;
        if !self.send(Command::StartContinuous { id, tx, paused, ready: ready_tx }) {
            return Err("The microphone is unavailable.".into());
        }
        match ready_rx.recv_timeout(HANDOVER) {
            Ok(Ok(())) => Ok(ContinuousMic { id, tx: Some(stop_tx) }),
            Ok(Err(error)) => Err(error),
            Err(_) => {
                let (done_tx, _done_rx) = sync_channel(1);
                let _ = self.send(Command::StopContinuous { id, done: done_tx });
                Err("The microphone did not respond.".into())
            }
        }
    }

    fn shutdown(&self) {
        let _ = self.send(Command::Shutdown);
        let handle = self.join.lock().ok().and_then(|mut join| join.take());
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

impl Drop for AudioThread {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_audio_loop<B: MicBackend>(backend: B, rx: Receiver<Command>) {
    let mut continuous: Option<ContinuousState<B::Stream>> = None;
    let mut recording: Option<RecordingState<B::Stream>> = None;
    let mut peak: Option<PeakState<B::Stream>> = None;
    let mut running = true;
    while running {
        let command = match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(command) => Some(command),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if let Some(command) = command {
            handle_command(&backend, command, &mut continuous, &mut recording, &mut peak, &mut running);
        }
        while running {
            match rx.try_recv() {
                Ok(command) => handle_command(&backend, command, &mut continuous, &mut recording, &mut peak, &mut running),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    running = false;
                }
            }
        }
        if !running {
            break;
        }
        service_continuous(&mut continuous);
        service_recording(&mut recording);
        service_peak(&mut peak);
    }
    if let Some(state) = continuous.take() {
        finish_continuous(state);
    }
    if let Some(state) = recording.take() {
        finish_recording(state);
    }
    if let Some(state) = peak.take() {
        finish_peak(state);
    }
}

fn handle_command<B: MicBackend>(
    backend: &B,
    command: Command,
    continuous: &mut Option<ContinuousState<B::Stream>>,
    recording: &mut Option<RecordingState<B::Stream>>,
    peak: &mut Option<PeakState<B::Stream>>,
    running: &mut bool,
) {
    match command {
        Command::StartContinuous { id, tx, paused, ready } => {
            if let Some(old) = continuous.take() {
                finish_continuous(old);
            }
            let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
            match backend.open(mono_push(samples.clone())) {
                Ok((stream, rate)) => {
                    let echo = crate::echo::EchoCanceller::new();
                    let now = Instant::now();
                    let _ = ready.send(Ok(()));
                    *continuous = Some(ContinuousState {
                        id,
                        stream,
                        tx,
                        paused,
                        samples,
                        resampler: StreamResampler::new(rate),
                        echo,
                        last_chunk: now,
                        keepalive: SparseKeepalive::new(now),
                        was_paused: false,
                    });
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            }
        }
        Command::StopContinuous { id, done } => {
            if continuous.as_ref().is_some_and(|state| state.id == id) {
                if let Some(state) = continuous.take() {
                    finish_continuous(state);
                }
            }
            let _ = done.send(());
        }
        Command::StartRecording { id, stream: stream_tx, reply } => {
            if let Some(old) = recording.take() {
                finish_recording(old);
            }
            let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
            match backend.open(mono_push(samples.clone())) {
                Ok((stream, rate)) => {
                    let now = Instant::now();
                    *recording = Some(RecordingState {
                        id,
                        stream,
                        rate,
                        samples,
                        stream_tx,
                        resampler: StreamResampler::new(rate),
                        sent: 0,
                        started: now,
                        last_chunk: now,
                        reply,
                    });
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            }
        }
        Command::StopRecording { id } => {
            if recording.as_ref().is_some_and(|state| state.id == id) {
                if let Some(state) = recording.take() {
                    finish_recording(state);
                }
            }
        }
        Command::Peak { ms, reply } => {
            if let Some(old) = peak.take() {
                finish_peak(old);
            }
            let value = Arc::new(Mutex::new(0.0f32));
            let sink = value.clone();
            let push: Arc<dyn Fn(&[f32], usize) + Send + Sync> = Arc::new(move |data: &[f32], _channels: usize| {
                let mut slot = crate::lock_recovering(&sink);
                *slot = max_peak(*slot, data);
            });
            match backend.open(push) {
                Ok((stream, _rate)) => {
                    *peak = Some(PeakState {
                        stream,
                        peak: value,
                        deadline: Instant::now() + Duration::from_millis(ms.max(120)),
                        reply,
                    });
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            }
        }
        Command::DeviceName { reply } => {
            let _ = reply.send(backend.name());
        }
        Command::Shutdown => {
            *running = false;
        }
    }
}

fn service_continuous<Stream>(slot: &mut Option<ContinuousState<Stream>>) {
    let Some(state) = slot.as_mut() else { return };
    if state.last_chunk.elapsed() < Duration::from_millis(STREAM_CHUNK_MS) {
        return;
    }
    let fresh = std::mem::take(&mut *crate::lock_recovering(&state.samples));
    let now = Instant::now();
    let mut finished = false;
    if state.paused.load(Ordering::Acquire) {
        if !state.was_paused {
            state.was_paused = true;
            state.keepalive = SparseKeepalive::new(now);
        }
        // Paused: drop captured audio and send 100 ms of zeros every 10 s so Live does not close the session as inactive.
        if state.keepalive.due(now) {
            if !push_chunk(&state.tx, SparseKeepalive::zeros()) {
                finished = true;
            } else {
                state.keepalive.sent(now);
            }
        }
    } else {
        state.was_paused = false;
        let raw = state.resampler.push(&fresh);
        let pcm = if raw.is_empty() { raw } else { state.echo.process(&raw) };
        if !pcm.is_empty() && !push_chunk(&state.tx, pcm) {
            finished = true;
        }
    }
    state.last_chunk = now;
    if finished {
        if let Some(state) = slot.take() {
            finish_continuous(state);
        }
    }
}

fn finish_continuous<Stream>(state: ContinuousState<Stream>) {
    let ContinuousState { stream, echo, .. } = state;
    drop(stream);
    drop(echo);
}

fn service_recording<Stream>(slot: &mut Option<RecordingState<Stream>>) {
    let Some(state) = slot.as_mut() else { return };
    if state.started.elapsed() >= MAX_RECORDING {
        if let Some(state) = slot.take() {
            finish_recording(state);
        }
        return;
    }
    if state.stream_tx.is_none() || state.last_chunk.elapsed() < Duration::from_millis(STREAM_CHUNK_MS) {
        return;
    }
    let fresh = take_fresh(&state.samples, &mut state.sent);
    let pcm = state.resampler.push(&fresh);
    if !pcm.is_empty() {
        if let Some(tx) = &state.stream_tx {
            let _ = push_chunk(tx, pcm);
        }
    }
    state.last_chunk = Instant::now();
}

fn finish_recording<Stream>(state: RecordingState<Stream>) {
    let RecordingState { stream, rate, samples, stream_tx, mut resampler, mut sent, reply, .. } = state;
    drop(stream);
    if let Some(tx) = &stream_tx {
        let fresh = take_fresh(&samples, &mut sent);
        let pcm = resampler.push(&fresh);
        if !pcm.is_empty() {
            let _ = push_chunk(tx, pcm);
        }
    }
    let samples = std::mem::take(&mut *crate::lock_recovering(&samples));
    let _ = reply.send(Ok((samples, rate)));
}

fn service_peak<Stream>(slot: &mut Option<PeakState<Stream>>) {
    let due = slot.as_ref().is_some_and(|state| Instant::now() >= state.deadline);
    if due {
        if let Some(state) = slot.take() {
            finish_peak(state);
        }
    }
}

fn finish_peak<Stream>(state: PeakState<Stream>) {
    let PeakState { stream, peak, reply, .. } = state;
    drop(stream);
    let level = *crate::lock_recovering(&peak);
    let _ = reply.send(Ok(level));
}

fn take_fresh(samples: &Arc<Mutex<Vec<f32>>>, sent: &mut usize) -> Vec<f32> {
    let lock = crate::lock_recovering(samples);
    let fresh = if *sent < lock.len() { lock[*sent..].to_vec() } else { Vec::new() };
    *sent = lock.len();
    fresh
}

fn max_peak(current: f32, data: &[f32]) -> f32 {
    data.iter().fold(current, |peak, sample| peak.max(sample.abs())).clamp(0.0, 1.0)
}

/// Starts recording; when `stream` is given, 16 kHz PCM chunks are also pushed while the chord is held.
pub(crate) fn start_with_stream(stream: Option<Sender<Vec<i16>>>) {
    let id = next_id();
    let (send, receive) = sync_channel(1);
    let worker = match audio() {
        Ok(worker) => worker,
        Err(error) => {
            let _ = send.send(Err(error.clone()));
            crate::lock_recovering(&RECORDING).replace((id, receive));
            return;
        }
    };
    let old = crate::lock_recovering(&RECORDING).replace((id, receive));
    if let Some((old_id, _)) = old {
        worker.stop_recording(old_id);
    }
    if !worker.send(Command::StartRecording { id, stream, reply: send }) {
        crate::lock_recovering(&RECORDING).take();
    }
}

/// Signals the recording to stop without waiting, so the polling thread never blocks on audio hardware.
pub(crate) fn stop() -> Option<Take> {
    let (id, receive) = crate::lock_recovering(&RECORDING).take()?;
    if let Ok(worker) = audio() {
        worker.stop_recording(id);
    }
    Some(Take(receive))
}

pub(crate) fn cancel() {
    if let Some((id, _)) = crate::lock_recovering(&RECORDING).take() {
        if let Ok(worker) = audio() {
            worker.stop_recording(id);
        }
    }
}

/// One short microphone peak reading for onboarding, run on the mic thread.
pub(crate) fn peak(ms: u64) -> Result<f32, String> {
    let worker = audio()?;
    let (reply_tx, reply_rx) = sync_channel(1);
    if !worker.send(Command::Peak { ms, reply: reply_tx }) {
        return Err("The microphone could not start.".into());
    }
    match reply_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(result) => result,
        Err(_) => Err("The microphone did not respond.".into()),
    }
}

/// The default microphone's plain name for onboarding.
pub(crate) fn device_name() -> String {
    let Ok(worker) = audio() else { return "Your microphone".into() };
    let (reply_tx, reply_rx) = sync_channel(1);
    if worker.send(Command::DeviceName { reply: reply_tx }) {
        if let Ok(name) = reply_rx.recv_timeout(HANDOVER) {
            return name;
        }
    }
    "Your microphone".into()
}

fn open_input(push: Arc<dyn Fn(&[f32], usize) + Send + Sync>) -> Result<(cpal::Stream, u32), String> {
    use cpal::traits::{DeviceTrait, StreamTrait};
    let host = cpal::default_host();
    let device = crate::platform::audio_device::default_input_device(&host).ok_or("No microphone was found.")?;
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

/// One owned continuous microphone stream; stopping waits until its stream is dropped on the mic thread.
pub(crate) struct ContinuousMic {
    id: u64,
    tx: Option<StdSender<Command>>,
}

impl ContinuousMic {
    pub(crate) fn stop(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        let Some(tx) = self.tx.take() else { return };
        let (done_tx, done_rx) = sync_channel(1);
        if tx.send(Command::StopContinuous { id: self.id, done: done_tx }).is_ok() {
            let _ = done_rx.recv_timeout(HANDOVER);
        }
    }
}

impl Drop for ContinuousMic {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

/// Starts a continuous 16 kHz PCM stream for hands-free Realtime; `paused` drops audio while keeping the device open.
pub(crate) fn start_continuous(tx: Sender<Vec<i16>>, paused: Arc<AtomicBool>) -> Result<ContinuousMic, String> {
    audio()?.start_continuous(tx, paused)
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
    use std::sync::Mutex as StdMutex;
    use std::thread::ThreadId;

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
    fn peak_tracks_loudest_sample_and_clamps() {
        assert_eq!(max_peak(0.0, &[0.0, 0.0]), 0.0);
        assert!((max_peak(0.0, &[0.25, -0.5, 0.1]) - 0.5).abs() < 1e-6);
        assert_eq!(max_peak(0.0, &[-2.0, 0.1]), 1.0);
        assert_eq!(max_peak(0.7, &[0.1]), 0.7);
    }

    #[derive(Default)]
    struct FakeState {
        opens: Vec<(ThreadId, String)>,
        drops: usize,
        active: usize,
    }

    struct FakeBackend {
        state: Arc<StdMutex<FakeState>>,
    }

    struct FakeStream {
        state: Arc<StdMutex<FakeState>>,
    }

    impl Drop for FakeStream {
        fn drop(&mut self) {
            let mut state = self.state.lock().unwrap();
            state.active = state.active.saturating_sub(1);
            state.drops += 1;
        }
    }

    impl MicBackend for FakeBackend {
        type Stream = FakeStream;

        fn open(&self, _push: Arc<dyn Fn(&[f32], usize) + Send + Sync>) -> Result<(Self::Stream, u32), String> {
            let mut state = self.state.lock().unwrap();
            let name = std::thread::current().name().unwrap_or_default().to_string();
            state.opens.push((std::thread::current().id(), name));
            state.active += 1;
            Ok((FakeStream { state: self.state.clone() }, 16_000))
        }

        fn name(&self) -> String {
            "Fake microphone".into()
        }
    }

    #[test]
    fn mic_opens_on_its_own_thread_even_when_the_caller_is_mta() {
        let state = Arc::new(StdMutex::new(FakeState::default()));
        let backend = FakeBackend { state: state.clone() };
        let caller = Arc::new(StdMutex::new(None));
        let caller_slot = caller.clone();
        let started = crate::platform::com::on_com_thread(move || {
            #[cfg(windows)]
            assert!(crate::platform::com::current_thread_is_mta(), "the caller thread must be MTA");
            let caller_id = std::thread::current().id();
            *caller_slot.lock().unwrap() = Some(caller_id);
            let audio = AudioThread::spawn(backend).expect("spawn mic audio thread");
            let (tx, _rx) = tokio::sync::mpsc::channel(4);
            let mic = audio.start_continuous(tx, Arc::new(AtomicBool::new(false)));
            let ok = mic.is_ok();
            if let Ok(mic) = mic {
                mic.stop();
            }
            audio.shutdown();
            ok
        });
        assert!(started, "opening the mic must succeed from an MTA caller");
        let caller = caller.lock().unwrap().expect("caller id recorded");
        let state = state.lock().unwrap();
        let (mic_thread, mic_name) = state.opens.first().expect("mic stream opened");
        assert_ne!(*mic_thread, caller, "the mic stream must open on the mic module's thread");
        assert_eq!(mic_name, "charlie-mic-audio");
        assert_eq!(state.active, 0);
        assert_eq!(state.drops, 1);
    }

    #[test]
    fn reconnect_reopens_the_mic_on_the_same_thread_after_stop() {
        let state = Arc::new(StdMutex::new(FakeState::default()));
        let audio = AudioThread::spawn(FakeBackend { state: state.clone() }).expect("spawn mic audio thread");
        let caller = std::thread::current().id();

        let (tx1, _rx1) = tokio::sync::mpsc::channel(4);
        let first = audio
            .start_continuous(tx1, Arc::new(AtomicBool::new(false)))
            .expect("first continuous mic opens");
        assert_eq!(state.lock().unwrap().active, 1);
        first.stop();
        {
            let state = state.lock().unwrap();
            assert_eq!(state.active, 0, "stop must drop the stream before returning");
            assert_eq!(state.drops, 1);
            assert_eq!(state.opens.len(), 1);
        }

        let (tx2, _rx2) = tokio::sync::mpsc::channel(4);
        let second = audio
            .start_continuous(tx2, Arc::new(AtomicBool::new(false)))
            .expect("reconnect reopens the mic after the drop");
        {
            let state = state.lock().unwrap();
            assert_eq!(state.opens.len(), 2, "reconnect opens a fresh stream");
            assert_eq!(state.active, 1);
            assert_eq!(state.drops, 1);
            assert_eq!(state.opens[0].0, state.opens[1].0, "both streams open on the same mic thread");
            assert_ne!(state.opens[0].0, caller, "never on the caller thread");
            assert_eq!(state.opens[1].1, "charlie-mic-audio");
        }
        second.stop();
        audio.shutdown();
        assert_eq!(state.lock().unwrap().active, 0);
        assert_eq!(state.lock().unwrap().drops, 2);
    }
}
