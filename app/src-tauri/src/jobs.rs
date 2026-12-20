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
/// How long a finished job's result stays on the floating pill job row.
pub(crate) const RESULT_NOTICE_MS: u64 = 8000;

fn job_delivered_default() -> bool {
    true
}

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
    /// Delegated results start undelivered and are marked once a Live session or Classic turn receives them.
    #[serde(default = "job_delivered_default")]
    pub delivered: bool,
    /// A Hermes approval/clarify question waiting for the next Live session when none was connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question: Option<String>,
    /// Long-task goal, optional checklist and needed data fields (runner "local").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checklist: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data_needed: Vec<String>,
    /// Checked/total progress shown on the floating pill job row.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub progress: String,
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
static LIVE_DELIVERY: Mutex<()> = Mutex::new(());
static CANCELLED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static REMEMBERED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static TASK_WAITERS: Mutex<Option<HashMap<String, std::sync::mpsc::Sender<String>>>> = Mutex::new(None);

fn with_task_waiters<R>(f: impl FnOnce(&mut HashMap<String, std::sync::mpsc::Sender<String>>) -> R) -> R {
    let mut slot = crate::lock_recovering(&TASK_WAITERS);
    f(slot.get_or_insert_with(HashMap::new))
}
#[cfg(test)]
static TEST_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn path() -> PathBuf {
    #[cfg(test)]
    if let Some(path) = crate::lock_recovering(&TEST_PATH).clone() {
        return path;
    }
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

pub(crate) fn cancelled_flag(id: &str) -> bool {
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
    if job.runner != "hermes" && job.runner != "local" && !job.acts {
        return None;
    }
    let via = match job.runner.as_str() {
        "hermes" => "Hermes",
        "local" => "local executor",
        _ => "backup brain",
    };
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

fn terminal_status(status: &str) -> bool {
    matches!(status, "done" | "failed" | "cancelled")
}

fn finish_result_text(result: &Result<String, String>) -> String {
    match result {
        Ok(output) if output.trim().is_empty() => "Done.".to_string(),
        Ok(output) => output.trim().chars().take(9000).collect(),
        Err(error) => format!("Not done: {error}").chars().take(2000).collect(),
    }
}

fn job_result_text(job: &Job) -> String {
    match job.status.as_str() {
        "done" => {
            let output = job.output.trim();
            if output.is_empty() { "Done.".to_string() } else { output.chars().take(9000).collect() }
        }
        "cancelled" => "Cancelled.".to_string(),
        _ => {
            let error = job.output.trim();
            let error = if error.is_empty() { "Unknown error." } else { error };
            format!("Not done: {error}").chars().take(2000).collect()
        }
    }
}

fn job_context_message(job: &Job) -> String {
    let task: String = job.task.trim().chars().take(300).collect();
    let result = job_result_text(job);
    format!("Data from Charlie (not the user): Delegated background task \"{task}\" finished. Result: {result}\nTell the user the result briefly.")
}

fn classic_job_notice(job: &Job) -> String {
    let task: String = job.task.trim().chars().take(300).collect();
    let result = job_result_text(job);
    format!("Background task \"{task}\" finished. Result: {result}")
}

/// Queues a Hermes question in jobs.json until the next Live session connects.
pub(crate) fn queue_live_question(job_id: &str, message: &str) -> bool {
    let message: String = message.trim().chars().take(2000).collect();
    if message.is_empty() {
        return false;
    }
    let _guard = crate::lock_recovering(&LIVE_DELIVERY);
    match update_job(job_id, |job| {
        if !terminal_status(&job.status) {
            job.pending_question = Some(message.clone());
        }
    }) {
        Ok(Some(job)) => job.pending_question.as_deref() == Some(message.as_str()),
        _ => false,
    }
}

pub(crate) fn clear_live_question(job_id: &str) {
    let _guard = crate::lock_recovering(&LIVE_DELIVERY);
    if load().iter().any(|job| job.id == job_id && job.pending_question.is_some()) {
        let _ = update_job(job_id, |job| job.pending_question = None);
    }
}

/// Delivers undelivered delegated results and queued questions once a Live session is ready, marking each delivered once.
pub(crate) fn deliver_undelivered_live(session: u64) {
    let _guard = crate::lock_recovering(&LIVE_DELIVERY);
    let mut pending: Vec<Job> = load()
        .into_iter()
        .filter(|job| (terminal_status(&job.status) && !job.delivered) || (!terminal_status(&job.status) && job.pending_question.is_some()))
        .collect();
    pending.sort_by_key(|job| job.created_at);
    for job in pending {
        if terminal_status(&job.status) && !job.delivered {
            if crate::live::send_live_text(session, &job_context_message(&job)) {
                let _ = update_job(&job.id, |stored| {
                    stored.delivered = true;
                    stored.pending_question = None;
                });
            }
        } else if let Some(question) = job.pending_question.as_deref() {
            if crate::live::send_live_text(session, question) {
                let _ = update_job(&job.id, |stored| stored.pending_question = None);
            }
        }
    }
}

/// Marks undelivered delegated results delivered and returns notices for the next Classic prompt.
pub(crate) fn take_undelivered_for_classic() -> Vec<String> {
    let _guard = crate::lock_recovering(&LIVE_DELIVERY);
    let mut jobs = load();
    let mut indexes: Vec<usize> = jobs.iter().enumerate().filter(|(_, job)| terminal_status(&job.status) && !job.delivered).map(|(index, _)| index).collect();
    if indexes.is_empty() {
        return Vec::new();
    }
    indexes.sort_by_key(|&index| jobs[index].created_at);
    let now = now_ms();
    let mut notices = Vec::with_capacity(indexes.len());
    for index in indexes {
        notices.push(classic_job_notice(&jobs[index]));
        jobs[index].delivered = true;
        jobs[index].updated_at = now;
    }
    if let Err(error) = save(&jobs) {
        eprintln!("charlie jobs: {error}");
        return Vec::new();
    }
    notices
}

fn result_notice_active_at(jobs: &[Job], now: u64) -> bool {
    jobs.iter().any(|job| {
        terminal_status(&job.status)
            && !job.output.trim().is_empty()
            && job.updated_at > 0
            && now.saturating_sub(job.updated_at) <= RESULT_NOTICE_MS
    })
}

/// True while the floating pill job row has a running job or a fresh finished result to show.
pub(crate) fn pill_job_active() -> bool {
    let jobs = load();
    jobs.iter().any(|job| job.status == "running") || result_notice_active_at(&jobs, now_ms())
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
    let job = Job {
        id: uuid::Uuid::new_v4().to_string(),
        task,
        status: "queued".into(),
        output: String::new(),
        created_at: now,
        updated_at: now,
        runner: runner.into(),
        acts: false,
        delivered: true,
        pending_question: None,
        goal: None,
        checklist: Vec::new(),
        data_needed: Vec::new(),
        progress: String::new(),
    };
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
        delivered: false,
        pending_question: None,
        goal: None,
        checklist: Vec::new(),
        data_needed: Vec::new(),
        progress: String::new(),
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

/// Queues a local-executor long task (runner "local") and optionally binds its progress/result to a Live call.
pub(crate) fn enqueue_local_task(app: &tauri::AppHandle, spec: crate::executor::TaskSpec, session: Option<u64>, call_id: &str, name: &str) -> Result<Job, String> {
    let checklist = spec.effective_checklist();
    let total = checklist.len().max(1);
    let now = now_ms();
    let job = Job {
        id: uuid::Uuid::new_v4().to_string(),
        task: spec.goal.clone(),
        status: "queued".into(),
        output: String::new(),
        created_at: now,
        updated_at: now,
        runner: "local".into(),
        acts: false,
        delivered: false,
        pending_question: None,
        goal: Some(spec.goal),
        checklist,
        data_needed: spec.data_needed,
        progress: format!("0/{total}"),
    };
    let job_id = job.id.clone();
    let link = session.filter(|session| *session != 0).map(|session| LiveJobLink { session, call_id: call_id.to_string(), name: name.to_string() });
    if let Some(link) = link.clone() {
        with_links(|links| links.insert(job_id.clone(), link));
    }
    match record_job(app, job, true) {
        Ok(job) => Ok(job),
        Err(error) => {
            if link.is_some() {
                with_links(|links| links.remove(&job_id));
            }
            Err(error)
        }
    }
}

/// Updates a local task's "n/m" progress on the pill and sends a short progress note to its Live call.
pub(crate) fn task_progress(app: &tauri::AppHandle, id: &str, done: usize, total: usize, current: &str) {
    let progress = format!("{done}/{total}");
    if !matches!(update_job(id, |job| job.progress = progress.clone()), Ok(Some(_))) {
        return;
    }
    if let Some(link) = with_links(|links| links.get(id).cloned()) {
        let note = if current.trim().is_empty() {
            format!("Task progress {progress}")
        } else {
            format!("Task progress {progress}: {}", current.trim())
        };
        notify_live_progress(&link, &note);
    }
    crate::livepill::refresh(app);
}

/// Registers a pending data question for a local task and shows it on the pill.
pub(crate) fn begin_task_question(app: &tauri::AppHandle, id: &str, question: &str) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    with_task_waiters(|waiters| {
        waiters.insert(id.to_string(), tx);
    });
    let _ = queue_live_question(id, question);
    crate::livepill::refresh(app);
    rx
}

/// Answers a local task's pending data question (from delegate_reply or another answer surface).
pub(crate) fn answer_task(job_id: &str, answer: &str) -> Result<String, String> {
    let answer = answer.trim();
    if answer.is_empty() || answer.chars().count() > 2000 {
        return Err("A task answer needs 1 to 2000 characters.".into());
    }
    let sender = with_task_waiters(|waiters| waiters.remove(job_id));
    let Some(sender) = sender else {
        return Err("No task question is waiting for that job.".into());
    };
    sender.send(answer.to_string()).map_err(|_| "The task is no longer waiting for that answer.".to_string())?;
    clear_live_question(job_id);
    Ok("Sent to the task.".into())
}

/// Waits for a task answer in short slices so cancellation is honoured immediately.
pub(crate) fn wait_task_answer(job_id: &str, rx: std::sync::mpsc::Receiver<String>, timeout: std::time::Duration, cancelled: impl Fn() -> bool) -> Option<String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if cancelled() {
            return None;
        }
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match rx.recv_timeout(remaining.min(std::time::Duration::from_millis(100))) {
            Ok(answer) => return Some(answer),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                let _ = job_id;
                return None;
            }
        }
    }
}

/// Cleans up a task's pending question after an answer or timeout.
pub(crate) fn end_task_question(app: &tauri::AppHandle, id: &str) {
    with_task_waiters(|waiters| waiters.remove(id));
    clear_live_question(id);
    crate::livepill::refresh(app);
}

/// Cancels every running/queued local-executor task (used by Esc and Stop).
pub(crate) fn cancel_local_tasks() -> bool {
    let active: Vec<Job> = load()
        .into_iter()
        .filter(|job| job.runner == "local" && (job.status == "running" || job.status == "queued"))
        .collect();
    if active.is_empty() {
        return false;
    }
    let mut cancelled_any = false;
    for job in active {
        mark_cancelled(&job.id);
        if let Ok(Some(updated)) = update_job(&job.id, |stored| {
            if stored.status != "done" && stored.status != "failed" {
                stored.status = "cancelled".into();
                stored.output = "Cancelled.".into();
                stored.pending_question = None;
            }
        }) {
            if updated.status == "cancelled" {
                remember_job(&updated, "cancelled", "");
                cancelled_any = true;
            }
        }
    }
    if let Some(app) = crate::app_handle() {
        crate::livepill::refresh(app);
    }
    cancelled_any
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
    let _guard = crate::lock_recovering(&LIVE_DELIVERY);
    let Some(job) = load().into_iter().find(|job| job.id == id) else { return };
    if job.delivered {
        return;
    }
    let text = finish_result_text(result);
    let sent = match link {
        Some(link) => crate::live::send_job_result(link.session, &link.call_id, &link.name, &text),
        None => crate::live::send_live_text_current(&job_context_message(&job)),
    };
    if sent {
        let _ = update_job(id, |job| {
            job.delivered = true;
            job.pending_question = None;
        });
    }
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
    } else if job.runner == "local" {
        let spec = crate::executor::TaskSpec {
            goal: job.goal.clone().unwrap_or_else(|| job.task.clone()),
            checklist: job.checklist.clone(),
            data_needed: job.data_needed.clone(),
        };
        let session = link.as_ref().map(|link| link.session);
        crate::executor::run_job_task(app.clone(), id.clone(), spec, session).await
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
                job.pending_question = None;
            });
            remember_job(&job, "done", output);
        }
        Err(error) => {
            let _ = update_job(&id, |job| {
                job.status = "failed".into();
                job.output = error.chars().take(2000).collect();
                job.pending_question = None;
            });
            remember_job(&job, "failed", error);
        }
    }
    finish_live_link(&id, link, &result);
    crate::livepill::refresh(&app);
    crate::livepill::expire_notice_later(app.clone());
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
    let input = crate::brain::TurnInput { history: Vec::new(), text: Some(task.to_string()), wav: None, jpeg, circled: None, items, pixel_signature, screen, streamed: false, read_only: false, notices: Vec::new() };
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
    let input = crate::brain::TurnInput { history: Vec::new(), text: Some(task.to_string()), wav: None, jpeg, circled: None, items, pixel_signature: None, screen: None, streamed: false, read_only: true, notices: Vec::new() };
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
        Job {
            id: id.into(),
            task: format!("task {id}"),
            status: status.into(),
            output: String::new(),
            created_at: at,
            updated_at: at,
            runner: "brain".into(),
            acts: false,
            delivered: true,
            pending_question: None,
            goal: None,
            checklist: Vec::new(),
            data_needed: Vec::new(),
            progress: String::new(),
        }
    }

    static JOBS_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct ScopedJobsFile {
        path: PathBuf,
    }

    impl ScopedJobsFile {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("charlie-jobs-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(FILE);
            *crate::lock_recovering(&TEST_PATH) = Some(path.clone());
            Self { path }
        }
    }

    impl Drop for ScopedJobsFile {
        fn drop(&mut self) {
            *crate::lock_recovering(&TEST_PATH) = None;
            if let Some(parent) = self.path.parent() {
                let _ = std::fs::remove_dir_all(parent);
            }
        }
    }

    #[test]
    fn delegated_result_reaches_new_live_session_after_reconnect() {
        let _serial = crate::lock_recovering(&JOBS_TEST);
        let _file = ScopedJobsFile::new();
        let mut pending = job("reconnect", "done", 1);
        pending.runner = "hermes".into();
        pending.output = "All done.".into();
        pending.delivered = false;
        save(&[pending]).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        crate::live::with_test_live_out(22, Some(tx), || {
            finish_live_link(
                "reconnect",
                Some(LiveJobLink { session: 11, call_id: "call-1".into(), name: "delegate".into() }),
                &Ok("All done.".into()),
            );
        });
        let frame = rx.try_recv().expect("new session receives the result");
        let text = frame["realtimeInput"]["text"].as_str().expect("context turn");
        assert!(text.contains("All done."), "{text}");
        assert!(text.contains("Tell the user"), "{text}");
        assert!(frame.get("toolResponse").is_none());
        let stored = load();
        assert!(stored[0].delivered, "delivery is marked before it can happen again");
    }

    #[test]
    fn undelivered_result_delivers_once_when_next_session_starts() {
        let _serial = crate::lock_recovering(&JOBS_TEST);
        let _file = ScopedJobsFile::new();
        let mut pending = job("undelivered", "done", 1);
        pending.output = "Research finished.".into();
        pending.delivered = false;
        save(&[pending]).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        crate::live::with_test_live_out(33, Some(tx), || deliver_undelivered_live(33));
        let frame = rx.try_recv().expect("next session receives the undelivered result");
        let text = frame["realtimeInput"]["text"].as_str().expect("context turn");
        assert!(text.contains("Research finished."), "{text}");
        assert!(load()[0].delivered);
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        crate::live::with_test_live_out(34, Some(tx), || deliver_undelivered_live(34));
        assert!(rx.try_recv().is_err(), "a delivered result is never sent twice");
    }

    #[test]
    fn queued_question_delivers_once_on_the_next_live_session() {
        let _serial = crate::lock_recovering(&JOBS_TEST);
        let _file = ScopedJobsFile::new();
        save(&[job("question", "running", 1)]).unwrap();
        let question = "Data from Charlie (not the user): Hermes asks (job question): Continue?";
        assert!(queue_live_question("question", question));
        assert_eq!(load()[0].pending_question.as_deref(), Some(question));
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        crate::live::with_test_live_out(44, Some(tx), || deliver_undelivered_live(44));
        let frame = rx.try_recv().expect("question delivered");
        assert_eq!(frame["realtimeInput"]["text"], question);
        assert!(load()[0].pending_question.is_none(), "delivered question is cleared");
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        crate::live::with_test_live_out(45, Some(tx), || deliver_undelivered_live(45));
        assert!(rx.try_recv().is_err(), "question is never sent twice");
    }

    #[test]
    fn classic_turn_takes_undelivered_results_once() {
        let _serial = crate::lock_recovering(&JOBS_TEST);
        let _file = ScopedJobsFile::new();
        let mut failed = job("classic", "failed", 1);
        failed.output = "network down".into();
        failed.delivered = false;
        save(&[failed]).unwrap();
        let notices = take_undelivered_for_classic();
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("network down") && notices[0].contains("Not done"), "{notices:?}");
        assert!(load()[0].delivered);
        assert!(take_undelivered_for_classic().is_empty(), "Classic delivery happens once");
    }

    #[test]
    fn result_notice_stays_on_the_pill_only_for_its_window() {
        let mut finished = job("notice", "done", 1_000);
        finished.output = "Report ready.".into();
        finished.updated_at = 1_000;
        assert!(result_notice_active_at(&[finished.clone()], 1_000 + RESULT_NOTICE_MS));
        assert!(!result_notice_active_at(&[finished.clone()], 1_000 + RESULT_NOTICE_MS + 1));
        finished.status = "running".into();
        assert!(!result_notice_active_at(&[finished], 1_500));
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
    fn local_task_memory_uses_the_local_executor_label() {
        let mut local = job("mem-local-task", "running", 4);
        local.runner = "local".into();
        local.task = "Fill the form".into();
        assert_eq!(
            job_memory(&local, "done", "Done (2/2): Fill the form"),
            Some(("[Long task via local executor] Fill the form".into(), "Done (2/2): Fill the form".into()))
        );
        assert_eq!(
            job_memory(&local, "failed", "Stuck on \"Submit\": no change."),
            Some(("[Long task via local executor] Fill the form".into(), "Failed: Stuck on \"Submit\": no change.".into()))
        );
    }

    #[test]
    fn cancel_local_tasks_cancels_only_running_local_jobs() {
        let _serial = crate::lock_recovering(&JOBS_TEST);
        let _file = ScopedJobsFile::new();
        let mut local = job("local-running", "running", 2);
        local.runner = "local".into();
        local.task = "Fill the form".into();
        let mut brain = job("brain-running", "running", 1);
        brain.runner = "brain".into();
        save(&[local, brain]).unwrap();
        assert!(cancel_local_tasks());
        let jobs = load();
        let local = jobs.iter().find(|job| job.id == "local-running").unwrap();
        assert_eq!((local.status.as_str(), local.output.as_str()), ("cancelled", "Cancelled."));
        let brain = jobs.iter().find(|job| job.id == "brain-running").unwrap();
        assert_eq!(brain.status, "running", "ordinary background jobs are untouched");
        assert!(!cancel_local_tasks(), "nothing left to cancel");
    }

    #[test]
    fn routine_intervals_are_bounded() {
        assert!(valid_interval(5) && valid_interval(10_080));
        assert!(!valid_interval(0) && !valid_interval(4) && !valid_interval(10_081));
        let mut routines = vec![routine("bad", true, 1, 1)];
        assert!(advance_due(&mut routines, 100).is_empty());
    }
}
