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
fn matching_window<'a>(windows: &'a [DesktopWindow], query: &str) -> Result<&'a DesktopWindow, String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Err("focus needs window: a visible window title or app name from the desktop window list".into());
    }
    let matches: Vec<&DesktopWindow> = windows
        .iter()
        .filter(|window| {
            !window.minimized && window.pid != std::process::id() && !window.title.trim().is_empty()
        })
        .filter(|window| window.title.to_lowercase().contains(&q) || window.process_name.to_lowercase().contains(&q))
        .collect();
    match matches.as_slice() {
        [] => Err(format!(
            "no visible window matches \"{}\"; use a title or app name from the desktop window list",
            query.trim()
        )),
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
        assert!(matching_window(&windows, "excel").unwrap_err().contains("no visible window"));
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
        assert!(err.contains("2 windows match"), "minimized windows are not focus candidates: {err}");
    }
}
