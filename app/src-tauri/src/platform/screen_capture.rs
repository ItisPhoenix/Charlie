//! One-shot PNG photo of a single named app window, for owner-approved
//! Gemini Live screen observation.
//!
//! Capture deliberately bypasses the cua-driver ComputerSession: it is a
//! read-only local GDI snapshot (`PrintWindow`, falling back to `BitBlt`),
//! never a driver action, so no driver session is started and no computer
//! control authority is exercised.

/// A captured window photo, already downscaled and encoded.
pub(crate) struct CapturedPhoto {
    pub png: Vec<u8>,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
    pub region_fallback: bool,
    pub grid_drawn: bool,
}

static OVERLAY_EXCLUSION_WANTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static OVERLAY_WDA_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static OVERLAY_CAPTURE_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn set_overlay_capture_state_storage(wanted: bool, native_excluded: bool) {
    OVERLAY_EXCLUSION_WANTED.store(wanted, std::sync::atomic::Ordering::Relaxed);
    OVERLAY_WDA_ACTIVE.store(wanted && native_excluded, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn overlay_capture_wanted_storage() -> bool {
    OVERLAY_EXCLUSION_WANTED.load(std::sync::atomic::Ordering::Relaxed)
}

/// True when the companion overlay is currently excluded from captures via
/// native display affinity. Internal pixel diffing (scroll-follow) only
/// samples frames while this holds so it never diffs its own moving ink.
pub(crate) fn overlay_capture_excluded_storage() -> bool {
    OVERLAY_WDA_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn set_overlay_capture_state(wanted: bool, native_excluded: bool) {
    use crate::platform::traits::{backend, OverlayExclude};
    OverlayExclude::set_capture_state(backend(), wanted, native_excluded);
}

pub(crate) fn overlay_capture_excluded() -> bool {
    use crate::platform::traits::{backend, OverlayExclude};
    OverlayExclude::capture_excluded(backend())
}

/// Pure: the overlay window labels among `labels`, in order.
pub(crate) fn overlay_labels(labels: impl Iterator<Item = String>) -> Vec<String> {
    labels.filter(|label| label.starts_with("overlay-")).collect()
}

/// Every Charlie window that must stay out of screen captures: overlays, the notch/island, onboarding and the floating Live pill.
pub(crate) fn protected_capture_labels(labels: impl Iterator<Item = String>) -> Vec<String> {
    labels
        .filter(|label| label.starts_with("overlay-") || label == "island" || label == "onboarding" || label == "livepill")
        .collect()
}

/// Marks one Charlie window so screen capture skips it; if native exclusion fails, switches captures to the hide-for-frame fallback.
pub(crate) fn exclude_window_from_capture(window: &tauri::WebviewWindow) -> bool {
    use crate::platform::traits::{backend, OverlayExclude};
    let overlay = backend();
    let excluded = OverlayExclude::exclude_window(overlay, window);
    if !excluded {
        OverlayExclude::set_capture_state(overlay, true, false);
    }
    excluded
}

/// Charlie's own windows that recordings show, and the boxes of its words on the overlays. Windows shows a window to every
/// picture or to none, so Charlie's own pictures get these painted over: it must never read or react to itself.
#[cfg(windows)]
static SHOWN_WINDOWS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());
static SHOWN_WORDS: std::sync::Mutex<Vec<(String, Vec<Box4>)>> = std::sync::Mutex::new(Vec::new());

/// Left, top, right and bottom in physical desktop pixels.
type Box4 = (i32, i32, i32, i32);

pub(crate) fn set_shown_windows(windows: &[tauri::WebviewWindow]) {
    #[cfg(windows)]
    {
        let handles = windows.iter().filter_map(|window| window.hwnd().ok().map(|hwnd| hwnd.0 as isize)).collect();
        *crate::lock_recovering(&SHOWN_WINDOWS) = handles;
    }
    #[cfg(not(windows))]
    let _ = windows;
}

/// The boxes of the words one overlay shows now; none forgets the overlay.
pub(crate) fn set_shown_words(label: &str, boxes: Vec<Box4>) {
    let mut words = crate::lock_recovering(&SHOWN_WORDS);
    words.retain(|(owner, _)| owner != label);
    if !boxes.is_empty() {
        words.push((label.to_string(), boxes));
    }
}

pub(crate) fn forget_shown_words() {
    crate::lock_recovering(&SHOWN_WORDS).clear();
}

#[cfg(windows)]
fn shown_boxes() -> Vec<Box4> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible};
    let mut boxes: Vec<Box4> = crate::lock_recovering(&SHOWN_WORDS).iter().flat_map(|(_, boxes)| boxes.iter().copied()).collect();
    for hwnd in crate::lock_recovering(&SHOWN_WINDOWS).iter() {
        let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if unsafe { IsWindowVisible(*hwnd as _) != 0 && GetWindowRect(*hwnd as _, &mut rect) != 0 } {
            boxes.push((rect.left, rect.top, rect.right, rect.bottom));
        }
    }
    boxes
}

/// Paints Charlie's own shown windows and words out of a picture whose top left pixel is at `origin`.
#[cfg(windows)]
pub(crate) fn paint_out_charlie(bgra: &mut [u8], width: u32, height: u32, origin: (i32, i32)) {
    for shown in shown_boxes() {
        paint_box(bgra, width, height, (shown.0 - origin.0, shown.1 - origin.1, shown.2 - origin.0, shown.3 - origin.1));
    }
}

/// Pure: fills a box with the average colour of the pixels right around it.
fn paint_box(bgra: &mut [u8], width: u32, height: u32, area: Box4) {
    let (w, h) = (width as i32, height as i32);
    let (left, top, right, bottom) = (area.0.clamp(0, w), area.1.clamp(0, h), area.2.clamp(0, w), area.3.clamp(0, h));
    if right <= left || bottom <= top || bgra.len() < width as usize * height as usize * 4 {
        return;
    }
    let at = |x: i32, y: i32| (y as usize * width as usize + x as usize) * 4;
    let (mut sum, mut count) = ([0u64; 3], 0u64);
    let mut add = |x: i32, y: i32| {
        if (0..w).contains(&x) && (0..h).contains(&y) {
            for (channel, total) in sum.iter_mut().enumerate() {
                *total += u64::from(bgra[at(x, y) + channel]);
            }
            count += 1;
        }
    };
    for x in left..right {
        add(x, top - 1);
        add(x, bottom);
    }
    for y in top..bottom {
        add(left - 1, y);
        add(right, y);
    }
    let fill = sum.map(|total| (total / count.max(1)) as u8);
    for y in top..bottom {
        for pixel in bgra[at(left, y)..at(left, y) + (right - left) as usize * 4].chunks_exact_mut(4) {
            pixel[..3].copy_from_slice(&fill);
        }
    }
}

#[cfg(windows)]
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmFlush() -> i32;
}

/// Flags DXGI capture while the companion is hidden below, so it waits
/// for a frame produced after the hide instead of returning a cached
/// pre-hide frame that still contains the overlay.
struct OverlayHidingGuard;

impl OverlayHidingGuard {
    fn new() -> Self {
        crate::platform::capture_dxgi::OVERLAY_HIDING.store(true, std::sync::atomic::Ordering::Relaxed);
        Self
    }
}

impl Drop for OverlayHidingGuard {
    fn drop(&mut self) {
        crate::platform::capture_dxgi::OVERLAY_HIDING.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Capture with the companion overlay protected either by WDA exclusion or,
/// when that API failed while the owner still wants exclusion, by hiding it
/// for the capture frame. Opting out never hides the overlay.
pub(crate) fn with_overlay_protected<T>(capture: impl FnOnce() -> T) -> T {
    use crate::platform::traits::{backend, OverlayExclude, OverlayExcludePolicy};
    let overlay = backend();
    if OverlayExclude::policy(overlay) == OverlayExcludePolicy::Unsupported {
        return capture();
    }
    let wanted = OverlayExclude::capture_wanted(overlay);
    let active = OverlayExclude::capture_excluded(overlay);
    if !wanted || active {
        return capture();
    }
    let _gate = crate::lock_recovering(&OVERLAY_CAPTURE_GATE);
    let Some(handle) = crate::app_handle() else {
        return capture();
    };
    use tauri::Manager;
    let mut hidden = Vec::new();
    for label in protected_capture_labels(handle.webview_windows().into_keys()) {
        let Some(window) = handle.get_webview_window(&label) else { continue };
        if window.is_visible().unwrap_or(false) && window.hide().is_ok() {
            hidden.push(window);
        }
    }
    if hidden.is_empty() {
        return capture();
    }
    struct ShowGuard(Vec<tauri::WebviewWindow>);
    impl Drop for ShowGuard {
        fn drop(&mut self) {
            for window in self.0.drain(..) {
                let _ = window.show();
            }
        }
    }
    let _show = ShowGuard(hidden);
    let _hiding = OverlayHidingGuard::new();
    wait_for_redraw();
    capture()
}

/// Waits until the screen shows what was just hidden or shown.
pub(crate) fn wait_for_redraw() {
    #[cfg(windows)]
    unsafe {
        let _ = DwmFlush();
    }
    std::thread::sleep(std::time::Duration::from_millis(16));
}

const MAX_WIDTH: i32 = 8192;
const MAX_HEIGHT: i32 = 8192;
const MAX_PHOTO_WIDTH: u32 = 1600;
const MAX_PHOTO_HEIGHT: u32 = 1000;
// Probe-tunable ceiling on the encoded photo sent to Gemini Live (precedent:
// the probe scripts' 1 MiB stream cap).
const MAX_PHOTO_PNG_BYTES: usize = 2 * 1024 * 1024;
// Continuous watching sends ~1 fps frames, so the per-frame caps are far
// tighter than the one-shot photo caps above.
const FRAME_MAX_WIDTH: u32 = 1280;
const FRAME_MAX_HEIGHT: u32 = 720;
const FRAME_MAX_PNG_BYTES: usize = 384 * 1024;
const RECENT_FRAME_TTL: std::time::Duration = std::time::Duration::from_secs(10);

struct RecentFrame {
    at: std::time::Instant,
    monitor: (i32, i32, u32, u32),
    width: u32,
    height: u32,
    /// Downscaled monitor frame in BGRA order (DXGI/GDI native layout).
    bgra: Vec<u8>,
}

static LAST_ACTIVE_FRAME: std::sync::Mutex<Option<RecentFrame>> = std::sync::Mutex::new(None);

/// Remember a full-monitor frame (BGRA, already downscaled) for contrast
/// ink lookups. Any capture path may store here, including one-shot
/// photos, so ink works even when continuous watching is off.
pub(crate) fn store_recent_frame(
    monitor: (i32, i32, u32, u32),
    width: u32,
    height: u32,
    bgra: Vec<u8>,
) {
    *crate::lock_recovering(&LAST_ACTIVE_FRAME) = Some(RecentFrame {
        at: std::time::Instant::now(),
        monitor,
        width,
        height,
        bgra,
    });
}

/// Swap BGRA pixels to RGBA for the PNG encoder.
pub(crate) fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut rgba = bgra.to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    rgba
}

/// Average background luma inside a virtual-canvas box of a recently captured
/// active-monitor frame. Returns `None` when the frame is missing or stale.
pub(crate) fn recent_frame_luma(
    monitor: (i32, i32, u32, u32),
    canvas_box: (f64, f64, f64, f64),
) -> Option<f64> {
    let mut guard = crate::lock_recovering(&LAST_ACTIVE_FRAME);
    if guard
        .as_ref()
        .is_some_and(|frame| frame.at.elapsed() > RECENT_FRAME_TTL)
    {
        *guard = None;
        return None;
    }
    let frame = guard.as_ref()?;
    if frame.monitor != monitor {
        return None;
    }
    luma_behind_bgra(&frame.bgra, frame.width, frame.height, canvas_box)
}

#[cfg(test)]
pub(crate) fn luma_behind(
    rgba: &[u8],
    width: u32,
    height: u32,
    canvas_box: (f64, f64, f64, f64),
) -> Option<f64> {
    luma_behind_ordered(rgba, width, height, canvas_box, false)
}

/// Like [`luma_behind`] for buffers stored in BGRA order.
pub(crate) fn luma_behind_bgra(
    bgra: &[u8],
    width: u32,
    height: u32,
    canvas_box: (f64, f64, f64, f64),
) -> Option<f64> {
    luma_behind_ordered(bgra, width, height, canvas_box, true)
}

fn luma_behind_ordered(
    pixels: &[u8],
    width: u32,
    height: u32,
    canvas_box: (f64, f64, f64, f64),
    bgra_order: bool,
) -> Option<f64> {
    if width == 0 || height == 0 || pixels.len() < (width as usize) * (height as usize) * 4 {
        return None;
    }
    let (x, y, w, h) = canvas_box;
    if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite()) || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let left = (x / crate::draw::draw_ops::CANVAS_WIDTH * width as f64).clamp(0.0, width as f64);
    let top = (y / crate::draw::draw_ops::CANVAS_HEIGHT * height as f64).clamp(0.0, height as f64);
    let right = ((x + w) / crate::draw::draw_ops::CANVAS_WIDTH * width as f64).clamp(0.0, width as f64);
    let bottom = ((y + h) / crate::draw::draw_ops::CANVAS_HEIGHT * height as f64).clamp(0.0, height as f64);
    if right <= left || bottom <= top {
        return None;
    }
    let steps_x = 16u32;
    let steps_y = 16u32;
    let mut total = 0.0;
    let mut samples = 0u32;
    for sy in 0..steps_y {
        let py = (top + (bottom - top) * (sy as f64 + 0.5) / steps_y as f64) as u32;
        let py = py.min(height - 1);
        for sx in 0..steps_x {
            let px = (left + (right - left) * (sx as f64 + 0.5) / steps_x as f64) as u32;
            let px = px.min(width - 1);
            let index = ((py as usize) * width as usize + px as usize) * 4;
            let (r, g, b) = if bgra_order {
                (pixels[index + 2] as f64, pixels[index + 1] as f64, pixels[index] as f64)
            } else {
                (pixels[index] as f64, pixels[index + 1] as f64, pixels[index + 2] as f64)
            };
            total += (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
            samples += 1;
        }
    }
    (samples > 0).then_some(total / samples as f64)
}

#[cfg(windows)]
unsafe extern "system" {
    // PrintWindow (user32) is not exposed by windows-sys 0.59's
    // WindowsAndMessaging module — there it only appears under Storage::Xps
    // behind an unenabled feature — so it is declared directly against
    // user32.dll. Returns BOOL (1 on success).
    fn PrintWindow(
        hwnd: windows_sys::Win32::Foundation::HWND,
        hdc: windows_sys::Win32::Graphics::Gdi::HDC,
        nflags: u32,
    ) -> i32;
}

/// Capture one window as a PNG photo.
///
/// `window_id` is `WindowTarget::window_id` from `app_control::resolve_target`
/// (a `u64` holding the `HWND` value). `PrintWindow` renders the full window
/// even when it is occluded; the `BitBlt` fallback instead copies the screen
/// rectangle at the window's coordinates and can therefore include any
/// occluding windows.
#[cfg(windows)]
pub(crate) fn windows_capture_window_png(window_id: u64) -> Result<CapturedPhoto, String> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HGDIOBJ,
        RGBQUAD, SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, IsHungAppWindow, IsIconic, IsWindow, PW_RENDERFULLCONTENT,
    };

    let hwnd = window_id as isize as HWND;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let (width, height) = unsafe {
        if IsWindow(hwnd) == 0 {
            return Err("target window no longer exists".into());
        }
        if IsIconic(hwnd) != 0 {
            return Err("target window is minimized".into());
        }
        if IsHungAppWindow(hwnd) != 0 {
            return Err("target window is not responding".into());
        }
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return Err("target window has no visible area".into());
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            return Err("target window has no visible area".into());
        }
        if width > MAX_WIDTH || height > MAX_HEIGHT {
            return Err("target window too large to capture".into());
        }
        (width, height)
    };

    let mut screen_dc = std::ptr::null_mut();
    let mut mem_dc = std::ptr::null_mut();
    let mut bitmap = std::ptr::null_mut();
    let mut old_object: HGDIOBJ = std::ptr::null_mut();
    let result: Result<CapturedPhoto, String> = (|| {
        unsafe {
            // Screen DC (GetDC(NULL)) as the compatibility reference for the
            // memory DC/bitmap and, for the BitBlt fallback, a source whose
            // coordinates are screen coordinates.
            screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err("screen capture failed".into());
            }
            mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                return Err("screen capture failed".into());
            }
            bitmap = CreateCompatibleBitmap(screen_dc, width, height);
            if bitmap.is_null() {
                return Err("screen capture failed".into());
            }
            old_object = SelectObject(mem_dc, bitmap);
            if old_object.is_null() || old_object as isize == -1 {
                return Err("screen capture failed".into());
            }
            let printed = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT);
            // Fallback only: copies the screen rectangle at the window's
            // coordinates, so occluding windows can appear in the photo.
            if printed == 0
                && BitBlt(
                    mem_dc, 0, 0, width, height, screen_dc, rect.left, rect.top, SRCCOPY,
                ) == 0
            {
                return Err("screen capture failed".into());
            }
            let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // Negative height: top-down rows, matching PNG order.
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [RGBQUAD {
                    rgbBlue: 0,
                    rgbGreen: 0,
                    rgbRed: 0,
                    rgbReserved: 0,
                }; 1],
            };
            let lines = GetDIBits(
                mem_dc,
                bitmap,
                0,
                height as u32,
                bgra.as_mut_ptr() as *mut c_void,
                &mut info,
                DIB_RGB_COLORS,
            );
            if lines != height {
                return Err("screen capture failed".into());
            }
            // PrintWindow can report success while leaving the bitmap
            // untouched (blank) on some UWP windows; treat that as a
            // failed capture so callers fall back to focus+retry/region.
            if bgra_looks_blank(&bgra, width as u32, height as u32) {
                return Err("screen capture returned a blank image".into());
            }
            let (photo_width, photo_height, rgba) =
                downscale_bgra(width as u32, height as u32, &bgra);
            let png = png_encode(&rgba, photo_width, photo_height);
            if png.len() > MAX_PHOTO_PNG_BYTES {
                return Err("captured photo too large to send".into());
            }
            Ok(CapturedPhoto {
                png,
                mime: "image/png",
                width: photo_width,
                height: photo_height,
                region_fallback: false,
                grid_drawn: false,
            })
        }
    })();
    // GDI cleanup on every path, after the result has been collected:
    // restore the previously selected object, then delete bitmap and DCs.
    unsafe {
        if !mem_dc.is_null() && !old_object.is_null() {
            SelectObject(mem_dc, old_object);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !mem_dc.is_null() {
            DeleteDC(mem_dc);
        }
        if !screen_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
        }
    }
    result
}

/// True when a sampled BGRA buffer is effectively one solid color.
/// An untouched PrintWindow bitmap is exactly one color (non-dominant
/// sampled pixels = 0). A mostly-white editor page with sparse text is
/// NOT blank: any non-background sampled content beyond a
/// tiny epsilon — a few sampled text-chrome pixels — passes, so the
/// capture ladder returns the photo instead of escalating to a failing
/// region capture. Sampling is denser (~180px grid) so sparse strokes
/// are hit. False positives only cost the focus+retry/region fallback.
pub(crate) fn bgra_looks_blank(bgra: &[u8], width: u32, height: u32) -> bool {
    if width == 0 || height == 0 || bgra.is_empty() {
        return true;
    }
    let step_x = (width / 180).max(1);
    let step_y = (height / 180).max(1);
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    let mut sampled = 0usize;
    let mut y = 0;
    while y < height {
        let mut x = 0;
        while x < width {
            let i = ((y as usize) * (width as usize) + (x as usize)) * 4;
            if i + 2 < bgra.len() {
                let key = [bgra[i], bgra[i + 1], bgra[i + 2]];
                *counts.entry(key).or_default() += 1;
                sampled += 1;
            }
            x += step_x;
        }
        y += step_y;
    }
    if sampled == 0 {
        return true;
    }
    let dominant = counts.values().copied().max().unwrap_or(0);
    let non_dominant = sampled - dominant;
    // Blank = essentially no sampled content beyond the dominant color:
    // at most a couple of stray samples (and never more than ~0.05%).
    let epsilon = (sampled / 2000).max(2);
    counts.len() <= 4 && non_dominant <= epsilon
}

pub(crate) fn capture_window_png(window_id: u64) -> Result<CapturedPhoto, String> {
    use crate::platform::traits::{backend, Capture};
    Capture::capture_window_png(backend(), window_id)
}

pub(crate) fn crop_bgra_frame(
    frame: &crate::platform::capture_dxgi::CapturedFrame,
    rect: (i32, i32, i32, i32),
) -> Option<(u32, u32, Vec<u8>)> {
    let (mx, my, _, _) = frame.monitor;
    let left = (rect.0 - mx).max(0).min(frame.width as i32);
    let top = (rect.1 - my).max(0).min(frame.height as i32);
    let right = (rect.2 - mx).max(0).min(frame.width as i32);
    let bottom = (rect.3 - my).max(0).min(frame.height as i32);
    if right <= left || bottom <= top {
        return None;
    }
    let width = (right - left) as u32;
    let height = (bottom - top) as u32;
    let source_stride = frame.width as usize * 4;
    let expected = source_stride.checked_mul(frame.height as usize)?;
    if frame.bgra.len() < expected {
        return None;
    }
    let row_bytes = width as usize * 4;
    let mut out = vec![0u8; row_bytes * height as usize];
    for row in 0..height as usize {
        let source_offset = (top as usize + row) * source_stride + left as usize * 4;
        let source_end = source_offset.checked_add(row_bytes)?;
        let destination_offset = row * row_bytes;
        out[destination_offset..destination_offset + row_bytes]
            .copy_from_slice(frame.bgra.get(source_offset..source_end)?);
    }
    Some((width, height, out))
}

/// Physical rect of the monitor holding `hwnd`, or `None` when it
/// cannot be resolved.
#[cfg(windows)]
fn window_monitor_rect(hwnd: windows_sys::Win32::Foundation::HWND) -> Option<(i32, i32, u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    if unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            &mut info,
        )
    } == 0
    {
        return None;
    }
    let rect = info.rcMonitor;
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    (width > 0 && height > 0).then_some((rect.left, rect.top, width as u32, height as u32))
}

/// True when a cropped window frame is smaller than the window rect,
/// i.e. the crop was clamped at a monitor edge.
pub(crate) fn crop_was_clamped(
    window_rect: (i32, i32, i32, i32),
    cropped_width: u32,
    cropped_height: u32,
) -> bool {
    let window_width = window_rect.2.saturating_sub(window_rect.0).max(0) as u32;
    let window_height = window_rect.3.saturating_sub(window_rect.1).max(0) as u32;
    cropped_width != window_width || cropped_height != window_height
}

/// Fast foreground-window capture via prewarmed DXGI + WIC JPEG. Background
/// and occluded windows keep using PrintWindow so hidden content still works.
#[cfg(windows)]
pub(crate) fn windows_capture_window_fast(window_id: u64) -> Result<CapturedPhoto, String> {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, IsIconic, IsWindow,
    };
    with_overlay_protected(|| {
        let hwnd = window_id as isize as HWND;
        let foreground = unsafe { GetForegroundWindow() };
        if foreground == hwnd {
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            let valid = unsafe {
                IsWindow(hwnd) != 0 && IsIconic(hwnd) == 0 && GetWindowRect(hwnd, &mut rect) != 0
            };
            if valid {
                // Capture the window's own monitor, not the selected one.
                if let Some(monitor) = window_monitor_rect(hwnd) {
                    if let Ok(frame) =
                        crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor))
                    {
                        let window_rect = (rect.left, rect.top, rect.right, rect.bottom);
                        if let Some((width, height, bgra)) =
                            crop_bgra_frame(&frame, window_rect)
                        {
                            let region_fallback = crop_was_clamped(window_rect, width, height);
                            let (photo_width, photo_height, small_bgra) =
                                crate::platform::capture_dxgi::downscale_bgra_capped_bgra(
                                    width,
                                    height,
                                    &bgra,
                                    FRAME_MAX_WIDTH,
                                    FRAME_MAX_HEIGHT,
                                );
                            if let Ok(jpeg) = crate::platform::capture_dxgi::jpeg_encode_bgra(
                                &small_bgra,
                                photo_width,
                                photo_height,
                            ) {
                                if jpeg.len() <= MAX_PHOTO_PNG_BYTES {
                                    // Contrast ink reads from the full
                                    // monitor frame, not the window crop.
                                    let (recent_w, recent_h, recent_bgra) =
                                        crate::platform::capture_dxgi::downscale_bgra_capped_bgra(
                                            frame.width,
                                            frame.height,
                                            &frame.bgra,
                                            FRAME_MAX_WIDTH,
                                            FRAME_MAX_HEIGHT,
                                        );
                                    store_recent_frame(
                                        frame.monitor,
                                        recent_w,
                                        recent_h,
                                        recent_bgra,
                                    );
                                    return Ok(CapturedPhoto {
                                        png: jpeg,
                                        mime: "image/jpeg",
                                        width: photo_width,
                                        height: photo_height,
                                        region_fallback,
                                        grid_drawn: false,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        windows_capture_window_png(window_id)
    })
}

pub(crate) fn capture_window_fast(window_id: u64) -> Result<CapturedPhoto, String> {
    use crate::platform::traits::{backend, Capture};
    Capture::capture_window_fast(backend(), window_id)
}

/// Intersect two `(x, y, width, height)` regions. Returns the intersection
/// as `(x, y, width, height)`, or `None` when either region is empty or
/// they do not overlap.
pub(crate) fn clamp_region(
    rect: (i32, i32, i32, i32),
    screen: (i32, i32, i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (x, y, width, height) = rect;
    let (screen_x, screen_y, screen_width, screen_height) = screen;
    if width <= 0 || height <= 0 || screen_width <= 0 || screen_height <= 0 {
        return None;
    }
    let left = i64::from(x.max(screen_x));
    let top = i64::from(y.max(screen_y));
    let right = i64::from(x)
        .saturating_add(i64::from(width))
        .min(i64::from(screen_x).saturating_add(i64::from(screen_width)));
    let bottom = i64::from(y)
        .saturating_add(i64::from(height))
        .min(i64::from(screen_y).saturating_add(i64::from(screen_height)));
    if right <= left || bottom <= top {
        return None;
    }
    Some((
        left as i32,
        top as i32,
        (right - left) as i32,
        (bottom - top) as i32,
    ))
}

/// Capture the screen region covered by a window as a PNG photo. Fallback
/// for windows (e.g. UWP `ApplicationFrameHost`) where `PrintWindow`
/// fails or blanks: copies the on-screen part of the window rect from
/// the screen, so occluding windows can appear in the photo.
#[cfg(windows)]
pub(crate) fn windows_capture_window_region_png(hwnd: usize) -> Result<CapturedPhoto, String> {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, GetWindowRect, IsWindow, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };

    let hwnd = hwnd as isize as HWND;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let (region_x, region_y, width, height) = unsafe {
        if IsWindow(hwnd) == 0 {
            return Err("target window no longer exists".into());
        }
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return Err("target window has no visible area".into());
        }
        // Virtual-screen metrics: GetWindowRect uses virtual coordinates,
        // which are negative when a secondary monitor sits left/above the
        // primary. Clamping to the primary screen wrongly rejects those.
        let region = clamp_region(
            (
                rect.left,
                rect.top,
                rect.right.saturating_sub(rect.left),
                rect.bottom.saturating_sub(rect.top),
            ),
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            ),
        )
        .ok_or("target window has no visible area")?;
        if region.2 > MAX_WIDTH || region.3 > MAX_HEIGHT {
            return Err("target window too large to capture".into());
        }
        region
    };
    windows_capture_screen_region_png(region_x, region_y, width, height)
}

/// Whole virtual desktop `(x, y, width, height)` in physical pixels
/// (origin negative when a secondary monitor sits left/above).
#[cfg(windows)]
pub(crate) fn windows_virtual_screen_rect() -> (i32, i32, i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

pub(crate) fn virtual_screen_rect() -> (i32, i32, i32, i32) {
    use crate::platform::traits::{backend, Capture};
    Capture::virtual_screen_rect(backend())
}

/// Names what a full-desktop photo shows; with several monitors it says where the primary one sits, so the model keeps them apart.
pub(crate) fn desktop_photo_subject() -> String {
    #[cfg(windows)]
    let monitors = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows_sys::Win32::UI::WindowsAndMessaging::SM_CMONITORS,
        )
    };
    #[cfg(not(windows))]
    let monitors = 1;
    let (x, y, width, height) = virtual_screen_rect();
    desktop_subject(monitors, x, y, width, height)
}

fn desktop_subject(monitors: i32, x: i32, y: i32, width: i32, height: i32) -> String {
    if monitors <= 1 || width <= 0 || height <= 0 {
        return "the entire desktop".into();
    }
    let primary_x = (-x).clamp(0, width) * 1000 / width;
    let primary_y = (-y).clamp(0, height) * 1000 / height;
    format!("the entire desktop: {monitors} monitors combined in one image; the primary monitor starts at x {primary_x}, y {primary_y}, each monitor shows different windows")
}

/// Pure: normalized (0..1000) bounds of the primary monitor inside the virtual desktop: (x1, y1, x2, y2).
fn primary_monitor_span(
    monitors: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    primary_width: i32,
    primary_height: i32,
) -> Option<(u32, u32, u32, u32)> {
    if monitors <= 1 || width <= 0 || height <= 0 || primary_width <= 0 || primary_height <= 0 {
        return None;
    }
    let norm = |value: i32, origin: i32, span: i32| {
        (((value - origin) as f64 / f64::from(span)) * 1000.0).round().clamp(0.0, 1000.0) as u32
    };
    Some((norm(0, x, width), norm(0, y, height), norm(primary_width, x, width), norm(primary_height, y, height)))
}

pub(crate) fn primary_monitor_side(span: (u32, u32, u32, u32)) -> &'static str {
    let (x1, y1, x2, y2) = span;
    if x1 >= 500 {
        "right"
    } else if x2 <= 500 {
        "left"
    } else if y1 >= 500 {
        "bottom"
    } else if y2 <= 500 {
        "top"
    } else {
        "center"
    }
}

#[cfg(windows)]
pub(crate) fn primary_monitor_span_on_desktop() -> Option<(u32, u32, u32, u32)> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CMONITORS, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };
    unsafe {
        primary_monitor_span(
            GetSystemMetrics(SM_CMONITORS),
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
        )
    }
}

#[cfg(not(windows))]
pub(crate) fn primary_monitor_span_on_desktop() -> Option<(u32, u32, u32, u32)> {
    None
}

fn grid_hint_text(grid_drawn: bool, has_primary_outline: bool) -> String {
    if !grid_drawn {
        return String::new();
    }
    let mut hint = " Faint green lines mark every 100 units; labels along the top and left mark hundreds.".to_owned();
    if has_primary_outline {
        hint.push_str(" The primary monitor is outlined in cyan.");
    }
    hint
}

/// Coordinate note that accompanies every full-desktop photo sent to the model.
pub(crate) fn desktop_aim_hint(grid_drawn: bool) -> String {
    let span = primary_monitor_span_on_desktop();
    let primary = span
        .map(|span| {
            format!(
                " The primary (main) monitor is the {} monitor, covering x {}..{}, y {}..{}.",
                primary_monitor_side(span),
                span.0,
                span.2,
                span.1,
                span.3
            )
        })
        .unwrap_or_default();
    let grid = grid_hint_text(grid_drawn, span.is_some());
    format!(
        "Positions are 0 to 1000 across the whole photo (0,0 top-left, 1000,1000 bottom-right; x and y span all monitors, not one monitor). The photo shows {}.{primary}{grid}",
        desktop_photo_subject()
    )
}

/// Blend one RGB color into an RGBA buffer pixel.
fn blend_pixel(rgba: &mut [u8], index: usize, color: [u8; 3], alpha: f32) {
    if index + 2 >= rgba.len() {
        return;
    }
    for (channel, value) in color.iter().enumerate() {
        let base = f32::from(rgba[index + channel]);
        rgba[index + channel] = (base * (1.0 - alpha) + f32::from(*value) * alpha).round() as u8;
    }
}

const GRID_DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// Draw one short numeric label in the 3x5 digit font, scaled 2x, on a dark backing.
fn draw_label(rgba: &mut [u8], width: u32, height: u32, x: u32, y: u32, text: &str) {
    const SCALE: u32 = 2;
    const GLYPH: u32 = 3 * SCALE;
    const GAP: u32 = 2;
    let characters = text.chars().count() as u32;
    let text_width = characters * GLYPH + characters.saturating_sub(1) * GAP;
    let box_width = text_width + 4;
    let box_height = 5 * SCALE + 4;
    for row in 0..box_height.min(height.saturating_sub(y)) {
        for column in 0..box_width.min(width.saturating_sub(x)) {
            let index = (((y + row) * width + x + column) * 4) as usize;
            blend_pixel(rgba, index, [0, 0, 0], 0.65);
        }
    }
    for (position, character) in text.chars().enumerate() {
        let Some(digit) = character.to_digit(10).map(|d| d as usize) else { continue };
        let glyph_x = x + 2 + position as u32 * (GLYPH + GAP);
        for (row, bits) in GRID_DIGITS[digit].iter().enumerate() {
            for column in 0..3u32 {
                if (bits & (1 << (2 - column))) == 0 {
                    continue;
                }
                for dy in 0..SCALE {
                    for dx in 0..SCALE {
                        let px = glyph_x + column * SCALE + dx;
                        let py = y + 2 + row as u32 * SCALE + dy;
                        if px < width && py < height {
                            let index = ((py * width + px) * 4) as usize;
                            blend_pixel(rgba, index, [255, 255, 255], 0.95);
                        }
                    }
                }
            }
        }
    }
}

/// Overlay a faint 10x10 coordinate grid (lines every 100 of 0..1000, labels every 200) on a downscaled desktop
/// photo; when a primary-monitor span is supplied, outline the main monitor in cyan.
pub(crate) fn draw_desktop_grid(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    primary_span: Option<(u32, u32, u32, u32)>,
) {
    if width < 2 || height < 2 || rgba.len() < (width as usize) * (height as usize) * 4 {
        return;
    }
    let span_x = width - 1;
    let span_y = height - 1;
    let line = [0, 180, 80];
    for tick in 1..10u32 {
        let x = ((tick * span_x) / 10).min(span_x);
        for y in 0..height {
            let index = ((y * width + x) * 4) as usize;
            blend_pixel(rgba, index, line, 0.5);
        }
        let y = ((tick * span_y) / 10).min(span_y);
        for x in 0..width {
            let index = ((y * width + x) * 4) as usize;
            blend_pixel(rgba, index, line, 0.5);
        }
    }
    if let Some((x1, y1, x2, y2)) = primary_span {
        let px = |value: u32, span: u32| ((u64::from(value.min(1000)) * u64::from(span)) / 1000) as u32;
        let left = px(x1, span_x);
        let right = px(x2, span_x);
        let top = px(y1, span_y);
        let bottom = px(y2, span_y);
        let border = [0, 210, 255];
        for thickness in 0..2u32 {
            for x in left..=right {
                for y in [top.saturating_add(thickness), bottom.saturating_sub(thickness)] {
                    let index = ((y.min(height - 1) * width + x.min(width - 1)) * 4) as usize;
                    blend_pixel(rgba, index, border, 0.8);
                }
            }
            for y in top..=bottom {
                for x in [left.saturating_add(thickness), right.saturating_sub(thickness)] {
                    let index = ((y.min(height - 1) * width + x.min(width - 1)) * 4) as usize;
                    blend_pixel(rgba, index, border, 0.8);
                }
            }
        }
    }
    for tick in [200u32, 400, 600, 800] {
        let text = tick.to_string();
        let x = ((tick * span_x) / 1000).min(span_x);
        let y = ((tick * span_y) / 1000).min(span_y);
        draw_label(rgba, width, height, (x + 2).min(width - 1), 2, &text);
        draw_label(rgba, width, height, 2, (y + 2).min(height - 1), &text);
    }
}

/// Capture the entire virtual desktop (all monitors) as a PNG photo.
#[cfg(windows)]
pub(crate) fn windows_capture_desktop_png() -> Result<CapturedPhoto, String> {
    with_overlay_protected(|| {
        let (x, y, width, height) = windows_virtual_screen_rect();
        capture_screen_region_png_with(x, y, width, height, true)
    })
}

pub(crate) fn capture_desktop_png() -> Result<CapturedPhoto, String> {
    use crate::platform::traits::{backend, Capture};
    Capture::capture_desktop_png(backend())
}

/// Capture an explicit virtual-screen region as a PNG photo. Shared body
/// for the window-region fallback and full-desktop photos.
#[cfg(windows)]
pub(crate) fn windows_capture_screen_region_png(
    region_x: i32,
    region_y: i32,
    width: i32,
    height: i32,
) -> Result<CapturedPhoto, String> {
    capture_screen_region_png_with(region_x, region_y, width, height, false)
}

pub(crate) fn capture_screen_region_png(
    region_x: i32,
    region_y: i32,
    width: i32,
    height: i32,
) -> Result<CapturedPhoto, String> {
    use crate::platform::traits::{backend, Capture};
    Capture::capture_screen_region_png(backend(), region_x, region_y, width, height)
}

#[cfg(windows)]
fn capture_screen_region_png_with(
    region_x: i32,
    region_y: i32,
    width: i32,
    height: i32,
    grid: bool,
) -> Result<CapturedPhoto, String> {
    use std::ffi::c_void;
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HGDIOBJ,
        RGBQUAD, SRCCOPY,
    };
    if width <= 0 || height <= 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
        return Err("screen region has no visible area".into());
    }

    let mut screen_dc = std::ptr::null_mut();
    let mut mem_dc = std::ptr::null_mut();
    let mut bitmap = std::ptr::null_mut();
    let mut old_object: HGDIOBJ = std::ptr::null_mut();
    let result: Result<CapturedPhoto, String> = (|| {
        unsafe {
            screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err("screen capture failed".into());
            }
            mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                return Err("screen capture failed".into());
            }
            bitmap = CreateCompatibleBitmap(screen_dc, width, height);
            if bitmap.is_null() {
                return Err("screen capture failed".into());
            }
            old_object = SelectObject(mem_dc, bitmap);
            if old_object.is_null() || old_object as isize == -1 {
                return Err("screen capture failed".into());
            }
            if BitBlt(
                mem_dc, 0, 0, width, height, screen_dc, region_x, region_y, SRCCOPY,
            ) == 0
            {
                return Err("screen capture failed".into());
            }
            let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // Negative height: top-down rows, matching PNG order.
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [RGBQUAD {
                    rgbBlue: 0,
                    rgbGreen: 0,
                    rgbRed: 0,
                    rgbReserved: 0,
                }; 1],
            };
            let lines = GetDIBits(
                mem_dc,
                bitmap,
                0,
                height as u32,
                bgra.as_mut_ptr() as *mut c_void,
                &mut info,
                DIB_RGB_COLORS,
            );
            if lines != height {
                return Err("screen capture failed".into());
            }
            paint_out_charlie(&mut bgra, width as u32, height as u32, (region_x, region_y));
            // Same blank check as the PrintWindow path:
            // a solid-color region capture (occluded/unrestored window)
            // must fail honestly instead of being reported as a photo
            // of a blank window.
            if bgra_looks_blank(&bgra, width as u32, height as u32) {
                return Err("screen capture returned a blank image".into());
            }
            if grid {
                if let Some(monitor) = crate::platform::monitors::active_monitor_rect() {
                    let (mx, my, _, _) = monitor;
                    let left = (mx - region_x).clamp(0, width);
                    let top = (my - region_y).clamp(0, height);
                    let right = (mx + monitor.2 as i32 - region_x).clamp(0, width);
                    let bottom = (my + monitor.3 as i32 - region_y).clamp(0, height);
                    if right > left && bottom > top {
                        let crop_w = (right - left) as u32;
                        let crop_h = (bottom - top) as u32;
                        let source_stride = width as usize * 4;
                        let row_bytes = crop_w as usize * 4;
                        let mut crop = vec![0u8; row_bytes * crop_h as usize];
                        for row in 0..crop_h as usize {
                            let from = (top as usize + row) * source_stride + left as usize * 4;
                            crop[row * row_bytes..(row + 1) * row_bytes]
                                .copy_from_slice(&bgra[from..from + row_bytes]);
                        }
                        let (recent_w, recent_h, small) =
                            crate::platform::capture_dxgi::downscale_bgra_capped_bgra(
                                crop_w,
                                crop_h,
                                &crop,
                                FRAME_MAX_WIDTH,
                                FRAME_MAX_HEIGHT,
                            );
                        store_recent_frame(monitor, recent_w, recent_h, small);
                    }
                }
            }
            let (photo_width, photo_height, mut rgba) =
                downscale_bgra(width as u32, height as u32, &bgra);
            let plain_rgba = if grid { Some(rgba.clone()) } else { None };
            if grid {
                draw_desktop_grid(
                    &mut rgba,
                    photo_width,
                    photo_height,
                    primary_monitor_span_on_desktop(),
                );
            }
            // JPEG first (far smaller for photos); PNG remains the
            // fallback when WIC fails or the JPEG somehow exceeds the cap.
            if let Ok(jpeg) =
                crate::platform::capture_dxgi::jpeg_encode_rgba(&rgba, photo_width, photo_height)
            {
                if jpeg.len() <= MAX_PHOTO_PNG_BYTES {
                    return Ok(CapturedPhoto {
                        png: jpeg,
                        mime: "image/jpeg",
                        width: photo_width,
                        height: photo_height,
                        region_fallback: true,
                        grid_drawn: grid,
                    });
                }
            }
            let mut png = png_encode(&rgba, photo_width, photo_height);
            let mut grid_drawn = grid;
            if png.len() > MAX_PHOTO_PNG_BYTES {
                // The grid must never turn a sendable desktop photo into a capture failure.
                if let Some(plain) = plain_rgba {
                    png = png_encode(&plain, photo_width, photo_height);
                    grid_drawn = false;
                }
            }
            if png.len() > MAX_PHOTO_PNG_BYTES {
                return Err("captured photo too large to send".into());
            }
            Ok(CapturedPhoto {
                png,
                mime: "image/png",
                width: photo_width,
                height: photo_height,
                region_fallback: true,
                grid_drawn,
            })
        }
    })();
    unsafe {
        if !mem_dc.is_null() && !old_object.is_null() {
            SelectObject(mem_dc, old_object);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !mem_dc.is_null() {
            DeleteDC(mem_dc);
        }
        if !screen_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
        }
    }
    result
}

pub(crate) fn capture_window_region_png(hwnd: usize) -> Result<CapturedPhoto, String> {
    use crate::platform::traits::{backend, Capture};
    Capture::capture_window_region_png(backend(), hwnd)
}

/// Raw GDI capture of one screen region as top-down BGRA. No overlay
/// protection is applied; callers that need it wrap with
/// [`with_overlay_protected`].
#[cfg(windows)]
fn capture_region_bgra_gdi(x: i32, y: i32, width: i32, height: i32) -> Result<Vec<u8>, String> {
    use std::ffi::c_void;
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HGDIOBJ,
        RGBQUAD, SRCCOPY,
    };
    if width <= 0 || height <= 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
        return Err("screen capture failed".into());
    }
    let mut screen_dc = std::ptr::null_mut();
    let mut mem_dc = std::ptr::null_mut();
    let mut bitmap = std::ptr::null_mut();
    let mut old_object: HGDIOBJ = std::ptr::null_mut();
    let result: Result<Vec<u8>, String> = (|| {
        unsafe {
            screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                return Err("screen capture failed".into());
            }
            mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc.is_null() {
                return Err("screen capture failed".into());
            }
            bitmap = CreateCompatibleBitmap(screen_dc, width, height);
            if bitmap.is_null() {
                return Err("screen capture failed".into());
            }
            old_object = SelectObject(mem_dc, bitmap);
            if old_object.is_null() || old_object as isize == -1 {
                return Err("screen capture failed".into());
            }
            if BitBlt(mem_dc, 0, 0, width, height, screen_dc, x, y, SRCCOPY) == 0 {
                return Err("screen capture failed".into());
            }
            let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // Negative height: top-down rows.
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [RGBQUAD {
                    rgbBlue: 0,
                    rgbGreen: 0,
                    rgbRed: 0,
                    rgbReserved: 0,
                }; 1],
            };
            let lines = GetDIBits(
                mem_dc,
                bitmap,
                0,
                height as u32,
                bgra.as_mut_ptr() as *mut c_void,
                &mut info,
                DIB_RGB_COLORS,
            );
            if lines != height {
                return Err("screen capture failed".into());
            }
            paint_out_charlie(&mut bgra, width as u32, height as u32, (x, y));
            Ok(bgra)
        }
    })();
    unsafe {
        if !mem_dc.is_null() && !old_object.is_null() {
            SelectObject(mem_dc, old_object);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !mem_dc.is_null() {
            DeleteDC(mem_dc);
        }
        if !screen_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
        }
    }
    result
}

/// Raw GDI capture of one monitor as a [`crate::platform::capture_dxgi::CapturedFrame`].
/// `monitor` is `(x, y, width, height)` in virtual-screen pixels; `None`
/// captures the monitor holding the foreground window. A rect that is
/// not on a present monitor is an error, never a different monitor.
/// No overlay protection is applied here.
#[cfg(windows)]
pub(crate) fn capture_monitor_bgra_gdi(
    monitor: Option<(i32, i32, u32, u32)>,
) -> Result<crate::platform::capture_dxgi::CapturedFrame, String> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, MONITORINFO,
        MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let rect = match monitor {
        Some(rect) => {
            let (x, y, width, height) = rect;
            if width == 0 || height == 0 {
                return Err("monitor rect has no visible area".into());
            }
            let right = (x as i64 + width.min(i32::MAX as u32) as i64).min(i64::from(i32::MAX));
            let bottom = (y as i64 + height.min(i32::MAX as u32) as i64).min(i64::from(i32::MAX));
            let center_x = ((x as i64 + right) / 2) as i32;
            let center_y = ((y as i64 + bottom) / 2) as i32;
            let center_rect = RECT {
                left: center_x,
                top: center_y,
                right: center_x,
                bottom: center_y,
            };
            if unsafe { MonitorFromRect(&center_rect, MONITOR_DEFAULTTONULL) }.is_null() {
                return Err(format!("monitor rect {rect:?} is not present"));
            }
            rect
        }
        None => {
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..unsafe { std::mem::zeroed() }
            };
            if unsafe {
                GetMonitorInfoW(
                    MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY),
                    &mut info,
                )
            } == 0
            {
                return Err("screen capture failed".into());
            }
            let r = info.rcMonitor;
            let width = r.right.saturating_sub(r.left);
            let height = r.bottom.saturating_sub(r.top);
            if width <= 0 || height <= 0 {
                return Err("screen capture failed".into());
            }
            (r.left, r.top, width as u32, height as u32)
        }
    };
    let (x, y, width, height) = rect;
    let width_i32 = i32::try_from(width).map_err(|_| "monitor too large to capture".to_string())?;
    let height_i32 =
        i32::try_from(height).map_err(|_| "monitor too large to capture".to_string())?;
    let bgra = capture_region_bgra_gdi(x, y, width_i32, height_i32)?;
    Ok(crate::platform::capture_dxgi::CapturedFrame {
        bgra,
        width,
        height,
        monitor: rect,
    })
}

#[cfg(not(windows))]
pub(crate) fn capture_monitor_bgra_gdi(
    _monitor: Option<(i32, i32, u32, u32)>,
) -> Result<crate::platform::capture_dxgi::CapturedFrame, String> {
    Err("screen capture is unavailable on this platform".into())
}

/// Capture the monitor holding the foreground window (the owner's work) as a capped PNG frame for continuous watching.
/// Read-only GDI snapshot like the photo path; bytes are never persisted.
/// A frame over the byte cap is retried once at the smaller ladder rung.
#[cfg(windows)]
fn capture_active_monitor_png_inner() -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let mut monitor = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..unsafe { std::mem::zeroed() } };
    if unsafe { GetMonitorInfoW(MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY), &mut monitor) } == 0 {
        return Err("screen capture failed".into());
    }
    let (left, top) = (monitor.rcMonitor.left, monitor.rcMonitor.top);
    let width = monitor.rcMonitor.right - left;
    let height = monitor.rcMonitor.bottom - top;
    if width <= 0 || height <= 0 || width > MAX_WIDTH || height > MAX_HEIGHT {
        return Err("screen capture failed".into());
    }

    let bgra = capture_region_bgra_gdi(left, top, width, height)?;
    let mut dims = (FRAME_MAX_WIDTH, FRAME_MAX_HEIGHT);
    loop {
        let (frame_width, frame_height, small_bgra) =
            crate::platform::capture_dxgi::downscale_bgra_capped_bgra(
                width as u32,
                height as u32,
                &bgra,
                dims.0,
                dims.1,
            );
        let png = png_encode(&bgra_to_rgba(&small_bgra), frame_width, frame_height);
        if png.len() <= FRAME_MAX_PNG_BYTES {
            store_recent_frame(
                (left, top, width.max(1) as u32, height.max(1) as u32),
                frame_width,
                frame_height,
                small_bgra,
            );
            return Ok(png);
        }
        match frame_retry_dims(dims.0, dims.1) {
            Some(next) => dims = next,
            None => return Err("screen frame too large".into()),
        }
    }
}

#[cfg(windows)]
fn capture_monitor_frame_inner(monitor: Option<(i32, i32, u32, u32)>) -> Result<(Vec<u8>, &'static str), String> {
    capture_with_frame(monitor).map(|(bytes, mime, _)| (bytes, mime))
}

/// Live upload cap: 960x540 keeps text legible while cutting frame bytes and signature work from 1280x720.
const LIVE_FRAME_MAX_WIDTH: u32 = 960;
const LIVE_FRAME_MAX_HEIGHT: u32 = 540;

fn observation_from_frame(frame: crate::platform::capture_dxgi::CapturedFrame) -> Option<crate::platform::capture_dxgi::CapturedFrame> {
    let (width, height, bgra) = crate::platform::capture_dxgi::downscale_bgra_capped_bgra(
        frame.width,
        frame.height,
        &frame.bgra,
        LIVE_FRAME_MAX_WIDTH,
        LIVE_FRAME_MAX_HEIGHT,
    );
    (width > 0 && height > 0).then(|| crate::platform::capture_dxgi::CapturedFrame { bgra, width, height, monitor: frame.monitor })
}

/// Capture the monitor for a live observation at the live size cap without JPEG encoding or OCR.
pub(crate) fn capture_monitor_observation(monitor: (i32, i32, u32, u32)) -> Option<crate::platform::capture_dxgi::CapturedFrame> {
    with_overlay_protected(|| {
        let frame = crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor)).ok()?;
        observation_from_frame(frame)
    })
}

/// Capture a new live observation only when the platform delivered a new frame; `Ok(None)` skips static-screen work.
pub(crate) fn capture_monitor_observation_if_new(monitor: (i32, i32, u32, u32)) -> Result<Option<crate::platform::capture_dxgi::CapturedFrame>, String> {
    #[cfg(windows)]
    {
        with_overlay_protected(|| {
            let frame = crate::platform::capture_dxgi::windows_capture_monitor_bgra_if_new(Some(monitor))?;
            Ok(frame.and_then(observation_from_frame))
        })
    }
    #[cfg(not(windows))]
    {
        let frame = crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor))?;
        Ok(observation_from_frame(frame))
    }
}

/// Encode an observation as JPEG under the live byte cap, shrinking when needed and keeping it for contrast ink.
pub(crate) fn encode_observation_jpeg(frame: crate::platform::capture_dxgi::CapturedFrame) -> Option<Vec<u8>> {
    let monitor = frame.monitor;
    let mut width = frame.width;
    let mut height = frame.height;
    let mut pixels = frame.bgra;
    loop {
        if let Ok(jpeg) = crate::platform::capture_dxgi::jpeg_encode_bgra(&pixels, width, height) {
            if jpeg.len() <= FRAME_MAX_PNG_BYTES {
                store_recent_frame(monitor, width, height, pixels);
                return Some(jpeg);
            }
        }
        let (next_width, next_height) = frame_retry_dims(width, height)?;
        let (scaled_width, scaled_height, scaled) =
            crate::platform::capture_dxgi::downscale_bgra_capped_bgra(width, height, &pixels, next_width, next_height);
        if scaled_width == 0 || scaled_height == 0 {
            return None;
        }
        pixels = scaled;
        width = scaled_width;
        height = scaled_height;
    }
}

/// Capture the screenshot sent with a question, plus the full-size frame it came from (none for the PNG fallback).
#[cfg(windows)]
pub(crate) fn windows_capture_question(monitor: (i32, i32, u32, u32)) -> Result<(Vec<u8>, &'static str, Option<crate::platform::capture_dxgi::CapturedFrame>), String> {
    with_overlay_protected(|| capture_with_frame(Some(monitor)))
}

pub(crate) fn capture_question(monitor: (i32, i32, u32, u32)) -> Result<(Vec<u8>, &'static str, Option<crate::platform::capture_dxgi::CapturedFrame>), String> {
    use crate::platform::traits::{backend, Capture};
    Capture::capture_question(backend(), monitor)
}

#[cfg(windows)]
fn capture_with_frame(monitor: Option<(i32, i32, u32, u32)>) -> Result<(Vec<u8>, &'static str, Option<crate::platform::capture_dxgi::CapturedFrame>), String> {
    if let Ok(frame) = crate::platform::capture_dxgi::capture_monitor_bgra(monitor) {
        let mut dims = (FRAME_MAX_WIDTH, FRAME_MAX_HEIGHT);
        loop {
            let (frame_width, frame_height, small_bgra) =
                crate::platform::capture_dxgi::downscale_bgra_capped_bgra(
                    frame.width,
                    frame.height,
                    &frame.bgra,
                    dims.0,
                    dims.1,
                );
            if frame_width == 0 || frame_height == 0 {
                break;
            }
            if let Ok(jpeg) =
                crate::platform::capture_dxgi::jpeg_encode_bgra(&small_bgra, frame_width, frame_height)
            {
                if jpeg.len() <= FRAME_MAX_PNG_BYTES {
                    let ocr_frame = crate::platform::capture_dxgi::CapturedFrame {
                        bgra: small_bgra.clone(),
                        width: frame_width,
                        height: frame_height,
                        monitor: frame.monitor,
                    };
                    store_recent_frame(frame.monitor, frame_width, frame_height, small_bgra);
                    return Ok((jpeg, "image/jpeg", Some(ocr_frame)));
                }
            }
            match frame_retry_dims(dims.0, dims.1) {
                Some(next) => dims = next,
                None => break,
            }
        }
    }
    capture_active_monitor_png_inner().map(|png| (png, "image/png", None))
}

/// One monitor (physical x, y, width, height) as `(bytes, mime)`, the same way as the active one.
#[cfg(windows)]
pub(crate) fn windows_capture_monitor_frame(monitor: (i32, i32, u32, u32)) -> Result<(Vec<u8>, &'static str), String> {
    with_overlay_protected(|| capture_monitor_frame_inner(Some(monitor)))
}

pub(crate) fn capture_monitor_frame(monitor: (i32, i32, u32, u32)) -> Result<(Vec<u8>, &'static str), String> {
    use crate::platform::traits::{backend, Capture};
    Capture::capture_monitor_frame(backend(), monitor)
}

/// Next smaller frame cap after an oversized encode: 1280x720 -> 960x540 ->
/// 640x360 -> 480x270 -> None (no further retry).
pub(crate) fn frame_retry_dims(width: u32, height: u32) -> Option<(u32, u32)> {
    if width > 960 || height > 540 {
        Some((960, 540))
    } else if width > 640 || height > 360 {
        Some((640, 360))
    } else if width > 480 || height > 270 {
        Some((480, 270))
    } else {
        None
    }
}

/// Convert a top-down BGRA buffer to RGBA, area-average downscaling to
/// fit 1600x1000 when the source is larger.
pub(crate) fn downscale_bgra(width: u32, height: u32, bgra: &[u8]) -> (u32, u32, Vec<u8>) {
    downscale_bgra_capped(width, height, bgra, MAX_PHOTO_WIDTH, MAX_PHOTO_HEIGHT)
}

/// Like [`downscale_bgra`] with caller-supplied caps, for continuous frames.
pub(crate) fn downscale_bgra_capped(
    width: u32,
    height: u32,
    bgra: &[u8],
    max_width: u32,
    max_height: u32,
) -> (u32, u32, Vec<u8>) {
    if width == 0 || height == 0 {
        return (0, 0, Vec::new());
    }
    let pixel = |x: u32, y: u32, src: &[u8], out: &mut [u8], dst_index: usize| {
        let src_index = ((y as usize) * (width as usize) + (x as usize)) * 4;
        let b = src.get(src_index).copied().unwrap_or(0);
        let g = src.get(src_index + 1).copied().unwrap_or(0);
        let r = src.get(src_index + 2).copied().unwrap_or(0);
        out[dst_index] = r;
        out[dst_index + 1] = g;
        out[dst_index + 2] = b;
        // GDI capture alpha is meaningless; photos are always opaque.
        out[dst_index + 3] = 255;
    };
    if width <= max_width && height <= max_height {
        let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
        for y in 0..height {
            for x in 0..width {
                pixel(x, y, bgra, &mut rgba, ((y * width + x) * 4) as usize);
            }
        }
        return (width, height, rgba);
    }
    let scale = (max_width as f64 / width as f64)
        .min(max_height as f64 / height as f64)
        .min(1.0);
    let out_width = ((width as f64 * scale).floor() as u32).max(1);
    let out_height = ((height as f64 * scale).floor() as u32).max(1);
    // Area average: every source pixel counts, so shrunken text stays legible instead of aliasing.
    let span = |i: u32, limit: u32| {
        let start = ((i as f64 / scale) as u32).min(limit - 1);
        let end = (((i + 1) as f64 / scale) as u32).clamp(start + 1, limit);
        start..end
    };
    let mut rgba = vec![0u8; (out_width as usize) * (out_height as usize) * 4];
    for y in 0..out_height {
        let rows = span(y, height);
        for x in 0..out_width {
            let (mut sum, mut count) = ([0u32; 3], 0u32);
            for sy in rows.clone() {
                for sx in span(x, width) {
                    let i = ((sy as usize) * (width as usize) + (sx as usize)) * 4;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u32::from(bgra.get(i + c).copied().unwrap_or(0));
                    }
                    count += 1;
                }
            }
            let o = ((y * out_width + x) * 4) as usize;
            rgba[o] = (sum[2] / count) as u8;
            rgba[o + 1] = (sum[1] / count) as u8;
            rgba[o + 2] = (sum[0] / count) as u8;
            rgba[o + 3] = 255;
        }
    }
    (out_width, out_height, rgba)
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0usize;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}

fn crc32(data: &[u8]) -> u32 {
    static TABLE: [u32; 256] = crc_table();
    let mut crc = !0u32;
    for &byte in data {
        crc = TABLE[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut signed = Vec::with_capacity(4 + data.len());
    signed.extend_from_slice(kind);
    signed.extend_from_slice(data);
    out.extend_from_slice(&crc32(&signed).to_be_bytes());
}

/// Encode RGBA pixels as a PNG with a zlib-compressed IDAT (flate2,
/// pure-Rust miniz_oxide backend by default).
pub(crate) fn png_encode(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let stride = (width as usize) * 4;
    let mut scanlines = Vec::with_capacity((stride + 1) * (height as usize));
    for y in 0..height as usize {
        scanlines.push(0);
        let start = y * stride;
        scanlines.extend_from_slice(&rgba[start..(start + stride).min(rgba.len())]);
        if start + stride > rgba.len() {
            scanlines.resize(scanlines.len() + (start + stride - rgba.len()), 0);
        }
    }
    let zlib = {
        use std::io::Write;
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder
            .write_all(&scanlines)
            .expect("in-memory PNG compression cannot fail");
        encoder
            .finish()
            .expect("in-memory PNG compression cannot fail")
    };

    let mut png = vec![137u8, 80, 78, 71, 13, 10, 26, 10];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    write_chunk(&mut png, b"IHDR", &ihdr);
    write_chunk(&mut png, b"IDAT", &zlib);
    write_chunk(&mut png, b"IEND", &[]);
    png
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crc32_bitwise(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in data {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    #[test]
    fn png_encode_writes_valid_signature_chunks_crc_and_compressed_zlib() {
        use std::io::Read;
        // BGRA fixture through downscale_bgra: row 0 red, green; row 1 blue
        // with alpha 0 and (10,20,30) with alpha 40 — alpha is forced to 255.
        let bgra: [u8; 16] = [
            0, 0, 255, 255, 0, 255, 0, 255, //
            255, 0, 0, 0, 30, 20, 10, 40,
        ];
        let (w, h, rgba) = downscale_bgra(2, 2, &bgra);
        assert_eq!((w, h), (2, 2));
        let png = png_encode(&rgba, 2, 2);
        assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        let expected_scanlines: Vec<u8> = vec![
            0, 255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 0, 255, 255, 10, 20, 30, 255,
        ];

        let mut offset = 8usize;
        let mut kinds: Vec<[u8; 4]> = Vec::new();
        let mut idat: Vec<u8> = Vec::new();
        while offset < png.len() {
            let len = u32::from_be_bytes(png[offset..offset + 4].try_into().unwrap()) as usize;
            let kind: [u8; 4] = png[offset + 4..offset + 8].try_into().unwrap();
            let data = &png[offset + 8..offset + 8 + len];
            let stored_crc =
                u32::from_be_bytes(png[offset + 8 + len..offset + 12 + len].try_into().unwrap());
            let mut signed = kind.to_vec();
            signed.extend_from_slice(data);
            assert_eq!(stored_crc, crc32_bitwise(&signed), "CRC for {kind:?}");
            if &kind == b"IHDR" {
                assert_eq!(len, 13);
                assert_eq!(u32::from_be_bytes(data[0..4].try_into().unwrap()), 2);
                assert_eq!(u32::from_be_bytes(data[4..8].try_into().unwrap()), 2);
                assert_eq!(&data[8..13], &[8, 6, 0, 0, 0]);
            }
            if &kind == b"IDAT" {
                idat.extend_from_slice(data);
            }
            if &kind == b"IEND" {
                assert_eq!(len, 0);
            }
            kinds.push(kind);
            offset += 12 + len;
        }
        assert_eq!(offset, png.len());
        assert_eq!(kinds, vec![*b"IHDR", *b"IDAT", *b"IEND"]);

        let mut inflated = Vec::new();
        flate2::read::ZlibDecoder::new(&idat[..])
            .read_to_end(&mut inflated)
            .unwrap();
        assert_eq!(inflated, expected_scanlines);
    }

    #[test]
    fn luma_behind_samples_virtual_canvas_box() {
        let black = vec![0u8; 16 * 16 * 4];
        assert_eq!(luma_behind(&black, 16, 16, (0.0, 0.0, 1280.0, 720.0)), Some(0.0));
        let white = vec![255u8; 16 * 16 * 4];
        let luma = luma_behind(&white, 16, 16, (0.0, 0.0, 1280.0, 720.0)).unwrap();
        assert!((luma - 1.0).abs() < 1e-6);
        // Only the top-left quadrant is white; a box in the bottom-right stays black.
        let mut quadrant = vec![0u8; 16 * 16 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let i = (y * 16 + x) * 4;
                quadrant[i] = 255;
                quadrant[i + 1] = 255;
                quadrant[i + 2] = 255;
                quadrant[i + 3] = 255;
            }
        }
        let top = luma_behind(&quadrant, 16, 16, (0.0, 0.0, 640.0, 360.0)).unwrap();
        let bottom = luma_behind(&quadrant, 16, 16, (640.0, 360.0, 640.0, 360.0)).unwrap();
        assert!(top > 0.0 && bottom < top);
        assert_eq!(luma_behind(&quadrant, 0, 16, (0.0, 0.0, 10.0, 10.0)), None);
        assert_eq!(luma_behind(&quadrant, 16, 16, (10.0, 10.0, 0.0, 10.0)), None);
    }

    #[test]
    fn desktop_subject_names_monitor_layout() {
        assert_eq!(desktop_subject(1, 0, 0, 1920, 1080), "the entire desktop");
        assert!(desktop_subject(2, -1920, 0, 3840, 1080)
            .contains("2 monitors combined in one image; the primary monitor starts at x 500, y 0"));
        assert!(desktop_subject(2, 0, 0, 3840, 1080).contains("starts at x 0, y 0"));
        assert!(desktop_subject(2, 0, -1080, 1920, 2160).contains("starts at x 0, y 500"));
        let hint = desktop_aim_hint(true);
        assert!(hint.contains("Positions are 0 to 1000 across the whole photo"), "{hint}");
        assert!(hint.contains("x and y span all monitors"), "{hint}");
        assert!(hint.contains("Faint green lines mark every 100 units"), "{hint}");
        let plain = desktop_aim_hint(false);
        assert!(plain.contains("Positions are 0 to 1000 across the whole photo"), "{plain}");
        assert!(!plain.contains("green lines"), "{plain}");
        assert!(!grid_hint_text(true, false).contains("cyan"), "single monitor has no primary outline");
        assert!(grid_hint_text(true, true).contains("outlined in cyan"));
        let span = primary_monitor_span(2, -1920, 0, 3840, 1080, 1920, 1080).expect("dual span");
        assert_eq!(span, (500, 0, 1000, 1000));
        assert_eq!(primary_monitor_side(span), "right");
        assert_eq!(primary_monitor_side((0, 0, 500, 1000)), "left");
        assert_eq!(primary_monitor_side((0, 500, 1000, 1000)), "bottom");
        assert!(primary_monitor_span(1, 0, 0, 1920, 1080, 1920, 1080).is_none());
    }

    #[test]
    fn desktop_grid_draws_lines_and_labels_within_bounds() {
        let (width, height) = (160u32, 90u32);
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        draw_desktop_grid(&mut rgba, width, height, None);
        let pixel = |x: u32, y: u32| {
            let i = ((y * width + x) * 4) as usize;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        // Grid line at 50% width (tick 5): green blended over black, while a cell interior stays black.
        let line_x = (5 * (width - 1)) / 10;
        assert_eq!(pixel(line_x, 30), [0, 90, 40]);
        assert_eq!(pixel(line_x + 1, 30), [0, 0, 0]);
        let line_y = (5 * (height - 1)) / 10;
        assert_eq!(pixel(30, line_y), [0, 90, 40]);
        // Label backing and glyph pixels near the top-left of the 200 intersection.
        let label_x = (200 * (width - 1)) / 1000 + 2;
        let changed = (0..18).any(|dy| (0..30).any(|dx| pixel(label_x + dx, 2 + dy) != [0, 0, 0]));
        assert!(changed, "label drawn at the 200 grid mark");
        // Primary-monitor outline: cyan border at the left edge of a right-hand primary span.
        let mut bordered = vec![0u8; (width * height * 4) as usize];
        draw_desktop_grid(&mut bordered, width, height, Some((500, 0, 1000, 1000)));
        let i = ((100) * 4) as usize;
        assert_eq!([bordered[i], bordered[i + 1], bordered[i + 2]], [0, 168, 204]);
        // Tiny buffers do not panic.
        let mut tiny = vec![0u8; 4];
        draw_desktop_grid(&mut tiny, 1, 1, Some((0, 0, 1000, 1000)));
    }

    #[test]
    fn downscale_averages_source_pixels_instead_of_sampling_one() {
        // 2x1 BGRA: black, white -> one pixel at half scale must be mid grey, not black or white.
        let bgra = [0, 0, 0, 255, 255, 255, 255, 255];
        let (w, h, rgba) = downscale_bgra_capped(2, 1, &bgra, 1, 1);
        assert_eq!((w, h), (1, 1));
        assert_eq!(rgba, vec![127, 127, 127, 255]);
    }

    #[test]
    fn downscale_bgra_swaps_channels_without_scaling_under_the_cap() {
        // BGRA pixels: (B=1,G=2,R=3,A=0), (B=5,G=6,R=7,A=8). Alpha is
        // always forced to 255 regardless of the captured value.
        let bgra: [u8; 8] = [1, 2, 3, 0, 5, 6, 7, 8];
        let (w, h, rgba) = downscale_bgra(2, 1, &bgra);
        assert_eq!((w, h), (2, 1));
        assert_eq!(rgba, vec![3, 2, 1, 255, 7, 6, 5, 255]);
    }

    #[test]
    fn downscale_bgra_handles_a_single_pixel() {
        let (w, h, rgba) = downscale_bgra(1, 1, &[10, 20, 30, 40]);
        assert_eq!((w, h), (1, 1));
        assert_eq!(rgba, vec![30, 20, 10, 255]);
    }

    #[test]
    fn downscale_bgra_scales_3200x2000_to_1600x1000_by_area_average() {
        let (width, height) = (3200u32, 2000u32);
        let mut bgra = vec![0u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let i = ((y * width + x) * 4) as usize;
                bgra[i] = (x % 251) as u8;
                bgra[i + 1] = (y % 241) as u8;
                bgra[i + 2] = ((x + y) % 239) as u8;
                bgra[i + 3] = 255;
            }
        }
        let (w, h, rgba) = downscale_bgra(width, height, &bgra);
        assert_eq!((w, h), (1600, 1000));
        let dst = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * w + x) * 4) as usize;
            rgba[i..i + 4].try_into().unwrap()
        };
        let src_as_rgba = |x: u32, y: u32| -> [u8; 4] {
            [((x + y) % 239) as u8, (y % 241) as u8, (x % 251) as u8, 255]
        };
        // Scale is exactly 0.5: destination (x, y) averages the 2x2 source block at (2x, 2y).
        let block = |x: u32, y: u32| -> [u8; 4] {
            let mut sum = [0u32; 3];
            for (sx, sy) in [(2 * x, 2 * y), (2 * x + 1, 2 * y), (2 * x, 2 * y + 1), (2 * x + 1, 2 * y + 1)] {
                let p = src_as_rgba(sx, sy);
                for c in 0..3 {
                    sum[c] += u32::from(p[c]);
                }
            }
            [(sum[0] / 4) as u8, (sum[1] / 4) as u8, (sum[2] / 4) as u8, 255]
        };
        for (x, y) in [(0, 0), (1, 1), (800, 500), (1599, 999)] {
            assert_eq!(dst(x, y), block(x, y));
        }
    }

    #[test]
    fn downscale_bgra_capped_limits_frames_to_1280x720_and_keeps_smaller_sizes() {
        let capped = |width: u32, height: u32| {
            let bgra = vec![128u8; (width * height * 4) as usize];
            let (w, h, rgba) =
                downscale_bgra_capped(width, height, &bgra, FRAME_MAX_WIDTH, FRAME_MAX_HEIGHT);
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            (w, h)
        };
        assert_eq!(capped(1920, 1080), (1280, 720));
        assert_eq!(capped(2560, 1440), (1280, 720));
        assert_eq!(capped(800, 600), (800, 600));
    }

    #[test]
    fn clamp_region_keeps_fully_on_screen_rect() {
        assert_eq!(
            clamp_region((100, 50, 800, 600), (0, 0, 1920, 1080)),
            Some((100, 50, 800, 600))
        );
        assert_eq!(
            clamp_region((0, 0, 1920, 1080), (0, 0, 1920, 1080)),
            Some((0, 0, 1920, 1080))
        );
    }

    #[test]
    fn clamp_region_clips_partially_off_screen_rect() {
        // Overhangs right and bottom.
        assert_eq!(
            clamp_region((1800, 1000, 400, 400), (0, 0, 1920, 1080)),
            Some((1800, 1000, 120, 80))
        );
        // Negative origin: clipped to the screen corner.
        assert_eq!(
            clamp_region((-100, -50, 400, 300), (0, 0, 1920, 1080)),
            Some((0, 0, 300, 250))
        );
    }

    #[test]
    fn clamp_region_rejects_off_screen_and_empty_rects() {
        assert_eq!(clamp_region((2000, 0, 100, 100), (0, 0, 1920, 1080)), None);
        assert_eq!(clamp_region((-200, 0, 100, 100), (0, 0, 1920, 1080)), None);
        assert_eq!(clamp_region((0, 2000, 100, 100), (0, 0, 1920, 1080)), None);
        assert_eq!(clamp_region((10, 10, 0, 100), (0, 0, 1920, 1080)), None);
        assert_eq!(clamp_region((10, 10, 100, -5), (0, 0, 1920, 1080)), None);
        // Touching the edge has no overlap area.
        assert_eq!(clamp_region((1920, 0, 100, 100), (0, 0, 1920, 1080)), None);
    }

    #[test]
    fn bgra_looks_blank_detects_untouched_and_solid_buffers() {
        // Untouched PrintWindow bitmap: all zero bytes.
        assert!(bgra_looks_blank(&vec![0u8; 100 * 100 * 4], 100, 100));
        // Solid non-black fill is still blank (distinct=1, dominant=1.0).
        assert!(bgra_looks_blank(&vec![255u8; 100 * 100 * 4], 100, 100));
        assert!(bgra_looks_blank(&[], 0, 0));
        // A single stray sampled pixel is still blank (epsilon floor).
        let mut stray = vec![255u8; 100 * 100 * 4];
        stray[0] = 0;
        stray[1] = 0;
        stray[2] = 0;
        assert!(bgra_looks_blank(&stray, 100, 100));
    }

    #[test]
    fn bgra_looks_blank_passes_legitimate_empty_and_content_captures() {
        // Empty Notepad-like probe capture: dominant share ~0.78 with many
        // distinct sampled colors (chrome, tabs, status bar).
        let mut empty_doc = Vec::with_capacity(100 * 100 * 4);
        for i in 0..100 * 100 {
            let (b, g, r) = if i % 5 == 0 {
                ((i % 251) as u8, (i % 241) as u8, (i % 239) as u8)
            } else {
                (40, 40, 40)
            };
            empty_doc.extend_from_slice(&[b, g, r, 255]);
        }
        assert!(!bgra_looks_blank(&empty_doc, 100, 100));
        // Gradient content.
        let mut gradient = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64u32 {
            for x in 0..64u32 {
                gradient.extend_from_slice(&[x as u8, y as u8, (x + y) as u8, 255]);
            }
        }
        assert!(!bgra_looks_blank(&gradient, 64, 64));
        // Four distinct colors in equal shares: few colors but no dominant.
        let four = [
            0u8, 0, 0, 0, 85, 85, 85, 85, 170, 170, 170, 170, 255, 255, 255, 255,
        ];
        assert!(!bgra_looks_blank(&four, 2, 2));
        // Sparse-text page: 99% white + 1% dark strokes (a few
        // typed lines in a mostly-empty editor) is content, not blank.
        let mut sparse = vec![255u8; 200 * 200 * 4];
        for px in 0..400usize {
            let base = px * 4;
            sparse[base] = 20;
            sparse[base + 1] = 20;
            sparse[base + 2] = 20;
        }
        assert!(!bgra_looks_blank(&sparse, 200, 200));
    }

    #[test]
    fn frame_retry_dims_walks_the_ladder_then_stops() {
        assert_eq!(frame_retry_dims(1280, 720), Some((960, 540)));
        assert_eq!(frame_retry_dims(1920, 1080), Some((960, 540)));
        assert_eq!(frame_retry_dims(960, 540), Some((640, 360)));
        assert_eq!(frame_retry_dims(640, 360), Some((480, 270)));
        assert_eq!(frame_retry_dims(480, 270), None);
    }

    #[test]
    fn luma_behind_bgra_uses_bgra_channel_order() {
        // Pure blue in BGRA order: luma weight is blue's 0.0722, not red's.
        let blue_bgra = vec![255u8, 0, 0, 255].repeat(16 * 16);
        let luma = luma_behind_bgra(&blue_bgra, 16, 16, (0.0, 0.0, 1280.0, 720.0)).unwrap();
        assert!((luma - 0.0722).abs() < 1e-6, "bgra blue luma {luma}");
        // The same bytes read as RGBA would be red (0.2126).
        let rgba_reading = luma_behind(&blue_bgra, 16, 16, (0.0, 0.0, 1280.0, 720.0)).unwrap();
        assert!((rgba_reading - 0.2126).abs() < 1e-6, "rgba red luma {rgba_reading}");
        // Pure red in BGRA order flips the weights back.
        let red_bgra = vec![0u8, 0, 255, 255].repeat(16 * 16);
        let red = luma_behind_bgra(&red_bgra, 16, 16, (0.0, 0.0, 1280.0, 720.0)).unwrap();
        assert!((red - 0.2126).abs() < 1e-6, "bgra red luma {red}");
    }

    #[test]
    fn crop_was_clamped_detects_truncated_window_crops() {
        assert!(!crop_was_clamped((100, 50, 900, 650), 800, 600));
        assert!(crop_was_clamped((100, 50, 2000, 650), 1820, 600));
        assert!(crop_was_clamped((-100, 50, 700, 650), 700, 600));
        assert!(crop_was_clamped((100, 50, 900, 2000), 800, 1030));
    }

    #[test]
    fn overlay_hiding_guard_sets_and_clears_the_capture_flag() {
        assert!(!crate::platform::capture_dxgi::OVERLAY_HIDING.load(std::sync::atomic::Ordering::Relaxed));
        {
            let _guard = OverlayHidingGuard::new();
            assert!(crate::platform::capture_dxgi::OVERLAY_HIDING.load(std::sync::atomic::Ordering::Relaxed));
        }
        assert!(!crate::platform::capture_dxgi::OVERLAY_HIDING.load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn charlies_own_box_takes_the_colour_around_it_and_nothing_else_changes() {
        let (width, height) = (8u32, 6u32);
        let mut bgra = [10u8, 20, 30, 255].repeat((width * height) as usize);
        let at = |x: usize, y: usize| (y * width as usize + x) * 4;
        for y in 2..4 {
            for x in 3..6 {
                bgra[at(x, y)..at(x, y) + 3].copy_from_slice(&[250, 250, 250]);
            }
        }
        let clean = [10u8, 20, 30, 255].repeat((width * height) as usize);
        paint_box(&mut bgra, width, height, (3, 2, 6, 4));
        assert_eq!(bgra, clean);
        bgra[at(0, 0)] = 99;
        let before = bgra.clone();
        paint_box(&mut bgra, width, height, (20, 20, 30, 30));
        assert_eq!(bgra, before, "a box on another monitor changes nothing");
        paint_box(&mut bgra, width, height, (-5, -5, 2, 2));
        assert_eq!(bgra, clean, "a box over the edge is cut to the picture");
        paint_box(&mut bgra, width, height, (-5, -5, 50, 50));
        assert!(bgra.chunks_exact(4).all(|pixel| pixel[..3] == [0, 0, 0]));
    }

    #[test]
    fn overlay_label_lookup_finds_overlay_n() {
        let labels = ["island", "overlay", "overlay-0", "overlay-1", "overlayed"].into_iter().map(str::to_string);
        assert_eq!(overlay_labels(labels), vec!["overlay-0".to_string(), "overlay-1".to_string()]);
        assert!(overlay_labels(["overlay", "island"].into_iter().map(str::to_string)).is_empty());
        let protected = ["island", "overlay-0", "onboarding", "charlie", "overlayed", "livepill"].into_iter().map(str::to_string);
        assert_eq!(protected_capture_labels(protected), vec!["island".to_string(), "overlay-0".to_string(), "onboarding".to_string(), "livepill".to_string()]);
    }

    #[test]
    fn store_recent_frame_roundtrips_through_recent_frame_luma() {
        let monitor = (-40_000, -40_000, 16, 16);
        let white_bgra = vec![255u8; 16 * 16 * 4];
        store_recent_frame(monitor, 16, 16, white_bgra);
        let luma = recent_frame_luma(monitor, (0.0, 0.0, 1280.0, 720.0)).unwrap();
        assert!((luma - 1.0).abs() < 1e-6);
        assert_eq!(recent_frame_luma((-1, -1, 16, 16), (0.0, 0.0, 1280.0, 720.0)), None);
    }

    #[test]
    fn bgra_to_rgba_swaps_red_and_blue() {
        assert_eq!(bgra_to_rgba(&[1, 2, 3, 0, 5, 6, 7, 8]), vec![3, 2, 1, 255, 7, 6, 5, 255]);
    }
}

/// Side of the square the watcher samples around its point, in physical pixels.
pub(crate) const WATCH_SIDE: i32 = 24;

/// Captures one small physical screen region from the existing DXGI monitor frame path and crops it
/// with [`crop_bgra_frame`]. Returns the cropped region's width, height and top-down BGRA pixels.
pub(crate) fn capture_region_bgra(rect: (i32, i32, i32, i32)) -> Result<(u32, u32, Vec<u8>), String> {
    let (x, y, width, height) = rect;
    if width <= 0 || height <= 0 {
        return Err("screen region has no visible area".into());
    }
    let center = (
        x.saturating_add(width / 2),
        y.saturating_add(height / 2),
    );
    let monitor = crate::platform::monitors::monitor_rect_for_point(center.0, center.1)
        .or_else(crate::platform::monitors::active_monitor_rect)
        .ok_or_else(|| "screen capture failed".to_string())?;
    let frame = with_overlay_protected(|| crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor)))?;
    let bounds = (x, y, x.saturating_add(width), y.saturating_add(height));
    crop_bgra_frame(&frame, bounds).ok_or_else(|| "screen region is off screen".to_string())
}

/// Grabs the BGRA pixels of a small square centred on a physical point with plain GDI (about a millisecond).
/// A watch hides Charlie's own windows from capture first, so the comet and its trail never count as a change.
#[cfg(windows)]
pub(crate) fn sample_square(center: (i32, i32)) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
    };
    let side = WATCH_SIDE;
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return None;
        }
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, side, side);
        let old = SelectObject(memory, bitmap);
        let copied = BitBlt(memory, 0, 0, side, side, screen, center.0 - side / 2, center.1 - side / 2, SRCCOPY) != 0;
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -side,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut pixels = vec![0u8; (side * side * 4) as usize];
        let rows = if copied { GetDIBits(memory, bitmap, 0, side as u32, pixels.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS) } else { 0 };
        SelectObject(memory, old);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), screen);
        (rows == side).then_some(pixels)
    }
}

#[cfg(not(windows))]
pub(crate) fn sample_square(_center: (i32, i32)) -> Option<Vec<u8>> {
    None
}

/// Pure: a watched square changed when at least a quarter of its pixels moved by more than 40 in some colour channel.
/// Small flicker (a blinking caret, anti-aliasing) stays under that; a colour flip or new content clears it.
pub(crate) fn square_changed(before: &[u8], after: &[u8]) -> bool {
    if before.len() != after.len() || before.is_empty() {
        return false;
    }
    let pixels = before.len() / 4;
    let moved = before
        .chunks_exact(4)
        .zip(after.chunks_exact(4))
        .filter(|(a, b)| (0..3).any(|channel| a[channel].abs_diff(b[channel]) > 40))
        .count();
    moved * 4 >= pixels
}

#[cfg(test)]
mod watch_tests {
    #[test]
    fn a_colour_flip_counts_and_small_flicker_does_not() {
        let red: Vec<u8> = [0u8, 0, 200, 255].repeat(100);
        let green: Vec<u8> = [0u8, 200, 0, 255].repeat(100);
        assert!(super::square_changed(&red, &green));
        let mut flicker = red.clone();
        for pixel in flicker.chunks_exact_mut(4).take(10) {
            pixel[1] = 255;
        }
        assert!(!super::square_changed(&red, &flicker), "10% of pixels is flicker");
        assert!(!super::square_changed(&red, &red));
    }
}

