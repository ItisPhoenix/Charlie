//! Native file actions for the island's shelf: open, reveal, copy path and drag out.

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(any(windows, test))]
use std::path::{Path, PathBuf};

#[cfg(windows)]
use windows::core::PCWSTR;
#[cfg(windows)]
use windows::Win32::Foundation::HWND;
#[cfg(windows)]
use windows::Win32::System::Com::IDataObject;
#[cfg(windows)]
use windows::Win32::System::Ole::{IDropSource, DROPEFFECT_COPY, DROPEFFECT_LINK};
#[cfg(windows)]
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
#[cfg(windows)]
use windows::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists, SHDoDragDrop, BHID_DataObject,
};

#[cfg(windows)]
use crate::system::clipboard::{ClipboardBackend, Win32Clipboard};

/// Accepts only an absolute path to a file or folder that still exists.
#[cfg(any(windows, test))]
fn existing_path(path: &str) -> Result<PathBuf, String> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err("Shelf paths must be absolute".into());
    }
    if !path.exists() {
        return Err("That file is no longer there".into());
    }
    Ok(path.to_path_buf())
}

#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::iter::once;
    path.as_os_str().encode_wide().chain(once(0)).collect()
}

#[cfg(windows)]
fn shell_open(path: &Path) -> Result<(), String> {
    crate::platform::com::on_com_thread(move || shell_open_on_com(path))
}

#[cfg(windows)]
fn shell_open_on_com(path: &Path) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    crate::platform::foreground::allow_foreground_for_any();
    let file = wide(path);
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_FLAG_NO_UI;
    info.lpFile = file.as_ptr();
    info.nShow = SW_SHOWNORMAL as i32;
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err("Windows could not open that file".into());
    }
    Ok(())
}

#[cfg(windows)]
fn reveal(path: &Path) -> Result<(), String> {
    crate::platform::foreground::allow_foreground_for_any();
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(|_| ())
        .map_err(|_| "Windows could not open Explorer".to_owned())
}

#[cfg(windows)]
fn copy_path(path: &Path) -> Result<(), String> {
    Win32Clipboard.write_text(&path.to_string_lossy())
}

#[cfg(windows)]
async fn file_action(
    window: tauri::WebviewWindow,
    path: String,
    action: fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    let path = existing_path(&path)?;
    tauri::async_runtime::spawn_blocking(move || action(&path))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(windows)]
#[tauri::command]
pub async fn shelf_open(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    file_action(window, path, shell_open).await
}

#[cfg(windows)]
#[tauri::command]
pub async fn shelf_reveal(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    file_action(window, path, reveal).await
}

#[cfg(windows)]
#[tauri::command]
pub async fn shelf_copy_path(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    file_action(window, path, copy_path).await
}

#[cfg(not(windows))]
fn unavailable() -> Result<(), String> {
    Err("Shelf actions are not available on this platform".into())
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn shelf_open(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    let _ = (window, path);
    unavailable()
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn shelf_reveal(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    let _ = (window, path);
    unavailable()
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn shelf_copy_path(window: tauri::WebviewWindow, path: String) -> Result<(), String> {
    let _ = (window, path);
    unavailable()
}

/// Runs the OLE drag on the UI thread, which owns the OLE initialisation.
#[cfg(windows)]
fn drag_files(hwnd: isize, paths: &[PathBuf]) -> windows::core::Result<()> {
    let pidls: Vec<*const ITEMIDLIST> = paths
        .iter()
        .map(|path| unsafe { ILCreateFromPathW(PCWSTR(wide(path).as_ptr())) } as *const ITEMIDLIST)
        .collect();
    let items = unsafe { SHCreateShellItemArrayFromIDLists(&pidls) };
    for pidl in pidls.iter().filter(|pidl| !pidl.is_null()) {
        unsafe { ILFree(Some(*pidl)) };
    }
    let data: IDataObject = unsafe { items?.BindToHandler(None, &BHID_DataObject) }?;
    unsafe {
        SHDoDragDrop(
            HWND(hwnd as *mut std::ffi::c_void),
            &data,
            None::<&IDropSource>,
            DROPEFFECT_COPY | DROPEFFECT_LINK,
        )
    }
    .map(|_| ())
}

#[cfg(windows)]
#[tauri::command]
pub async fn shelf_drag_out(window: tauri::WebviewWindow, paths: Vec<String>) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    let paths = paths
        .iter()
        .map(|path| existing_path(path))
        .collect::<Result<Vec<_>, _>>()?;
    if paths.is_empty() {
        return Err("Nothing to drag".into());
    }
    let hwnd = window.hwnd().map_err(|error| error.to_string())?.0 as isize;
    window
        .run_on_main_thread(move || {
            if let Err(error) = drag_files(hwnd, &paths) {
                eprintln!("Charlie shelf drag-out failed: {error}");
            }
        })
        .map_err(|error| error.to_string())
}

#[cfg(not(windows))]
#[tauri::command]
pub async fn shelf_drag_out(window: tauri::WebviewWindow, paths: Vec<String>) -> Result<(), String> {
    let _ = (window, paths);
    unavailable()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_paths_must_be_absolute() {
        assert!(existing_path("").is_err());
        assert!(existing_path("notes.txt").is_err());
        assert!(existing_path("relative\\notes.txt").is_err());
    }

    #[test]
    fn shelf_paths_must_exist() {
        let missing = std::env::temp_dir().join("charlie-shelf-definitely-missing.txt");
        assert!(existing_path(&missing.to_string_lossy()).is_err());
    }

    #[test]
    fn an_existing_absolute_path_is_accepted() {
        let present = std::env::temp_dir();
        assert_eq!(existing_path(&present.to_string_lossy()).unwrap(), present);
    }
}
