//! Hold-to-talk recording: a cpal input stream owned by its own thread (streams are not Send), mixed to mono and handed back as a 16-bit WAV.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Samples = Result<(Vec<f32>, u32), String>;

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

pub(crate) fn start() {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (send, receive) = sync_channel(1);
    let thread = std::thread::Builder::new().name("charlie-mic".into()).spawn(move || {
        let _ = send.send(record(&flag));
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

fn record(stop: &AtomicBool) -> Samples {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_input_device().ok_or("No microphone was found.")?;
    let config = device.default_input_config().map_err(|e| format!("The microphone is unavailable: {e}"))?;
    let channels = config.channels().max(1) as usize;
    let rate = config.sample_rate();
    let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
    let sink = samples.clone();
    let error = |e| eprintln!("charlie mic: {e}");
    // One mono sample per frame keeps the length truthful (interleaved channels otherwise double it).
    let push = move |frames: Vec<f32>| crate::lock_recovering(&sink).extend(frames.chunks(channels).map(|f| f.iter().sum::<f32>() / f.len() as f32));
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(config.config(), move |d: &[f32], _: &_| push(d.to_vec()), error, None),
        cpal::SampleFormat::I16 => device.build_input_stream(config.config(), move |d: &[i16], _: &_| push(d.iter().map(|s| *s as f32 / 32768.0).collect()), error, None),
        format => return Err(format!("Unsupported microphone format {format:?}.")),
    }
    .map_err(|e| format!("The microphone could not start: {e}"))?;
    stream.play().map_err(|e| format!("The microphone could not start: {e}"))?;
    let started = std::time::Instant::now();
    while !stop.load(Ordering::Acquire) && started.elapsed() < MAX_RECORDING {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    drop(stream);
    let samples = std::mem::take(&mut *crate::lock_recovering(&samples));
    Ok((samples, rate))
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
}
