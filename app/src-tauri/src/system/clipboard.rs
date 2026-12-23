//! Bounded system-clipboard access for the Chief gateway.
//!
//! The backend is the only piece that touches the OS clipboard; the pure
//! helpers own every size/sequence rule so they can be tested with a fake
//! backend and never launch anything.

use serde_json::{json, Value};

/// Hard cap on clipboard text accepted or returned, in bytes (256 KiB).
pub(crate) const MAX_CLIPBOARD_BYTES: usize = 256 * 1024;

/// Clipboard backend: sequence queries, text reads and text writes.
pub(crate) trait ClipboardBackend: Send + Sync {
    fn sequence(&self) -> u32;
    fn read_text(&self) -> Result<String, String>;
    fn write_text(&self, text: &str) -> Result<(), String>;
}

/// Production backend backed by the Win32 clipboard APIs.
pub(crate) struct Win32Clipboard;

#[cfg(windows)]
impl ClipboardBackend for Win32Clipboard {
    fn sequence(&self) -> u32 {
        use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
        unsafe { GetClipboardSequenceNumber() }
    }

    fn read_text(&self) -> Result<String, String> {
        win32_read_text()
    }

    fn write_text(&self, text: &str) -> Result<(), String> {
        win32_write_text(text)
    }
}

#[cfg(not(windows))]
impl ClipboardBackend for Win32Clipboard {
    fn sequence(&self) -> u32 {
        0
    }

    fn read_text(&self) -> Result<String, String> {
        Err("clipboard is available on Windows only".to_owned())
    }

    fn write_text(&self, _text: &str) -> Result<(), String> {
        Err("clipboard is available on Windows only".to_owned())
    }
}

/// `CF_UNICODETEXT`.
#[cfg(windows)]
const CF_UNICODETEXT: u32 = 13;
/// `GMEM_MOVEABLE`.
#[cfg(windows)]
const GMEM_MOVEABLE: u32 = 0x0002;

/// Opens the clipboard, retrying briefly while another owner holds it. The
/// returned guard closes the clipboard on drop, on every return path.
#[cfg(windows)]
struct ClipboardGuard;

#[cfg(windows)]
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::System::DataExchange::CloseClipboard;
        unsafe {
            CloseClipboard();
        }
    }
}

#[cfg(windows)]
fn open_clipboard() -> Result<ClipboardGuard, String> {
    use windows_sys::Win32::System::DataExchange::OpenClipboard;
    for attempt in 0..10 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return Ok(ClipboardGuard);
        }
        if attempt < 9 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    Err("clipboard is busy".to_owned())
}

#[cfg(windows)]
fn win32_read_text() -> Result<String, String> {
    use windows_sys::Win32::System::DataExchange::{GetClipboardData, IsClipboardFormatAvailable};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    let _guard = open_clipboard()?;
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } == 0 {
        return Err("clipboard does not contain text".to_owned());
    }
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
    if handle.is_null() {
        return Err("clipboard data is unavailable".to_owned());
    }
    let size = unsafe { GlobalSize(handle) };
    if size > MAX_CLIPBOARD_BYTES + 2 {
        return Err("clipboard content too large".to_owned());
    }
    let locked = unsafe { GlobalLock(handle) };
    if locked.is_null() {
        return Err("clipboard data could not be locked".to_owned());
    }
    let result = (|| {
        let units = size / 2;
        let slice = unsafe { std::slice::from_raw_parts(locked as *const u16, units) };
        let end = slice.iter().position(|unit| *unit == 0).unwrap_or(units);
        String::from_utf16(&slice[..end])
            .map_err(|_| "clipboard text is not valid UTF-16".to_owned())
    })();
    unsafe {
        GlobalUnlock(handle);
    }
    result
}

#[cfg(windows)]
fn win32_write_text(text: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock};

    let _guard = open_clipboard()?;
    // Allocate and fill the new content before touching the clipboard's
    // current content: an allocation or lock failure leaves it intact.
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units.len() * 2;
    let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
    if handle.is_null() {
        return Err("clipboard memory allocation failed".to_owned());
    }
    let locked = unsafe { GlobalLock(handle) };
    if locked.is_null() {
        unsafe {
            GlobalFree(handle);
        }
        return Err("clipboard memory could not be locked".to_owned());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(units.as_ptr(), locked as *mut u16, units.len());
        GlobalUnlock(handle);
    }
    if unsafe { EmptyClipboard() } == 0 {
        unsafe {
            GlobalFree(handle);
        }
        return Err("clipboard could not be emptied".to_owned());
    }
    let placed = unsafe { SetClipboardData(CF_UNICODETEXT, handle) };
    if placed.is_null() {
        unsafe {
            GlobalFree(handle);
        }
        return Err("clipboard data could not be placed".to_owned());
    }
    // SetClipboardData transfers ownership of the handle to the clipboard;
    // it must never be freed here. The guard closes the clipboard on drop.
    Ok(())
}

/// The user's clipboard, lent to Charlie while it puts text into an app. Everything on it (text, pictures, files) goes
/// back when this is dropped, unless the user copied something new meanwhile.
pub(crate) struct Borrowed {
    #[cfg(windows)]
    saved: Vec<(u32, Vec<u8>)>,
    #[cfg(windows)]
    ours: std::cell::Cell<u32>,
}

/// More than this is not worth holding: typing falls back to keys.
#[cfg(windows)]
const MAX_BORROWED_BYTES: usize = 128 * 1024 * 1024;

#[cfg(windows)]
impl Borrowed {
    pub(crate) fn take() -> Result<Self, String> {
        use windows_sys::Win32::System::DataExchange::{EnumClipboardFormats, GetClipboardData};
        use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
        let _guard = open_clipboard()?;
        let mut saved = Vec::new();
        let mut total = 0;
        let mut format = 0;
        loop {
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                break;
            }
            // These hold drawing handles, not memory; Windows rebuilds the bitmap from the saved DIB.
            if matches!(format, 2 | 3 | 9 | 14 | 0x80..=0x8E | 0x300..=0x3FF) {
                continue;
            }
            let handle = unsafe { GetClipboardData(format) };
            if handle.is_null() {
                continue;
            }
            let size = unsafe { GlobalSize(handle) };
            total += size;
            if total > MAX_BORROWED_BYTES {
                return Err("clipboard content too large".into());
            }
            let locked = unsafe { GlobalLock(handle) };
            if size == 0 || locked.is_null() {
                continue;
            }
            saved.push((format, unsafe { std::slice::from_raw_parts(locked as *const u8, size) }.to_vec()));
            unsafe { GlobalUnlock(handle) };
        }
        Ok(Self { saved, ours: std::cell::Cell::new(Win32Clipboard.sequence()) })
    }

    /// Puts text up for the app, marked so that clipboard histories do not keep it.
    pub(crate) fn put(&self, text: &str) -> Result<(), String> {
        if Win32Clipboard.sequence() != self.ours.get() {
            return Err("the user copied something".into());
        }
        let name: Vec<u16> = "ExcludeClipboardContentFromMonitorProcessing".encode_utf16().chain([0]).collect();
        let private = unsafe { windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW(name.as_ptr()) };
        let units = text.replace('\n', "\r\n").encode_utf16().chain([0]).flat_map(u16::to_ne_bytes).collect();
        place(&[(CF_UNICODETEXT, units), (private, vec![0; 4])])?;
        self.ours.set(Win32Clipboard.sequence());
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for Borrowed {
    fn drop(&mut self) {
        if Win32Clipboard.sequence() == self.ours.get() {
            let _ = place(&self.saved);
        }
    }
}

#[cfg(not(windows))]
impl Borrowed {
    pub(crate) fn take() -> Result<Self, String> {
        Err("clipboard is available on Windows only".into())
    }

    pub(crate) fn put(&self, _text: &str) -> Result<(), String> {
        Err("clipboard is available on Windows only".into())
    }
}

/// Replaces the clipboard with these formats.
#[cfg(windows)]
fn place(formats: &[(u32, Vec<u8>)]) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock};
    let _guard = open_clipboard()?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err("clipboard could not be emptied".into());
    }
    for (format, bytes) in formats {
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            let locked = if handle.is_null() { handle } else { GlobalLock(handle) };
            if locked.is_null() {
                return Err("clipboard memory allocation failed".into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), locked as *mut u8, bytes.len());
            GlobalUnlock(handle);
            if SetClipboardData(*format, handle).is_null() {
                GlobalFree(handle);
            }
        }
    }
    Ok(())
}

/// Read the clipboard text, short-circuiting when `since` already equals the
/// current sequence number (the caller already has this content).
pub(crate) fn read_clipboard<B: ClipboardBackend + ?Sized>(
    backend: &B,
    since: Option<u32>,
) -> Result<Value, String> {
    let sequence = backend.sequence();
    if since == Some(sequence) {
        return Ok(json!({ "ok": true, "unchanged": true, "sequence": sequence }));
    }
    let text = backend.read_text()?;
    if text.len() > MAX_CLIPBOARD_BYTES {
        return Err("clipboard content too large".to_owned());
    }
    Ok(json!({ "ok": true, "text": text, "sequence": sequence }))
}

/// Write text and read it back: a write whose read-back differs is refused,
/// never reported as written.
pub(crate) fn write_clipboard<B: ClipboardBackend + ?Sized>(
    backend: &B,
    text: &str,
) -> Result<Value, String> {
    if text.contains('\0') {
        return Err("clipboard text must not contain NUL".to_owned());
    }
    if text.len() > MAX_CLIPBOARD_BYTES {
        return Err("clipboard content too large".to_owned());
    }
    backend.write_text(text)?;
    let back = backend.read_text()?;
    if back != text {
        return Err("clipboard write could not be verified".to_owned());
    }
    Ok(json!({ "ok": true, "verified": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeState {
        content: String,
        sequence: u32,
        has_text: bool,
        tamper: bool,
        read_calls: usize,
        write_calls: usize,
    }

    struct FakeClipboard(Mutex<FakeState>);

    impl FakeClipboard {
        fn new(content: &str, sequence: u32) -> Self {
            Self(Mutex::new(FakeState {
                content: content.to_owned(),
                sequence,
                has_text: true,
                tamper: false,
                read_calls: 0,
                write_calls: 0,
            }))
        }

        fn with_state(&self, update: impl FnOnce(&mut FakeState)) {
            update(&mut self.0.lock().unwrap());
        }

        fn counts(&self) -> (usize, usize) {
            let state = self.0.lock().unwrap();
            (state.read_calls, state.write_calls)
        }
    }

    impl ClipboardBackend for FakeClipboard {
        fn sequence(&self) -> u32 {
            self.0.lock().unwrap().sequence
        }

        fn read_text(&self) -> Result<String, String> {
            let mut state = self.0.lock().unwrap();
            state.read_calls += 1;
            if !state.has_text {
                return Err("clipboard does not contain text".to_owned());
            }
            Ok(state.content.clone())
        }

        fn write_text(&self, text: &str) -> Result<(), String> {
            let mut state = self.0.lock().unwrap();
            state.write_calls += 1;
            state.content = if state.tamper {
                "tampered".to_owned()
            } else {
                text.to_owned()
            };
            state.sequence += 1;
            Ok(())
        }
    }

    #[test]
    fn read_short_circuits_when_sequence_unchanged() {
        let backend = FakeClipboard::new("hello", 7);
        let value = read_clipboard(&backend, Some(7)).expect("unchanged read");
        assert_eq!(
            value,
            json!({ "ok": true, "unchanged": true, "sequence": 7 })
        );
        assert_eq!(backend.counts(), (0, 0), "sequence hit must not read text");
    }

    #[test]
    fn read_returns_text_and_sequence() {
        let backend = FakeClipboard::new("hello", 7);
        let value = read_clipboard(&backend, Some(3)).expect("read");
        assert_eq!(value, json!({ "ok": true, "text": "hello", "sequence": 7 }));
        assert_eq!(backend.counts().0, 1);
    }

    #[test]
    fn read_refuses_oversize_content() {
        let oversize = "x".repeat(MAX_CLIPBOARD_BYTES + 1);
        let backend = FakeClipboard::new(&oversize, 1);
        let error = read_clipboard(&backend, None).expect_err("oversize must be refused");
        assert!(error.contains("too large"), "{error}");
    }

    #[test]
    fn read_refuses_when_clipboard_has_no_text() {
        let backend = FakeClipboard::new("", 1);
        backend.with_state(|state| state.has_text = false);
        let error = read_clipboard(&backend, None).expect_err("no-text clipboard must fail");
        assert!(error.contains("does not contain text"), "{error}");
    }

    #[test]
    fn write_rejects_nul_and_oversize_before_writing() {
        let backend = FakeClipboard::new("before", 1);
        let error = write_clipboard(&backend, "a\0b").expect_err("NUL must be refused");
        assert!(error.contains("NUL"), "{error}");
        let oversize = "x".repeat(MAX_CLIPBOARD_BYTES + 1);
        let error = write_clipboard(&backend, &oversize).expect_err("oversize must be refused");
        assert!(error.contains("too large"), "{error}");
        assert_eq!(
            backend.counts(),
            (0, 0),
            "refused writes must not touch the backend"
        );
        assert_eq!(backend.0.lock().unwrap().content, "before");
    }

    #[test]
    fn write_refuses_readback_mismatch() {
        let backend = FakeClipboard::new("before", 1);
        backend.with_state(|state| state.tamper = true);
        let error = write_clipboard(&backend, "intended").expect_err("mismatch must be refused");
        assert!(error.contains("could not be verified"), "{error}");
    }

    #[test]
    fn write_verifies_by_reading_back() {
        let backend = FakeClipboard::new("before", 1);
        let value = write_clipboard(&backend, "intended").expect("verified write");
        assert_eq!(value, json!({ "ok": true, "verified": true }));
        assert_eq!(backend.0.lock().unwrap().content, "intended");
        assert_eq!(backend.counts(), (1, 1));
    }

    /// Live clipboard round-trip. Writes to the owner's real clipboard, so it
    /// only runs when explicitly opted in with CHARLIE_CLIPBOARD_TEST=1.
    #[cfg(windows)]
    #[ignore = "writes to the owner's real clipboard; only run explicitly with CHARLIE_CLIPBOARD_TEST=1"]
    #[test]
    fn set_clipboard_roundtrip_gated() {
        if std::env::var("CHARLIE_CLIPBOARD_TEST").as_deref() != Ok("1") {
            return;
        }
        let backend = Win32Clipboard;
        let original_sequence = backend.sequence();
        let original = backend.read_text().ok();
        let marker = format!("charlie-clipboard-test-{original_sequence}");
        backend.write_text(&marker).expect("write marker");
        assert_eq!(backend.read_text().expect("read marker back"), marker);
        if let Some(original) = original {
            let _ = backend.write_text(&original);
        }
    }
}
