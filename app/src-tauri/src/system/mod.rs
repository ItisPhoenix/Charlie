//! System pieces the notch island shows and drives, ported from Charlie Buddy with their tests: media, volume and brightness, installed apps and the dock, task load, clipboard history and the shelf.

pub mod app_control;
pub mod clipboard;
pub mod clipboard_history;
pub mod default_browser;
pub mod dock;
pub mod media;
pub mod registry;
pub mod shelf;
pub mod system_control;
pub mod system_watch;
pub mod tasks;

use crate::platform::audio_output::{self, OutputState};

/// The detected default output for Settings' Auto row, same shape as `audio://output`.
#[tauri::command]
pub(crate) fn audio_output_state(window: tauri::WebviewWindow) -> Result<OutputState, String> {
    crate::require_window(&window, &["island", "onboarding"])?;
    Ok(audio_output::current_state())
}

/// A file in Charlie's data folder; falls back to the working folder only in unit tests, where no app runs.
pub(crate) fn data_file(name: &str) -> std::path::PathBuf {
    crate::app_handle()
        .and_then(|app| crate::brain::data_dir(app).ok())
        .unwrap_or_default()
        .join(name)
}

/// The playing session's cover art or video thumbnail, or null.
#[tauri::command]
pub async fn media_thumbnail(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    crate::require_window(&window, &["island"])?;
    tauri::async_runtime::spawn_blocking(media::thumbnail).await.map_err(|_| "Could not read the cover".into())
}

/// The real Windows media session, or an honest unavailable when there is none.
#[tauri::command]
pub async fn media_state(window: tauri::WebviewWindow) -> Result<media::MediaState, String> {
    crate::require_window(&window, &["island"])?;
    Ok(tauri::async_runtime::spawn_blocking(media::state).await.unwrap_or_else(|_| media::MediaState::unavailable()))
}

/// Forwards a supported transport command to the current Windows media session.
#[tauri::command]
pub async fn media_control(window: tauri::WebviewWindow, action: String) -> Result<media::MediaState, String> {
    crate::require_window(&window, &["island"])?;
    tauri::async_runtime::spawn_blocking(move || media::control(&action)).await.map_err(|error| error.to_string())?
}

/// Moves the playing track to `position_ms` (the island's seek bar).
#[tauri::command]
pub async fn media_seek(window: tauri::WebviewWindow, position_ms: i64) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    tauri::async_runtime::spawn_blocking(move || media::seek(position_ms)).await.map_err(|error| error.to_string())?
}

#[derive(serde::Serialize)]
pub struct VolumeLevel {
    percent: u32,
    muted: bool,
}

/// The master volume for the island: sets it first when `percent` is given (unmuting above 0), then reads it back.
#[tauri::command]
pub async fn volume_level(window: tauri::WebviewWindow, percent: Option<u32>) -> Result<Option<VolumeLevel>, String> {
    crate::require_window(&window, &["island"])?;
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(percent) = percent.map(|p| p.min(100)) {
            system_control::set_volume("set", Some(percent))?;
            if percent > 0 && system_control::default_render_snapshot().is_some_and(|now| now.muted) {
                system_control::set_volume("unmute", None)?;
            }
        }
        Ok(system_control::default_render_snapshot().map(|now| VolumeLevel { percent: now.percent, muted: now.muted }))
    })
    .await
    .map_err(|error| error.to_string())?
}
