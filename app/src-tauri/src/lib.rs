use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use std::sync::OnceLock;
use tauri::{AppHandle, Manager};

// ponytail: allow until later steps wire the callers; remove once each module has a live caller.
#[allow(dead_code)]
pub mod draw;
mod brain;
mod companion;
#[allow(dead_code)]
pub mod platform;

static APP: OnceLock<AppHandle> = OnceLock::new();

/// The running app, once setup has installed it; `None` in unit tests.
#[allow(dead_code)]
pub(crate) fn app_handle() -> Option<&'static AppHandle> {
    APP.get()
}

#[allow(dead_code)]
pub(crate) fn lock_recovering<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn show(app: &AppHandle, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app, "settings")))
        .setup(|app| {
            let _ = APP.set(app.handle().clone());
            let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&settings, &quit])?;
            let mut tray = TrayIconBuilder::new()
                .menu(&menu)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "settings" => show(app, "settings"),
                    "quit" => app.exit(0),
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            companion::start(app.handle())?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            companion::companion_ask,
            companion::companion_text_closed,
            companion::companion_perf,
            brain::brain_settings,
            brain::brain_save,
            brain::brain_models
        ])
        .run(tauri::generate_context!())
        .expect("error while running Charlie");
}
