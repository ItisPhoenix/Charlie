//! The island's dock: up to eight pinned app names. Rust owns the list so a
//! launch can only open an app the owner pinned in Settings.

use serde_json::Value;

const MAX_APPS: usize = 8;
const MAX_NAME_CHARS: usize = 60;

fn path() -> std::path::PathBuf {
    crate::system::data_file("dock-apps.json")
}

/// Trims names, drops empty and repeated ones (ignoring case) and keeps the first eight (pure).
pub(crate) fn normalize(names: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for name in names {
        let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
        if !name.is_empty() && !kept.iter().any(|k| k.eq_ignore_ascii_case(&name)) {
            kept.push(name);
        }
    }
    kept.truncate(MAX_APPS);
    kept
}

/// The exact pinned name for a requested one, or None when it is not pinned (pure).
pub(crate) fn pinned<'a>(list: &'a [String], name: &str) -> Option<&'a str> {
    list.iter().map(String::as_str).find(|p| p.eq_ignore_ascii_case(name.trim()))
}

fn load() -> Vec<String> {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .map(normalize)
        .unwrap_or_default()
}

#[tauri::command]
pub fn dock_get(window: tauri::WebviewWindow) -> Result<Vec<String>, String> {
    crate::require_window(&window, &["island"])?;
    Ok(load())
}

#[tauri::command]
pub fn dock_set(window: tauri::WebviewWindow, apps: Vec<String>) -> Result<Vec<String>, String> {
    crate::require_window(&window, &["island"])?;
    let apps = normalize(apps);
    let raw = serde_json::to_vec(&apps).map_err(|_| "Could not save the dock")?;
    crate::platform::keystore::atomic_write(&path(), &raw).map_err(|_| "Could not save the dock")?;
    Ok(apps)
}

/// Sorted, de-duplicated display names (ignoring case) of the apps Windows lists (pure).
pub(crate) fn app_names(labels: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = labels.into_iter().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty() && l.chars().count() <= MAX_NAME_CHARS).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// The installed apps the Settings picker searches.
#[tauri::command]
pub async fn dock_apps(window: tauri::WebviewWindow) -> Result<Vec<String>, String> {
    crate::require_window(&window, &["island"])?;
    let found = tauri::async_runtime::spawn_blocking(|| app_names(crate::system::app_control::discover().into_iter().map(|c| c.label)))
        .await
        .map_err(|_| "Could not read the installed apps")?;
    Ok(found)
}

/// The pinned apps' own icons as PNG data URLs, in dock order; None where Windows has none.
#[tauri::command]
pub async fn dock_icons(window: tauri::WebviewWindow) -> Result<Vec<Option<String>>, String> {
    crate::require_window(&window, &["island"])?;
    let list = load();
    tauri::async_runtime::spawn_blocking(move || {
        let installed = crate::system::app_control::discover();
        list.iter()
            .map(|name| {
                let app = crate::system::app_control::resolve_candidates(name, installed.clone()).ok()?;
                icon_data_url(&app.target)
            })
            .collect()
    })
    .await
    .map_err(|_| "Could not read the app icons".into())
}

/// A file's or app's own icon as a PNG data URL.
pub(crate) fn icon_data_url(target: &str) -> Option<String> {
    if target.is_empty() {
        return None;
    }
    icon_png(target).map(|png| {
        format!(
            "data:image/png;base64,{}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png)
        )
    })
}

/// Premultiplied BGRA (what Windows hands back) to straight RGBA; icons without any alpha are opaque (pure).
pub(crate) fn straight_rgba(mut pixels: Vec<u8>) -> Vec<u8> {
    let no_alpha = pixels.chunks_exact(4).all(|p| p[3] == 0);
    for p in pixels.chunks_exact_mut(4) {
        let a = if no_alpha { 255 } else { u32::from(p[3]) };
        let un = |c: u8| {
            if a == 0 {
                0
            } else {
                ((u32::from(c) * 255 + a / 2) / a).min(255) as u8
            }
        };
        let (b, g, r) = if no_alpha {
            (p[0], p[1], p[2])
        } else {
            (un(p[0]), un(p[1]), un(p[2]))
        };
        p.copy_from_slice(&[r, g, b, a as u8]);
    }
    pixels
}

/// A 64 px icon for an app target (a packaged app id or a file path), as PNG.
#[cfg(windows)]
fn icon_png(target: &str) -> Option<Vec<u8>> {
    crate::platform::com::on_com_thread(move || icon_png_on_com(target))
}

#[cfg(windows)]
fn icon_png_on_com(target: &str) -> Option<Vec<u8>> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
    };
    let parsing = if target.contains('!') && !target.contains(['\\', '/']) {
        format!("shell:AppsFolder\\{target}")
    } else {
        target.to_owned()
    };
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(parsing), None).ok()?;
        let bitmap = factory
            .GetImage(SIZE { cx: 64, cy: 64 }, SIIGBF_ICONONLY)
            .ok()?;
        let mut header = BITMAP::default();
        let got = GetObjectW(
            HGDIOBJ(bitmap.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(std::ptr::addr_of_mut!(header).cast()),
        );
        let (width, height) = (header.bmWidth, header.bmHeight.abs());
        let mut pixels = vec![0u8; (width.max(0) * height * 4) as usize];
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = GetDC(None);
        let lines = if got > 0 && width > 0 && width <= 256 && height <= 256 {
            GetDIBits(
                dc,
                bitmap,
                0,
                height as u32,
                Some(pixels.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };
        ReleaseDC(None, dc);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        (lines == height && height > 0).then(|| {
            crate::platform::screen_capture::png_encode(&straight_rgba(pixels), width as u32, height as u32)
        })
    }
}

#[cfg(not(windows))]
fn icon_png(_target: &str) -> Option<Vec<u8>> {
    None
}

/// Opens a pinned app; anything not pinned is refused.
#[tauri::command]
pub fn dock_launch(window: tauri::WebviewWindow, name: String) -> Result<Value, String> {
    crate::require_window(&window, &["island"])?;
    let list = load();
    let app = pinned(&list, &name).ok_or("That app is not in the dock")?;
    let result = crate::system::app_control::launch(app);
    match result.get("error").and_then(Value::as_str) {
        Some(error) => Err(error.to_owned()),
        None => Ok(result),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn app_names_sorts_and_dedupes_ignoring_case() {
        assert_eq!(
            app_names(names(&["zoom", "Notepad", "notepad", " ", "Calc"])),
            names(&["Calc", "Notepad", "zoom"])
        );
    }

    #[test]
    fn normalize_trims_dedupes_and_caps_at_eight() {
        assert_eq!(normalize(names(&[" Notepad ", "notepad", "", "Spotify"])), names(&["Notepad", "Spotify"]));
        let many: Vec<String> = (0..12).map(|i| format!("app{i}")).collect();
        assert_eq!(normalize(many).len(), 8);
    }

    #[test]
    fn icon_pixels_lose_premultiplication_and_swap_to_rgba() {
        // Half-transparent pure blue, premultiplied: BGRA (128, 0, 0, 128).
        assert_eq!(straight_rgba(vec![128, 0, 0, 128]), vec![0, 0, 255, 128]);
        // An icon with no alpha at all is drawn opaque.
        assert_eq!(straight_rgba(vec![10, 20, 30, 0]), vec![30, 20, 10, 255]);
        // Fully transparent pixels stay empty when others have alpha.
        assert_eq!(
            straight_rgba(vec![9, 9, 9, 0, 1, 2, 3, 255]),
            vec![0, 0, 0, 0, 3, 2, 1, 255]
        );
    }

    #[test]
    fn a_launch_is_refused_unless_the_name_is_pinned() {
        let list = names(&["Notepad", "Spotify"]);
        assert_eq!(pinned(&list, "spotify "), Some("Spotify"));
        assert_eq!(pinned(&list, "Calculator"), None);
        assert_eq!(pinned(&[], "Notepad"), None);
    }
}
