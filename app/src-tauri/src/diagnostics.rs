//! Diagnostics helpers: copy a bounded summary of Charlie's local logs and open the app data folder.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Bytes read from each log file at most, so a long-running log never bloats the clipboard.
const MAX_LOG_BYTES: u64 = 64 * 1024;
/// Files larger than this are skipped when scanning the folder.
const MAX_FILES: usize = 12;

fn log_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(u64, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "jsonl" | "log"))
        })
        .filter_map(|path| {
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
            Some((modified, path))
        })
        .collect();
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    files.into_iter().take(MAX_FILES).map(|(_, path)| path).collect()
}

/// Plain-text summary of the logs, always bounded in size.
pub(crate) fn log_summary(dir: &Path) -> String {
    let files = log_files(dir);
    if files.is_empty() {
        return "Charlie logs: no logs yet.".into();
    }
    use std::io::{Read, Seek, SeekFrom};
    let mut lines = vec!["Charlie logs".to_string()];
    for path in files {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("log");
        let Ok(mut file) = std::fs::File::open(&path) else { continue };
        let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        if len > MAX_LOG_BYTES && file.seek(SeekFrom::Start(len - MAX_LOG_BYTES)).is_err() {
            continue;
        }
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let tail: Vec<&str> = text.lines().rev().take(40).collect();
        lines.push(format!("{name}: {} lines shown", tail.len()));
        lines.extend(tail.into_iter().rev().map(str::to_string));
    }
    lines.join("\n")
}

#[tauri::command]
pub fn diagnostics_copy_logs(window: tauri::WebviewWindow) -> Result<String, String> {
    crate::require_window(&window, &["island"])?;
    let summary = log_summary(&crate::downloads::app_data_dir());
    let backend = crate::system::clipboard::Win32Clipboard;
    crate::system::clipboard::write_clipboard(&backend, &summary)?;
    Ok(summary)
}

#[tauri::command]
pub fn diagnostics_open_folder(window: tauri::WebviewWindow) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    let dir = crate::downloads::app_data_dir();
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe").arg(&dir).spawn().map_err(|error| error.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Err("Opening the folder is available on Windows only.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_is_empty_without_logs_and_bounded_when_long() {
        let dir = std::env::temp_dir().join(format!("charlie-logs-{}", uuid::Uuid::new_v4()));
        assert!(log_summary(&dir).contains("no logs yet"));
        std::fs::create_dir_all(&dir).unwrap();
        let big = "x".repeat(200);
        let body = (0..1000).map(|index| format!("line {index} {big}\n")).collect::<String>();
        std::fs::write(dir.join("frames.jsonl"), body).unwrap();
        let summary = log_summary(&dir);
        assert!((summary.len() as u64) < MAX_LOG_BYTES + 1024);
        assert!(summary.contains("frames.jsonl"));
        assert!(summary.contains("line 999"));
        assert!(!summary.contains("line 0 "));
        // A sparse multi-megabyte log is read from its tail only, never materialized whole.
        let sparse = std::fs::File::create(dir.join("act.jsonl")).unwrap();
        sparse.set_len(512 * 1024 * 1024).unwrap();
        drop(sparse);
        let summary = log_summary(&dir);
        assert!(summary.contains("act.jsonl"));
        assert!((summary.len() as u64) < 2 * MAX_LOG_BYTES + 1024);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
