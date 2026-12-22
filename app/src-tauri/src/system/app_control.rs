//! Typed, dynamically resolved Windows application control.
//!
//! Apps are discovered from the Start Menu and the per-machine/per-user App
//! Paths registry. A label resolves to exactly one installed target; zero or
//! multiple distinct targets fail closed. Launching uses `ShellExecuteExW` on
//! the resolved executable or shortcut — never a shell command and never
//! model-supplied arguments. Every result reports the process and window that
//! were actually observed.

/// One exact top-level window of an app: its process and HWND.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowTarget {
    pub pid: u64,
    pub window_id: u64,
}

use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopWindow {
    pub window_id: u64,
    pub pid: u32,
    pub title: String,
    pub process_name: String,
    pub rect: (i32, i32, u32, u32),
    pub minimized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppCandidate {
    pub label: String,
    pub target: String,
    pub source: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    NotFound,
    Ambiguous(Vec<String>),
    Invalid,
}

impl ResolveError {
    pub fn state(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Ambiguous(_) => "ambiguous",
            Self::Invalid => "invalid",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::NotFound => "no installed application matches that label".into(),
            Self::Ambiguous(candidates) => format!(
                "more than one installed application matches that label: {}",
                candidates.join(", ")
            ),
            Self::Invalid => "app label is empty or invalid".into(),
        }
    }

    pub fn candidates(&self) -> Vec<String> {
        match self {
            Self::Ambiguous(candidates) => candidates.clone(),
            _ => Vec::new(),
        }
    }
}

fn normalize(label: &str) -> String {
    let trimmed = label.trim();
    let trimmed = trimmed.strip_suffix(".exe").unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix(".lnk").unwrap_or(trimmed);
    trimmed.trim().to_lowercase()
}

/// A packaged shell frame belongs to the app when its non-empty title is the
/// app's installed label. Used only as a fallback when process-AUMID matching
/// found no window at all (host AUMID/child enumeration is inconsistent).
fn packaged_frame_title_matches(title: &str, label: &str) -> bool {
    !title.trim().is_empty() && title.trim().eq_ignore_ascii_case(label.trim())
}

/// A window title names the app when it is the label or ends with " - <label>" (browser/editor convention).
fn title_names_app(title: &str, label: &str) -> bool {
    // Edge titles carry a zero-width space ("Microsoft\u{200b} Edge"); drop invisible characters first.
    let clean = |s: &str| {
        s.chars()
            .filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{feff}'))
            .collect::<String>()
            .trim()
            .to_lowercase()
    };
    let (title, label) = (clean(title), clean(label));
    !label.is_empty() && (title == label || title.ends_with(&format!(" - {label}")))
}

/// Focus is verified only when the activation ladder succeeded AND the window
/// is no longer minimized afterwards. A foreground-equal result for a window
/// that is still iconic must never be reported as focused.
fn focus_verified(now_iconic: bool, ladder_ok: bool) -> bool {
    ladder_ok && !now_iconic
}

fn matching_candidates(wanted: &str, candidates: &[AppCandidate]) -> Vec<AppCandidate> {
    let mut matches: Vec<AppCandidate> = Vec::new();
    for candidate in candidates {
        if normalize(&candidate.label) == wanted {
            let duplicate = matches
                .iter()
                .any(|existing| existing.target.eq_ignore_ascii_case(&candidate.target));
            if !duplicate {
                matches.push(candidate.clone());
            }
        }
    }
    matches
}

fn label_from_path(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let stem = name
        .strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".lnk"))
        .unwrap_or(name);
    stem.trim().to_string()
}

// Accept only package-family/app identifiers supplied by the OS catalogue.
fn packaged_id(value: &str) -> bool {
    let Some((family, app)) = value.split_once('!') else {
        return false;
    };
    let Some((name, publisher)) = family.rsplit_once('_') else {
        return false;
    };
    !name.is_empty()
        && publisher.len() == 13
        && !app.is_empty()
        && value.len() <= 256
        && [name, publisher, app].iter().all(|part| {
            part.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        })
}

// A registry entry inside the same WindowsApps package is an alternate
// registration, not a different app, if exactly one packaged label matches.
fn same_package_path(target: &str, family: &str) -> bool {
    let mut parts = target.split(['\\', '/']);
    while let Some(part) = parts.next() {
        if !part.eq_ignore_ascii_case("WindowsApps") {
            continue;
        }
        let Some(full_name) = parts.next() else {
            return false;
        };
        let fields: Vec<_> = full_name.rsplitn(5, '_').collect();
        if fields.len() != 5 {
            return false;
        }
        return format!("{}_{}", fields[4], fields[0]).eq_ignore_ascii_case(family)
            && fields[3].split('.').count() == 4
            && fields[3]
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    }
    false
}

pub(crate) fn resolve_candidates(
    label: &str,
    candidates: Vec<AppCandidate>,
) -> Result<AppCandidate, ResolveError> {
    if label.trim().is_empty() || label.len() > 120 {
        return Err(ResolveError::Invalid);
    }
    let wanted = normalize(label);
    let mut matches = matching_candidates(&wanted, &candidates);
    // Exact labels always win. Only when nothing matches exactly, retry
    // without a leading "windows " prefix: the shell catalogue names these
    // apps "Calculator"/"Notepad", while requests commonly say
    // "Windows Calculator"/"Windows Notepad" (a generic prefix, never an
    // app-specific alias).
    if matches.is_empty() {
        if let Some(rest) = wanted.strip_prefix("windows ") {
            matches = matching_candidates(rest, &candidates);
        }
    }
    let packaged: Vec<_> = matches
        .iter()
        .filter(|c| c.source == "apps-folder")
        .cloned()
        .collect();
    if packaged.len() == 1 {
        if let Some((family, _)) = packaged[0].target.split_once('!') {
            matches.retain(|c| !(c.source == "app-paths" && same_package_path(&c.target, family)));
        }
    }
    // Classic duplicate registrations of one executable (e.g. an App
    // Paths entry and its Start Menu shortcut) match the same windows,
    // so collapse them, preferring a direct executable target.
    let mut collapsed: Vec<AppCandidate> = Vec::new();
    for candidate in matches {
        if candidate.source == "apps-folder" {
            collapsed.push(candidate);
            continue;
        }
        let key = normalize(&label_from_path(&candidate.target));
        let existing = collapsed
            .iter_mut()
            .find(|c| c.source != "apps-folder" && normalize(&label_from_path(&c.target)) == key);
        match existing {
            Some(slot) => {
                if slot.target.to_ascii_lowercase().ends_with(".lnk")
                    && !candidate.target.to_ascii_lowercase().ends_with(".lnk")
                {
                    *slot = candidate;
                }
            }
            None => collapsed.push(candidate),
        }
    }
    matches = collapsed;
    match matches.len() {
        0 => Err(ResolveError::NotFound),
        1 => Ok(matches.remove(0)),
        _ => Err(ResolveError::Ambiguous(
            matches
                .into_iter()
                .map(|candidate| candidate.label)
                .collect(),
        )),
    }
}

/// Resolve one label to exactly one distinct installed target.
pub fn resolve(label: &str) -> Result<AppCandidate, ResolveError> {
    resolve_from(&APPS, label, std::time::Instant::now(), discover)
}

/// Listing the installed apps takes about half a second, and one open command resolves its app several times.
const APPS_FRESH: std::time::Duration = std::time::Duration::from_secs(300);
type AppList = std::sync::Mutex<Option<(std::time::Instant, Vec<AppCandidate>)>>;
static APPS: AppList = std::sync::Mutex::new(None);
static REFRESHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Starts at most one background refresh of the remembered installed-app list.
pub fn refresh_in_background() {
    use std::sync::atomic::Ordering;
    if REFRESHING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new().name("charlie-apps-refresh".into()).spawn(|| {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                REFRESHING.store(false, Ordering::Release);
            }
        }
        let _reset = Reset;
        let list = discover();
        *crate::lock_recovering(&APPS) = Some((std::time::Instant::now(), list));
    });
    if spawned.is_err() {
        REFRESHING.store(false, Ordering::Release);
    }
}

/// Non-blocking check against the remembered installed-app list.
/// When the list is missing or stale, starts one background refresh and returns `false`.
pub fn known(label: &str) -> bool {
    known_from(&APPS, label, std::time::Instant::now(), refresh_in_background)
}

fn known_from(apps: &AppList, label: &str, now: std::time::Instant, trigger_refresh: impl FnOnce()) -> bool {
    let remembered = crate::lock_recovering(apps)
        .as_ref()
        .filter(|(at, _)| now.saturating_duration_since(*at) < APPS_FRESH)
        .map(|(_, list)| list.clone());
    match remembered {
        Some(list) => resolve_candidates(label, list).is_ok(),
        None => {
            trigger_refresh();
            false
        }
    }
}

/// Resolves from the remembered list; a label it lacks is looked up afresh, so a new install is found at once.
fn resolve_from(apps: &AppList, label: &str, now: std::time::Instant, discover: impl Fn() -> Vec<AppCandidate>) -> Result<AppCandidate, ResolveError> {
    let remembered = crate::lock_recovering(apps).as_ref().filter(|(at, _)| now.saturating_duration_since(*at) < APPS_FRESH).map(|(_, list)| list.clone());
    if let Some(list) = remembered {
        let found = resolve_candidates(label, list);
        if !matches!(found, Err(ResolveError::NotFound)) {
            return found;
        }
    }
    let list = discover();
    *crate::lock_recovering(apps) = Some((now, list.clone()));
    resolve_candidates(label, list)
}

pub fn discover() -> Vec<AppCandidate> {
    imp::discover()
}

pub fn launch(label: &str) -> Value {
    imp::launch(label)
}

pub fn close(label: &str) -> Value {
    imp::close(label)
}

pub fn focus(label: &str) -> Value {
    imp::focus(label)
}

pub fn verify(label: &str) -> Value {
    imp::verify(label)
}

pub fn manage(label: &str, action: &str) -> Value {
    imp::manage(label, action)
}

pub fn list_windows() -> Value {
    imp::list_windows()
}

/// Visible top-level application windows with live window rectangles, for desktop overview and focus-by-title.
pub fn desktop_windows() -> Vec<DesktopWindow> {
    imp::desktop_windows()
}

/// Resolve the single visible window of one app for a CUA session.
pub fn resolve_target(label: &str) -> Result<WindowTarget, String> {
    imp::resolve_target(label)
}

/// Physical-pixel rect `(left, top, width, height)` of a window by id, for
/// window-relative fraction clicks. None when the window is gone/invalid.
pub fn window_rect(window_id: u64) -> Option<(i32, i32, u32, u32)> {
    imp::window_rect(window_id)
}

/// Executable file name (with extension) for a process id, via the same
/// limited-information process image query window matching uses. Empty
/// when unavailable (exited/protected process).
pub fn process_exe_name(pid: u32) -> String {
    imp::process_name(pid)
}

fn error_value(state: &str, error: ResolveError) -> Value {
    json!({
        "ok": false,
        "name": "",
        "state": state,
        "error": error.message(),
        "candidates": error.candidates(),
    })
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    const MAX_PATH: usize = 260;

    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_SUCCESS, HWND, LPARAM};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow,
        GetWindowLongW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindow, IsWindowVisible, IsZoomed, PostMessageW, ShowWindow, GWL_EXSTYLE, GW_OWNER,
        SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL, WM_CLOSE, WS_EX_TOOLWINDOW,
    };

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buffer: &[u16]) -> String {
        let end = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    }

    fn window_title(hwnd: HWND) -> String {
        let length = unsafe { GetWindowTextLengthW(hwnd) };
        if length <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; (length + 1) as usize];
        let read = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
        if read <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..read as usize])
    }

    fn window_class(hwnd: HWND) -> String {
        let mut buffer = [0u16; 128];
        let length = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
        if length <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..length as usize])
    }

    fn pid_of(hwnd: HWND) -> u32 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid
    }

    pub fn process_path(pid: u32) -> Option<String> {
        if pid == 0 {
            return None;
        }
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let mut buffer = vec![0u16; MAX_PATH as usize * 4];
        let mut length = buffer.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut length) };
        unsafe { CloseHandle(handle) };
        if ok == 0 || length == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..length as usize]))
    }

    pub fn process_name(pid: u32) -> String {
        process_path(pid)
            .map(|path| path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string())
            .unwrap_or_default()
    }

    fn process_matches(label: &str, pid: u32) -> bool {
        let stem = normalize(label);
        if stem.is_empty() {
            return false;
        }
        let name = process_name(pid);
        let name = name
            .strip_suffix(".exe")
            .or_else(|| name.strip_suffix(".EXE"))
            .unwrap_or(&name);
        name.to_lowercase() == stem
    }

    fn visible_top_level() -> Vec<HWND> {
        unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> i32 {
            let out = &mut *(param as *mut Vec<HWND>);
            if unsafe { IsWindowVisible(hwnd) } != 0
                && unsafe { GetWindowTextLengthW(hwnd) } > 0
                && unsafe { GetWindow(hwnd, GW_OWNER) }.is_null()
                && (unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW) == 0
            {
                out.push(hwnd);
            }
            1
        }
        let mut windows: Vec<HWND> = Vec::new();
        unsafe {
            EnumWindows(Some(visit), &mut windows as *mut Vec<HWND> as LPARAM);
        }
        windows
    }

    fn process_aumid(pid: u32) -> Option<String> {
        use windows_sys::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let mut buffer = [0u16; 256];
        let mut size = buffer.len() as u32;
        let status = unsafe { GetApplicationUserModelId(handle, &mut size, buffer.as_mut_ptr()) };
        unsafe { CloseHandle(handle) };
        (status == ERROR_SUCCESS).then(|| from_wide(&buffer))
    }

    fn packaged_window_matches(hwnd: HWND, aumid: &str) -> bool {
        fn matches(pid: u32, aumid: &str) -> bool {
            process_aumid(pid).is_some_and(|id| id.eq_ignore_ascii_case(aumid))
        }
        if matches(pid_of(hwnd), aumid) {
            return true;
        }
        if window_class(hwnd) != "ApplicationFrameWindow" {
            return false;
        }
        struct Search<'a> {
            aumid: &'a str,
            found: bool,
        }
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
            let search = unsafe { &mut *(data as *mut Search<'_>) };
            if matches(pid_of(hwnd), search.aumid) {
                search.found = true;
                return 0;
            }
            1
        }
        let mut search = Search {
            aumid,
            found: false,
        };
        unsafe {
            EnumChildWindows(hwnd, Some(visit), &mut search as *mut Search<'_> as LPARAM);
        }
        search.found
    }

    fn windows_for(label: &str, candidate: &AppCandidate) -> Vec<HWND> {
        let all = visible_top_level();
        if candidate.source == "apps-folder" {
            let matches = all
                .iter()
                .copied()
                .filter(|hwnd| packaged_window_matches(*hwnd, &candidate.target))
                .collect::<Vec<_>>();
            // Packaged apps may expose both their app-process window and the
            // ApplicationFrameHost shell window for one visual window. Treat
            // the shell frame as the canonical target to avoid false duplicate
            // windows, repeated activation and ambiguous close results.
            // The frame relationship cannot rely on HWND children (the hosted
            // CoreWindow is a separate top-level window with no parent-child
            // link on current Windows) nor only on the host process AUMID,
            // which is inconsistent. Pair frames with matched app windows by
            // identical non-empty title from an ApplicationFrameHost process:
            // WM_CLOSE to the inner CoreWindow is ignored, while the frame
            // window is the one Windows closes the app through.
            let mut frames = matches
                .iter()
                .copied()
                .filter(|hwnd| window_class(*hwnd) == "ApplicationFrameWindow")
                .collect::<Vec<_>>();
            if !matches.is_empty() {
                let titles: Vec<String> = matches.iter().map(|h| window_title(*h)).collect();
                for &hwnd in &all {
                    if frames.contains(&hwnd)
                        || window_class(hwnd) != "ApplicationFrameWindow"
                        || !process_name(pid_of(hwnd))
                            .eq_ignore_ascii_case("ApplicationFrameHost.exe")
                    {
                        continue;
                    }
                    let title = window_title(hwnd);
                    if !title.is_empty() && titles.iter().any(|t| t == &title) {
                        frames.push(hwnd);
                    }
                }
            }
            // Fallback for the inconsistent-host case: neither the app
            // process nor the frame child search identified any window.
            // A host frame titled with the app's installed label is that
            // app's shell window; frames are unique top-level windows, so
            // this cannot merge windows of different apps.
            if frames.is_empty() && matches.is_empty() {
                let mut fallback: Vec<HWND> = Vec::new();
                for &hwnd in &all {
                    if window_class(hwnd) == "ApplicationFrameWindow"
                        && process_name(pid_of(hwnd))
                            .eq_ignore_ascii_case("ApplicationFrameHost.exe")
                        && packaged_frame_title_matches(&window_title(hwnd), &candidate.label)
                    {
                        fallback.push(hwnd);
                    }
                }
                if !fallback.is_empty() {
                    return fallback;
                }
                // Unpackaged apps with a Start-menu AUMID (Edge "MSEdge", Chrome) have no process AUMID; match their titles ("Page - Microsoft Edge").
                return all
                    .into_iter()
                    .filter(|hwnd| title_names_app(&window_title(*hwnd), &candidate.label))
                    .collect();
            }
            return if frames.is_empty() { matches } else { frames };
        }
        let target_name = label_from_path(&candidate.target);
        let target_name = normalize(&target_name);
        let by_process: Vec<HWND> = all
            .iter()
            .copied()
            .filter(|hwnd| {
                let pid = pid_of(*hwnd);
                if process_matches(label, pid) {
                    return true;
                }
                let name = process_name(pid);
                let name = name
                    .strip_suffix(".exe")
                    .or_else(|| name.strip_suffix(".EXE"))
                    .unwrap_or(&name)
                    .to_lowercase();
                !target_name.is_empty() && name == target_name
            })
            .collect();
        if !by_process.is_empty() {
            return by_process;
        }
        // Shortcut labels rarely equal the exe name ("Microsoft Edge.lnk" runs msedge.exe): fall back to the window title.
        all.into_iter()
            .filter(|hwnd| title_names_app(&window_title(*hwnd), &candidate.label))
            .collect()
    }

    fn window_on_primary_monitor(hwnd: HWND) -> bool {
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        };
        const MONITORINFOF_PRIMARY: u32 = 1;
        let handle = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if handle.is_null() {
            return false;
        }
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        unsafe { GetMonitorInfoW(handle, &mut info) != 0 && (info.dwFlags & MONITORINFOF_PRIMARY) != 0 }
    }

    /// Pure: prefer the app window already in front, then one on the primary/main monitor, then topmost Z-order.
    pub(super) fn preferred_index(
        windows: &[HWND],
        foreground: HWND,
        on_primary: &dyn Fn(HWND) -> bool,
    ) -> Option<usize> {
        if windows.is_empty() {
            return None;
        }
        if let Some(index) = windows.iter().position(|hwnd| *hwnd == foreground) {
            return Some(index);
        }
        windows.iter().position(|hwnd| on_primary(*hwnd)).or(Some(0))
    }

    // EnumWindows yields top-to-bottom Z order. Prefer the app's current
    // foreground window, then its window on the primary monitor, so an app
    // with windows on two monitors defaults to the main screen.
    fn preferred_window(windows: &[HWND]) -> Option<HWND> {
        let foreground = unsafe { GetForegroundWindow() };
        preferred_index(windows, foreground, &window_on_primary_monitor).map(|index| windows[index])
    }

    // Close/launch keep the previous foreground-or-topmost choice so they never
    // pick a different document merely because it sits on the primary monitor.
    fn foreground_or_topmost_window(windows: &[HWND]) -> Option<HWND> {
        let foreground = unsafe { GetForegroundWindow() };
        windows
            .iter()
            .copied()
            .find(|hwnd| *hwnd == foreground)
            .or_else(|| windows.first().copied())
    }

    pub fn desktop_windows() -> Vec<DesktopWindow> {
        visible_top_level()
            .into_iter()
            .filter_map(|hwnd| {
                let pid = pid_of(hwnd);
                let rect = window_rect(hwnd as usize as u64)?;
                Some(DesktopWindow {
                    window_id: hwnd as usize as u64,
                    pid,
                    title: window_title(hwnd),
                    process_name: process_name(pid),
                    rect,
                    minimized: unsafe { IsIconic(hwnd) } != 0,
                })
            })
            .collect()
    }

    fn window_identity(hwnd: HWND) -> Value {
        let pid = pid_of(hwnd);
        json!({
            "hwnd": hwnd as usize as u64,
            "window_id": hwnd as usize as u64,
            "title": window_title(hwnd),
            "pid": pid,
            "process_name": process_name(pid),
            "executable": process_path(pid).unwrap_or_default(),
            "create_time": 0,
        })
    }

    fn app_paths(hive: HKEY, root: &str, out: &mut Vec<AppCandidate>) {
        let root_wide = wide(OsStr::new(root));
        let mut key: HKEY = std::ptr::null_mut();
        let opened = unsafe { RegOpenKeyExW(hive, root_wide.as_ptr(), 0, KEY_READ, &mut key) };
        if opened != ERROR_SUCCESS {
            return;
        }
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 512];
            let mut name_len = name.len() as u32;
            let status = unsafe {
                RegEnumKeyExW(
                    key,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                break;
            }
            index += 1;
            let subkey = from_wide(&name[..name_len as usize]);
            if !subkey.to_lowercase().ends_with(".exe") {
                continue;
            }
            let mut sub_key: HKEY = std::ptr::null_mut();
            let sub = wide(OsStr::new(&format!("{root}\\\\{subkey}")));
            if unsafe { RegOpenKeyExW(hive, sub.as_ptr(), 0, KEY_READ, &mut sub_key) }
                != ERROR_SUCCESS
            {
                continue;
            }
            // The default value is the executable path.
            let mut kind = 0u32;
            let mut size = 0u32;
            let empty = wide(OsStr::new(""));
            let probe = unsafe {
                RegQueryValueExW(
                    sub_key,
                    empty.as_ptr(),
                    std::ptr::null_mut(),
                    &mut kind,
                    std::ptr::null_mut(),
                    &mut size,
                )
            };
            if probe == ERROR_SUCCESS && kind == REG_SZ && size > 2 {
                let mut data = vec![0u8; size as usize];
                let read = unsafe {
                    RegQueryValueExW(
                        sub_key,
                        empty.as_ptr(),
                        std::ptr::null_mut(),
                        &mut kind,
                        data.as_mut_ptr(),
                        &mut size,
                    )
                };
                if read == ERROR_SUCCESS {
                    let units: Vec<u16> = data
                        .chunks_exact(2)
                        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                        .collect();
                    let target = from_wide(&units);
                    if !target.trim().is_empty() {
                        out.push(AppCandidate {
                            label: label_from_path(&subkey),
                            target,
                            source: "app-paths",
                        });
                    }
                }
            }
            unsafe { RegCloseKey(sub_key) };
        }
        unsafe { RegCloseKey(key) };
    }

    fn walk_shortcuts(root: &Path, depth: u8, out: &mut Vec<AppCandidate>) {
        if depth > 6 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(root) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk_shortcuts(&path, depth + 1, out);
                continue;
            }
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_lowercase();
            if extension != "lnk" && extension != "exe" {
                continue;
            }
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            let label = label_from_path(name);
            if label.is_empty() {
                continue;
            }
            out.push(AppCandidate {
                label,
                target: path.to_string_lossy().to_string(),
                source: "start-menu",
            });
        }
    }

    // Use the Windows shell catalogue directly, without a shell process,
    // guessed executable names, or app-specific rules.
    fn packaged_apps(out: &mut Vec<AppCandidate>) {
        crate::platform::com::on_com_thread(move || packaged_apps_on_com(out));
    }

    fn packaged_apps_on_com(out: &mut Vec<AppCandidate>) {
        use windows::core::{w, PWSTR};
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{
            BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName,
            SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
        };
        fn owned_string(value: PWSTR) -> Option<String> {
            let result = unsafe { value.to_string() }.ok();
            unsafe {
                CoTaskMemFree(Some(value.0.cast()));
            }
            result
        }
        unsafe {
            let Ok(folder): windows::core::Result<IShellItem> =
                SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)
            else {
                return;
            };
            let Ok(items): windows::core::Result<IEnumShellItems> =
                folder.BindToHandler(None, &BHID_EnumItems)
            else {
                return;
            };
            for _ in 0..8192 {
                let mut row = [None];
                let mut fetched = 0;
                if items.Next(&mut row, Some(&mut fetched)).is_err() || fetched != 1 {
                    break;
                }
                let Some(item) = row[0].take() else {
                    continue;
                };
                let Some(id) = item
                    .GetDisplayName(SIGDN_PARENTRELATIVEPARSING)
                    .ok()
                    .and_then(owned_string)
                else {
                    continue;
                };
                if !packaged_id(&id) {
                    continue;
                }
                let Some(label) = item
                    .GetDisplayName(SIGDN_NORMALDISPLAY)
                    .ok()
                    .and_then(owned_string)
                else {
                    continue;
                };
                if label.trim().is_empty() || label.chars().count() > 120 {
                    continue;
                }
                out.push(AppCandidate {
                    label,
                    target: id,
                    source: "apps-folder",
                });
            }
        }
    }

    fn activate_packaged(id: &str) -> Result<Option<u32>, u32> {
        crate::platform::com::on_com_thread(move || activate_packaged_on_com(id))
    }

    fn activate_packaged_on_com(id: &str) -> Result<Option<u32>, u32> {
        use windows::core::PCWSTR;
        use windows::Win32::System::Com::{
            CoAllowSetForegroundWindow, CoCreateInstance, CLSCTX_LOCAL_SERVER,
        };
        use windows::Win32::UI::Shell::{
            ApplicationActivationManager, IApplicationActivationManager, AO_NONE,
        };
        if !packaged_id(id) {
            return Err(87);
        }
        let app = wide(OsStr::new(id));
        unsafe {
            let manager: IApplicationActivationManager =
                CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)
                    .map_err(|e| e.code().0 as u32)?;
            // Give the actual activation broker a chance to foreground the
            // app, rather than relying solely on a subsequent focus request.
            let _ = CoAllowSetForegroundWindow(&manager, None);
            manager
                .ActivateApplication(PCWSTR(app.as_ptr()), PCWSTR::null(), AO_NONE)
                .map(Some)
                .map_err(|e| e.code().0 as u32)
        }
    }

    pub fn discover() -> Vec<AppCandidate> {
        let mut out: Vec<AppCandidate> = Vec::new();
        packaged_apps(&mut out);
        app_paths(
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths",
            &mut out,
        );
        app_paths(
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths",
            &mut out,
        );
        if let Ok(program_data) = std::env::var("ProgramData") {
            walk_shortcuts(
                &PathBuf::from(program_data).join(r"Microsoft\Windows\Start Menu\Programs"),
                0,
                &mut out,
            );
        }
        if let Ok(app_data) = std::env::var("APPDATA") {
            walk_shortcuts(
                &PathBuf::from(app_data).join(r"Microsoft\Windows\Start Menu\Programs"),
                0,
                &mut out,
            );
        }
        // Stable order and no duplicate label/target pairs.
        out.sort_by(|a, b| {
            a.label
                .to_lowercase()
                .cmp(&b.label.to_lowercase())
                .then_with(|| a.target.cmp(&b.target))
        });
        out.dedup_by(|a, b| {
            a.label.eq_ignore_ascii_case(&b.label) && a.target.eq_ignore_ascii_case(&b.target)
        });
        out
    }

    fn shell_execute(path: &str) -> Result<Option<u32>, u32> {
        // Strict focus rule: the app we are about to start may take the
        // foreground even though Charlie itself is a background process.
        crate::platform::foreground::allow_foreground_for_any();
        let file = wide(OsStr::new(path));
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
        info.lpFile = file.as_ptr();
        info.nShow = SW_SHOWNORMAL as i32;
        let ok = unsafe { ShellExecuteExW(&mut info) };
        if ok == 0 {
            let code = unsafe { GetLastError() };
            return Err(code);
        }
        if info.hProcess.is_null() {
            return Ok(None);
        }
        let pid = unsafe { GetProcessId(info.hProcess) };
        unsafe { CloseHandle(info.hProcess) };
        Ok(Some(pid))
    }

    fn poll_window(
        label: &str,
        candidate: &AppCandidate,
        launched_pid: Option<u32>,
        existing: &[HWND],
        timeout: Duration,
    ) -> Option<HWND> {
        let start = Instant::now();
        loop {
            let windows = windows_for(label, candidate);
            let mut fresh: Vec<HWND> = windows
                .into_iter()
                .filter(|hwnd| !existing.contains(hwnd))
                .collect();
            if candidate.source == "apps-folder" {
                // Wait briefly for Windows' ApplicationFrameHost wrapper.
                // Returning the inner app-process HWND too early makes the
                // next open resolve to a different HWND for the same window.
                if let Some(frame) = fresh
                    .iter()
                    .find(|hwnd| window_class(**hwnd) == "ApplicationFrameWindow")
                {
                    return Some(*frame);
                }
                if start.elapsed() >= Duration::from_secs(2) && fresh.len() == 1 {
                    return fresh.pop();
                }
            } else {
                if let Some(pid) = launched_pid {
                    if let Some(found) = fresh.iter().find(|hwnd| pid_of(**hwnd) == pid) {
                        return Some(*found);
                    }
                }
                if fresh.len() == 1 {
                    return fresh.pop();
                }
            }
            if start.elapsed() >= timeout {
                return None;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    // An open request includes bringing its exact window into view. Do not
    // report success for an activation that was only momentarily foreground.
    fn launched_window(hwnd: HWND, label: &str, source: &str) -> Value {
        let focused = crate::platform::foreground::force_foreground(hwnd as usize as isize)
            && crate::platform::foreground::verify_foreground(hwnd as usize as isize);
        let mut value = window_identity(hwnd);
        if let Some(object) = value.as_object_mut() {
            object.insert("ok".into(), json!(focused));
            object.insert("name".into(), json!(label));
            object.insert(
                "state".into(),
                json!(if focused {
                    "focused"
                } else {
                    "launched_not_focused"
                }),
            );
            object.insert("focus_verified".into(), json!(focused));
            object.insert("source".into(), json!(source));
            if !focused {
                object.insert(
                    "error".into(),
                    json!("Application opened but Windows did not confirm foreground focus"),
                );
            }
        }
        value
    }

    pub fn launch(label: &str) -> Value {
        let candidate = match resolve(label) {
            Ok(candidate) => candidate,
            Err(error) => return error_value(error.state(), error),
        };
        let existing = windows_for(label, &candidate);
        // "Open" is idempotent: if any matching window already exists,
        // foreground the existing one instead of starting another instance.
        if let Some(hwnd) = preferred_window(&existing) {
            return launched_window(hwnd, &candidate.label, "existing-window");
        }
        let started = if candidate.source == "apps-folder" {
            activate_packaged(&candidate.target)
        } else {
            shell_execute(&candidate.target)
        };
        match started {
            Ok(pid) => {
                let found = poll_window(label, &candidate, pid, &existing, Duration::from_secs(8));
                match found {
                    Some(hwnd) => launched_window(hwnd, &candidate.label, "process-window"),
                    None => {
                        // A single-instance app (Notepad, Settings) reuses its
                        // existing window instead of creating a new one. Focus
                        // that window rather than reporting a false failure.
                        let reused = windows_for(label, &candidate);
                        match reused.as_slice() {
                            [hwnd] => launched_window(*hwnd, &candidate.label, "reused-window"),
                            _ => json!({
                                "ok": false,
                                "name": candidate.label,
                                "state": "unverified",
                                "pid": pid,
                                "error": "Windows did not identify exactly one matching window after launch",
                            }),
                        }
                    }
                }
            }
            Err(code) => json!({
                "ok": false,
                "name": candidate.label,
                "state": "denied",
                "error": format!("Windows refused to start the resolved application (error {code})"),
            }),
        }
    }

    fn has_modal_dialog(hwnd: HWND) -> bool {
        unsafe extern "system" fn visit(child: HWND, param: LPARAM) -> i32 {
            let found = &mut *(param as *mut bool);
            if *found {
                return 0;
            }
            if unsafe { IsWindowVisible(child) } != 0 && window_class(child) == "#32770" {
                *found = true;
                return 0;
            }
            1
        }
        let mut found = false;
        unsafe {
            EnumChildWindows(hwnd, Some(visit), &mut found as *mut bool as LPARAM);
        }
        found
    }

    fn modal_dialogs_for(pid: u32) -> Vec<HWND> {
        visible_top_level()
            .into_iter()
            .filter(|hwnd| pid_of(*hwnd) == pid && window_class(*hwnd) == "#32770")
            .collect()
    }

    fn has_unsaved_indicator(title: &str) -> bool {
        title.starts_with('*') || title.starts_with('●') || title.starts_with('•')
    }

    pub fn close(label: &str) -> Value {
        let candidate = match resolve(label) {
            Ok(candidate) => candidate,
            Err(error) => return error_value(error.state(), error),
        };
        let windows = windows_for(label, &candidate);
        if windows.is_empty() {
            return json!({
                "ok": false,
                "name": candidate.label,
                "state": "not_running",
                "error": "no visible window for that application is open",
            });
        }
        // A singular close targets the active matching window, or the
        // topmost matching window when the app is not foreground. Never
        // silently close every document/window belonging to an app.
        let Some(hwnd) = foreground_or_topmost_window(&windows) else {
            return json!({"ok":false,"name":candidate.label,"state":"not_running","error":"no visible window for that application is open"});
        };
        let pid = pid_of(hwnd);
        let title = window_title(hwnd);
        if has_unsaved_indicator(&title)
            || has_modal_dialog(hwnd)
            || !modal_dialogs_for(pid).is_empty()
        {
            return json!({
                "ok": false,
                "name": candidate.label,
                "state": "blocked",
                "window_title": title,
                "error": "the window shows unsaved changes or an open dialog; nothing was dismissed",
            });
        }
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            // A save/confirm dialog is a refusal to close, not a success.
            if !modal_dialogs_for(pid).is_empty() {
                return json!({
                    "ok": false,
                    "name": candidate.label,
                    "state": "blocked",
                    "window_title": window_title(hwnd),
                    "error": "a save or confirmation dialog is open; nothing was dismissed",
                });
            }
            if unsafe { IsWindow(hwnd) } == 0 {
                return json!({
                    "ok": true,
                    "name": candidate.label,
                    "state": "closed",
                    "window_title": title,
                });
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        json!({
            "ok": false,
            "name": candidate.label,
            "state": "blocked",
            "window_title": window_title(hwnd),
            "error": "the window remained open after the close request",
        })
    }

    pub fn focus(label: &str) -> Value {
        let candidate = match resolve(label) {
            Ok(candidate) => candidate,
            Err(error) => return error_value(error.state(), error),
        };
        let windows = windows_for(label, &candidate);
        if windows.is_empty() {
            return json!({
                "ok": false,
                "name": candidate.label,
                "state": "not_running",
                "error": "no visible window for that application is open",
            });
        }
        // Focus is non-destructive: prefer the app's foreground window, then
        // its window on the primary monitor, then z-order; report how many
        // candidates existed instead of refusing an app with several windows.
        // A minimized target is restored explicitly first, then the ladder
        // runs, then "focused" is verified: never report success while the
        // window is still iconic.
        let Some(hwnd) = preferred_window(&windows) else {
            return json!({
                "ok": false,
                "name": candidate.label,
                "state": "not_running",
                "error": "no visible window for that application is open",
            });
        };
        let was_iconic = unsafe { IsIconic(hwnd) } != 0;
        if was_iconic {
            unsafe { ShowWindow(hwnd, SW_RESTORE) };
        }
        let ladder_ok = crate::platform::foreground::force_foreground(hwnd as usize as isize);
        let now_iconic = unsafe { IsIconic(hwnd) } != 0;
        let still_foreground = unsafe { GetForegroundWindow() } == hwnd;
        let focused = focus_verified(now_iconic, ladder_ok && still_foreground);
        json!({
            "ok": focused,
            "name": candidate.label,
            "state": if focused { "focused" } else { "denied" },
            "window_title": window_title(hwnd),
            "window_id": hwnd as usize as u64,
            "candidate_count": windows.len(),
            "was_minimized": was_iconic,
            "is_minimized": now_iconic,
            "focus_verified": focused,
            "error": if focused { Value::Null } else if now_iconic { json!("the window is minimized and could not be restored") } else { json!("Windows refused to foreground the window") },
        })
    }

    pub fn verify(label: &str) -> Value {
        let candidate = match resolve(label) {
            Ok(candidate) => candidate,
            Err(error) => return error_value(error.state(), error),
        };
        let windows = windows_for(label, &candidate);
        if windows.len() != 1 {
            return json!({
                "ok": false,
                "name": candidate.label,
                "state": if windows.is_empty() { "not_running" } else { "ambiguous" },
                "count": windows.len(),
            });
        }
        let mut value = window_identity(windows[0]);
        if let Some(object) = value.as_object_mut() {
            object.insert("ok".into(), json!(true));
            object.insert("name".into(), json!(candidate.label));
            object.insert("state".into(), json!("running"));
        }
        value
    }

    pub fn manage(label: &str, action: &str) -> Value {
        let command = match action {
            "minimize" => SW_MINIMIZE,
            "maximize" => SW_MAXIMIZE,
            "restore" => SW_RESTORE,
            _ => {
                return json!({
                    "ok": false,
                    "name": label,
                    "state": "invalid",
                    "error": "action must be minimize, maximize or restore",
                })
            }
        };
        let candidate = match resolve(label) {
            Ok(candidate) => candidate,
            Err(error) => return error_value(error.state(), error),
        };
        let windows = windows_for(label, &candidate);
        if windows.is_empty() {
            return json!({
                "ok": false,
                "name": candidate.label,
                "state": "not_running",
                "error": "no visible window for that application is open",
            });
        }
        // Window state changes are reversible and non-destructive, so the
        // topmost window of the app is the deterministic target.
        let hwnd = windows[0];
        unsafe { ShowWindow(hwnd, command) };
        let verified = match action {
            "minimize" => (unsafe { IsIconic(hwnd) }) != 0,
            "maximize" => (unsafe { IsZoomed(hwnd) }) != 0,
            _ => (unsafe { IsIconic(hwnd) }) == 0 && (unsafe { IsZoomed(hwnd) }) == 0,
        };
        json!({
            "ok": verified,
            "name": candidate.label,
            "state": if verified { action } else { "unverified" },
            "window_title": window_title(hwnd),
            "window_id": hwnd as usize as u64,
            "candidate_count": windows.len(),
            "error": if verified { Value::Null } else { json!("the window did not reach the requested state") },
        })
    }

    pub fn list_windows() -> Value {
        let windows: Vec<Value> = visible_top_level()
            .into_iter()
            .take(64)
            .map(window_identity)
            .collect();
        let count = windows.len();
        json!({
            "ok": true,
            "name": "",
            "state": "listed",
            "windows": windows,
            "count": count,
        })
    }

    pub fn resolve_target(label: &str) -> Result<WindowTarget, String> {
        let candidate = resolve(label).map_err(|error| error.message())?;
        // Several windows: take the same main-screen preference focus() uses.
        let windows = windows_for(label, &candidate);
        let Some(hwnd) = preferred_window(&windows) else {
            return Err("no visible window for the requested app is open".to_string());
        };
        let pid = pid_of(hwnd) as u64;
        Ok(WindowTarget {
            pid,
            window_id: hwnd as usize as u64,
        })
    }

    pub fn window_rect(window_id: u64) -> Option<(i32, i32, u32, u32)> {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
        let mut rect: RECT = unsafe { std::mem::zeroed() };
        let ok = unsafe { GetWindowRect(window_id as HWND, &mut rect) };
        if ok == 0 {
            return None;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        (width > 0 && height > 0).then_some((rect.left, rect.top, width as u32, height as u32))
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn discover() -> Vec<AppCandidate> {
        Vec::new()
    }

    fn unavailable() -> Value {
        json!({
            "ok": false,
            "state": "unavailable",
            "error": "native application control is only implemented on Windows",
        })
    }

    pub fn launch(_label: &str) -> Value {
        unavailable()
    }
    pub fn close(_label: &str) -> Value {
        unavailable()
    }
    pub fn focus(_label: &str) -> Value {
        unavailable()
    }
    pub fn verify(_label: &str) -> Value {
        unavailable()
    }
    pub fn manage(_label: &str, _action: &str) -> Value {
        unavailable()
    }
    pub fn list_windows() -> Value {
        unavailable()
    }
    pub fn desktop_windows() -> Vec<DesktopWindow> {
        Vec::new()
    }
    pub fn resolve_target(_label: &str) -> Result<WindowTarget, String> {
        Err("native application control is only implemented on Windows".into())
    }

    pub fn window_rect(_window_id: u64) -> Option<(i32, i32, u32, u32)> {
        None
    }

    pub fn process_name(_pid: u32) -> String {
        String::new()
    }
}

#[cfg(test)]
mod catalog_tests {
    use super::*;

    fn app(label: &str, target: &str, source: &'static str) -> AppCandidate {
        AppCandidate {
            label: label.into(),
            target: target.into(),
            source,
        }
    }

    #[test]
    fn validates_os_packaged_identity() {
        assert!(packaged_id("Example.Sample_123456789abcd!Main"));
        assert!(!packaged_id("C:\\Windows\\calc.exe"));
        assert!(!packaged_id("Example.Sample_123456789abcd!Main;cmd"));
        assert!(!packaged_id("Example.Sample_123456789abcd!"));
    }

    #[test]
    fn resolves_packaged_and_classic_apps_without_name_special_cases() {
        let a = app(
            "Example",
            "Example.Sample_123456789abcd!Main",
            "apps-folder",
        );
        let classic = app(
            "Classic",
            r"C:\Program Files\Example\classic.exe",
            "app-paths",
        );
        assert_eq!(
            resolve_candidates("example", vec![a.clone(), classic.clone()]),
            Ok(a)
        );
        assert_eq!(
            resolve_candidates("Classic", vec![classic.clone()]),
            Ok(classic)
        );
        assert_eq!(
            resolve_candidates("Missing", vec![]),
            Err(ResolveError::NotFound)
        );
    }

    #[test]
    fn classic_duplicate_registrations_collapse_to_executable() {
        let exe = app(
            "brave",
            r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
            "app-paths",
        );
        let shortcut = app(
            "Brave",
            r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Brave.lnk",
            "start-menu",
        );
        assert_eq!(
            resolve_candidates("Brave", vec![shortcut.clone(), exe.clone()]),
            Ok(exe.clone())
        );
        assert_eq!(
            resolve_candidates("brave", vec![exe.clone(), shortcut]),
            Ok(exe)
        );
        // Two different executables under one label stay ambiguous.
        let other = app("brave", r"C:\Other\other.exe", "app-paths");
        assert!(matches!(
            resolve_candidates(
                "Brave",
                vec![app("brave", r"C:\A\brave.exe", "app-paths"), other]
            ),
            Err(ResolveError::Ambiguous(_))
        ));
    }

    #[test]
    fn separate_same_name_apps_remain_ambiguous() {
        let a = app(
            "Example",
            "Example.Sample_123456789abcd!Main",
            "apps-folder",
        );
        let b = app(
            "Example",
            r"C:\Program Files\Other\example.exe",
            "app-paths",
        );
        assert!(matches!(
            resolve_candidates("Example", vec![a.clone(), b]),
            Err(ResolveError::Ambiguous(_))
        ));
        let c = app(
            "Example",
            "Example.Sample_123456789abcd!Other",
            "apps-folder",
        );
        assert!(matches!(
            resolve_candidates("Example", vec![a, c]),
            Err(ResolveError::Ambiguous(_))
        ));
    }

    #[test]
    fn same_package_registration_does_not_create_duplicate() {
        let a = app(
            "Example",
            "Example.Sample_123456789abcd!Main",
            "apps-folder",
        );
        let b = app(
            "Example",
            r"C:\Program Files\WindowsApps\Example.Sample_1.0.0.0_x64__123456789abcd\sample.exe",
            "app-paths",
        );
        assert_eq!(resolve_candidates("Example", vec![a.clone(), b]), Ok(a));
    }

    #[test]
    fn windows_prefix_falls_back_only_without_an_exact_match() {
        let calc = app(
            "Calculator",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "apps-folder",
        );
        assert_eq!(
            resolve_candidates("Windows Calculator", vec![calc.clone()]),
            Ok(calc.clone())
        );
        // Exact label still wins over the stripped fallback.
        let both = vec![
            calc.clone(),
            app("Windows Calculator", r"C:\Apps\wincalc.exe", "app-paths"),
        ];
        match resolve_candidates("Windows Calculator", both) {
            Ok(found) => assert_eq!(found.label, "Windows Calculator"),
            other => panic!("expected exact match, got {other:?}"),
        }
        // No prefix, no match: still NotFound (no fuzzy guessing).
        assert_eq!(
            resolve_candidates("Calc", vec![calc]),
            Err(ResolveError::NotFound)
        );
    }

    #[test]
    fn app_focus_prefers_foreground_then_primary_monitor_then_z_order() {
        #[cfg(windows)]
        {
            let h = |n: usize| n as windows_sys::Win32::Foundation::HWND;
            let windows = [h(1), h(2), h(3)];
            assert_eq!(imp::preferred_index(&windows, h(3), &|_| false), Some(2), "foreground wins");
            assert_eq!(imp::preferred_index(&windows, h(9), &|w| w == h(2)), Some(1), "primary monitor next");
            assert_eq!(imp::preferred_index(&windows, h(9), &|_| false), Some(0), "topmost fallback");
            assert_eq!(imp::preferred_index(&[], h(1), &|_| false), None);
        }
    }

    #[test]
    fn packaged_frame_title_and_focus_verified_decisions() {
        assert!(packaged_frame_title_matches("Calculator", "Calculator"));
        assert!(packaged_frame_title_matches(" calculator ", "Calculator"));
        assert!(!packaged_frame_title_matches("", "Calculator"));
        assert!(!packaged_frame_title_matches("Notepad", "Calculator"));
        // Restored + ladder ok = verified; still iconic or ladder refused = not.
        assert!(focus_verified(false, true));
        assert!(!focus_verified(true, true));
        assert!(!focus_verified(false, false));
        assert!(!focus_verified(true, false));
    }
}

#[cfg(test)]
mod title_match_tests {
    #[test]
    fn title_names_app_by_suffix_or_exact_label() {
        assert!(super::title_names_app("YouTube - Personal - Microsoft Edge", "Microsoft Edge"));
        assert!(super::title_names_app("Microsoft Edge", "microsoft edge"));
        assert!(super::title_names_app("about:blank - Profile 1 - Microsoft\u{200b} Edge", "Microsoft Edge"));
        assert!(!super::title_names_app("Microsoft Edge notes.txt - Notepad", "Microsoft Edge"));
        assert!(!super::title_names_app("Anything", "  "));
    }
}

#[cfg(test)]
mod app_list_tests {
    use super::*;

    #[test]
    fn the_app_list_is_read_once_and_again_only_for_an_unknown_label_or_after_a_while() {
        let apps: AppList = std::sync::Mutex::new(None);
        let reads = std::cell::Cell::new(0);
        let discover = || {
            reads.set(reads.get() + 1);
            let labels: &[&str] = if reads.get() > 1 { &["Editor", "Fresh"] } else { &["Editor"] };
            labels.iter().map(|label| AppCandidate { label: label.to_string(), target: format!("C:\\{label}.exe"), source: "start-menu" }).collect()
        };
        let now = std::time::Instant::now();
        assert!(resolve_from(&apps, "Editor", now, discover).is_ok());
        assert!(resolve_from(&apps, "Editor", now, discover).is_ok());
        assert_eq!(reads.get(), 1);
        assert_eq!(resolve_from(&apps, "Fresh", now, discover).unwrap().label, "Fresh", "an app installed since then is found");
        assert_eq!(reads.get(), 2);
        assert!(resolve_from(&apps, "Editor", now + APPS_FRESH, discover).is_ok());
        assert_eq!(reads.get(), 3);
    }

    #[test]
    fn known_never_blocks_when_missing_or_stale() {
        let apps: AppList = std::sync::Mutex::new(None);
        let now = std::time::Instant::now();
        let refreshes = std::cell::Cell::new(0);
        assert!(!known_from(&apps, "Editor", now, || refreshes.set(refreshes.get() + 1)));
        assert_eq!(refreshes.get(), 1);

        *crate::lock_recovering(&apps) = Some((
            now,
            vec![AppCandidate { label: "Editor".into(), target: "C:\\Editor.exe".into(), source: "start-menu" }],
        ));
        assert!(known_from(&apps, "Editor", now + std::time::Duration::from_secs(10), || panic!("fresh cache must not refresh")));
        assert!(!known_from(&apps, "Unknown", now + std::time::Duration::from_secs(10), || panic!("fresh cache must not refresh")));

        assert!(!known_from(&apps, "Editor", now + APPS_FRESH, || refreshes.set(refreshes.get() + 1)));
        assert_eq!(refreshes.get(), 2);
    }
}
