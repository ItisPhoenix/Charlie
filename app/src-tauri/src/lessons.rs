//! Saved interactive lessons: helper-call drawing scripts with per-step progress, wait-for hover/click targets and a short progress log.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FILE: &str = "lessons.json";
const MAX_LOG_LINES: usize = 100;
const WAIT_LIMIT: Duration = Duration::from_secs(30);
static WRITE: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lesson {
    pub id: String,
    pub name: String,
    pub script: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub completed_step: u32,
    #[serde(default)]
    pub log: Vec<String>,
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

fn load() -> Vec<Lesson> {
    std::fs::read(path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save(lessons: &[Lesson]) -> Result<(), String> {
    let _guard = crate::lock_recovering(&WRITE);
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(lessons).map_err(|error| error.to_string())?;
    std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &path).map_err(|error| error.to_string())
}

fn record_progress(lessons: &mut [Lesson], id: &str, completed_step: Option<u32>, log: Option<&str>) -> Result<Lesson, String> {
    let lesson = lessons.iter_mut().find(|lesson| lesson.id == id).ok_or("That lesson no longer exists.")?;
    if let Some(step) = completed_step {
        lesson.completed_step = step;
    }
    if let Some(line) = log.map(str::trim).filter(|line| !line.is_empty()) {
        let stamp = format!("{}: {}", lesson.completed_step, line.chars().take(240).collect::<String>());
        lesson.log.push(stamp);
        if lesson.log.len() > MAX_LOG_LINES {
            let excess = lesson.log.len() - MAX_LOG_LINES;
            lesson.log.drain(..excess);
        }
    }
    Ok(lesson.clone())
}

#[tauri::command]
pub fn lessons_progress(id: String, completed_step: Option<u32>, log: Option<String>) -> Result<Lesson, String> {
    let mut lessons = load();
    let lesson = record_progress(&mut lessons, &id, completed_step, log.as_deref())?;
    save(&lessons)?;
    Ok(lesson)
}

#[derive(Debug, Clone, Serialize)]
pub struct WaitDone {
    pub ok: bool,
    pub target: String,
}

fn inside(rect: (i32, i32, i32, i32), point: (i32, i32)) -> bool {
    point.0 >= rect.0 && point.0 < rect.2 && point.1 >= rect.1 && point.1 < rect.3
}

#[cfg(windows)]
fn cursor_position() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

#[cfg(not(windows))]
fn cursor_position() -> Option<(i32, i32)> {
    None
}

#[cfg(windows)]
fn key_down(vk: i32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let state = unsafe { GetAsyncKeyState(vk) };
    state < 0
}

#[cfg(not(windows))]
fn key_down(_vk: i32) -> bool {
    false
}

fn wait_for_target(target: &str, mode: &str) -> Result<WaitDone, String> {
    let click = mode == "click";
    let started = Instant::now();
    let mut seen = false;
    while started.elapsed() < WAIT_LIMIT {
        if key_down(0x1B) {
            return Err("Lesson stopped.".into());
        }
        if let Some(rect) = crate::act::named_rect(target) {
            seen = true;
            if let Some(point) = cursor_position() {
                let over = inside(rect, point);
                if over && !click {
                    std::thread::sleep(Duration::from_millis(120));
                    return Ok(WaitDone { ok: true, target: target.to_string() });
                }
                if over && click && key_down(0x01) {
                    std::thread::sleep(Duration::from_millis(260));
                    return Ok(WaitDone { ok: true, target: target.to_string() });
                }
            }
        } else if seen {
            return Err(format!("Could not find \"{target}\" on screen."));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    if seen {
        Err(format!("Timed out waiting for {} on \"{target}\".", if click { "a click" } else { "the pointer" }))
    } else {
        Err(format!("Could not find \"{target}\" on screen."))
    }
}

/// Waits until the pointer hovers over or clicks the named control; never injects input.
#[tauri::command]
pub async fn lesson_wait(target: String, mode: String) -> Result<WaitDone, String> {
    let shot_target = target.clone();
    tauri::async_runtime::spawn_blocking(move || wait_for_target(&shot_target, &mode))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_testing_is_bounded() {
        assert!(inside((10, 20, 110, 60), (10, 20)));
        assert!(inside((10, 20, 110, 60), (109, 59)));
        assert!(!inside((10, 20, 110, 60), (110, 20)));
        assert!(!inside((10, 20, 110, 60), (50, 19)));
    }

    #[test]
    fn progress_log_is_capped() {
        let lesson = Lesson { id: "a".into(), name: "a".into(), script: "x".into(), created_at: 0, completed_step: 0, log: Vec::new() };
        let mut lessons = vec![lesson];
        for i in 0..(MAX_LOG_LINES + 10) {
            record_progress(&mut lessons, "a", Some(i as u32), Some("line")).unwrap();
        }
        assert_eq!(lessons[0].log.len(), MAX_LOG_LINES);
        assert_eq!(lessons[0].completed_step, (MAX_LOG_LINES + 9) as u32);
    }
}
