use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use std::sync::OnceLock;
use tauri::AppHandle;

// ponytail: allow until acting wires the callers (window control, drawing); remove once each module has a live caller.
#[allow(dead_code)]
pub mod draw;
mod act;
mod behavior;
mod brain;
mod companion;
mod confirm;
mod diagnostics;
mod dictation;
mod downloads;
mod echo;
#[allow(dead_code)] mod fast_lane;
#[allow(dead_code)] mod hermes;
mod icon_detect;
#[allow(dead_code)] mod jobs;
mod laya;
#[allow(dead_code)] mod lessons;
#[allow(dead_code)] mod listen;
mod listen_loop;
mod live;
mod local_command;
#[allow(dead_code)] mod memory;
mod notch;
mod onboarding;
mod rewind;
#[allow(dead_code)] mod scroll_follow;
#[allow(dead_code)] mod speech;
#[allow(dead_code)] mod tts;
mod tts_text;
mod tts_kokoro;
mod turns;
mod tts_phonemes;
mod tts_piper;
mod updater;
mod voice;
mod voice_models;
mod voice_preview;
mod frame_gate;
#[allow(dead_code)] mod system;
#[allow(dead_code)]
pub mod platform;

static APP: OnceLock<AppHandle> = OnceLock::new();

/// The running app, once setup has installed it; `None` in unit tests.
pub(crate) fn app_handle() -> Option<&'static AppHandle> {
    APP.get()
}

pub(crate) fn lock_recovering<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poison| poison.into_inner())
}

#[tauri::command]
fn companion_follow_marks() -> crate::draw::follow::FollowUpdate {
    crate::draw::follow::refresh()
}

#[tauri::command]
fn companion_follow_clear() {
    crate::draw::follow::clear();
}

/// Matches a window label against exact labels or `prefix*` entries.
fn window_allowed(label: &str, allowed: &[&str]) -> bool {
    allowed.iter().any(|entry| match entry.strip_suffix('*') {
        Some(prefix) => label.starts_with(prefix),
        None => label == *entry,
    })
}

/// Commands that only the notch or overlays may call; other windows are refused.
pub(crate) fn require_window(window: &tauri::WebviewWindow, allowed: &[&str]) -> Result<(), String> {
    if window_allowed(window.label(), allowed) {
        Ok(())
    } else {
        Err("Not available here.".to_owned())
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| notch::open_settings(app)))
        .setup(|app| {
            let _ = APP.set(app.handle().clone());
            eprintln!("charlie dpi: {}", crate::platform::monitors::dpi_awareness_label());
            let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&settings, &quit])?;
            let mut tray = TrayIconBuilder::new()
                .menu(&menu)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "settings" => notch::open_settings(app),
                    "quit" => app.exit(0),
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            if let Ok(dir) = brain::data_dir(app.handle()) {
                act::set_notes_dir(dir);
            }
            companion::start(app.handle())?;
            notch::start(app.handle());
            #[cfg(windows)]
            companion::keep_on_top(app.handle());
            system::system_watch::spawn_watch(app.handle().clone());
            system::clipboard_history::spawn_watch();
            jobs::start_routines(app.handle().clone());
            live::start_live_supervisor(app.handle().clone());
            listen_loop::start(app.handle().clone());
            onboarding::maybe_show(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            companion::companion_ask,
            companion::live_circle,
            companion::live_continuous_active,
            companion::overlay_pointer,
            companion::companion_open_chat,
            companion::companion_resume,
            companion::plan_go,
            companion::plan_cancel,
            confirm::confirm_answer,
            behavior::behavior_get,
            behavior::behavior_save,
            onboarding::onboarding_open,
            onboarding::onboarding_finish,
            onboarding::onboarding_mic_level,
            onboarding::onboarding_mic_name,
            onboarding::onboarding_screen_check,
            onboarding::onboarding_ask_count,
            hermes::hermes_status,
            hermes::hermes_save,
            hermes::hermes_test,
            hermes::hermes_disconnect,
            jobs::jobs_list,
            jobs::jobs_start,
            jobs::jobs_cancel,
            jobs::jobs_clear,
            jobs::routines_list,
            jobs::routines_add,
            jobs::routines_toggle,
            jobs::routines_remove,
            diagnostics::diagnostics_copy_logs,
            diagnostics::diagnostics_open_folder,
            updater::update_get,
            updater::update_save,
            updater::update_check,
            updater::update_install,
            companion::companion_text_closed,
            companion::companion_perf,
            companion_follow_marks,
            companion_follow_clear,
            brain::brain_settings,
            brain::brain_save,
            brain::brain_models,
            brain::providers::brain_providers,
            brain::cli::brain_cli_models,
            brain::cli::brain_cli_account,
            brain::cli::brain_cli_connect,
            brain::cli::brain_cli_disconnect,
            notch::notch_resize,
            notch::notch_focus,
            live::live_models,
            rewind::rewind_list,
            rewind::rewind_show,
            rewind::rewind_reopen,
            downloads::downloads_catalog,
            downloads::downloads_state,
            downloads::downloads_start,
            live::live_set_paused,
            live::live_set_screen_paused,
            live::live_stop_now,
            dictation::dictation_view,
            dictation::dictation_save,
            dictation::dictation_clear_learned,
            voice_models::voice_models_get,
            voice_models::voice_models_set,
            voice_models::models_list,
            voice_models::models_download,
            voice_models::models_stop,
            voice_models::models_use,
            voice_models::models_remove,
            voice_models::models_add_user,
            voice_models::models_choose_file,
            voice_models::voice_groups,
            voice_preview::voice_preview,
            lessons::lessons_progress,
            lessons::lesson_wait,
            notch::ui_prefs,
            notch::ui_prefs_save,
            system::media_thumbnail,
            system::media_state,
            system::media_control,
            system::media_seek,
            system::volume_level,
            system::dock::dock_get,
            frame_gate::frames_stats,
            system::dock::dock_set,
            system::dock::dock_apps,
            system::dock::dock_icons,
            system::dock::dock_launch,
            system::tasks::task_snapshot,
            system::clipboard_history::clipboard_history,
            system::clipboard_history::clipboard_restore,
            system::shelf::shelf_open,
            system::shelf::shelf_reveal,
            system::shelf::shelf_copy_path,
            system::shelf::shelf_drag_out
        ])
        .run(tauri::generate_context!())
        .expect("error while running Charlie");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_window_rejects_wrong_window() {
        let island = &["island"];
        assert!(window_allowed("island", island));
        assert!(!window_allowed("overlay-0", island));
        assert!(!window_allowed("onboarding", island));

        let overlay = &["overlay-*"];
        assert!(window_allowed("overlay-0", overlay));
        assert!(window_allowed("overlay-12", overlay));
        assert!(!window_allowed("island", overlay));
        assert!(!window_allowed("overlay", overlay));

        let editable = &["island", "onboarding"];
        assert!(window_allowed("island", editable));
        assert!(window_allowed("onboarding", editable));
        assert!(!window_allowed("overlay-0", editable));
    }
}
