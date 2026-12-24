//! First-run onboarding helpers: whether it is due, finishing it, a short mic level probe and a screen check.

use base64::Engine;
use serde::Serialize;
use std::path::PathBuf;
use std::time::Instant;

const FILE: &str = "onboarding.json";

#[derive(Debug, Default, Serialize, serde::Deserialize)]
struct OnboardingState {
    #[serde(default)]
    done: bool,
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

fn done() -> bool {
    std::fs::read(path()).ok().and_then(|bytes| serde_json::from_slice::<OnboardingState>(&bytes).ok()).is_some_and(|state| state.done)
}

/// Pure: the welcome opens by itself until it is finished once, never on a start with Windows.
fn due(is_done: bool, background: bool) -> bool {
    !is_done && !background
}

/// Whether the notch should open the welcome now that its page is ready.
#[tauri::command]
pub fn onboarding_due() -> bool {
    due(done(), crate::autostart::background_launch())
}

#[tauri::command]
pub fn onboarding_finish(window: tauri::WebviewWindow) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    let dir = crate::downloads::app_data_dir();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let temp = path().with_extension("json.tmp");
    std::fs::write(&temp, br#"{"done":true}"#).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, path()).map_err(|error| error.to_string())
}

/// One short microphone level reading (peak 0..1) for the onboarding meter.
#[tauri::command]
pub async fn onboarding_mic_level() -> Result<f32, String> {
    tauri::async_runtime::spawn_blocking(|| crate::companion::mic::peak(300))
        .await
        .map_err(|error| error.to_string())?
}

/// The default microphone's plain name for the onboarding card.
#[tauri::command]
pub fn onboarding_mic_name() -> String {
    crate::companion::mic::device_name()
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
    fn the_welcome_opens_until_it_is_finished_and_never_with_windows() {
        assert!(due(false, false));
        assert!(!due(true, false));
        assert!(!due(false, true));
    }
}
