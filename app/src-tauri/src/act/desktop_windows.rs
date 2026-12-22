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

/// Pure: the one name whose folded text contains the query (folded); None when none or several match.
pub(crate) fn unique_folded_match<'a>(names: impl IntoIterator<Item = &'a str>, query: &str) -> Option<&'a str> {
    let q = fold(query);
    if q.is_empty() {
        return None;
    }
    let mut hits = names.into_iter().filter(|name| fold(name).contains(&q));
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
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

/// True when `focus` with `query` would match a single open window.
pub(crate) fn window_matches(query: &str) -> bool {
    let windows = crate::system::app_control::desktop_windows();
    matching_window(&windows, query).is_ok()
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

/// Valid resize edges/corners and drag grab locations.
pub(crate) const EDGES: &[&str] = &[
    "left", "right", "top", "bottom",
    "top_left", "top_right", "bottom_left", "bottom_right",
];

pub(crate) const CORNERS: &[&str] = &["top_left", "top_right", "bottom_left", "bottom_right"];

pub(crate) fn is_edge(edge: &str) -> bool {
    EDGES.contains(&edge)
}

pub(crate) fn is_corner(edge: &str) -> bool {
    CORNERS.contains(&edge)
}

/// Pure: the point `inset` pixels inside (negative: outside) the given edge or corner of `frame = (left, top, right, bottom)`.
pub(crate) fn grip_point(frame: (i32, i32, i32, i32), edge: &str, inset: i32) -> Option<(i32, i32)> {
    let (l, t, r, b) = frame;
    let (w, h) = (r.saturating_sub(l), b.saturating_sub(t));
    if w <= 0 || h <= 0 || !is_edge(edge) {
        return None;
    }
    let (inset_x, inset_y) = (inset.min((w - 1) / 2), inset.min((h - 1) / 2));
    let x = if edge.contains("left") { l + inset_x } else if edge.contains("right") { r - inset_x } else { l + w / 2 };
    let y = if edge.contains("top") { t + inset_y } else if edge.contains("bottom") { b - inset_y } else { t + h / 2 };
    Some((x, y))
}

/// Pure: grab point on a rect for `drag`'s `from` field (edge/corner name or default centre).
pub(crate) fn grab_point(rect: (i32, i32, i32, i32), from: Option<&str>) -> Option<(i32, i32)> {
    match from.map(str::trim).filter(|s| !s.is_empty()) {
        None | Some("center" | "centre") => {
            let (l, t, r, b) = rect;
            if r <= l || b <= t {
                return None;
            }
            Some((l + (r - l) / 2, t + (b - t) / 2))
        }
        Some(edge) => grip_point(rect, edge, 3),
    }
}

/// Pure: choose the resize corner whose opposite corner is nearest a corner of `work`,
/// so a window docked in the bottom-right grows toward the upper-left.
pub(crate) fn default_resize_corner(frame: (i32, i32, i32, i32), work: (i32, i32, i32, i32)) -> &'static str {
    let (l, t, r, b) = frame;
    let (wl, wt, wr, wb) = work;
    let work_corners = [(wl, wt), (wr, wt), (wl, wb), (wr, wb)];
    let candidates = [
        ("top_left", (r, b)),
        ("top_right", (l, b)),
        ("bottom_left", (r, t)),
        ("bottom_right", (l, t)),
    ];
    let nearest_sq = |(x, y): (i32, i32)| -> i64 {
        work_corners
            .iter()
            .map(|&(cx, cy)| {
                let dx = i64::from(x) - i64::from(cx);
                let dy = i64::from(y) - i64::from(cy);
                dx * dx + dy * dy
            })
            .min()
            .unwrap_or(i64::MAX)
    };
    candidates
        .into_iter()
        .min_by_key(|(_, opp)| nearest_sq(*opp))
        .map_or("bottom_right", |(name, _)| name)
}

/// Pure: new window frame `(left, top, right, bottom)` after resizing `edge` to `percent` (20..=400)
/// of the current size, preserving aspect ratio for corners and clamping inside `work`.
pub(crate) fn resized_rect(
    frame: (i32, i32, i32, i32),
    edge: &str,
    percent: f64,
    work: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (l, t, r, b) = frame;
    let (wl, wt, wr, wb) = work;
    let cur_w = r.saturating_sub(l);
    let cur_h = b.saturating_sub(t);
    let work_w = wr.saturating_sub(wl);
    let work_h = wb.saturating_sub(wt);
    if cur_w <= 0 || cur_h <= 0 || work_w <= 0 || work_h <= 0 || !is_edge(edge) || !percent.is_finite() {
        return None;
    }
    let scale = (percent.clamp(20.0, 400.0)) / 100.0;
    let min_w = 120.min(work_w);
    let min_h = 80.min(work_h);
    let move_left = matches!(edge, "left" | "top_left" | "bottom_left");
    let move_right = matches!(edge, "right" | "top_right" | "bottom_right");
    let move_top = matches!(edge, "top" | "top_left" | "top_right");
    let move_bottom = matches!(edge, "bottom" | "bottom_left" | "bottom_right");
    let max_w = if move_left { r - wl } else if move_right { wr - l } else { cur_w }.max(min_w).min(work_w);
    let max_h = if move_top { b - wt } else if move_bottom { wb - t } else { cur_h }.max(min_h).min(work_h);
    let (new_w, new_h) = if is_corner(edge) {
        let mut s = scale;
        let fit_w = f64::from(max_w) / f64::from(cur_w);
        let fit_h = f64::from(max_h) / f64::from(cur_h);
        s = s.min(fit_w).min(fit_h);
        let floor_w = f64::from(min_w) / f64::from(cur_w);
        let floor_h = f64::from(min_h) / f64::from(cur_h);
        s = s.max(floor_w.max(floor_h)).min(fit_w.min(fit_h));
        (
            (f64::from(cur_w) * s).round().clamp(f64::from(min_w), f64::from(max_w)) as i32,
            (f64::from(cur_h) * s).round().clamp(f64::from(min_h), f64::from(max_h)) as i32,
        )
    } else if move_left || move_right {
        (
            (f64::from(cur_w) * scale).round().clamp(f64::from(min_w), f64::from(max_w)) as i32,
            cur_h,
        )
    } else {
        (
            cur_w,
            (f64::from(cur_h) * scale).round().clamp(f64::from(min_h), f64::from(max_h)) as i32,
        )
    };
    let (mut nl, mut nr) = if move_left { (r - new_w, r) } else if move_right { (l, l + new_w) } else { (l, r) };
    let (mut nt, mut nb) = if move_top { (b - new_h, b) } else if move_bottom { (t, t + new_h) } else { (t, b) };
    if nl < wl { nl = wl; nr = (nl + new_w).min(wr); }
    if nr > wr { nr = wr; nl = (nr - new_w).max(wl); }
    if nt < wt { nt = wt; nb = (nt + new_h).min(wb); }
    if nb > wb { nb = wb; nt = (nb - new_h).max(wt); }
    Some((nl, nt, nr, nb))
}

/// Pure: relative drag end from `start` using `dx`, `dy` on the 0..1000 virtual-screen scale.
pub(crate) fn drag_end_from_delta(start: (i32, i32), dx: f64, dy: f64, vs: crate::act::input::VirtualScreen) -> (i32, i32) {
    let ex = start.0 + (dx / 1000.0 * f64::from(vs.width)).round() as i32;
    let ey = start.1 + (dy / 1000.0 * f64::from(vs.height)).round() as i32;
    (
        ex.clamp(vs.x, vs.x.saturating_add(vs.width.saturating_sub(1) as i32)),
        ey.clamp(vs.y, vs.y.saturating_add(vs.height.saturating_sub(1) as i32)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MoveTarget<'a> {
    /// Target window centre on the 0..1000 virtual-desktop scale.
    Center(f64, f64),
    /// Named screen corner (`top_left`, `top_right`, `bottom_left`, `bottom_right`).
    Corner(&'a str),
}

/// Pure: new window frame `(left, top, right, bottom)` after moving it to a centre point or corner of `work`.
pub(crate) fn moved_rect(
    frame: (i32, i32, i32, i32),
    target: MoveTarget<'_>,
    work: (i32, i32, i32, i32),
    vs: crate::act::input::VirtualScreen,
) -> Option<(i32, i32, i32, i32)> {
    let (l, t, r, b) = frame;
    let (wl, wt, wr, wb) = work;
    let w = r.saturating_sub(l);
    let h = b.saturating_sub(t);
    if w <= 0 || h <= 0 || wr <= wl || wb <= wt {
        return None;
    }
    let (mut nl, mut nt) = match target {
        MoveTarget::Center(tx, ty) => {
            let (cx, cy) = crate::act::input::screen_fraction_to_pixel(tx / 1000.0, ty / 1000.0, vs);
            (cx - w / 2, cy - h / 2)
        }
        MoveTarget::Corner("top_left") => (wl, wt),
        MoveTarget::Corner("top_right") => (wr - w, wt),
        MoveTarget::Corner("bottom_left") => (wl, wb - h),
        MoveTarget::Corner("bottom_right") => (wr - w, wb - h),
        MoveTarget::Corner(_) => return None,
    };
    nl = nl.clamp(wl, (wr - w).max(wl));
    nt = nt.clamp(wt, (wb - h).max(wt));
    Some((nl, nt, nl + w, nt + h))
}

#[cfg(windows)]
fn resolve_window_hwnd(query: Option<&str>, action: &str) -> Result<(isize, String), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let (hwnd, label) = match query.map(str::trim).filter(|q| !q.is_empty()) {
        Some(q) => {
            let windows = crate::system::app_control::desktop_windows();
            let window = matching_window(&windows, q)?;
            (window.window_id as isize, clip(&window.title, 80))
        }
        None => {
            let hwnd = foreground();
            if hwnd == 0 {
                return Err(format!("{action} found no front window"));
            }
            (hwnd, clip(&title_of_window(hwnd), 80))
        }
    };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd as _, &mut pid) };
    if pid == std::process::id() {
        return Err(format!("Charlie cannot {action} its own window."));
    }
    if crate::act::stops::elevated_above_us(hwnd) {
        return Err(format!("\"{label}\" runs as administrator, so Charlie cannot {action} it."));
    }
    Ok((hwnd, label))
}

#[cfg(windows)]
fn visible_frame(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: windows_sys::Win32::Foundation::HWND,
            dwattribute: u32,
            pvattribute: *mut core::ffi::c_void,
            cbattribute: u32,
        ) -> i32;
    }
    const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd as _,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if hr != 0 && unsafe { GetWindowRect(hwnd as _, &mut rect) } == 0 {
        return None;
    }
    (rect.right > rect.left && rect.bottom > rect.top).then_some((rect.left, rect.top, rect.right, rect.bottom))
}

#[cfg(windows)]
fn work_area(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> Result<(i32, i32, i32, i32), String> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return Err("could not read monitor work area".into());
    }
    Ok((info.rcWork.left, info.rcWork.top, info.rcWork.right, info.rcWork.bottom))
}

/// The first of `points` that the window itself calls one of `parts` (WM_NCHITTEST codes) and that no other window covers.
/// Apps draw their own borders and title bars, so only the window knows where it can be grabbed.
#[cfg(windows)]
fn part_at(hwnd: isize, points: impl IntoIterator<Item = (i32, i32)>, parts: &[usize]) -> Option<(i32, i32)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_NCHITTEST};
    points.into_iter().find(|&(x, y)| {
        let at = ((y as u32 & 0xFFFF) << 16 | (x as u32 & 0xFFFF)) as i32 as isize;
        let mut part = 0usize;
        super::root_window_at_point(x, y) == Some(hwnd)
            && unsafe { SendMessageTimeoutW(hwnd as _, WM_NCHITTEST, 0, at, SMTO_ABORTIFHUNG, 100, &mut part) } != 0
            && parts.contains(&part)
    })
}

/// Where the window can be grabbed to resize it by `edge`; outside the frame it shows first,
/// because just inside the top right corner the press lands on the close button.
#[cfg(windows)]
fn resize_grip(hwnd: isize, frame: (i32, i32, i32, i32), edge: &str) -> Option<(i32, i32)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT};
    let part = match edge {
        "left" => HTLEFT,
        "right" => HTRIGHT,
        "top" => HTTOP,
        "bottom" => HTBOTTOM,
        "top_left" => HTTOPLEFT,
        "top_right" => HTTOPRIGHT,
        "bottom_left" => HTBOTTOMLEFT,
        _ => HTBOTTOMRIGHT,
    };
    part_at(hwnd, [-1, -2, -3, 0, 1, 2, 3, 4, 6, -4, 8, -6].into_iter().filter_map(|inset| grip_point(frame, edge, inset)), &[part as usize])
}

/// Where the window can be grabbed to move it: its title bar, or anywhere it calls one.
#[cfg(windows)]
fn title_grip(hwnd: isize, (l, t, r, b): (i32, i32, i32, i32)) -> Option<(i32, i32)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::HTCAPTION;
    let rows = [t + 14, t + 24, t + 8, t + (b - t) / 2];
    let points = rows.into_iter().flat_map(|y| [50, 35, 65, 20, 80].map(|part| (l + (r - l) * part / 100, y)));
    part_at(hwnd, points, &[HTCAPTION as usize])
}

/// Brings the window forward and finds its grip; a window just raised is still covered for a moment.
#[cfg(windows)]
fn grip_in_front(hwnd: isize, find: impl Fn() -> Option<(i32, i32)>) -> Option<(i32, i32)> {
    let _ = crate::platform::foreground::force_foreground(hwnd);
    (0..5).find_map(|attempt| {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(40));
        }
        find()
    })
}

/// Puts the frame the user sees at `frame`; the window's own rectangle also has invisible borders around it.
#[cfg(windows)]
fn place_frame(hwnd: isize, frame: (i32, i32, i32, i32)) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
    let mut whole = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    let Some(seen) = visible_frame(hwnd) else { return };
    unsafe {
        if GetWindowRect(hwnd as _, &mut whole) == 0 {
            return;
        }
        let (left, top) = (frame.0 + whole.left - seen.0, frame.1 + whole.top - seen.1);
        let (right, bottom) = (frame.2 + whole.right - seen.2, frame.3 + whole.bottom - seen.3);
        SetWindowPos(hwnd as _, std::ptr::null_mut(), left, top, right - left, bottom - top, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    std::thread::sleep(Duration::from_millis(40));
}

/// Leaves full size, so the window can be resized and moved, and waits for Windows' animation.
#[cfg(windows)]
fn leave_maximized(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsZoomed, ShowWindow, SW_RESTORE};
    if unsafe { IsZoomed(hwnd as _) != 0 || IsIconic(hwnd as _) != 0 } {
        unsafe { ShowWindow(hwnd as _, SW_RESTORE) };
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Drags like a hand: rides the pointer to `from`, holds, moves by `by`, lets go. The user's own movement ends it.
#[cfg(windows)]
fn drag_by(from: (i32, i32), by: (i32, i32), stop: &dyn Fn() -> bool) -> Result<(), String> {
    use crate::act::{input, take_back};
    input::travel_cursor_to(from.0, from.1, stop)?;
    let end = (from.0 + by.0, from.1 + by.1);
    input::mouse_drag_pixels_checked(from, end, input::MouseButton::Left, &[], &|| stop() || take_back::check().is_err())?;
    std::thread::sleep(Duration::from_millis(60));
    Ok(())
}

#[cfg(windows)]
pub(super) fn resize_matching(
    query: Option<&str>,
    edge: Option<&str>,
    percent: f64,
    background_only: bool,
    stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    let (hwnd, label) = resolve_window_hwnd(query, "resize")?;
    leave_maximized(hwnd);
    let old = visible_frame(hwnd).ok_or_else(|| format!("could not read the size of \"{label}\""))?;
    let work = work_area(unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONEAREST) })?;
    let edge = edge.map(str::trim).filter(|edge| !edge.is_empty()).unwrap_or_else(|| default_resize_corner(old, work));
    let target = resized_rect(old, edge, percent, work).ok_or("could not compute target window size")?;
    let size = |frame: (i32, i32, i32, i32)| (frame.2 - frame.0, frame.3 - frame.1);
    let differs = |a: (i32, i32), b: (i32, i32)| (a.0 - b.0).abs() >= 4 || (a.1 - b.1).abs() >= 4;
    let (ow, oh) = size(old);
    if !differs(size(target), (ow, oh)) {
        return Ok(format!("\"{label}\" is {ow}×{oh} and has no room to change that way."));
    }
    if !background_only {
        if let Some(grip) = grip_in_front(hwnd, || resize_grip(hwnd, old, edge)) {
            let by = (target.0 - old.0 + target.2 - old.2, target.1 - old.1 + target.3 - old.3);
            drag_by(grip, by, stop)?;
        }
    }
    let mut after = visible_frame(hwnd).unwrap_or(old);
    let dragged = differs(size(after), (ow, oh));
    if !dragged {
        place_frame(hwnd, target);
        after = visible_frame(hwnd).unwrap_or(old);
    }
    let (nw, nh) = size(after);
    if !differs((nw, nh), (ow, oh)) {
        return Err(format!("\"{label}\" has a fixed size and could not be resized"));
    }
    let how = if dragged { "" } else { " directly" };
    Ok(format!("Resized \"{label}\"{how} from {ow}×{oh} to {nw}×{nh}."))
}

#[cfg(not(windows))]
pub(super) fn resize_matching(
    _query: Option<&str>,
    _edge: Option<&str>,
    _percent: f64,
    _background_only: bool,
    _stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    Err("window resizing is only implemented on Windows".into())
}

#[cfg(windows)]
pub(super) fn move_matching(
    query: Option<&str>,
    target: MoveTarget<'_>,
    background_only: bool,
    stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    let (hwnd, label) = resolve_window_hwnd(query, "move")?;
    leave_maximized(hwnd);
    let old = visible_frame(hwnd).ok_or_else(|| format!("could not read the position of \"{label}\""))?;
    let vs = crate::act::input::virtual_screen().ok_or("virtual screen metrics unavailable")?;
    let monitor = match target {
        MoveTarget::Center(x, y) => {
            let (x, y) = crate::act::input::screen_fraction_to_pixel(x / 1000.0, y / 1000.0, vs);
            unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) }
        }
        MoveTarget::Corner(_) => unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONEAREST) },
    };
    let dest = moved_rect(old, target, work_area(monitor)?, vs).ok_or("could not compute target window position")?;
    let off = |frame: (i32, i32, i32, i32)| (frame.0 - dest.0).abs() >= 8 || (frame.1 - dest.1).abs() >= 8;
    if !off(old) {
        return Ok(format!("\"{label}\" is already there."));
    }
    if !background_only {
        if let Some(grip) = grip_in_front(hwnd, || title_grip(hwnd, old)) {
            drag_by(grip, (dest.0 - old.0, dest.1 - old.1), stop)?;
        }
    }
    // A drag that ends near a screen edge can make Windows snap or maximize the window instead of leaving it there.
    if visible_frame(hwnd).is_none_or(|frame| off(frame) || (frame.2 - frame.0 - (old.2 - old.0)).abs() >= 8) {
        leave_maximized(hwnd);
        place_frame(hwnd, dest);
    }
    let after = visible_frame(hwnd).unwrap_or(old);
    if off(after) {
        return Err(format!("\"{label}\" did not go there; it is at {}, {}", after.0, after.1));
    }
    Ok(format!("Moved \"{label}\" from {}, {} to {}, {}.", old.0, old.1, after.0, after.1))
}

#[cfg(not(windows))]
pub(super) fn move_matching(
    _query: Option<&str>,
    _target: MoveTarget<'_>,
    _background_only: bool,
    _stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    Err("window moving is only implemented on Windows".into())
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

    #[test]
    fn grip_point_sits_just_inside_each_edge_and_corner() {
        let frame = (100, 200, 500, 400);
        assert_eq!(grip_point(frame, "left", 3), Some((103, 300)));
        assert_eq!(grip_point(frame, "right", 3), Some((497, 300)));
        assert_eq!(grip_point(frame, "top", 3), Some((300, 203)));
        assert_eq!(grip_point(frame, "bottom", 3), Some((300, 397)));
        assert_eq!(grip_point(frame, "top_left", 3), Some((103, 203)));
        assert_eq!(grip_point(frame, "top_right", 3), Some((497, 203)));
        assert_eq!(grip_point(frame, "bottom_left", 3), Some((103, 397)));
        assert_eq!(grip_point(frame, "bottom_right", 3), Some((497, 397)));
        assert_eq!(grip_point(frame, "middle", 3), None);
        assert_eq!(grip_point(frame, "bottom_right", -2), Some((502, 402)), "most windows are grabbed just outside");
        assert_eq!(grab_point(frame, None), Some((300, 300)));
        assert_eq!(grab_point(frame, Some("center")), Some((300, 300)));
        assert_eq!(grab_point(frame, Some("right")), Some((497, 300)));
    }

    /// Opens its own small window and resizes and moves it with the real mouse, once the user has let go of it.
    #[cfg(windows)]
    #[test]
    #[ignore = "opens a window and moves the real mouse for a few seconds"]
    fn a_real_window_is_resized_and_moved_like_by_hand() {
        const TITLE: &str = "Charlie resize check";
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form; $f.Text = '{TITLE}'; $f.StartPosition = 'Manual'; $f.Left = 500; $f.Top = 400; $f.Width = 420; $f.Height = 300; [void]$f.ShowDialog()"
        );
        let mut child = std::process::Command::new("powershell").args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script]).spawn().unwrap();
        let wait = |what: &str, done: &dyn Fn() -> bool| {
            let since = std::time::Instant::now();
            while !done() {
                if since.elapsed() > Duration::from_secs(90) {
                    return Err(format!("{what} took too long"));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(())
        };
        let run = || -> Result<Vec<String>, String> {
            wait("the window", &|| window_matches(TITLE))?;
            std::thread::sleep(Duration::from_millis(500));
            wait("an idle mouse", &|| crate::platform::input_watch::idle_for().is_some_and(|idle| idle > Duration::from_secs(4)))?;
            crate::act::take_back::start();
            let go = || false;
            let mut lines = Vec::new();
            for (edge, percent) in [(None, 120.0), (Some("bottom_right"), 130.0), (Some("top_left"), 80.0), (Some("bottom_left"), 90.0), (Some("top_right"), 110.0), (Some("left"), 125.0), (Some("top"), 110.0)] {
                lines.push(resize_matching(Some(TITLE), edge, percent, false, &go)?);
            }
            for corner in ["top_right", "bottom_left", "bottom_right"] {
                lines.push(move_matching(Some(TITLE), MoveTarget::Corner(corner), false, &go)?);
            }
            lines.push(resize_matching(Some(TITLE), None, 120.0, false, &go)?);
            lines.push(resize_matching(Some(TITLE), Some("bottom_right"), 80.0, true, &go)?);
            Ok(lines)
        };
        let result = run();
        let _ = child.kill();
        let lines = result.unwrap();
        println!("{}", lines.join("\n"));
        assert!(lines[..7].iter().chain([&lines[10]]).all(|line| line.starts_with("Resized") && !line.contains("directly")), "{lines:#?}");
        assert!(lines[11].contains("directly"));
    }

    #[test]
    fn default_resize_corner_grows_away_from_nearest_screen_corner() {
        let work = (0, 0, 1920, 1040);
        // Docked bottom-right -> grow toward upper-left.
        assert_eq!(default_resize_corner((1400, 700, 1910, 1030), work), "top_left");
        // Docked top-left -> grow toward bottom-right.
        assert_eq!(default_resize_corner((10, 10, 500, 300), work), "bottom_right");
        // Docked top-right -> grow toward bottom-left.
        assert_eq!(default_resize_corner((1400, 10, 1910, 300), work), "bottom_left");
        // Docked bottom-left -> grow toward top-right.
        assert_eq!(default_resize_corner((10, 700, 500, 1030), work), "top_right");
    }

    #[test]
    fn resized_rect_keeps_aspect_ratio_for_corners_and_clamps_to_work_area() {
        let work = (0, 0, 1920, 1040);
        let frame = (1000, 600, 1400, 800); // 400x200 (2:1)
        let grown = resized_rect(frame, "bottom_right", 150.0, work).unwrap();
        assert_eq!(grown, (1000, 600, 1600, 900));
        // Anchored at bottom-right when growing top-left.
        let grown_tl = resized_rect(frame, "top_left", 150.0, work).unwrap();
        assert_eq!(grown_tl, (800, 500, 1400, 800));
        // Single edge only changes that axis.
        let wider = resized_rect(frame, "right", 125.0, work).unwrap();
        assert_eq!(wider, (1000, 600, 1500, 800));
        let taller = resized_rect(frame, "top", 150.0, work).unwrap();
        assert_eq!(taller, (1000, 500, 1400, 800));
        // Clamped to work area.
        let clamped = resized_rect((1000, 600, 1900, 1000), "bottom_right", 400.0, work).unwrap();
        assert!(clamped.2 <= work.2 && clamped.3 <= work.3 && clamped.0 >= work.0 && clamped.1 >= work.1, "{clamped:?}");
        // Ratio preserved even when clamped.
        let (nw, nh) = (clamped.2 - clamped.0, clamped.3 - clamped.1);
        let orig_ratio = 900.0 / 400.0;
        let new_ratio = f64::from(nw) / f64::from(nh);
        assert!((orig_ratio - new_ratio).abs() < 0.05, "{orig_ratio} vs {new_ratio}");
    }

    #[test]
    fn drag_end_from_delta_uses_0_to_1000_scale_and_clamps() {
        let vs = crate::act::input::VirtualScreen { x: 0, y: 0, width: 1920, height: 1080 };
        assert_eq!(drag_end_from_delta((500, 500), 100.0, -50.0, vs), (692, 446));
        assert_eq!(drag_end_from_delta((100, 100), -500.0, -500.0, vs), (0, 0));
        assert_eq!(drag_end_from_delta((1800, 1000), 500.0, 500.0, vs), (1919, 1079));
    }

    #[test]
    fn moved_rect_places_center_or_corner_inside_work_area() {
        let vs = crate::act::input::VirtualScreen { x: 0, y: 0, width: 1920, height: 1080 };
        let work = (0, 0, 1920, 1040);
        let frame = (100, 100, 500, 300); // 400x200
        assert_eq!(moved_rect(frame, MoveTarget::Corner("top_left"), work, vs), Some((0, 0, 400, 200)));
        assert_eq!(moved_rect(frame, MoveTarget::Corner("bottom_right"), work, vs), Some((1520, 840, 1920, 1040)));
        let centered = moved_rect(frame, MoveTarget::Center(500.0, 500.0), work, vs).unwrap();
        assert_eq!(centered.2 - centered.0, 400);
        assert_eq!(centered.3 - centered.1, 200);
        assert!((centered.0 - 760).abs() <= 1 && (centered.1 - 440).abs() <= 1, "{centered:?}");
        // Clamped when target centre is at the very edge.
        let edge = moved_rect(frame, MoveTarget::Center(0.0, 0.0), work, vs).unwrap();
        assert_eq!(edge, (0, 0, 400, 200));
    }
}
