//! Freeze and crash evidence in `health.jsonl` (timing and code location only, never screen text or speech).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;

const PING_EVERY: Duration = Duration::from_secs(2);
/// Windows calls a window hung after about 5 s, so a stall is logged before it can be killed.
const STALL_AFTER_MS: u64 = 3000;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn log(kind: &str, detail: &str) {
    let entry = json!({ "kind": kind, "reason": detail, "at_ms": now_ms() });
    if let Ok(line) = serde_json::to_string(&entry) {
        let _ = crate::log_file::append_line(&crate::downloads::app_data_dir().join("health.jsonl"), &line);
    }
}

/// Pure: how long the main thread has owed an answer, once that passes the stall threshold.
fn stalled_for(pending_since_ms: u64, now_ms: u64) -> Option<u64> {
    if pending_since_ms == 0 {
        return None;
    }
    let waited = now_ms.saturating_sub(pending_since_ms);
    (waited >= STALL_AFTER_MS).then_some(waited)
}

/// Installs the panic hook and the UI-thread watchdog.
pub(crate) fn start(app: tauri::AppHandle) {
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map(|at| format!("{}:{}", at.file(), at.line())).unwrap_or_default();
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        log("panic", &format!("{place} thread={thread} {}", message.chars().take(300).collect::<String>()));
    }));
    let pending = Arc::new(AtomicU64::new(0));
    let _ = std::thread::Builder::new().name("ui-watchdog".into()).spawn(move || {
        let mut reported = false;
        loop {
            std::thread::sleep(PING_EVERY);
            let since = pending.load(Ordering::Acquire);
            if let Some(waited) = stalled_for(since, now_ms()) {
                if !reported {
                    log("ui_stall", &format!("main thread silent for {waited} ms"));
                    reported = true;
                }
                continue;
            }
            if since != 0 {
                continue;
            }
            if reported {
                log("ui_recovered", "main thread answering again");
                reported = false;
            }
            pending.store(now_ms(), Ordering::Release);
            let answered = Arc::clone(&pending);
            if app.run_on_main_thread(move || answered.store(0, Ordering::Release)).is_err() {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stall_is_reported_only_after_the_threshold() {
        assert_eq!(stalled_for(0, 10_000), None, "nothing owed");
        assert_eq!(stalled_for(10_000, 12_000), None, "a short wait is not a stall");
        assert_eq!(stalled_for(10_000, 13_500), Some(3500));
    }
}
