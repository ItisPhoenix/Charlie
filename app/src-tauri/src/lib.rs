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
mod dictation;
mod downloads;
#[allow(dead_code)] mod fast_lane;
mod hermes;
#[allow(dead_code)] mod highlight;
mod icon_detect;
mod jobs;
mod laya;
mod lessons;
mod live;
mod local_command;
mod memory;
mod notch;
mod onboarding;
mod rewind;
#[allow(dead_code)] mod scroll_follow;
#[allow(dead_code)] mod speech;
#[allow(dead_code)] mod tts;
mod tts_kokoro;
mod tts_phonemes;
mod tts_piper;
mod updater;
mod voice;
mod voice_models;
mod frame_diff;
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

/// Commands that only the notch may call; other windows are refused.
pub(crate) fn require_window(window: &tauri::WebviewWindow, allowed: &[&str]) -> Result<(), String> {
    if allowed.contains(&window.label()) {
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
            confirm::confirm_answer,
            behavior::behavior_get,
            behavior::behavior_save,
            onboarding::onboarding_open,
            onboarding::onboarding_finish,
            onboarding::onboarding_mic_level,
            onboarding::onboarding_screen_check,
            onboarding::onboarding_ask_count,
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
            live::live_stop_now,
            dictation::dictation_view,
            dictation::dictation_save,
            dictation::dictation_clear_learned,
            voice_models::voice_models_get,
            voice_models::voice_models_set,
            memory::memory_view,
            memory::memory_add_fact,
            memory::memory_update_fact,
            memory::memory_delete_fact,
            memory::memory_set_preference,
            memory::memory_delete_preference,
            memory::memory_clear_chats,
            memory::memory_search,
            memory::hindsight_status,
            memory::hindsight_connect,
            memory::hindsight_test,
            memory::hindsight_disconnect,
            hermes::hermes_status,
            hermes::hermes_save,
            hermes::hermes_test,
            hermes::hermes_disconnect,
            lessons::lessons_list,
            lessons::lessons_save,
            lessons::lessons_delete,
            lessons::lessons_progress,
            lessons::lessons_reset,
            lessons::lessons_run,
            lessons::lesson_wait,
            jobs::jobs_list,
            jobs::jobs_start,
            jobs::jobs_cancel,
            jobs::jobs_clear,
            jobs::routines_list,
            jobs::routines_add,
            jobs::routines_toggle,
            jobs::routines_remove,
            notch::ui_prefs,
            notch::ui_prefs_save,
            system::media_thumbnail,
            system::media_state,
            system::media_control,
            system::media_seek,
            system::volume_level,
            system::dock::dock_get,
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
