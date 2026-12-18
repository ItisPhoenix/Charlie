//! In-memory clipboard history: the newest ten text or image copies, served to the island.

use std::collections::VecDeque;
use std::sync::Mutex;
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use base64::Engine as _;
use serde::Serialize;
#[cfg(windows)]
use serde_json::json;
#[cfg(windows)]
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
#[cfg(windows)]
use windows_sys::Win32::Foundation::GlobalFree;
#[cfg(windows)]
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

#[cfg(windows)]
use crate::system::clipboard::{ClipboardBackend, Win32Clipboard};

const CAPACITY: usize = 10;
const TEXT_PREVIEW_CHARS: usize = 2000;
#[cfg(windows)]
const THUMB_PX: u32 = 96;
#[cfg(windows)]
const POLL: Duration = Duration::from_millis(400);
#[cfg(windows)]
const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
#[cfg(windows)]
const CF_DIB: u32 = 8;
#[cfg(windows)]
const CF_DIBV5: u32 = 17;
#[cfg(windows)]
const PRIVACY_FORMATS: [&str; 2] = [
    "ExcludeClipboardContentFromMonitorProcessing",
    "Clipboard Viewer Ignore",
];
#[cfg(windows)]
const CAN_INCLUDE_FORMAT: &str = "CanIncludeInClipboardHistory";
#[cfg(windows)]
const CHANGE_EVENT: &str = "island://clipboard-change";

#[derive(Clone, PartialEq)]
enum Content {
    Text(String),
    Image { dib: Vec<u8>, preview: String },
}

struct Stored {
    id: u64,
    at_ms: u64,
    content: Content,
}

#[derive(Serialize)] #[serde(rename_all = "camelCase")]
pub struct ClipEntry {
    id: u64,
    kind: &'static str,
    text: Option<String>,
    preview: Option<String>,
    at_ms: u64,
}

impl From<&Stored> for ClipEntry {
    fn from(entry: &Stored) -> Self {
        let (kind, text, preview) = match &entry.content {
            Content::Text(text) => (
                "text",
                Some(text.chars().take(TEXT_PREVIEW_CHARS).collect::<String>()),
                None,
            ),
            Content::Image { preview, .. } => ("image", None, Some(preview.clone())),
        };
        Self { id: entry.id, kind, text, preview, at_ms: entry.at_ms }
    }
}

struct History {
    entries: VecDeque<Stored>,
    next_id: u64,
    seen_sequence: Option<u32>,
}

static HISTORY: Mutex<History> = Mutex::new(History {
    entries: VecDeque::new(),
    next_id: 1,
    seen_sequence: None,
});

impl History {
    /// Adds a copy at the top; a copy equal to the newest entry only refreshes its time.
    fn record(&mut self, content: Content, now_ms: u64) {
        if let Some(newest) = self.entries.front_mut() {
            if newest.content == content {
                newest.at_ms = now_ms;
                return;
            }
        }
        self.entries.push_front(Stored { id: self.next_id, at_ms: now_ms, content });
        self.next_id += 1;
        self.entries.truncate(CAPACITY);
    }

    fn promote(&mut self, index: usize, now_ms: u64) {
        if let Some(mut entry) = self.entries.remove(index) {
            entry.at_ms = now_ms;
            self.entries.push_front(entry);
        }
    }
}

/// Converts a 24- or 32-bit uncompressed DIB into top-down BGRA with opaque alpha.
fn dib_to_bgra(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let u32_at = |offset: usize| -> Option<u32> {
        Some(u32::from_le_bytes(dib.get(offset..offset + 4)?.try_into().ok()?))
    };
    let header = u32_at(0)? as usize;
    let width = u32_at(4)? as i32;
    let height = u32_at(8)? as i32;
    let bpp = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    let compression = u32_at(16)?;
    if header < 40 || width <= 0 || height == 0 || !matches!(bpp, 24 | 32) || !matches!(compression, 0 | 3) {
        return None;
    }
    // BI_BITFIELDS with a plain 40-byte header keeps three colour masks before the pixels.
    let masks = if compression == 3 && header == 40 { 12 } else { 0 };
    let pixels = dib.get(header + masks..)?;
    let (w, h) = (width as usize, height.unsigned_abs() as usize);
    let stride = (w * usize::from(bpp)).div_ceil(32) * 4;
    if pixels.len() < stride.checked_mul(h)? {
        return None;
    }
    let bytes_per_pixel = usize::from(bpp / 8);
    let mut bgra = vec![255u8; w * h * 4];
    for row in 0..h {
        // Bottom-up DIBs store the last image row first unless the height is negative.
        let source_row = if height > 0 { h - 1 - row } else { row };
        let source = &pixels[source_row * stride..];
        for column in 0..w {
            let from = column * bytes_per_pixel;
            let to = (row * w + column) * 4;
            bgra[to..to + 3].copy_from_slice(&source[from..from + 3]);
        }
    }
    Some((width as u32, h as u32, bgra))
}

#[cfg(windows)]
fn image_content(dib: Vec<u8>) -> Option<Content> {
    let (width, height, bgra) = dib_to_bgra(&dib)?;
    let (thumb_w, thumb_h, rgba) =
        crate::platform::screen_capture::downscale_bgra_capped(width, height, &bgra, THUMB_PX, THUMB_PX);
    let png = crate::platform::screen_capture::png_encode(&rgba, thumb_w, thumb_h);
    let preview = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    );
    Some(Content::Image { dib, preview })
}

#[cfg(windows)]
struct ClipboardGuard;

#[cfg(windows)]
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

#[cfg(windows)]
fn open_clipboard() -> Result<ClipboardGuard, String> {
    for _ in 0..10 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return Ok(ClipboardGuard);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("clipboard is busy".into())
}

#[cfg(windows)]
fn register_format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}

#[cfg(windows)]
fn format_present(format: u32) -> bool {
    format != 0 && unsafe { IsClipboardFormatAvailable(format) } != 0
}

/// True when the copy's DWORD `CanIncludeInClipboardHistory` is zero.
#[cfg(windows)]
fn can_include_refused() -> bool {
    let format = register_format(CAN_INCLUDE_FORMAT);
    if !format_present(format) {
        return false;
    }
    let handle = unsafe { GetClipboardData(format) };
    if handle.is_null() || unsafe { GlobalSize(handle) } < 4 {
        return false;
    }
    let locked = unsafe { GlobalLock(handle) };
    if locked.is_null() {
        return false;
    }
    let value = unsafe { std::ptr::read_unaligned(locked as *const u32) };
    unsafe {
        GlobalUnlock(handle);
    }
    value == 0
}

/// True when the copy asked to stay out of history; fails closed if the clipboard cannot be inspected.
#[cfg(windows)]
fn privacy_refused() -> bool {
    let Ok(_guard) = open_clipboard() else {
        return true;
    };
    PRIVACY_FORMATS
        .iter()
        .any(|name| format_present(register_format(name)))
        || can_include_refused()
}

#[cfg(windows)]
fn read_dib() -> Option<Vec<u8>> {
    let _guard = open_clipboard().ok()?;
    let format = [CF_DIB, CF_DIBV5]
        .into_iter()
        .find(|format| format_present(*format))?;
    let handle = unsafe { GetClipboardData(format) };
    if handle.is_null() {
        return None;
    }
    let size = unsafe { GlobalSize(handle) };
    if size == 0 || size > MAX_IMAGE_BYTES {
        return None;
    }
    let locked = unsafe { GlobalLock(handle) };
    if locked.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(locked as *const u8, size) }.to_vec();
    unsafe {
        GlobalUnlock(handle);
    }
    Some(bytes)
}

#[cfg(windows)]
fn write_dib(dib: &[u8]) -> Result<(), String> {
    let _guard = open_clipboard()?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err("clipboard could not be cleared".into());
    }
    let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, dib.len()) };
    if handle.is_null() {
        return Err("clipboard memory allocation failed".into());
    }
    let locked = unsafe { GlobalLock(handle) };
    if locked.is_null() {
        unsafe {
            GlobalFree(handle);
        }
        return Err("clipboard memory could not be locked".into());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(dib.as_ptr(), locked as *mut u8, dib.len());
        GlobalUnlock(handle);
    }
    if unsafe { SetClipboardData(CF_DIB, handle) }.is_null() {
        unsafe {
            GlobalFree(handle);
        }
        return Err("clipboard refused the image".into());
    }
    Ok(())
}

#[cfg(windows)]
fn capture() -> Option<Content> {
    if privacy_refused() {
        return None;
    }
    match Win32Clipboard.read_text() {
        Ok(text) if !text.is_empty() => Some(Content::Text(text)),
        Ok(_) => None,
        Err(_) => image_content(read_dib()?),
    }
}

#[cfg(windows)]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// Polls the clipboard sequence number and records each new copy. The sequence is read under the history lock so restores can suppress their own change.
#[cfg(windows)]
pub(crate) fn spawn_watch() {
    std::thread::Builder::new()
        .name("charlie-clipboard-history".into())
        .spawn(|| loop {
            std::thread::sleep(POLL);
            poll_once();
        })
        .ok();
}

#[cfg(not(windows))]
pub(crate) fn spawn_watch() {}

#[cfg(windows)]
fn poll_once() {
    let mut history = crate::lock_recovering(&HISTORY);
    let sequence = Win32Clipboard.sequence();
    if history.seen_sequence == Some(sequence) {
        return;
    }
    history.seen_sequence = Some(sequence);
    let Some(content) = capture() else {
        return;
    };
    history.record(content, now_ms());
    drop(history);
    crate::system::system_watch::emit_island(CHANGE_EVENT, json!({}));
}

#[cfg(windows)]
fn restore(id: u64) -> Result<(), String> {
    let mut history = crate::lock_recovering(&HISTORY);
    let index = history
        .entries
        .iter()
        .position(|entry| entry.id == id)
        .ok_or_else(|| "That clipboard entry is no longer in history".to_owned())?;
    match &history.entries[index].content {
        Content::Text(text) => Win32Clipboard.write_text(text)?,
        Content::Image { dib, .. } => write_dib(dib)?,
    }
    // The write is ours: remember its sequence so the watcher does not record it again.
    history.seen_sequence = Some(Win32Clipboard.sequence());
    history.promote(index, now_ms());
    drop(history);
    crate::system::system_watch::emit_island(CHANGE_EVENT, json!({}));
    Ok(())
}

#[cfg(not(windows))]
fn restore(_id: u64) -> Result<(), String> {
    Err("Clipboard restore is not available on this platform".into())
}

#[tauri::command]
pub async fn clipboard_history(window: tauri::WebviewWindow) -> Result<Vec<ClipEntry>, String> {
    crate::require_window(&window, &["island"])?;
    tauri::async_runtime::spawn_blocking(|| {
        crate::lock_recovering(&HISTORY)
            .entries
            .iter()
            .map(ClipEntry::from)
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn clipboard_restore(window: tauri::WebviewWindow, id: u64) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    tauri::async_runtime::spawn_blocking(move || restore(id))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Content {
        Content::Text(value.to_owned())
    }

    fn empty_history() -> History {
        History { entries: VecDeque::new(), next_id: 1, seen_sequence: None }
    }

    fn dib(width: i32, height: i32, bpp: u16, compression: u32, pixels: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&40u32.to_le_bytes());
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&bpp.to_le_bytes());
        bytes.extend_from_slice(&compression.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 20]);
        bytes.extend_from_slice(pixels);
        bytes
    }

    #[test]
    fn a_bottom_up_32_bit_dib_becomes_top_down_bgra() {
        let pixels = [0, 1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
        let (width, height, bgra) = dib_to_bgra(&dib(2, 2, 32, 0, &pixels)).unwrap();
        assert_eq!((width, height), (2, 2));
        assert_eq!(bgra, [0, 0, 0, 255, 1, 0, 0, 255, 0, 1, 0, 255, 1, 1, 0, 255]);
    }

    #[test]
    fn a_top_down_24_bit_dib_skips_row_padding() {
        let pixels = [10, 20, 30, 0, 40, 50, 60, 0];
        let (width, height, bgra) = dib_to_bgra(&dib(1, -2, 24, 0, &pixels)).unwrap();
        assert_eq!((width, height), (1, 2));
        assert_eq!(bgra, [10, 20, 30, 255, 40, 50, 60, 255]);
    }

    #[test]
    fn unsupported_or_truncated_dibs_are_rejected() {
        assert!(dib_to_bgra(&dib(2, 2, 8, 0, &[0; 8])).is_none());
        assert!(dib_to_bgra(&dib(0, 2, 32, 0, &[0; 8])).is_none());
        assert!(dib_to_bgra(&dib(2, 2, 32, 0, &[0; 4])).is_none());
        assert!(dib_to_bgra(&dib(2, 2, 32, 4, &[0; 16])).is_none());
    }

    #[test]
    fn a_copy_equal_to_the_newest_entry_is_not_added_again() {
        let mut history = empty_history();
        history.record(text("a"), 1);
        history.record(text("a"), 5);
        assert_eq!(history.entries.len(), 1);
        assert_eq!(history.entries[0].at_ms, 5);
    }

    #[test]
    fn history_keeps_the_newest_ten_entries_first() {
        let mut history = empty_history();
        for value in 0..12u64 {
            history.record(text(&value.to_string()), value);
        }
        assert_eq!(history.entries.len(), CAPACITY);
        assert_eq!(history.entries.front().map(|entry| entry.id), Some(12));
        assert_eq!(history.entries.back().map(|entry| entry.id), Some(3));
    }

    #[test]
    fn promoting_an_entry_moves_it_to_the_top_without_a_new_id() {
        let mut history = empty_history();
        history.record(text("a"), 1);
        history.record(text("b"), 2);
        history.promote(1, 9);
        assert_eq!(history.entries[0].id, 1);
        assert_eq!(history.entries[0].at_ms, 9);
        assert_eq!(history.entries.len(), 2);
    }

    #[test]
    fn the_listed_text_is_capped_but_the_stored_text_is_not() {
        let stored = Stored { id: 1, at_ms: 0, content: text(&"x".repeat(2500)) };
        let shown = ClipEntry::from(&stored);
        assert_eq!(shown.text.map(|text| text.chars().count()), Some(TEXT_PREVIEW_CHARS));
        assert!(matches!(&stored.content, Content::Text(full) if full.len() == 2500));
    }
}
