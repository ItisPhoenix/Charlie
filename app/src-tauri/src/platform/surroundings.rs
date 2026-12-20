//! Surrounding-window probes: top-level windows, the focused window's address/tabs and focused password state.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowEntry {
    pub id: u64,
    pub title: String,
    pub process: String,
    pub class: String,
    pub monitor: String,
    pub focused: bool,
    pub minimized: bool,
}

#[cfg(windows)]
pub(crate) fn class_of(hwnd: isize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClassNameW(hwnd as _, buffer.as_mut_ptr(), buffer.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..length])
}

#[cfg(not(windows))]
pub(crate) fn class_of(_hwnd: isize) -> String {
    String::new()
}

#[cfg(windows)]
fn monitor_label(rect: (i32, i32, u32, u32)) -> String {
    let cx = rect.0.saturating_add(rect.2 as i32 / 2);
    let cy = rect.1.saturating_add(rect.3 as i32 / 2);
    crate::platform::monitors::monitor_rect_for_point(cx, cy)
        .map(|(x, y, w, h)| format!("{}x{}+{}+{}", w, h, x, y))
        .unwrap_or_else(|| format!("{}x{}+{}+{}", rect.2, rect.3, rect.0, rect.1))
}

#[cfg(not(windows))]
fn monitor_label(_rect: (i32, i32, u32, u32)) -> String {
    String::new()
}

#[cfg(windows)]
pub(crate) fn windows() -> Vec<WindowEntry> {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let focused = unsafe { GetForegroundWindow() } as u64;
    let own_pid = std::process::id();
    crate::system::app_control::desktop_windows()
        .into_iter()
        .filter(|window| window.pid != own_pid && !window.title.trim().is_empty())
        .map(|window| WindowEntry {
            id: window.window_id,
            title: window.title,
            process: window.process_name,
            class: class_of(window.window_id as isize),
            monitor: monitor_label(window.rect),
            focused: window.window_id == focused,
            minimized: window.minimized,
        })
        .collect()
}

#[cfg(not(windows))]
pub(crate) fn windows() -> Vec<WindowEntry> {
    Vec::new()
}

/// Tabs and address text of the focused window when accessibility data is cheaply available.
#[cfg(windows)]
pub(crate) fn focused_survey(hwnd: isize) -> (Vec<String>, Option<String>) {
    if hwnd == 0 {
        return (Vec::new(), None);
    }
    crate::platform::com::on_com_thread(move || crate::act::desktop::window_survey(hwnd))
}

#[cfg(not(windows))]
pub(crate) fn focused_survey(_hwnd: isize) -> (Vec<String>, Option<String>) {
    (Vec::new(), None)
}

/// Focused window handle used by the surroundings probe.
#[cfg(windows)]
pub(crate) fn foreground_hwnd() -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe { GetForegroundWindow() as isize }
}

#[cfg(not(windows))]
pub(crate) fn foreground_hwnd() -> isize {
    0
}

/// Whether the focused UI Automation element is a password field.
pub(crate) fn focused_password() -> bool {
    focused_password_rect().is_some()
}

/// Some(rect) when the focused element is a password field (rect when readable).
#[cfg(windows)]
pub(crate) fn focused_password_rect() -> Option<Option<(i32, i32, i32, i32)>> {
    crate::platform::com::on_com_thread(focused_password_rect_on_com)
}

#[cfg(windows)]
fn focused_password_rect_on_com() -> Option<Option<(i32, i32, i32, i32)>> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
    unsafe {
        let automation = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let element = automation.GetFocusedElement().ok()?;
        if !element.CurrentIsPassword().ok()?.as_bool() {
            return None;
        }
        let rect = element.CurrentBoundingRectangle().ok().map(|r| (r.left, r.top, r.right, r.bottom)).filter(|r| r.2 > r.0 && r.3 > r.1);
        Some(rect)
    }
}

#[cfg(not(windows))]
pub(crate) fn focused_password_rect() -> Option<Option<(i32, i32, i32, i32)>> {
    None
}
