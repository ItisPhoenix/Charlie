//! Start with Windows via the per-user Run key, with a one-time default for new installs.

use tauri::{AppHandle, Emitter};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "Charlie";
const MARKER_FILE: &str = "startup.json";
const MARKER_BODY: &[u8] = br#"{"defaultApplied":true}"#;
const EVENT: &str = "startup://changed";

/// The Run value for this executable: always quoted, with the background flag.
pub(crate) fn run_command(exe: &str) -> String {
    let path = exe.trim().trim_matches('"');
    format!("\"{path}\" --background")
}

/// Pure: new installs get Start with Windows once; the marker preserves a later off.
pub(crate) fn should_apply_default(marker_exists: bool) -> bool {
    !marker_exists
}

/// Pure: whether command line arguments request a background launch.
pub(crate) fn background_from_args(args: &[String]) -> bool {
    args.iter().skip(1).any(|arg| arg == "--background")
}

pub(crate) fn background_launch() -> bool {
    background_from_args(&std::env::args().collect::<Vec<_>>())
}

pub(crate) fn enabled() -> bool {
    win::read().is_some()
}

fn own_command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|error| format!("Could not find Charlie's executable: {error}"))?;
    Ok(run_command(&exe.to_string_lossy()))
}

/// A developer build loads its pages from the dev server, so starting it with Windows only shows a browser error page.
pub(crate) fn set_enabled(on: bool) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Err("Only the installed Charlie can start with Windows.".into());
    }
    if on { win::write(&own_command()?) } else { win::remove() }
}

/// Pure: whether the startup entry starts some other copy of Charlie.
fn starts_another_copy(saved: Option<&str>, own: &str) -> bool {
    saved.is_some_and(|saved| !saved.trim().eq_ignore_ascii_case(own))
}

/// Points an existing startup entry at this copy, so an entry left by a developer build or an old folder mends itself.
fn mend() {
    if own_command().is_ok_and(|own| starts_another_copy(win::read().as_deref(), &own)) {
        if let Err(error) = set_enabled(true) {
            eprintln!("charlie autostart: {error}");
        }
    }
}

fn remember(app: &AppHandle) {
    if let Ok(dir) = crate::brain::data_dir(app) {
        let _ = std::fs::write(dir.join(MARKER_FILE), MARKER_BODY);
    }
}

/// Applies the first-run default and records it only once so a later off stays off.
pub(crate) fn ensure_default(app: &AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    mend();
    let Ok(dir) = crate::brain::data_dir(app) else { return };
    let marker = dir.join(MARKER_FILE);
    if !should_apply_default(marker.exists()) {
        return;
    }
    if set_enabled(true).is_ok() && enabled() {
        let _ = std::fs::write(marker, MARKER_BODY);
    }
}

/// Writes the user's choice, remembers it and keeps Settings and the tray in step with the registry.
pub(crate) fn apply_choice(app: &AppHandle, on: bool) -> Result<bool, String> {
    set_enabled(on)?;
    remember(app);
    let actual = enabled();
    let _ = app.emit(EVENT, actual);
    crate::tray::refresh(app);
    Ok(actual)
}

#[tauri::command]
pub fn autostart_get(window: tauri::WebviewWindow) -> Result<bool, String> {
    crate::require_window(&window, &["island"])?;
    Ok(enabled())
}

#[tauri::command]
pub fn autostart_set(window: tauri::WebviewWindow, app: AppHandle, enabled: bool) -> Result<bool, String> {
    crate::require_window(&window, &["island"])?;
    apply_choice(&app, enabled)
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn read() -> Option<String> {
        let key = wide(super::RUN_KEY);
        let name = wide(super::VALUE_NAME);
        let mut size = 0u32;
        let status = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size)
        };
        if (status != ERROR_SUCCESS && status != ERROR_MORE_DATA) || size == 0 {
            return None;
        }
        let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
        let status = unsafe {
            RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut size)
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
        let value = String::from_utf16_lossy(&buffer[..end]);
        (!value.trim().is_empty()).then_some(value)
    }

    pub(super) fn write(command: &str) -> Result<(), String> {
        let subkey = wide(super::RUN_KEY);
        let mut key: HKEY = std::ptr::null_mut();
        let status = unsafe {
            RegCreateKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, std::ptr::null(), &mut key, std::ptr::null_mut())
        };
        if status != ERROR_SUCCESS {
            return Err(format!("Could not open the Windows startup list (error {status})."));
        }
        let name = wide(super::VALUE_NAME);
        let value = wide(command);
        let status = unsafe { RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32) };
        unsafe { RegCloseKey(key) };
        if status != ERROR_SUCCESS {
            return Err(format!("Could not save Start with Windows (error {status})."));
        }
        Ok(())
    }

    pub(super) fn remove() -> Result<(), String> {
        let subkey = wide(super::RUN_KEY);
        let mut key: HKEY = std::ptr::null_mut();
        let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut key) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if status != ERROR_SUCCESS {
            return Err(format!("Could not open the Windows startup list (error {status})."));
        }
        let name = wide(super::VALUE_NAME);
        let status = unsafe { RegDeleteValueW(key, name.as_ptr()) };
        unsafe { RegCloseKey(key) };
        if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
            return Err(format!("Could not remove Start with Windows (error {status})."));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod win {
    pub(super) fn read() -> Option<String> {
        None
    }

    pub(super) fn write(_command: &str) -> Result<(), String> {
        Err("Start with Windows is only available on Windows.".into())
    }

    pub(super) fn remove() -> Result<(), String> {
        Err("Start with Windows is only available on Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_command_quotes_paths_with_spaces() {
        assert_eq!(
            run_command(r"C:\Program Files\Charlie\Charlie.exe"),
            r#""C:\Program Files\Charlie\Charlie.exe" --background"#
        );
        assert_eq!(run_command(r"C:\Charlie\charlie.exe"), r#""C:\Charlie\charlie.exe" --background"#);
        assert_eq!(run_command(r#""C:\Program Files\Charlie\Charlie.exe""#), r#""C:\Program Files\Charlie\Charlie.exe" --background"#);
    }

    #[test]
    fn an_entry_for_another_copy_is_mended_and_an_absent_one_stays_off() {
        let own = run_command(r"C:\Apps\Charlie\charlie.exe");
        assert!(starts_another_copy(Some(r#""D:\src\target\debug\charlie.exe" --background"#), &own));
        assert!(!starts_another_copy(Some(r#""c:\apps\charlie\Charlie.exe" --background"#), &own));
        assert!(!starts_another_copy(None, &own));
    }

    #[test]
    fn a_developer_build_never_registers_itself() {
        assert_eq!(set_enabled(true).is_err(), cfg!(debug_assertions));
    }

    #[test]
    fn first_run_default_is_applied_once() {
        assert!(should_apply_default(false), "a new install defaults to Start with Windows on");
        assert!(!should_apply_default(true), "a remembered default respects a later off");
    }

    #[test]
    fn background_flag_is_read_from_arguments() {
        let args = |items: &[&str]| items.iter().map(|item| item.to_string()).collect::<Vec<_>>();
        assert!(background_from_args(&args(&["charlie.exe", "--background"])));
        assert!(background_from_args(&args(&["charlie.exe", "--background", "--other"])));
        assert!(!background_from_args(&args(&["charlie.exe"])));
        assert!(!background_from_args(&args(&["--background"])));
        assert!(!background_from_args(&args(&["charlie.exe", "--backgrounds"])));
    }
}
