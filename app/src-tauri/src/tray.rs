//! Tray icon, tray menu and close-to-background window handling.

use std::sync::OnceLock;
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

static LISTEN_ITEM: OnceLock<MenuItem<tauri::Wry>> = OnceLock::new();
static UPDATE_ITEM: OnceLock<MenuItem<tauri::Wry>> = OnceLock::new();
static AUTOSTART_ITEM: OnceLock<CheckMenuItem<tauri::Wry>> = OnceLock::new();

/// Pure: what a window close request does. Settings folds back into the notch; every other window stays alive; onboarding hides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseAction {
    HideSettings,
    HideWindow,
    KeepOpen,
}

pub(crate) fn close_action(label: &str) -> CloseAction {
    match label {
        "island" => CloseAction::HideSettings,
        "onboarding" => CloseAction::HideWindow,
        _ => CloseAction::KeepOpen,
    }
}

/// Pure: minimizing Settings folds it back into the notch instead of minimizing to the taskbar.
pub(crate) fn should_fold_on_minimize(label: &str, minimized: bool) -> bool {
    label == "island" && minimized
}

pub(crate) fn listen_label(stopped: bool) -> &'static str {
    if stopped { "Start listening" } else { "Stop listening" }
}

/// Pure: the tray update item names the ready version, or stays a disabled generic label.
pub(crate) fn update_menu_label(version: Option<&str>) -> String {
    match version {
        Some(version) => format!("Install update {version}"),
        None => "Install update".to_string(),
    }
}

pub(crate) fn init(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Charlie", true, None::<&str>)?;
    let listen = MenuItem::with_id(app, "listen", listen_label(crate::listen::listening_stopped(app)), true, None::<&str>)?;
    let ready = crate::updater::ready_version();
    let update = MenuItem::with_id(app, "install-update", update_menu_label(ready.as_deref()), ready.is_some(), None::<&str>)?;
    let autostart = CheckMenuItem::with_id(app, "autostart", "Start with Windows", true, crate::autostart::enabled(), None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Charlie", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &listen, &update, &autostart, &quit])?;
    let _ = LISTEN_ITEM.set(listen);
    let _ = UPDATE_ITEM.set(update);
    let _ = AUTOSTART_ITEM.set(autostart);
    let mut tray = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Charlie")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => crate::notch::open_settings(tray.app_handle()),
            TrayIconEvent::Click { button: MouseButton::Right, button_state: MouseButtonState::Down, .. } => refresh(tray.app_handle()),
            _ => {}
        })
        .on_menu_event(|app, event| handle_menu(app, event.id().as_ref()));
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn handle_menu(app: &AppHandle, id: &str) {
    match id {
        "open" => crate::notch::open_settings(app),
        "listen" => {
            let stopped = crate::listen::listening_stopped(app);
            let result = if stopped { crate::listen::start_listening(app) } else { crate::listen::stop_listening(app) };
            if let Err(error) = result {
                eprintln!("charlie tray: {error}");
            }
            refresh(app);
        }
        "install-update" => {
            if crate::updater::ready_version().is_some() {
                crate::updater::install_from_tray(app.clone());
            }
        }
        "autostart" => {
            let next = !crate::autostart::enabled();
            if let Err(error) = crate::autostart::apply_choice(app, next) {
                eprintln!("charlie tray: {error}");
                refresh(app);
            }
        }
        "quit" => quit(app),
        _ => {}
    }
}

/// Keeps the listening label, ready update item and Start with Windows check tied to current state and the registry.
pub(crate) fn refresh(app: &AppHandle) {
    if let Some(item) = LISTEN_ITEM.get() {
        let _ = item.set_text(listen_label(crate::listen::listening_stopped(app)));
    }
    if let Some(item) = UPDATE_ITEM.get() {
        let version = crate::updater::ready_version();
        let _ = item.set_text(update_menu_label(version.as_deref()));
        let _ = item.set_enabled(version.is_some());
    }
    if let Some(item) = AUTOSTART_ITEM.get() {
        let _ = item.set_checked(crate::autostart::enabled());
    }
}

fn quit(app: &AppHandle) {
    crate::companion::cancel_generation();
    crate::act::input::release_held_inputs();
    crate::live::interrupt_continuous("tray");
    crate::live::stop_listening(app);
    crate::live::stop_warm_session();
    crate::listen_loop::stop_listening(app);
    app.exit(0);
}

/// Prevents any window close from exiting Charlie; Settings folds back into the notch and onboarding hides.
/// Overlay DPI changes flag the input loop to re-sync overlay positions and sizes.
pub(crate) fn on_window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    match event {
        tauri::WindowEvent::ScaleFactorChanged { .. } if window.label().starts_with("overlay-") => {
            crate::companion::mark_layout_dirty();
        }
        tauri::WindowEvent::Resized(_) if should_fold_on_minimize(window.label(), window.is_minimized().unwrap_or(false)) => {
            let _ = window.unminimize();
            let _ = window.set_skip_taskbar(true);
            let _ = window.app_handle().emit_to(window.label(), "notch://settings-closed", ());
        }
        tauri::WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            match close_action(window.label()) {
                CloseAction::HideSettings => {
                    let _ = window.set_skip_taskbar(true);
                    let _ = window.app_handle().emit_to(window.label(), "notch://settings-closed", ());
                }
                CloseAction::HideWindow => {
                    let _ = window.hide();
                }
                CloseAction::KeepOpen => {}
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_request_hides_settings_and_keeps_the_app_alive() {
        assert_eq!(close_action("island"), CloseAction::HideSettings);
        assert_eq!(close_action("onboarding"), CloseAction::HideWindow);
        assert_eq!(close_action("livepill"), CloseAction::KeepOpen);
        assert_eq!(close_action("overlay-0"), CloseAction::KeepOpen);
    }

    #[test]
    fn minimizing_settings_folds_to_the_notch() {
        assert!(should_fold_on_minimize("island", true));
        assert!(!should_fold_on_minimize("island", false));
        assert!(!should_fold_on_minimize("onboarding", true));
        assert!(!should_fold_on_minimize("livepill", true));
    }

    #[test]
    fn listen_menu_label_reflects_the_stop_state() {
        assert_eq!(listen_label(false), "Stop listening");
        assert_eq!(listen_label(true), "Start listening");
    }

    #[test]
    fn update_menu_item_names_the_ready_version() {
        assert_eq!(update_menu_label(None), "Install update");
        assert_eq!(update_menu_label(Some("0.2.0")), "Install update 0.2.0");
    }
}
