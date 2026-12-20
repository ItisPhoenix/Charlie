use super::*;
use crate::system::app_control::DesktopWindow;

fn normalized_rect(rect: (i32, i32, u32, u32), vs: crate::act::input::VirtualScreen) -> Option<(u32, u32, u32, u32)> {
    let (left, top, width, height) = rect;
    let right = left.saturating_add(width as i32);
    let bottom = top.saturating_add(height as i32);
    let x1 = left.max(vs.x);
    let y1 = top.max(vs.y);
    let x2 = right.min(vs.x.saturating_add(vs.width as i32));
    let y2 = bottom.min(vs.y.saturating_add(vs.height as i32));
    if x2 <= x1 || y2 <= y1 {
        return None;
    }
    let norm_x = |value: i32| (((value - vs.x) as f64 / f64::from(vs.width)) * 1000.0).round().clamp(0.0, 1000.0) as u32;
    let norm_y = |value: i32| (((value - vs.y) as f64 / f64::from(vs.height)) * 1000.0).round().clamp(0.0, 1000.0) as u32;
    Some((norm_x(x1), norm_y(y1), norm_x(x2), norm_y(y2)))
}

/// Compact live list of visible application windows on all monitors, marking the primary monitor and front window.
pub(super) fn overview() -> String {
    let Some(vs) = crate::act::input::virtual_screen() else {
        return String::new();
    };
    let primary = crate::platform::screen_capture::primary_monitor_span_on_desktop();
    let layout = match primary {
        Some((x1, y1, x2, y2)) => format!(
            "primary/main monitor is the {} monitor, x {x1}..{x2}, y {y1}..{y2}",
            crate::platform::screen_capture::primary_monitor_side((x1, y1, x2, y2))
        ),
        None => "one monitor".into(),
    };
    let front = foreground() as u64;
    let mut lines = Vec::new();
    for window in crate::system::app_control::desktop_windows() {
        if window.minimized || window.pid == std::process::id() || window.title.trim().is_empty() {
            continue;
        }
        let Some((x1, y1, x2, y2)) = normalized_rect(window.rect, vs) else {
            continue;
        };
        let (cx, cy) = ((x1 + x2) / 2, (y1 + y2) / 2);
        let monitor = match primary {
            Some((px1, py1, px2, py2)) if cx >= px1 && cx <= px2 && cy >= py1 && cy <= py2 => "primary",
            Some(_) => "second",
            None => "only",
        };
        let app = if window.process_name.is_empty() { "?" } else { window.process_name.as_str() };
        let front_mark = if window.window_id == front { " FRONT" } else { "" };
        lines.push(format!(
            "- \"{}\" ({app}) on {monitor} monitor, x {x1}..{x2}, y {y1}..{y2}{front_mark}",
            clip(&window.title, 80)
        ));
        if lines.len() >= 12 {
            break;
        }
    }
    if lines.is_empty() {
        format!("Desktop windows ({layout}): none visible.")
    } else {
        format!(
            "Desktop windows (x,y are 0..1000 across all monitors; {layout}) — use action focus with window \"<title or app>\" to bring one to front, or its x,y to click it:\n{}",
            lines.join("\n")
        )
    }
}

/// Pure: choose the visible window matching a title or app fragment; ambiguity is reported, never guessed.
/// Letters and digits only, lowercased, so "anti-gravity", "Anti Gravity" and "Antigravity" all match.
pub(super) fn fold(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Browser processes whose tabs Charlie can switch to by name.
pub(super) fn is_browser(process: &str) -> bool {
    let process = process.to_lowercase();
    ["chrome", "msedge", "brave", "firefox", "opera", "vivaldi", "arc"].iter().any(|name| process.contains(name))
}

/// Pure: the one tab whose name contains the query (folded); None when no tab or several tabs match.
pub(super) fn pick_tab<'a>(tabs: &'a [(String, (i32, i32, i32, i32))], query: &str) -> Option<&'a (String, (i32, i32, i32, i32))> {
    let q = fold(query);
    if q.is_empty() {
        return None;
    }
    let mut hits = tabs.iter().filter(|(name, _)| fold(name).contains(&q));
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

/// Pure: up to 8 windows as `"title" (process)`, for the model to choose from.
fn window_list<'a>(windows: impl Iterator<Item = &'a DesktopWindow>) -> String {
    windows.take(8).map(|window| format!("\"{}\" ({})", clip(&window.title, 50), window.process_name.trim_end_matches(".exe"))).collect::<Vec<_>>().join("; ")
}

/// Every open window, so the model knows what else is on the PC besides the front window (a cheap window listing,
/// no accessibility read). A browser tab can be reached with `focus` and its name even when the window is behind.
pub(crate) fn desktop_map() -> String {
    let windows = crate::system::app_control::desktop_windows();
    let open = windows.iter().filter(|window| window.pid != std::process::id() && !window.title.trim().is_empty());
    format!("Open windows: {}", window_list(open))
}

fn matching_window<'a>(windows: &'a [DesktopWindow], query: &str) -> Result<&'a DesktopWindow, String> {
    let q = fold(query);
    if q.is_empty() {
        return Err("focus needs window: a visible window title or app name from the desktop window list".into());
    }
    let visible: Vec<&DesktopWindow> = windows
        .iter()
        .filter(|window| window.pid != std::process::id() && !window.title.trim().is_empty())
        .collect();
    let matches: Vec<&DesktopWindow> = visible
        .iter()
        .copied()
        .filter(|window| fold(&window.title).contains(&q) || fold(window.process_name.trim_end_matches(".exe")).contains(&q))
        .collect();
    // A minimized window still counts when it is the only match; Windows restores it on focus.
    let shown: Vec<&DesktopWindow> = matches.iter().copied().filter(|window| !window.minimized).collect();
    let matches = if shown.is_empty() { matches } else { shown };
    match matches.as_slice() {
        [] => Err(format!("no window matches \"{}\"; open windows: {}", query.trim(), window_list(visible.iter().copied()))),
        [only] => Ok(only),
        many => {
            let titles = many
                .iter()
                .take(4)
                .map(|window| format!("\"{}\"", clip(&window.title, 60)))
                .collect::<Vec<_>>()
                .join("; ");
            Err(format!(
                "{} windows match \"{}\" ({titles}); pass a more specific title",
                many.len(),
                query.trim()
            ))
        }
    }
}

pub(super) fn focus_matching(query: &str) -> Result<String, String> {
    let windows = crate::system::app_control::desktop_windows();
    let window = matching_window(&windows, query)?;
    if crate::platform::foreground::force_foreground(window.window_id as isize) {
        Ok(format!(
            "Focused \"{}\" ({}).",
            clip(&window.title, 80),
            if window.process_name.is_empty() { "app" } else { window.process_name.as_str() }
        ))
    } else {
        Err(format!(
            "Windows could not bring \"{}\" to the front: {}.",
            clip(&window.title, 80),
            "it stayed behind another window"
        ))
    }
}

/// Pure: compute `(x, y, width, height)` for snapping a window to half of a monitor's work area.
fn snap_rect(work: (i32, i32, i32, i32), side: &str) -> Option<(i32, i32, i32, i32)> {
    let (left, top, right, bottom) = work;
    let width = right.saturating_sub(left);
    let height = bottom.saturating_sub(top);
    if width <= 0 || height <= 0 {
        return None;
    }
    let half = width / 2;
    match side {
        "left" => Some((left, top, half, height)),
        "right" => Some((left.saturating_add(half), top, width.saturating_sub(half), height)),
        _ => None,
    }
}

#[cfg(windows)]
pub(super) fn snap_matching(query: Option<&str>, state: &str) -> Result<String, String> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE};
    let (hwnd, label) = match query.map(str::trim).filter(|q| !q.is_empty()) {
        Some(q) => {
            let windows = crate::system::app_control::desktop_windows();
            let window = matching_window(&windows, q)?;
            (window.window_id as isize, clip(&window.title, 80))
        }
        None => {
            let hwnd = foreground();
            if hwnd == 0 {
                return Err("snap found no front window".into());
            }
            (hwnd, clip(&title_of_window(hwnd), 80))
        }
    };
    let hwnd_ptr = hwnd as _;
    match state {
        "maximize" => {
            let _ = crate::platform::foreground::force_foreground(hwnd);
            unsafe { ShowWindow(hwnd_ptr, SW_MAXIMIZE) };
            Ok(format!("Maximized \"{label}\"."))
        }
        "minimize" => {
            unsafe { ShowWindow(hwnd_ptr, SW_MINIMIZE) };
            Ok(format!("Minimized \"{label}\"."))
        }
        "restore" => {
            let _ = crate::platform::foreground::force_foreground(hwnd);
            unsafe { ShowWindow(hwnd_ptr, SW_RESTORE) };
            Ok(format!("Restored \"{label}\"."))
        }
        "left" | "right" => {
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                rcMonitor: unsafe { std::mem::zeroed() },
                rcWork: unsafe { std::mem::zeroed() },
                dwFlags: 0,
            };
            let monitor = unsafe { MonitorFromWindow(hwnd_ptr, MONITOR_DEFAULTTONEAREST) };
            if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
                return Err("could not read monitor work area for snap".into());
            }
            let work = (info.rcWork.left, info.rcWork.top, info.rcWork.right, info.rcWork.bottom);
            let (x, y, w, h) = snap_rect(work, state).ok_or("monitor work area is empty")?;
            unsafe {
                ShowWindow(hwnd_ptr, SW_RESTORE);
                let _ = SetWindowPos(hwnd_ptr, std::ptr::null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            let _ = crate::platform::foreground::force_foreground(hwnd);
            Ok(format!("Snapped \"{label}\" {state}."))
        }
        other => Err(format!("snap state must be left, right, maximize, minimize or restore (got {other})")),
    }
}

#[cfg(not(windows))]
pub(super) fn snap_matching(_query: Option<&str>, _state: &str) -> Result<String, String> {
    Err("window snapping is only implemented on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, pid: u32, title: &str, process: &str) -> DesktopWindow {
        DesktopWindow {
            window_id: id,
            pid,
            title: title.into(),
            process_name: process.into(),
            rect: (0, 0, 800, 600),
            minimized: false,
        }
    }

    #[test]
    fn tab_pick_needs_one_folded_match() {
        let tabs = vec![
            ("2048 • Play the Free Online Game - Memory usage - 101 MB".to_string(), (0, 0, 10, 10)),
            ("Human Benchmark - Reaction Time Test".to_string(), (10, 0, 20, 10)),
            ("(1) Home / X".to_string(), (20, 0, 30, 10)),
        ];
        assert_eq!(pick_tab(&tabs, "2048").map(|t| t.1), Some((0, 0, 10, 10)));
        assert_eq!(pick_tab(&tabs, "human-benchmark").map(|t| t.1), Some((10, 0, 20, 10)));
        assert!(pick_tab(&tabs, "e").is_none(), "several tabs match");
        assert!(pick_tab(&tabs, "youtube").is_none());
        assert!(is_browser("brave.exe") && !is_browser("claude.exe"));
    }

    #[test]
    fn focus_match_requires_one_visible_window() {
        let windows = vec![
            window(1, 10, "Loops - Brave", "brave.exe"),
            window(2, 10, "Rakazone Live Stream - Brave", "brave.exe"),
            window(3, 11, "for-loop.txt - Notepad", "notepad.exe"),
        ];
        assert_eq!(matching_window(&windows, "notepad").expect("notepad").window_id, 3);
        assert_eq!(matching_window(&windows, "Loops").expect("title").window_id, 1);
        let err = matching_window(&windows, "brave").unwrap_err();
        assert!(err.contains("2 windows match") && err.contains("Loops"), "{err}");
        let miss = matching_window(&windows, "excel").unwrap_err();
        assert!(miss.contains("no window matches") && miss.contains("for-loop.txt - Notepad"), "{miss}");
        assert_eq!(matching_window(&windows, "note-pad").expect("hyphen ignored").window_id, 3);
        assert!(matching_window(&windows, "  ").is_err());
        let mut minimized = windows.clone();
        minimized.push(DesktopWindow {
            window_id: 4,
            pid: 10,
            title: "Old - Brave".into(),
            process_name: "brave.exe".into(),
            rect: (-32000, -32000, 0, 0),
            minimized: true,
        });
        assert_eq!(matching_window(&minimized, "notepad").expect("notepad").window_id, 3);
        let err = matching_window(&minimized, "brave").unwrap_err();
        assert!(err.contains("2 windows match"), "visible windows win over minimized ones: {err}");
        assert_eq!(matching_window(&minimized, "old").expect("only match, though minimized").window_id, 4);
    }

    #[test]
    fn snap_rect_splits_monitor_work_area_cleanly() {
        assert_eq!(snap_rect((0, 0, 1920, 1040), "left"), Some((0, 0, 960, 1040)));
        assert_eq!(snap_rect((0, 0, 1920, 1040), "right"), Some((960, 0, 960, 1040)));
        assert_eq!(snap_rect((-1920, 0, 0, 1080), "right"), Some((-960, 0, 960, 1080)));
        assert_eq!(snap_rect((0, 0, 1921, 1000), "left"), Some((0, 0, 960, 1000)));
        assert_eq!(snap_rect((0, 0, 1921, 1000), "right"), Some((960, 0, 961, 1000)));
        assert_eq!(snap_rect((0, 0, 1920, 1040), "center"), None);
        assert_eq!(snap_rect((0, 0, 0, 100), "left"), None);
    }
}
