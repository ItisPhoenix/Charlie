//! Background jobs: local read-only Brain tasks, or Hermes runs when Hermes is connected; saved and cancellable.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

const FILE: &str = "jobs.json";
const ROUTINE_FILE: &str = "routines.json";
const MAX_JOBS: usize = 30;
const MAX_ROUTINES: usize = 10;
const MAX_TASK_CHARS: usize = 4000;
const MIN_INTERVAL_MINUTES: u32 = 5;
const MAX_INTERVAL_MINUTES: u32 = 10_080;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub task: String,
    pub status: String,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub runner: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Routine {
    pub id: String,
    pub task: String,
    pub interval_minutes: u32,
    #[serde(default = "routine_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub next_run_at: u64,
    #[serde(default)]
    pub last_run_at: u64,
    #[serde(default)]
    pub last_status: String,
}

fn routine_enabled() -> bool {
    true
}

static WRITE: Mutex<()> = Mutex::new(());
static ROUTINES_LOCK: Mutex<()> = Mutex::new(());
static CANCELLED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

fn routines_path() -> PathBuf {
    crate::downloads::app_data_dir().join(ROUTINE_FILE)
}

fn load() -> Vec<Job> {
    std::fs::read(path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save(jobs: &[Job]) -> Result<(), String> {
    let _guard = crate::lock_recovering(&WRITE);
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(jobs).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &path).map_err(|error| error.to_string())
}

fn load_routines() -> Vec<Routine> {
    std::fs::read(routines_path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save_routines(routines: &[Routine]) -> Result<(), String> {
    let _guard = crate::lock_recovering(&WRITE);
    let path = routines_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(routines).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &path).map_err(|error| error.to_string())
}

fn valid_interval(minutes: u32) -> bool {
    (MIN_INTERVAL_MINUTES..=MAX_INTERVAL_MINUTES).contains(&minutes)
}

/// Pure: enabled routines whose scheduled time has arrived, advancing each to its next run.
fn advance_due(routines: &mut [Routine], now: u64) -> Vec<usize> {
    let mut due = Vec::new();
    for (index, routine) in routines.iter_mut().enumerate() {
        if !routine.enabled || routine.next_run_at == 0 || routine.next_run_at > now || !valid_interval(routine.interval_minutes) {
            continue;
        }
        routine.last_run_at = now;
        routine.next_run_at = now.saturating_add(u64::from(routine.interval_minutes) * 60_000);
        due.push(index);
    }
    due
}

fn kept(mut jobs: Vec<Job>) -> Vec<Job> {
    jobs.sort_by_key(|job| std::cmp::Reverse(job.created_at));
    jobs.truncate(MAX_JOBS);
    jobs
}

fn update_job(id: &str, change: impl FnOnce(&mut Job)) -> Result<Option<Job>, String> {
    let mut jobs = load();
    let Some(job) = jobs.iter_mut().find(|job| job.id == id) else { return Ok(None) };
    change(job);
    job.updated_at = now_ms();
    let result = job.clone();
    save(&jobs)?;
    Ok(Some(result))
}

fn is_cancelled(id: &str) -> bool {
    let mut slot = crate::lock_recovering(&CANCELLED);
    let set = slot.get_or_insert_with(HashSet::new);
    let found = set.contains(id);
    if found {
        set.remove(id);
    }
    found
}

fn cancelled_flag(id: &str) -> bool {
    crate::lock_recovering(&CANCELLED).as_ref().is_some_and(|set| set.contains(id))
}

fn mark_cancelled(id: &str) {
    crate::lock_recovering(&CANCELLED).get_or_insert_with(HashSet::new).insert(id.to_string());
}

#[tauri::command]
pub fn jobs_list() -> Vec<Job> {
    load()
}

fn enqueue(app: &tauri::AppHandle, task: &str, trim_finished: bool) -> Result<Job, String> {
    let task = task.trim().to_string();
    if task.is_empty() || task.chars().count() > MAX_TASK_CHARS {
        return Err("A job needs a task of 1 to 4000 characters.".into());
    }
    let mut jobs = load();
    if jobs.len() >= MAX_JOBS {
        if trim_finished {
            jobs.retain(|job| job.status == "queued" || job.status == "running");
        }
        if jobs.len() >= MAX_JOBS {
            return Err("Job history is full; clear finished jobs first.".into());
        }
    }
    let now = now_ms();
    let runner = if crate::hermes::configured() { "hermes" } else { "brain" };
    let job = Job { id: uuid::Uuid::new_v4().to_string(), task, status: "queued".into(), output: String::new(), created_at: now, updated_at: now, runner: runner.into() };
    jobs.insert(0, job.clone());
    save(&kept(jobs))?;
    let job_id = job.id.clone();
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        run_job(app_handle, job_id).await;
    });
    Ok(job)
}

#[tauri::command]
pub fn jobs_start(window: tauri::WebviewWindow, app: tauri::AppHandle, task: String) -> Result<Job, String> {
    crate::require_window(&window, &["island"])?;
    enqueue(&app, &task, false)
}

#[tauri::command]
pub fn jobs_cancel(window: tauri::WebviewWindow, id: String) -> Result<Vec<Job>, String> {
    crate::require_window(&window, &["island"])?;
    let status = load().into_iter().find(|job| job.id == id).map(|job| job.status);
    if matches!(status.as_deref(), Some("queued" | "running")) {
        mark_cancelled(&id);
        update_job(&id, |job| {
            if job.status != "done" && job.status != "failed" {
                job.status = "cancelled".into();
                job.output = "Cancelled.".into();
            }
        })?;
    }
    Ok(load())
}

#[tauri::command]
pub fn jobs_clear(window: tauri::WebviewWindow) -> Result<Vec<Job>, String> {
    crate::require_window(&window, &["island"])?;
    let active: Vec<Job> = load().into_iter().filter(|job| job.status == "queued" || job.status == "running").collect();
    save(&active)?;
    Ok(active)
}

#[tauri::command]
pub fn routines_list() -> Vec<Routine> {
    load_routines()
}

#[tauri::command]
pub fn routines_add(window: tauri::WebviewWindow, task: String, interval_minutes: u32) -> Result<Vec<Routine>, String> {
    crate::require_window(&window, &["island"])?;
    let _guard = crate::lock_recovering(&ROUTINES_LOCK);
    let task = task.trim().to_string();
    if task.is_empty() || task.chars().count() > MAX_TASK_CHARS {
        return Err("A routine needs a task of 1 to 4000 characters.".into());
    }
    if !valid_interval(interval_minutes) {
        return Err(format!("An interval must be between {MIN_INTERVAL_MINUTES} and {MAX_INTERVAL_MINUTES} minutes."));
    }
    let mut routines = load_routines();
    if routines.len() >= MAX_ROUTINES {
        return Err("You can keep up to 10 routines.".into());
    }
    let now = now_ms();
    routines.push(Routine {
        id: uuid::Uuid::new_v4().to_string(),
        task,
        interval_minutes,
        enabled: true,
        next_run_at: now.saturating_add(u64::from(interval_minutes) * 60_000),
        last_run_at: 0,
        last_status: "Scheduled".into(),
    });
    save_routines(&routines)?;
    Ok(routines)
}

#[tauri::command]
pub fn routines_toggle(window: tauri::WebviewWindow, id: String, enabled: bool) -> Result<Vec<Routine>, String> {
    crate::require_window(&window, &["island"])?;
    let _guard = crate::lock_recovering(&ROUTINES_LOCK);
    let mut routines = load_routines();
    if let Some(routine) = routines.iter_mut().find(|routine| routine.id == id) {
        routine.enabled = enabled;
        if enabled && routine.next_run_at <= now_ms() {
            routine.next_run_at = now_ms().saturating_add(u64::from(routine.interval_minutes) * 60_000);
        }
    }
    save_routines(&routines)?;
    Ok(routines)
}

#[tauri::command]
pub fn routines_remove(window: tauri::WebviewWindow, id: String) -> Result<Vec<Routine>, String> {
    crate::require_window(&window, &["island"])?;
    let _guard = crate::lock_recovering(&ROUTINES_LOCK);
    let mut routines = load_routines();
    routines.retain(|routine| routine.id != id);
    save_routines(&routines)?;
    Ok(routines)
}

/// Starts the optional routine ticker; a due routine enqueues a background job.
pub(crate) fn start_routines(app: tauri::AppHandle) {
    let _ = std::thread::Builder::new().name("charlie-routines".into()).spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(20));
        let due: Vec<(String, String)> = {
            let _guard = crate::lock_recovering(&ROUTINES_LOCK);
            let mut routines = load_routines();
            let indexes = advance_due(&mut routines, now_ms());
            if indexes.is_empty() {
                continue;
            }
            let due = indexes.iter().filter_map(|&index| routines.get(index).map(|routine| (routine.id.clone(), routine.task.clone()))).collect();
            let _ = save_routines(&routines);
            due
        };
        for (id, task) in due {
            let status = match enqueue(&app, &task, true) {
                Ok(job) => format!("Started job {}", job.id),
                Err(error) => error,
            };
            let _guard = crate::lock_recovering(&ROUTINES_LOCK);
            let mut routines = load_routines();
            if let Some(item) = routines.iter_mut().find(|item| item.id == id) {
                item.last_status = status.chars().take(200).collect();
                let _ = save_routines(&routines);
            }
        }
    });
}

async fn run_job(app: tauri::AppHandle, id: String) {
    let Some(job) = load().into_iter().find(|job| job.id == id) else { return };
    if cancelled_flag(&id) {
        let _ = is_cancelled(&id);
        return;
    }
    let _ = update_job(&id, |job| job.status = "running".into());
    let result = if job.runner == "hermes" {
        crate::hermes::run_task(&job.task).await
    } else {
        run_local_brain(&app, &id, &job.task).await
    };
    if is_cancelled(&id) {
        return;
    }
    match result {
        Ok(output) => {
            let _ = update_job(&id, |job| {
                job.status = "done".into();
                job.output = output.chars().take(8000).collect();
            });
        }
        Err(error) => {
            let _ = update_job(&id, |job| {
                job.status = "failed".into();
                job.output = error.chars().take(2000).collect();
            });
        }
    }
}

async fn run_local_brain(app: &tauri::AppHandle, id: &str, task: &str) -> Result<String, String> {
    let monitor = crate::platform::monitors::active_monitor_rect().unwrap_or((0, 0, 1920, 1080));
    let capture = tauri::async_runtime::spawn_blocking(move || crate::platform::screen_capture::capture_question(monitor).ok()).await.ok().flatten();
    let (jpeg, frame) = capture.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
    let items = frame.as_ref().map(|frame| crate::act::screen_items(monitor, Some(frame), &crate::act::Focus::default()).text);
    let input = crate::brain::TurnInput { history: Vec::new(), text: Some(task.to_string()), wav: None, jpeg, circled: None, items, pixel_signature: None, screen: None, streamed: false, read_only: true };
    let stop_id = id.to_string();
    let live = move || !cancelled_flag(&stop_id);
    let status = |_status: crate::act::Status| {};
    let hands = crate::act::Hands { monitor, generation: 0, status };
    let mut said = Vec::new();
    crate::brain::turn(app, input, live, hands, |line| {
        if !line.say.is_empty() {
            said.push(line.say);
        }
    })
    .await?;
    let output = said.join(" ");
    if output.trim().is_empty() {
        Err("The Brain sent no reply.".into())
    } else {
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: &str, status: &str, at: u64) -> Job {
        Job { id: id.into(), task: format!("task {id}"), status: status.into(), output: String::new(), created_at: at, updated_at: at, runner: "brain".into() }
    }

    #[test]
    fn history_is_newest_first_and_bounded() {
        let jobs: Vec<Job> = (0..40).map(|i| job(&format!("j{i}"), "done", i)).collect();
        let kept = kept(jobs);
        assert_eq!(kept.len(), MAX_JOBS);
        assert_eq!(kept[0].id, "j39");
        assert_eq!(kept.last().unwrap().id, "j10");
    }

    #[test]
    fn cancellation_flag_is_one_shot() {
        let id = format!("test-{}", uuid::Uuid::new_v4());
        mark_cancelled(&id);
        assert!(cancelled_flag(&id));
        assert!(is_cancelled(&id));
        assert!(!cancelled_flag(&id));
    }

    fn routine(id: &str, enabled: bool, due: u64, interval_minutes: u32) -> Routine {
        Routine { id: id.into(), task: "Summarize the screen".into(), interval_minutes, enabled, next_run_at: due, last_run_at: 0, last_status: String::new() }
    }

    #[test]
    fn routines_fire_when_due_and_advance_by_their_interval() {
        let mut routines = vec![routine("due", true, 1_000, 10), routine("later", true, 10_000_000, 10), routine("off", false, 1_000, 10)];
        assert!(advance_due(&mut routines, 999).is_empty());
        assert_eq!(advance_due(&mut routines, 1_000), vec![0]);
        assert_eq!(routines[0].last_run_at, 1_000);
        assert_eq!(routines[0].next_run_at, 1_000 + 10 * 60_000);
        assert!(advance_due(&mut routines, 2_000).is_empty());
        assert_eq!(advance_due(&mut routines, 1_000 + 10 * 60_000), vec![0]);
        assert_eq!(advance_due(&mut routines, 10_000_000), vec![0, 1]);
    }

    #[test]
    fn routine_intervals_are_bounded() {
        assert!(valid_interval(5) && valid_interval(10_080));
        assert!(!valid_interval(0) && !valid_interval(4) && !valid_interval(10_081));
        let mut routines = vec![routine("bad", true, 1, 1)];
        assert!(advance_due(&mut routines, 100).is_empty());
    }
}
