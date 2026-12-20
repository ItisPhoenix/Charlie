//! Shared capped JSONL append writer: every diagnostic log stays bounded on disk.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Any diagnostic `.jsonl` log is trimmed back to half this size once it exceeds the cap.
pub(crate) const MAX_LOG_BYTES: u64 = 4 * 1024 * 1024;
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Appends one line to a JSONL log, creating its folder, and trims the oldest half when the file exceeds the cap.
pub(crate) fn append_line(path: &Path, line: &str) -> Result<(), String> {
    append_line_capped(path, line, MAX_LOG_BYTES)
}

fn append_line_capped(path: &Path, line: &str, max_bytes: u64) -> Result<(), String> {
    let _guard = crate::lock_recovering(&WRITE_LOCK);
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|error| error.to_string())?;
    writeln!(file, "{line}").map_err(|error| error.to_string())?;
    drop(file);
    let len = std::fs::metadata(path).map_err(|error| error.to_string())?.len();
    if len > max_bytes {
        trim_to_tail(path, max_bytes / 2)?;
    }
    Ok(())
}

/// Keeps the newest whole lines fitting in `keep_bytes`, writing through a temp file so a crash never leaves a partial log.
fn trim_to_tail(path: &Path, keep_bytes: u64) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let start = bytes.len().saturating_sub(keep_bytes.max(1) as usize);
    let start = match bytes[start..].iter().position(|byte| *byte == b'\n') {
        Some(offset) => start + offset + 1,
        None => bytes.len(),
    };
    let mut tmp_name = path.as_os_str().to_os_string();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    std::fs::write(&tmp, &bytes[start..]).map_err(|error| error.to_string())?;
    std::fs::rename(&tmp, path).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_creates_parent_and_keeps_newest_lines_within_cap() {
        let dir = std::env::temp_dir().join(format!("charlie-log-{}", uuid::Uuid::new_v4()));
        let path = dir.join("nested").join("test.jsonl");
        for index in 0..200 {
            append_line_capped(&path, &format!("line {index:03} {}", "x".repeat(40)), 512).unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.len() <= 512, "{} bytes", text.len());
        assert!(text.ends_with(&format!("line 199 {}\n", "x".repeat(40))), "newest line kept");
        assert!(!text.contains("line 000"), "oldest lines trimmed");
        assert!(text.lines().all(|line| line.starts_with("line ")), "only whole lines remain");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_keeps_normal_sized_log_untouched() {
        let path = std::env::temp_dir().join(format!("charlie-log-small-{}.jsonl", uuid::Uuid::new_v4()));
        append_line_capped(&path, "{\"a\":1}", 1024).unwrap();
        append_line_capped(&path, "{\"a\":2}", 1024).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"a\":1}\n{\"a\":2}\n");
        let _ = std::fs::remove_file(&path);
    }
}
