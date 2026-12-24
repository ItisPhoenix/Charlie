//! Live's 24 kHz voice on the default speaker: a queue the session fills and a cpal output stream on its own thread drains (streams are not Send).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Gemini Live speaks 16-bit mono PCM at this rate.
pub(crate) const RATE: u32 = 24_000;
/// Audio gathered before speaking again after the queue runs dry (100 ms), so late network chunks do not chop words.
/// Audio buffered before playback (re)starts: 300 ms rides out the network jitter at the start of a reply.
const REFILL: usize = RATE as usize * 3 / 10;
/// Most queued voice samples kept (two minutes) so a stalled speaker cannot grow memory without bound.
const MAX_QUEUE_SAMPLES: usize = RATE as usize * 120;

/// Converts between the device rate and 24 kHz with a phase accumulator, so long replies never drift.
#[derive(Default)]
struct RateClock(u64);

impl RateClock {
    fn advance(&mut self, from: u32, to: u32) -> usize {
        self.0 += u64::from(to);
        let count = self.0 / u64::from(from);
        self.0 %= u64::from(from);
        count as usize
    }
}

#[derive(Default)]
pub(crate) struct Queue {
    samples: VecDeque<i16>,
    /// Samples ever queued and ever played (or skipped), so a caption can wait for the point in the voice it belongs to.
    pub pushed: u64,
    pub played: u64,
    /// Samples played when the voice was cut, until someone asks.
    cut_at: Option<u64>,
    clock: RateClock,
    current: i16,
    refilling: bool,
    waited: usize,
}

impl Queue {
    pub(crate) fn push_pcm(&mut self, bytes: &[u8]) {
        let room = MAX_QUEUE_SAMPLES.saturating_sub(self.samples.len());
        let incoming = bytes.as_chunks::<2>().0;
        let take = incoming.len().min(room);
        self.samples.extend(incoming[..take].iter().map(|b| i16::from_le_bytes(*b)));
        self.pushed += take as u64;
    }

    /// Drops what is queued; everything waiting on it counts as played.
    pub(crate) fn clear(&mut self) {
        let pushed = self.pushed;
        let cut_at = self.cut_at.or(Some(self.played));
        *self = Self { pushed, played: pushed, cut_at, ..Self::default() };
    }

    /// How much had been played when the voice was last cut.
    pub(crate) fn take_cut(&mut self) -> Option<u64> {
        self.cut_at.take()
    }

    pub(crate) fn len(&self) -> usize {
        self.samples.len()
    }

    /// The next sample at the device rate.
    fn next(&mut self, device_rate: u32) -> f32 {
        for _ in 0..self.clock.advance(device_rate, RATE) {
            if self.refilling {
                let ready = self.samples.len() >= REFILL || (!self.samples.is_empty() && self.waited >= REFILL);
                if !ready {
                    self.waited += usize::from(!self.samples.is_empty());
                    self.current = 0;
                    continue;
                }
                self.refilling = false;
                self.waited = 0;
            }
            self.current = match self.samples.pop_front() {
                Some(sample) => {
                    self.played += 1;
                    sample
                }
                None => {
                    self.refilling = true;
                    0
                }
            };
        }
        f32::from(self.current) / 32768.0
    }
}

/// A speaker stream that plays the shared queue until dropped.
pub(crate) struct Speaker {
    pub queue: Arc<Mutex<Queue>>,
    stop: Arc<AtomicBool>,
}

impl Speaker {
    pub(crate) fn open() -> Result<Self, String> {
        let queue = Arc::new(Mutex::new(Queue::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, started) = std::sync::mpsc::sync_channel(1);
        let (q, flag) = (queue.clone(), stop.clone());
        std::thread::Builder::new()
            .name("charlie-speaker".into())
            .spawn(move || {
                let stream = play(q);
                let ok = stream.as_ref().map(|_| ()).map_err(Clone::clone);
                let _ = ready.send(ok);
                while stream.is_ok() && !flag.load(Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            })
            .map_err(|e| e.to_string())?;
        started.recv().map_err(|e| e.to_string())??;
        Ok(Self { queue, stop })
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn play(queue: Arc<Mutex<Queue>>) -> Result<cpal::Stream, String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let default = crate::platform::audio_device::default_output_device(&host).ok_or("No speaker was found.")?;
    match play_on(&default, queue.clone()) {
        Ok(stream) => Ok(stream),
        // The "follow the default" handle activates asynchronously and can fail (seen: RPC_E_CHANGED_MODE after a
        // device change); opening the same speaker as a listed device takes the direct path instead.
        Err(error) => {
            let wanted = default.description().ok();
            let mut devices: Vec<cpal::Device> = host.output_devices().map_err(|_| error.clone())?.collect();
            // The listed device with the default speaker's name first, then any other speaker.
            devices.sort_by_key(|device| device.description().ok() != wanted);
            devices.iter().find_map(|device| play_on(device, queue.clone()).ok()).ok_or(error)
        }
    }
}

fn play_on(device: &cpal::Device, queue: Arc<Mutex<Queue>>) -> Result<cpal::Stream, String> {
    use cpal::traits::{DeviceTrait, StreamTrait};
    let config = device.default_output_config().map_err(|e| format!("The speaker is unavailable: {e}"))?;
    let channels = usize::from(config.channels().max(1));
    let rate = config.sample_rate();
    let error = |e| eprintln!("charlie speaker: {e}");
    // The audio callback never waits on the session: a busy queue plays one buffer of silence.
    macro_rules! stream {
        ($t:ty, $convert:expr) => {{
            let mut tap = crate::echo::PlaybackTap::new(rate);
            device.build_output_stream(
                config.config(),
                move |data: &mut [$t], _: &_| {
                    let mut queue = queue.try_lock().ok();
                    for frame in data.chunks_exact_mut(channels) {
                        let value = queue.as_mut().map_or(0.0, |q| q.next(rate));
                        tap.push(value);
                        frame.fill($convert(value));
                    }
                },
                error,
                None,
            )
        }};
    }
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => stream!(f32, |v: f32| v),
        cpal::SampleFormat::I16 => stream!(i16, |v: f32| (v * 32767.0) as i16),
        format => return Err(format!("Unsupported speaker format {format:?}.")),
    }
    .map_err(|e| format!("The speaker could not start: {e}"))?;
    stream.play().map_err(|e| format!("The speaker could not start: {e}"))?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_at_the_device_rate_after_a_short_refill() {
        let mut queue = Queue::default();
        queue.push_pcm(&[0x00, 0x40].repeat(REFILL));
        // 48 kHz device: each 24 kHz sample is heard twice.
        let heard: Vec<f32> = (0..4).map(|_| queue.next(48_000)).collect();
        assert_eq!(heard, vec![0.0, 0.5, 0.5, 0.5]);
        assert_eq!(queue.samples.len(), REFILL - 2);
        assert_eq!((queue.pushed, queue.played), (REFILL as u64, 2));
        queue.clear();
        assert_eq!(queue.played, queue.pushed, "cleared audio counts as heard");
    }

    #[test]
    fn a_cut_voice_remembers_how_much_was_heard() {
        let mut queue = Queue::default();
        queue.push_pcm(&[0x00, 0x40].repeat(REFILL));
        queue.next(RATE);
        queue.next(RATE);
        queue.clear();
        queue.clear();
        assert_eq!(queue.take_cut(), Some(2), "a second clear keeps the place of the first");
        assert_eq!(queue.take_cut(), None);
    }

    #[test]
    fn playback_queue_caps_buffered_audio() {
        let mut queue = Queue::default();
        queue.push_pcm(&vec![0u8; (MAX_QUEUE_SAMPLES + 100) * 2]);
        assert_eq!(queue.len(), MAX_QUEUE_SAMPLES);
        assert_eq!(queue.pushed, MAX_QUEUE_SAMPLES as u64, "dropped samples do not shift caption timing");
    }

    #[test]
    fn clearing_the_queue_silences_the_sample_already_in_flight() {
        let mut queue = Queue::default();
        queue.push_pcm(&[0x00, 0x40].repeat(REFILL));
        assert_eq!(queue.next(RATE), 0.5, "a refilled queue starts speaking");
        assert_eq!(queue.next(RATE), 0.5);
        queue.clear();
        assert_eq!(queue.next(RATE), 0.0, "the sample in flight is dropped with the queue, not played again");
        assert_eq!(queue.len(), 0);
    }

    #[test]
    fn a_dry_queue_waits_for_more_before_speaking_again() {
        let mut queue = Queue::default();
        queue.push_pcm(&[0x00, 0x40]);
        assert_eq!(queue.next(RATE), 0.5);
        assert_eq!(queue.next(RATE), 0.0);
        queue.push_pcm(&[0x00, 0x40]);
        assert_eq!(queue.next(RATE), 0.0, "one sample is not enough to resume");
    }
}
