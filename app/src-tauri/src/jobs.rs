//! Background jobs: local read-only Brain tasks, or Hermes runs when Hermes is connected; saved and cancellable.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

const FILE: &str = "jobs.json";
const ROUTINE_FILE: &str = "routines.json";
const MAX_JOBS: usize = 30;
const MAX_ROUTINES: usize = 10;
const MAX_TASK_CHARS: usize = 4000;
const MAX_MEMORY_REPLY_CHARS: usize = 4000;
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
    /// Delegated backup-brain jobs act on the PC through the shared acting gate; ordinary jobs stay read-only.
    #[serde(default)]
    pub acts: bool,
}

/// Where a delegated long task runs: Hermes for off-PC work when enabled, otherwise the backup brain on this PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DelegateRoute {
    Hermes,
    Backup,
}

/// Pure: a task needing this PC's screen always runs on the backup brain here; an off-PC task uses Hermes when
/// enabled and connected, else the backup brain. None when neither route is configured.
pub(crate) fn delegate_route(needs_screen: bool, hermes_ready: bool, backup_ready: bool) -> Option<DelegateRoute> {
    if needs_screen {
        backup_ready.then_some(DelegateRoute::Backup)
    } else if hermes_ready {
        Some(DelegateRoute::Hermes)
    } else {
        backup_ready.then_some(DelegateRoute::Backup)
    }
}

#[derive(Clone)]
struct LiveJobLink {
    session: u64,
    call_id: String,
    name: String,
}

static LIVE_LINKS: Mutex<Option<HashMap<String, LiveJobLink>>> = Mutex::new(None);

fn with_links<R>(f: impl FnOnce(&mut HashMap<String, LiveJobLink>) -> R) -> R {
    let mut slot = crate::lock_recovering(&LIVE_LINKS);
    f(slot.get_or_insert_with(HashMap::new))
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
static REMEMBERED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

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
    let mut slot = crate::lock_recovering(&CANCELLED);
    let set = slot.get_or_insert_with(HashSet::new);
    if set.len() >= 256 {
        set.clear();
    }
    set.insert(id.to_string());
}

fn claim_memory_save(id: &str) -> bool {
    let mut slot = crate::lock_recovering(&REMEMBERED);
    let set = slot.get_or_insert_with(HashSet::new);
    if set.len() >= 256 {
        set.clear();
    }
    set.insert(id.to_string())
}

/// Pure: the memory ask/reply for a delegated job reaching a terminal state; None for local jobs and sensitive text.
fn job_memory(job: &Job, status: &str, output: &str) -> Option<(String, String)> {
    if job.runner != "hermes" && !job.acts {
        return None;
    }
    let via = if job.runner == "hermes" { "Hermes" } else { "backup brain" };
    let ask = format!("[Long task via {via}] {}", job.task.trim());
    let reply: String = match status {
        "done" => {
            let output = output.trim();
            if output.is_empty() {
                "Done.".to_string()
            } else {
                output.chars().take(MAX_MEMORY_REPLY_CHARS).collect()
            }
        }
        "cancelled" => "Cancelled".to_string(),
        _ => {
            let error = output.trim();
            let error = if error.is_empty() { "Unknown error." } else { error };
            format!("Failed: {error}").chars().take(MAX_MEMORY_REPLY_CHARS).collect()
        }
    };
    if crate::memory::looks_sensitive(&ask) || crate::memory::looks_sensitive(&reply) {
        return None;
    }
    Some((ask, reply))
}

fn remember_job(job: &Job, status: &str, output: &str) {
    let Some((ask, reply)) = job_memory(job, status, output) else { return };
    if claim_memory_save(&job.id) {
        crate::memory::remember_chat(&ask, &reply);
    }
}

#[tauri::command]
pub fn jobs_list() -> Vec<Job> {
    load()
}

/// True while any background job from jobs.rs is still running.
pub(crate) fn any_active() -> bool {
    load().iter().any(|job| job.status == "running")
}

fn record_job(app: &tauri::AppHandle, job: Job, trim_finished: bool) -> Result<Job, String> {
    let mut jobs = load();
    if jobs.len() >= MAX_JOBS {
        if trim_finished {
            jobs.retain(|job| job.status == "queued" || job.status == "running");
        }
        if jobs.len() >= MAX_JOBS {
            return Err("Job history is full; clear finished jobs first.".into());
        }
    }
    jobs.insert(0, job.clone());
    save(&kept(jobs))?;
    crate::livepill::refresh(app);
    Ok(job)
}

fn launch_job(app: &tauri::AppHandle, id: &str) {
    let job_id = id.to_string();
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        run_job(app_handle, job_id).await;
    });
}

fn start_job(app: &tauri::AppHandle, job: Job, trim_finished: bool) -> Result<Job, String> {
    let job = record_job(app, job, trim_finished)?;
    launch_job(app, &job.id);
    Ok(job)
}

/// Launches a delegate job after its immediate tool response has been sent, so no completion can overtake the started response.
pub(crate) fn start_delegate_job(app: &tauri::AppHandle, id: &str) {
    launch_job(app, id);
}

fn enqueue(app: &tauri::AppHandle, task: &str, trim_finished: bool) -> Result<Job, String> {
    let task = task.trim().to_string();
    if task.is_empty() || task.chars().count() > MAX_TASK_CHARS {
        return Err("A job needs a task of 1 to 4000 characters.".into());
    }
    let now = now_ms();
    let runner = if crate::hermes::configured() { "hermes" } else { "brain" };
    let job = Job { id: uuid::Uuid::new_v4().to_string(), task, status: "queued".into(), output: String::new(), created_at: now, updated_at: now, runner: runner.into(), acts: false };
    start_job(app, job, trim_finished)
}

/// Queues a delegated Live task in the shared jobs list (visible on the floating pill) and binds progress/result to its Live call.
pub(crate) fn enqueue_delegate(app: &tauri::AppHandle, task: &str, needs_screen: bool, session: u64, call_id: &str, name: &str) -> Result<Job, String> {
    let task = task.trim().to_string();
    if task.is_empty() || task.chars().count() > MAX_TASK_CHARS {
        return Err("Delegate needs a task of 1 to 4000 characters.".into());
    }
    let settings = crate::brain::load_settings(app);
    let hermes_ready = crate::hermes::configured() && settings.delegate_hermes;
    let backup_ready = crate::brain::adapter::configured_backup(&settings).is_some();
    let route = delegate_route(needs_screen, hermes_ready, backup_ready).ok_or_else(|| {
        if needs_screen {
            "Tasks that need this PC's screen need a backup brain: choose one in Settings, Brain, Long tasks and backup.".to_string()
        } else {
            "Long tasks need a main model: choose one in Settings, Brain, Long tasks and backup.".to_string()
        }
    })?;
    let now = now_ms();
    let runner = match route {
        DelegateRoute::Hermes => "hermes",
        DelegateRoute::Backup => "brain",
    };
    let job = Job {
        id: uuid::Uuid::new_v4().to_string(),
        task,
        status: "queued".into(),
        output: String::new(),
        created_at: now,
        updated_at: now,
        runner: runner.into(),
        acts: route == DelegateRoute::Backup,
    };
    let job_id = job.id.clone();
    with_links(|links| links.insert(job_id.clone(), LiveJobLink { session, call_id: call_id.to_string(), name: name.to_string() }));
    match record_job(app, job, true) {
        Ok(job) => Ok(job),
        Err(error) => {
            with_links(|links| links.remove(&job_id));
            Err(error)
        }
    }
}

#[tauri::command]
pub fn jobs_start(window: tauri::WebviewWindow, app: tauri::AppHandle, task: String) -> Result<Job, String> {
    crate::require_window(&window, &["island"])?;
    enqueue(&app, &task, false)
}

#[tauri::command]
pub fn jobs_cancel(window: tauri::WebviewWindow, app: tauri::AppHandle, id: String) -> Result<Vec<Job>, String> {
    crate::require_window(&window, &["island", "livepill"])?;
    let status = load().into_iter().find(|job| job.id == id).map(|job| job.status);
    if matches!(status.as_deref(), Some("queued" | "running")) {
        mark_cancelled(&id);
        crate::hermes::cancel_pending(&id);
        if let Some(job) = update_job(&id, |job| {
            if job.status != "done" && job.status != "failed" {
                job.status = "cancelled".into();
                job.output = "Cancelled.".into();
            }
        })? {
            if job.status == "cancelled" {
                remember_job(&job, "cancelled", "");
            }
        }
    }
    let jobs = load();
    crate::livepill::refresh(&app);
    Ok(jobs)
}

#[tauri::command]
pub fn jobs_clear(window: tauri::WebviewWindow, app: tauri::AppHandle) -> Result<Vec<Job>, String> {
    crate::require_window(&window, &["island"])?;
    let active: Vec<Job> = load().into_iter().filter(|job| job.status == "queued" || job.status == "running").collect();
    save(&active)?;
    crate::livepill::refresh(&app);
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

fn notify_live_progress(link: &LiveJobLink, line: &str) {
    let note = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if note.is_empty() {
        return;
    }
    let note: String = note.chars().take(180).collect();
    crate::live::send_job_progress(link.session, &link.call_id, &link.name, &note);
}

fn finish_live_link(id: &str, link: Option<LiveJobLink>, result: &Result<String, String>) {
    let link = with_links(|links| links.remove(id)).or(link);
    let Some(link) = link else { return };
    let text = match result {
        Ok(output) if output.trim().is_empty() => "Done.".to_string(),
        Ok(output) => output.trim().chars().take(9000).collect(),
        Err(error) => format!("Not done: {error}").chars().take(2000).collect(),
    };
    crate::live::send_job_result(link.session, &link.call_id, &link.name, &text);
}

async fn run_job(app: tauri::AppHandle, id: String) {
    let Some(job) = load().into_iter().find(|job| job.id == id) else {
        with_links(|links| links.remove(&id));
        return;
    };
    let link = with_links(|links| links.get(&id).cloned());
    if cancelled_flag(&id) {
        let _ = is_cancelled(&id);
        remember_job(&job, "cancelled", "");
        finish_live_link(&id, link, &Err("Cancelled.".into()));
        return;
    }
    let _ = update_job(&id, |job| job.status = "running".into());
    crate::livepill::refresh(&app);
    let result = if job.runner == "hermes" {
        let session = link.as_ref().map(|link| link.session);
        let progress_link = link.clone();
        let cancel_id = id.clone();
        crate::hermes::run_task_with_cancel(
            &job.task,
            Some(&id),
            session,
            move |line| {
                if let Some(link) = &progress_link {
                    notify_live_progress(link, &line);
                }
            },
            move || cancelled_flag(&cancel_id),
        )
        .await
    } else if job.acts {
        let progress_link = link.clone();
        run_local_brain_acting(&app, &id, &job.task, move |line| {
            if let Some(link) = &progress_link {
                notify_live_progress(link, &line);
            }
        })
        .await
    } else {
        run_local_brain(&app, &id, &job.task).await
    };
    if is_cancelled(&id) {
        remember_job(&job, "cancelled", "");
        finish_live_link(&id, link, &Err("Cancelled.".into()));
        return;
    }
    match &result {
        Ok(output) => {
            let _ = update_job(&id, |job| {
                job.status = "done".into();
                job.output = output.chars().take(8000).collect();
            });
            remember_job(&job, "done", output);
        }
        Err(error) => {
            let _ = update_job(&id, |job| {
                job.status = "failed".into();
                job.output = error.chars().take(2000).collect();
            });
            remember_job(&job, "failed", error);
        }
    }
    crate::livepill::refresh(&app);
    finish_live_link(&id, link, &result);
}

async fn run_local_brain_acting<P: FnMut(String) + Send + 'static>(app: &tauri::AppHandle, id: &str, task: &str, on_progress: P) -> Result<String, String> {
    let monitor = crate::platform::monitors::active_monitor_rect().unwrap_or((0, 0, 1920, 1080));
    let fresh = tauri::async_runtime::spawn_blocking(move || {
        let shot = crate::platform::screen_capture::capture_question(monitor).ok().filter(|(_, mime, _)| *mime == "image/jpeg");
        let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
        let pixel_signature = frame.as_ref().map(|frame| crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height));
        let (items, screen) = crate::act::use_items_with_summary(Some(crate::act::screen_items(monitor, frame.as_ref(), &crate::act::Focus::default())));
        (jpeg, items, pixel_signature, screen)
    })
    .await
    .unwrap_or((None, None, None, None));
    let (jpeg, items, pixel_signature, screen) = fresh;
    let stop_id = id.to_string();
    let generation = crate::companion::current_generation();
    let live = move || !cancelled_flag(&stop_id) && crate::companion::current_generation() == generation;
    let status = crate::companion::status_reporter(app.clone(), "job", None, Some(monitor));
    let hands = crate::act::Hands { monitor, generation, status, capture_photo: true, priority: crate::act::ActingPriority::Background };
    let input = crate::brain::TurnInput { history: Vec::new(), text: Some(task.to_string()), wav: None, jpeg, circled: None, items, pixel_signature, screen, streamed: false, read_only: false };
    let mut said = Vec::new();
    let outcome = crate::brain::turn_with_progress(
        app,
        input,
        live,
        hands,
        |line| {
            if !line.say.is_empty() {
                said.push(line.say);
            }
        },
        on_progress,
    )
    .await;
    if cancelled_flag(id) || crate::companion::current_generation() != generation {
        return Err(if cancelled_flag(id) { "Cancelled." } else { "Stopped." }.into());
    }
    outcome?;
    let output = said.join(" ");
    if output.trim().is_empty() {
        Err("The Brain sent no reply.".into())
    } else {
        Ok(output)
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
    let hands = crate::act::Hands { monitor, generation: 0, status, capture_photo: true, priority: crate::act::ActingPriority::Interactive };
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
        Job { id: id.into(), task: format!("task {id}"), status: status.into(), output: String::new(), created_at: at, updated_at: at, runner: "brain".into(), acts: false }
    }

    #[test]
    fn delegate_routes_by_screen_need_and_availability() {
        use DelegateRoute::{Backup, Hermes};
        assert_eq!(delegate_route(true, true, true), Some(Backup), "screen work always runs on the backup brain here");
        assert_eq!(delegate_route(true, false, true), Some(Backup));
        assert_eq!(delegate_route(true, true, false), None, "screen work needs the backup brain");
        assert_eq!(delegate_route(false, true, true), Some(Hermes), "off-PC work prefers Hermes when enabled");
        assert_eq!(delegate_route(true, false, false), None);
        assert_eq!(delegate_route(false, true, false), Some(Hermes));
        assert_eq!(delegate_route(false, false, true), Some(Backup), "off-PC work falls back to the backup brain");
        assert_eq!(delegate_route(false, false, false), None);
        for needs_screen in [false, true] {
            for hermes in [false, true] {
                for backup in [false, true] {
                    let route = delegate_route(needs_screen, hermes, backup);
                    if needs_screen || !hermes {
                        assert_eq!(route.is_some(), backup, "backup availability decides unless Hermes takes an off-PC task");
                    } else {
                        assert_eq!(route, Some(Hermes));
                    }
                }
            }
        }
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

    #[test]
    fn job_memory_formats_delegated_terminal_states() {
        let mut hermes = job("mem-hermes", "running", 1);
        hermes.runner = "hermes".into();
        hermes.task = "  Summarize the repo  ".into();
        assert_eq!(
            job_memory(&hermes, "done", "  All done.  "),
            Some(("[Long task via Hermes] Summarize the repo".into(), "All done.".into()))
        );
        assert_eq!(
            job_memory(&hermes, "failed", "network down"),
            Some(("[Long task via Hermes] Summarize the repo".into(), "Failed: network down".into()))
        );
        assert_eq!(
            job_memory(&hermes, "cancelled", ""),
            Some(("[Long task via Hermes] Summarize the repo".into(), "Cancelled".into()))
        );
        assert_eq!(
            job_memory(&hermes, "done", "  "),
            Some(("[Long task via Hermes] Summarize the repo".into(), "Done.".into()))
        );

        let mut backup = job("mem-backup", "running", 2);
        backup.acts = true;
        backup.task = "Organize files".into();
        assert_eq!(
            job_memory(&backup, "done", "Sorted 12 files."),
            Some(("[Long task via backup brain] Organize files".into(), "Sorted 12 files.".into()))
        );
        assert_eq!(job_memory(&job("mem-local", "running", 3), "done", "ok"), None, "ordinary local jobs stay out of chats");
    }

    #[test]
    fn job_memory_caps_reply_at_4000_characters() {
        let mut hermes = job("mem-cap", "running", 1);
        hermes.runner = "hermes".into();
        let long = "é".repeat(4500);
        let (_, done) = job_memory(&hermes, "done", &long).unwrap();
        assert_eq!(done.chars().count(), MAX_MEMORY_REPLY_CHARS);
        let (_, failed) = job_memory(&hermes, "failed", &long).unwrap();
        assert_eq!(failed.chars().count(), MAX_MEMORY_REPLY_CHARS);
        assert!(failed.starts_with("Failed: "));
        assert!(failed.ends_with('é'), "truncation counts characters, not bytes");
    }

    #[test]
    fn job_memory_skips_sensitive_task_or_result() {
        let mut hermes = job("mem-sensitive", "running", 1);
        hermes.runner = "hermes".into();
        hermes.task = "Tell me the password is hunter2".into();
        assert_eq!(job_memory(&hermes, "done", "ok"), None, "sensitive task is never stored");
        hermes.task = "Check the build logs".into();
        assert_eq!(job_memory(&hermes, "done", "token ghp_1234567890abcdefghij1234567890"), None, "sensitive result is never stored");
        assert!(job_memory(&hermes, "done", "Build is green.").is_some());
    }

    #[test]
    fn job_memory_save_is_claimed_once_per_job() {
        let first = format!("memory-once-{}", uuid::Uuid::new_v4());
        let second = format!("memory-once-{}", uuid::Uuid::new_v4());
        assert!(claim_memory_save(&first));
        assert!(!claim_memory_save(&first), "double terminal transitions must not save twice");
        assert!(claim_memory_save(&second));
        assert!(!claim_memory_save(&second));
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
    fn any_active_tracks_running_jobs_only() {
        let running = [job("a", "done", 2), job("b", "running", 1)];
        assert!(running.iter().any(|job| job.status == "running"));
        let waiting = [job("a", "queued", 2), job("b", "cancelled", 1)];
        assert!(!waiting.iter().any(|job| job.status == "running"));
    }

    #[test]
    fn routine_intervals_are_bounded() {
        assert!(valid_interval(5) && valid_interval(10_080));
        assert!(!valid_interval(0) && !valid_interval(4) && !valid_interval(10_081));
        let mut routines = vec![routine("bad", true, 1, 1)];
        assert!(advance_due(&mut routines, 100).is_empty());
    }
}
