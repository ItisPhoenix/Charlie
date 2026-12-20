use std::sync::OnceLock;
use tauri::AppHandle;

// ponytail: allow until acting wires the callers (window control, drawing); remove once each module has a live caller.
#[allow(dead_code)]
pub mod draw;
mod act;
mod assist;
mod autostart;
mod awareness;
mod behavior;
mod brain;
mod capabilities;
mod companion;
mod confirm;
mod diagnostics;
mod dictation;
mod downloads;
mod echo;
mod explore;
mod executor;
#[allow(dead_code)] mod fast_lane;
#[allow(dead_code)] mod hermes;
mod icon_detect;
mod learning;
mod timeline;
mod web_search;
#[allow(dead_code)] mod jobs;
mod laya;
#[allow(dead_code)] mod lessons;
#[allow(dead_code)] mod listen;
mod listen_loop;
mod live;
mod livepill;
mod local_command;
mod log_file;
mod memory;
mod models3d;
mod notch;
mod onboarding;
mod rewind;
#[allow(dead_code)] mod scroll_follow;
#[allow(dead_code)] mod speech;
#[allow(dead_code)] mod tts;
mod tts_text;
mod tts_kokoro;
mod tray;
mod turns;
mod tts_phonemes;
mod tts_piper;
mod updater;
mod voice;
mod voice_models;
mod voice_preview;
mod frame_gate;
#[allow(dead_code)] mod system;
mod system_tool;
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
        .on_window_event(tray::on_window_event)
        .setup(|app| {
            let _ = APP.set(app.handle().clone());
            eprintln!("charlie dpi: {}", crate::platform::monitors::dpi_awareness_label());
            autostart::ensure_default(app.handle());
            tray::init(app.handle())?;
            updater::start(app.handle().clone());
            if let Ok(dir) = brain::data_dir(app.handle()) {
                act::set_notes_dir(dir);
            }
            companion::start(app.handle())?;
            awareness::start(app.handle().clone());
            notch::start(app.handle());
            livepill::start(app.handle());
            #[cfg(windows)]
            companion::keep_on_top(app.handle());
            system::system_watch::spawn_watch(app.handle().clone());
            system::clipboard_history::spawn_watch();
            jobs::start_routines(app.handle().clone());
            memory::start_background_flush();
            assist::start(app.handle().clone());
            live::start_live_supervisor(app.handle().clone());
            listen_loop::start(app.handle().clone());
            if !autostart::background_launch() {
                onboarding::maybe_show(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            companion::companion_ask,
            companion::live_circle,
            companion::live_continuous_active,
            companion::overlay_pointer,
            companion::companion_open_chat,
            companion::companion_resume,
            behavior::behavior_get,
            behavior::behavior_save,
            autostart::autostart_get,
            autostart::autostart_set,
            onboarding::onboarding_open,
            onboarding::onboarding_finish,
            onboarding::onboarding_mic_level,
            onboarding::onboarding_mic_name,
            onboarding::onboarding_screen_check,
            hermes::hermes_status,
            hermes::hermes_save,
            hermes::hermes_test,
            hermes::hermes_disconnect,
            web_search::tinyfish_save,
            web_search::tinyfish_test,
            web_search::tinyfish_status,
            web_search::tinyfish_disconnect,
            memory::memory_view,
            memory::memory_add_fact,
            memory::memory_update_fact,
            memory::memory_delete_fact,
            memory::memory_set_preference,
            memory::memory_delete_preference,
            memory::memory_clear_chats,
            memory::memory_search,
            memory::hindsight::hindsight_status,
            memory::hindsight::hindsight_connect,
            memory::hindsight::hindsight_test,
            memory::hindsight::hindsight_disconnect,
            memory::hindsight::hindsight_remove_key,
            memory::hindsight::hindsight_save_settings,
            memory::hindsight::hindsight_upload,
            memory::agent::memory_history_list,
            memory::agent::memory_history_undo,
            learning::skills_list,
            learning::skills_update,
            learning::skills_delete,
            timeline::timeline_list,
            timeline::timeline_clear,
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
            draw::ui_kit::ui_note_save,
            draw::ui_kit::ui_card_image,
            models3d::models3d_find,
            models3d::models3d_file,
            companion_follow_marks,
            companion_follow_clear,
            brain::brain_settings,
            brain::brain_save,
            brain::brain_models,
            brain::brain_ping,
            brain::providers::brain_providers,
            brain::cli::brain_cli_account,
            brain::cli::brain_cli_connect,
            brain::cli::brain_cli_disconnect,
            brain::cli::cli_ping,
            notch::notch_resize,
            notch::frost_shape,
            notch::notch_focus,
            livepill::live_pill_state,
            livepill::live_pill_moved,
            livepill::live_pill_fit,
            live::live_models,
            rewind::rewind_list,
            rewind::rewind_show,
            rewind::rewind_reopen,
            live::live_set_paused,
            live::live_set_screen_paused,
            live::live_stop_now,
            listen::listening_stop,
            listen::listening_start,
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
