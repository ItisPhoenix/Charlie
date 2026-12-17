//! Saved interactive lessons: helper-call drawing scripts with per-step progress, wait-for hover/click targets and a short progress log.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FILE: &str = "lessons.json";
const MAX_LESSONS: usize = 50;
const MAX_SCRIPT_CHARS: usize = 20_000;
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

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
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

fn validate(name: &str, script: &str) -> Result<(String, String), String> {
    let name = name.trim();
    let script = script.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("Give the lesson a name of 1 to 80 characters.".into());
    }
    if script.is_empty() || script.chars().count() > MAX_SCRIPT_CHARS {
        return Err("A lesson script must be 1 to 20000 characters.".into());
    }
    Ok((name.to_string(), script.to_string()))
}

fn upsert(mut lessons: Vec<Lesson>, id: Option<&str>, name: &str, script: &str) -> Result<Vec<Lesson>, String> {
    let (name, script) = validate(name, script)?;
    if let Some(existing) = id.and_then(|id| lessons.iter_mut().find(|lesson| lesson.id == id)) {
        if existing.script != script {
            existing.completed_step = 0;
        }
        existing.name = name;
        existing.script = script;
        return Ok(lessons);
    }
    if lessons.len() >= MAX_LESSONS {
        return Err("Saved lessons are full; delete one first.".into());
    }
    lessons.push(Lesson { id: uuid::Uuid::new_v4().to_string(), name, script, created_at: now_ms(), completed_step: 0, log: Vec::new() });
    Ok(lessons)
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

/// The next step that should run after `completed_step`; waits and drawing of finished steps are skipped on rerun.
#[cfg(test)]
pub(crate) fn first_pending_step(completed_step: u32, max_step: u32) -> u32 {
    if completed_step >= max_step { 1 } else { completed_step + 1 }
}

#[tauri::command]
pub fn lessons_list() -> Vec<Lesson> {
    load()
}

#[tauri::command]
pub fn lessons_save(id: Option<String>, name: String, script: String) -> Result<Lesson, String> {
    let lessons = upsert(load(), id.as_deref(), &name, &script)?;
    let saved = lessons.iter().rev().find(|lesson| Some(lesson.id.as_str()) == id.as_deref() || lesson.name == name.trim()).cloned();
    save(&lessons)?;
    saved.ok_or_else(|| "Lesson could not be saved.".into())
}

#[tauri::command]
pub fn lessons_delete(id: String) -> Result<Vec<Lesson>, String> {
    let mut lessons = load();
    lessons.retain(|lesson| lesson.id != id);
    save(&lessons)?;
    Ok(lessons)
}

#[tauri::command]
pub fn lessons_progress(id: String, completed_step: Option<u32>, log: Option<String>) -> Result<Lesson, String> {
    let mut lessons = load();
    let lesson = record_progress(&mut lessons, &id, completed_step, log.as_deref())?;
    save(&lessons)?;
    Ok(lesson)
}

#[tauri::command]
pub fn lessons_reset(id: String) -> Result<Lesson, String> {
    let mut lessons = load();
    let lesson = lessons.iter_mut().find(|lesson| lesson.id == id).ok_or("That lesson no longer exists.")?;
    lesson.completed_step = 0;
    lesson.log.clear();
    let done = lesson.clone();
    save(&lessons)?;
    Ok(done)
}

#[tauri::command]
pub fn lessons_run(app: tauri::AppHandle, id: String) -> Result<(), String> {
    use tauri::Emitter;
    let lesson = load().into_iter().find(|lesson| lesson.id == id).ok_or("That lesson no longer exists.")?;
    let label = crate::companion::cursor_overlay_label().ok_or("No screen under the cursor.")?;
    app.emit_to(&label, "companion://lesson", serde_json::json!({
        "id": lesson.id,
        "name": lesson.name,
        "script": lesson.script,
        "completedStep": lesson.completed_step,
        "log": lesson.log,
    }))
    .map_err(|error| error.to_string())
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
    fn lessons_upsert_resets_progress_when_the_script_changes() {
        let lessons = upsert(Vec::new(), None, "Open Downloads", "step(1); say(\"Hi\");").unwrap();
        assert_eq!(lessons.len(), 1);
        let id = lessons[0].id.clone();
        let mut with_progress = lessons.clone();
        record_progress(&mut with_progress, &id, Some(2), Some("hovered Save")).unwrap();
        assert_eq!(with_progress[0].completed_step, 2);
        assert_eq!(with_progress[0].log.len(), 1);
        let unchanged = upsert(with_progress.clone(), Some(&id), "Open Downloads", "step(1); say(\"Hi\");").unwrap();
        assert_eq!(unchanged[0].completed_step, 2);
        let changed = upsert(with_progress, Some(&id), "Open Downloads", "step(1); say(\"Hello\");").unwrap();
        assert_eq!(changed[0].completed_step, 0);
        assert_eq!(changed[0].log.len(), 1);
    }

    #[test]
    fn lesson_validation_and_bounds_hold() {
        assert!(validate("", "say(\"x\");").is_err());
        assert!(validate("name", "").is_err());
        assert!(upsert(vec![], None, "x", &"a".repeat(MAX_SCRIPT_CHARS + 1)).is_err());
        let lesson = Lesson { id: "a".into(), name: "a".into(), script: "x".into(), created_at: 0, completed_step: 0, log: Vec::new() };
        let mut many = vec![lesson; MAX_LESSONS];
        assert!(upsert(many.clone(), None, "extra", "say(\"x\");").is_err());
        many.pop();
        assert!(upsert(many, None, "extra", "say(\"x\");").is_ok());
    }

    #[test]
    fn resume_skips_completed_steps_and_hit_testing_is_bounded() {
        assert_eq!(first_pending_step(0, 3), 1);
        assert_eq!(first_pending_step(2, 3), 3);
        assert_eq!(first_pending_step(3, 3), 1);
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
