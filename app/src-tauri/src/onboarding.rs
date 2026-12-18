//! First-run onboarding helpers: open/finish the window, a short mic level probe, a screen check and a question counter.

use base64::Engine;
use serde::Serialize;
use std::path::PathBuf;
use tauri::Emitter;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FILE: &str = "onboarding.json";
static ASKS: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Default, Serialize, serde::Deserialize)]
struct OnboardingState {
    #[serde(default)]
    done: bool,
}

#[cfg(windows)]
fn mic_name() -> String {
    use cpal::traits::{DeviceTrait, HostTrait};
    if let Some(device) = cpal::default_host().default_input_device() {
        if let Ok(description) = device.description() {
            let trimmed = description.name().trim();
            if !trimmed.is_empty() {
                return trimmed.chars().take(80).collect();
            }
        }
    }
    "Your microphone".into()
}

#[cfg(not(windows))]
fn mic_name() -> String {
    "Your microphone".into()
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

fn done() -> bool {
    std::fs::read(path()).ok().and_then(|bytes| serde_json::from_slice::<OnboardingState>(&bytes).ok()).is_some_and(|state| state.done)
}

fn should_show(is_done: bool) -> bool {
    !is_done
}

pub(crate) fn note_ask() {
    ASKS.fetch_add(1, Ordering::Release);
}

#[tauri::command]
pub fn onboarding_ask_count() -> u64 {
    ASKS.load(Ordering::Acquire)
}

#[cfg(windows)]
fn show_window(window: &tauri::WebviewWindow) {
    let _ = window.show();
    if let Ok(hwnd) = window.hwnd() {
        if !crate::platform::foreground::force_foreground(hwnd.0 as isize) {
            let _ = window.set_focus();
        }
    } else {
        let _ = window.set_focus();
    }
}

#[cfg(not(windows))]
fn show_window(window: &tauri::WebviewWindow) {
    let _ = window.show();
    let _ = window.set_focus();
}

/// Shows the onboarding window on first run.
pub(crate) fn maybe_show(app: &tauri::AppHandle) {
    if !should_show(done()) {
        return;
    }
    if let Some(window) = tauri::Manager::get_webview_window(app, "onboarding") {
        crate::platform::screen_capture::exclude_window_from_capture(&window);
        show_window(&window);
    }
}

#[tauri::command]
pub fn onboarding_open(app: tauri::AppHandle) -> Result<(), String> {
    let window = tauri::Manager::get_webview_window(&app, "onboarding").ok_or("The welcome window is unavailable.")?;
    crate::platform::screen_capture::exclude_window_from_capture(&window);
    show_window(&window);
    let _ = window.emit("onboarding://reset", ());
    Ok(())
}

#[tauri::command]
pub fn onboarding_finish(window: tauri::WebviewWindow) -> Result<(), String> {
    crate::require_window(&window, &["onboarding"])?;
    let dir = crate::downloads::app_data_dir();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let temp = path().with_extension("json.tmp");
    std::fs::write(&temp, br#"{"done":true}"#).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, path()).map_err(|error| error.to_string())?;
    let _ = window.hide();
    Ok(())
}

#[cfg(test)]
fn peak_from_samples(samples: impl Iterator<Item = f32>) -> f32 {
    samples.fold(0.0f32, |peak, sample| peak.max(sample.abs())).clamp(0.0, 1.0)
}

#[cfg(windows)]
fn mic_peak(ms: u64) -> Result<f32, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_input_device().ok_or("No microphone was found.")?;
    let config = device.default_input_config().map_err(|error| format!("The microphone is unavailable: {error}"))?;
    let peak = Arc::new(Mutex::new(0.0f32));
    let sink_f32 = peak.clone();
    let sink_i16 = peak.clone();
    let error = |error| eprintln!("charlie onboarding mic: {error}");
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            config.config(),
            move |data: &[f32], _: &_| {
                let mut slot = crate::lock_recovering(&sink_f32);
                for sample in data {
                    *slot = slot.max(sample.abs()).min(1.0);
                }
            },
            error,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            config.config(),
            move |data: &[i16], _: &_| {
                let mut slot = crate::lock_recovering(&sink_i16);
                for sample in data {
                    *slot = slot.max((*sample as f32 / 32768.0).abs()).min(1.0);
                }
            },
            error,
            None,
        ),
        format => return Err(format!("Unsupported microphone format {format:?}.")),
    }
    .map_err(|error| format!("The microphone could not start: {error}"))?;
    stream.play().map_err(|error| format!("The microphone could not start: {error}"))?;
    std::thread::sleep(Duration::from_millis(ms.max(120)));
    drop(stream);
    let level = *crate::lock_recovering(&peak);
    Ok(level)
}

#[cfg(not(windows))]
fn mic_peak(_ms: u64) -> Result<f32, String> {
    Err("Microphone check is available on Windows only.".into())
}

/// One short microphone level reading (peak 0..1) for the onboarding meter.
#[tauri::command]
pub async fn onboarding_mic_level() -> Result<f32, String> {
    tauri::async_runtime::spawn_blocking(|| mic_peak(300)).await.map_err(|error| error.to_string())?
}

/// The default microphone's plain name for the onboarding card.
#[tauri::command]
pub fn onboarding_mic_name() -> String {
    mic_name()
}

#[derive(Serialize)]
pub struct ScreenCheck {
    width: u32,
    height: u32,
    ms: u64,
    image: String,
}

#[cfg(windows)]
fn screen_check_blocking() -> Result<ScreenCheck, String> {
    let monitor = crate::platform::monitors::active_monitor_rect().ok_or("No monitor was found.")?;
    let started = Instant::now();
    let (bytes, mime) = crate::platform::screen_capture::capture_monitor_frame(monitor)?;
    let elapsed = started.elapsed().as_millis() as u64;
    let image = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
    Ok(ScreenCheck { width: monitor.2, height: monitor.3, ms: elapsed, image })
}

#[cfg(not(windows))]
fn screen_check_blocking() -> Result<ScreenCheck, String> {
    Err("Screen check is available on Windows only.".into())
}

/// Captures the monitor under the cursor once so onboarding can show it and time the capture.
#[tauri::command]
pub async fn onboarding_screen_check() -> Result<ScreenCheck, String> {
    tauri::async_runtime::spawn_blocking(screen_check_blocking).await.map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_run_shows_and_finished_hides() {
        assert!(should_show(false));
        assert!(!should_show(true));
    }

    #[test]
    fn peak_clamps_and_reports_silence_and_loud_input() {
        assert_eq!(peak_from_samples([0.0, 0.0].into_iter()), 0.0);
        assert!((peak_from_samples([0.25, -0.5, 0.1].into_iter()) - 0.5).abs() < 1e-6);
        assert_eq!(peak_from_samples([-2.0, 0.1].into_iter()), 1.0);
    }
}
