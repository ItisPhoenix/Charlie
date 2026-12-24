//! Hermes Agent connector over its API server (`/v1/runs` plus SSE); URL and API key share one DPAPI file.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const FILE: &str = "hermes.dpapi";
/// One stable Hermes session so long tasks keep their context across turns and restarts.
const SESSION_ID: &str = "charlie";
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The network may come up after the app does.
const START_CHECKS: usize = 10;
/// How often a run is asked for once its event stream is gone.
const POLL: Duration = if cfg!(test) { Duration::from_millis(10) } else { Duration::from_secs(5) };
pub(crate) const NOT_CONNECTED: &str = "Hermes is not connected. Add it in Settings → Connections.";

#[derive(Clone, Serialize, Deserialize)]
struct Config {
    url: String,
    key: String,
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

pub(crate) fn configured() -> bool {
    load().is_some()
}

fn load() -> Option<Config> {
    let raw = std::fs::read(path()).ok()?;
    let plain = crate::platform::keystore::dpapi_unprotect(&raw).ok()?;
    serde_json::from_slice(&plain).ok()
}

fn save(config: &Config) -> Result<(), String> {
    use crate::platform::keystore::{atomic_write, dpapi_protect, restrict_file_acl};
    let plain = serde_json::to_vec(config).map_err(|_| "Hermes settings could not be encoded".to_string())?;
    let protected = dpapi_protect(&plain).map_err(|_| "Hermes settings could not be protected".to_string())?;
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "Hermes settings could not be saved".to_string())?;
    }
    atomic_write(&path, &protected).map_err(|_| "Hermes settings could not be saved".to_string())?;
    restrict_file_acl(&path)?;
    Ok(())
}

static LINK: Mutex<(&'static str, u64)> = Mutex::new(("unconfigured", 0));

fn note(state: &'static str) {
    let mut link = crate::lock_recovering(&LINK);
    link.0 = state;
    link.1 = 1;
}

fn note_status(status: reqwest::StatusCode) {
    match status.as_u16() {
        401 | 403 => note("rejected"),
        200..=299 | 400..=499 => note("connected"),
        _ => note("unreachable"),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub configured: bool,
    pub url: Option<String>,
    pub state: &'static str,
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
    #[serde(rename = "key_tail")]
    pub key_tail: Option<String>,
}

/// Until it was reached in this run of the app, a saved connection is unverified, not missing.
fn link_state(configured: bool, known: &'static str) -> &'static str {
    match (configured, known) {
        (false, _) => "unconfigured",
        (true, "unconfigured") => "unverified",
        (true, known) => known,
    }
}

/// Finds out at startup whether a saved connection works, so Charlie never says that Hermes is missing when it is not.
pub(crate) fn check_at_start(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        for _ in 0..START_CHECKS {
            let Some(config) = load() else { return };
            let is_reached = probe(&config).await.is_ok();
            crate::capabilities::changed(&app);
            if is_reached {
                return;
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

#[tauri::command]
pub fn hermes_status() -> Status {
    let config = load();
    let state = link_state(config.is_some(), crate::lock_recovering(&LINK).0);
    let key_tail = crate::brain::key_tail(config.as_ref().map(|c| c.key.as_str()));
    Status { configured: config.is_some(), url: config.map(|c| c.url), state, message: None, ms: None, key_tail }
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| "Hermes connection could not start.".to_string())
}

fn request(config: &Config, method: reqwest::Method, path: &str) -> Result<reqwest::RequestBuilder, String> {
    Ok(client()?
        .request(method, format!("{}{path}", config.url.trim_end_matches('/')))
        .bearer_auth(&config.key)
        .header("x-hermes-session-key", SESSION_ID))
}

fn require() -> Result<Config, String> {
    load().ok_or_else(|| NOT_CONNECTED.to_owned())
}

fn reach_error(error: &reqwest::Error) -> String {
    note("unreachable");
    if error.is_timeout() { "Hermes did not answer in time.".into() } else { "Hermes could not be reached.".into() }
}

fn http_error(status: reqwest::StatusCode) -> String {
    note_status(status);
    match status.as_u16() {
        401 | 403 => "Hermes rejected the API key.".into(),
        n => format!("Hermes answered HTTP {n}."),
    }
}

async fn probe(config: &Config) -> Result<(), String> {
    let response = request(config, reqwest::Method::GET, "/health/detailed")?
        .timeout(CALL_TIMEOUT)
        .send()
        .await
        .map_err(|error| reach_error(&error))?;
    if response.status().is_success() {
        note("connected");
        Ok(())
    } else {
        Err(http_error(response.status()))
    }
}

/// Saves the Hermes address and key; the Test action checks them with the server.
#[tauri::command]
pub fn hermes_save(window: tauri::WebviewWindow, app: tauri::AppHandle, url: String, key: String) -> Result<Status, String> {
    crate::require_window(&window, &["island"])?;
    let url = crate::brain::endpoint(&url)?;
    let typed = key.trim().to_owned();
    let key = if typed.is_empty() {
        load().map(|config| config.key).ok_or_else(|| "Enter the Hermes API key.".to_string())?
    } else {
        if typed.len() > 512 || typed.chars().any(char::is_control) {
            return Err("Enter the Hermes API key.".into());
        }
        typed
    };
    save(&Config { url, key })?;
    note("unverified");
    crate::capabilities::changed(&app);
    Ok(hermes_status())
}

#[tauri::command]
pub async fn hermes_test(window: tauri::WebviewWindow, app: tauri::AppHandle) -> Result<Status, String> {
    crate::require_window(&window, &["island"])?;
    let config = load().ok_or_else(|| NOT_CONNECTED.to_string())?;
    let started = Instant::now();
    let outcome = probe(&config).await;
    crate::capabilities::changed(&app);
    outcome?;
    let mut status = hermes_status();
    status.message = Some("Hermes connected.".into());
    status.ms = Some(started.elapsed().as_millis() as u64);
    Ok(status)
}

#[tauri::command]
pub fn hermes_disconnect(window: tauri::WebviewWindow, app: tauri::AppHandle) -> Result<Status, String> {
    crate::require_window(&window, &["island"])?;
    match std::fs::remove_file(path()) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Hermes settings could not be removed.".into()),
    }
    note("unconfigured");
    crate::capabilities::changed(&app);
    Ok(hermes_status())
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlKind {
    Approval,
    Clarify,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub request_id: String,
    pub generation: Option<u64>,
    pub kind: ControlKind,
    pub text: String,
    pub choices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RunEvent {
    Delta(String),
    Completed(String),
    Failed(String),
    Cancelled,
    Control(Control),
}

/// Pure: a short progress line for tool/interim events on the run stream (not terminal).
pub(crate) fn progress_line(data: &Value) -> Option<String> {
    let name = data.get("event").and_then(Value::as_str)?;
    let clean = |text: &str| {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.chars().count() > 120 {
            format!("{}…", line.chars().take(119).collect::<String>())
        } else {
            line
        }
    };
    match name {
        "tool.started" => first_str(data, &["tool"]).map(|tool| clean(&format!("Using {tool}"))),
        "tool.completed" => first_str(data, &["tool"]).map(|tool| {
            let bad = data.get("error").is_some_and(|error| !error.is_null());
            clean(&format!("{} {tool}", if bad { "Failed" } else { "Finished" }))
        }),
        "message.interim" => first_str(data, &["text"]).map(clean).filter(|line| !line.is_empty()),
        "subagent.start" => Some("Started a helper task".into()),
        "subagent.complete" => Some("Helper task finished".into()),
        _ => None,
    }
}

fn first_str<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| value.get(*key).and_then(Value::as_str)).filter(|text| !text.trim().is_empty())
}

fn parse_control(value: &Value, kind: ControlKind) -> Option<Control> {
    let request_id = first_str(value, &["request_id", "prompt_id", "id"])?.to_owned();
    let text = first_str(value, &["question", "prompt", "message", "description", "command", "text", "preview"])
        .unwrap_or("Hermes needs your input.")
        .to_owned();
    let choices = ["choices", "options"]
        .iter()
        .find_map(|key| value.get(*key).and_then(Value::as_array))
        .map(|items| items.iter().filter_map(|choice| choice.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    Some(Control { request_id, generation: value.get("execution_generation").and_then(Value::as_u64), kind, text, choices })
}

fn parse_event(data: &Value) -> Option<RunEvent> {
    let name = data.get("event").and_then(Value::as_str)?;
    match name {
        "message.delta" => first_str(data, &["delta"]).map(|delta| RunEvent::Delta(delta.to_owned())),
        "run.completed" => Some(RunEvent::Completed(first_str(data, &["output"]).unwrap_or("").to_owned())),
        "run.failed" => Some(RunEvent::Failed(first_str(data, &["error", "reason"]).unwrap_or("unknown error").to_owned())),
        "run.cancelled" | "run.interrupted" => Some(RunEvent::Cancelled),
        "approval.request" => parse_control(data, ControlKind::Approval).map(RunEvent::Control),
        name if name.starts_with("clarify") && !name.ends_with("responded") => parse_control(data, ControlKind::Clarify).map(RunEvent::Control),
        _ => None,
    }
}

#[derive(Default)]
struct Sse {
    buf: String,
}

const MAX_SSE_BYTES: usize = 1024 * 1024;
/// A Hermes stream that sends nothing (not even a keepalive comment) for this long is treated as dead.
const SSE_IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

impl Sse {
    fn push(&mut self, chunk: &str) -> Vec<Value> {
        self.buf.push_str(&chunk.replace("\r\n", "\n"));
        let mut out = Vec::new();
        while let Some(end) = self.buf.find("\n\n") {
            let frame: String = self.buf.drain(..end + 2).collect();
            let data: Vec<&str> = frame.lines().filter_map(|line| line.strip_prefix("data:")).map(str::trim_start).collect();
            if let Ok(value) = serde_json::from_str::<Value>(&data.join("\n")) {
                out.push(value);
            }
        }
        if self.buf.len() > MAX_SSE_BYTES {
            self.buf.clear();
        }
        out
    }
}

async fn start_run(config: &Config, text: &str, nonce: &str) -> Result<String, String> {
    let key: String = nonce.chars().filter(char::is_ascii_graphic).take(255).collect();
    let mut call = request(config, reqwest::Method::POST, "/v1/runs")?.timeout(CALL_TIMEOUT).json(&json!({ "input": text, "session_id": SESSION_ID }));
    if !key.is_empty() {
        call = call.header("idempotency-key", key);
    }
    let response = call.send().await.map_err(|error| reach_error(&error))?;
    if !response.status().is_success() {
        return Err(http_error(response.status()));
    }
    note("connected");
    let body: Value = response.json().await.map_err(|_| "Hermes sent an unreadable reply.".to_string())?;
    first_str(&body, &["run_id", "id"]).map(str::to_owned).ok_or_else(|| "Hermes did not return a run id.".into())
}

/// Pure: trim and validate a `delegate_reply` call's job id and answer.
pub(crate) fn validate_delegate_reply(job_id: &str, answer: &str) -> Result<(String, String), String> {
    let job_id = job_id.trim();
    let answer = answer.trim();
    if job_id.is_empty() || job_id.len() > 128 || job_id.chars().any(char::is_control) {
        return Err("delegate_reply needs a job_id.".into());
    }
    if answer.is_empty() || answer.chars().count() > 2000 {
        return Err("delegate_reply needs an answer of 1 to 2000 characters.".into());
    }
    Ok((job_id.to_string(), answer.to_string()))
}

/// Pure: map a spoken/typed answer onto the Hermes control choice (clarify passes text through).
pub(crate) fn resolve_control_answer(kind: &ControlKind, choices: &[String], answer: &str) -> Result<String, String> {
    let answer = answer.trim();
    if answer.is_empty() {
        return Err("delegate_reply needs an answer.".into());
    }
    if answer.chars().count() > 2000 {
        return Err("That answer is too long for Hermes.".into());
    }
    if *kind == ControlKind::Clarify || choices.is_empty() {
        return Ok(answer.to_string());
    }
    if let Some(choice) = choices.iter().find(|choice| choice.trim().eq_ignore_ascii_case(answer)) {
        return Ok(choice.clone());
    }
    let lower = answer.to_lowercase();
    let yes = ["yes", "y", "ok", "okay", "allow", "approve", "approved", "go ahead", "do it", "once", "sure"];
    let no = ["no", "n", "deny", "denied", "reject", "block", "cancel", "stop", "don't", "do not", "never"];
    let wanted: &[&str] = if yes.contains(&lower.as_str()) {
        &["once", "allow", "approve", "yes", "accept", "confirm"]
    } else if no.contains(&lower.as_str()) {
        &["deny", "reject", "no", "block", "cancel", "decline"]
    } else {
        return Err(format!("Answer with one of: {}.", choices.join(", ")));
    };
    choices
        .iter()
        .find(|choice| {
            let choice = choice.trim().to_lowercase();
            wanted.iter().any(|word| choice == *word || choice.starts_with(word) || choice.contains(word))
        })
        .cloned()
        .ok_or_else(|| format!("Answer with one of: {}.", choices.join(", ")))
}

struct PendingControl {
    control: Control,
    tx: tokio::sync::mpsc::UnboundedSender<Result<String, String>>,
}

static PENDING_CONTROLS: Mutex<Option<HashMap<String, PendingControl>>> = Mutex::new(None);

fn with_pending<R>(f: impl FnOnce(&mut HashMap<String, PendingControl>) -> R) -> R {
    let mut slot = crate::lock_recovering(&PENDING_CONTROLS);
    f(slot.get_or_insert_with(HashMap::new))
}

/// Answers a pending Hermes approval/clarify question for a delegated job; never resolves an owner-only stop.
pub(crate) fn reply_pending(job_id: &str, answer: &str) -> Result<String, String> {
    let (job_id, answer) = validate_delegate_reply(job_id, answer)?;
    with_pending(|pending| {
        let Some(entry) = pending.get(&job_id) else {
            return Err("No Hermes question is waiting for that job.".into());
        };
        if crate::act::stops::text_needs_owner(&entry.control.text) {
            return Err("needs the owner".into());
        }
        let resolved = resolve_control_answer(&entry.control.kind, &entry.control.choices, &answer)?;
        let Some(entry) = pending.remove(&job_id) else {
            return Err("No Hermes question is waiting for that job.".into());
        };
        entry.tx.send(Ok(resolved)).map_err(|_| "Hermes stopped waiting for that answer.".to_string())?;
        Ok("Sent to Hermes.".into())
    })
}

/// Wakes a job waiting on a Hermes question when the job is cancelled.
pub(crate) fn cancel_pending(job_id: &str) {
    let entry = with_pending(|pending| pending.remove(job_id));
    if let Some(entry) = entry {
        let _ = entry.tx.send(Err("Cancelled.".into()));
    }
}

async fn wait_for_answer(control: &Control, job_id: &str, session: u64) -> Result<String, String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    with_pending(|pending| {
        if let Some(old) = pending.remove(job_id) {
            let _ = old.tx.send(Err("Hermes asked a new question.".into()));
        }
        pending.insert(job_id.to_string(), PendingControl { control: control.clone(), tx });
    });
    if !crate::live::send_delegate_question(session, job_id, &control.text, &control.choices) {
        with_pending(|pending| pending.remove(job_id));
        return Err(format!("Hermes needs input: {}", control.text));
    }
    let answer = match tokio::time::timeout(Duration::from_secs(300), rx.recv()).await {
        Ok(Some(result)) => result,
        Ok(None) => Err("Hermes stopped waiting for that answer.".into()),
        Err(_) => Err("Hermes question went unanswered.".into()),
    };
    with_pending(|pending| pending.remove(job_id));
    crate::jobs::clear_live_question(job_id);
    answer
}

async fn respond_control(config: &Config, run_id: &str, control: &Control, answer: &str) -> Result<(), String> {
    let (path, mut body) = match control.kind {
        ControlKind::Approval => (format!("/v1/runs/{run_id}/approval"), json!({ "request_id": control.request_id, "choice": answer })),
        ControlKind::Clarify => (format!("/v1/runs/{run_id}/clarify"), json!({ "request_id": control.request_id, "answer": answer })),
    };
    if let Some(generation) = control.generation {
        body["execution_generation"] = json!(generation);
    }
    let response = request(config, reqwest::Method::POST, &path)?
        .timeout(CALL_TIMEOUT)
        .json(&body)
        .send()
        .await
        .map_err(|error| reach_error(&error))?;
    if !response.status().is_success() {
        return Err(http_error(response.status()));
    }
    note("connected");
    Ok(())
}

async fn stop_run(config: &Config, run_id: &str) -> Result<(), String> {
    let response = request(config, reqwest::Method::POST, &format!("/v1/runs/{run_id}/stop"))?
        .timeout(CALL_TIMEOUT)
        .send()
        .await
        .map_err(|error| reach_error(&error))?;
    if !response.status().is_success() {
        return Err(http_error(response.status()));
    }
    note("connected");
    Ok(())
}

/// What the server keeps of a run, also after its event stream is gone: nothing while it still works.
fn run_answer(status: &Value) -> Option<Result<String, String>> {
    let error = || first_str(status, &["error"]).unwrap_or("unknown error").to_owned();
    match status.get("status").and_then(Value::as_str)? {
        "completed" => Some(Ok(first_str(status, &["output"]).unwrap_or("").to_owned())),
        "failed" => Some(Err(format!("Hermes run failed: {}", error()))),
        "cancelled" | "interrupted" => Some(Err("Hermes run was cancelled.".into())),
        _ => None,
    }
}

const ASKS: &str = "waiting_for_approval";

/// Whether the run waits for a yes or no; so it does when the server can't tell.
async fn still_asks(config: &Config, run_id: &str) -> bool {
    let Ok(call) = request(config, reqwest::Method::GET, &format!("/v1/runs/{run_id}")) else { return true };
    let Ok(response) = call.timeout(CALL_TIMEOUT).send().await else { return true };
    let status: Value = response.json().await.unwrap_or_default();
    status["status"].as_str().is_none_or(|status| status == ASKS)
}

/// Puts a question of the run to the user and sends the answer back.
async fn ask(config: &Config, run_id: &str, control: &Control, job_id: Option<&str>, session: Option<u64>) -> Result<(), String> {
    if crate::act::stops::text_needs_owner(&control.text) {
        let _ = stop_run(config, run_id).await;
        return Err("needs the owner".into());
    }
    let (Some(job_id), Some(session)) = (job_id, session) else {
        return Err(format!("Hermes needs input: {}", control.text));
    };
    let answer = wait_for_answer(control, job_id, session).await?;
    respond_control(config, run_id, control, &answer).await
}

/// Asks for a run until it has finished. A lost connection is waited out for as long as a silent stream is.
async fn poll_run(config: &Config, run_id: &str, job_id: Option<&str>, session: Option<u64>, cancel: &(dyn Fn() -> bool + Sync)) -> Result<String, String> {
    let mut reached = Instant::now();
    loop {
        if cancel() {
            return Err("Cancelled.".into());
        }
        let sent = request(config, reqwest::Method::GET, &format!("/v1/runs/{run_id}"))?.timeout(CALL_TIMEOUT).send().await;
        let error = match sent {
            Ok(response) if response.status().is_success() => {
                note("connected");
                reached = Instant::now();
                let status: Value = response.json().await.map_err(|_| "Hermes sent an unreadable reply.".to_string())?;
                if let Some(answer) = run_answer(&status) {
                    return answer;
                }
                if status["status"] == ASKS {
                    if let Some(control) = parse_control(&status["approval"], ControlKind::Approval) {
                        ask(config, run_id, &control, job_id, session).await?;
                    }
                }
                None
            }
            Ok(response) if response.status() == reqwest::StatusCode::NOT_FOUND => return Err("Hermes no longer has that job.".into()),
            Ok(response) if response.status().is_client_error() => return Err(http_error(response.status())),
            Ok(response) => Some(http_error(response.status())),
            Err(error) => Some(reach_error(&error)),
        };
        if let Some(error) = error.filter(|_| reached.elapsed() >= SSE_IDLE_TIMEOUT) {
            return Err(error);
        }
        let asked = Instant::now();
        while asked.elapsed() < POLL && !cancel() {
            tokio::time::sleep(POLL.min(Duration::from_millis(250))).await;
        }
    }
}

/// Follows a run to its end: nothing when its event stream was lost before that.
async fn wait_for_run<P: FnMut(String)>(
    config: &Config,
    run_id: &str,
    job_id: Option<&str>,
    session: Option<u64>,
    on_progress: &mut P,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Option<String>, String> {
    let sent = request(config, reqwest::Method::GET, &format!("/v1/runs/{run_id}/events"))?.header("accept", "text/event-stream").send().await;
    let Ok(mut response) = sent.map_err(|error| reach_error(&error)) else { return Ok(None) };
    if !response.status().is_success() {
        return Ok(None);
    }
    let mut sse = Sse::default();
    let mut tail = Vec::new();
    let mut last_chunk = Instant::now();
    loop {
        if cancel() {
            return Err("Cancelled.".into());
        }
        if last_chunk.elapsed() >= SSE_IDLE_TIMEOUT {
            return Ok(None);
        }
        let chunk = match tokio::time::timeout(Duration::from_millis(250), response.chunk()).await {
            Err(_) => continue,
            Ok(Ok(Some(chunk))) => chunk,
            Ok(Ok(None)) => break,
            Ok(Err(error)) => {
                reach_error(&error);
                break;
            }
        };
        last_chunk = Instant::now();
        tail.extend_from_slice(&chunk);
        let valid = match std::str::from_utf8(&tail) {
            Ok(text) => text.len(),
            Err(error) => error.valid_up_to(),
        };
        let text = String::from_utf8_lossy(&tail[..valid]).into_owned();
        tail.drain(..valid);
        for value in sse.push(&text) {
            match parse_event(&value) {
                None | Some(RunEvent::Delta(_)) => {
                    if let Some(line) = progress_line(&value) {
                        on_progress(line.chars().take(160).collect());
                    }
                }
                Some(RunEvent::Completed(output)) => return Ok(Some(output)),
                Some(RunEvent::Failed(error)) => return Err(format!("Hermes run failed: {error}")),
                Some(RunEvent::Cancelled) => return Err("Hermes run was cancelled.".into()),
                // A stream that is opened again repeats the questions that were answered before.
                Some(RunEvent::Control(control)) if control.kind == ControlKind::Approval && !still_asks(config, run_id).await => {}
                Some(RunEvent::Control(control)) => ask(config, run_id, &control, job_id, session).await?,
            }
        }
    }
    Ok(None)
}

/// Runs one long task in Hermes and returns its completed output.
pub(crate) async fn run_task(task: &str) -> Result<String, String> {
    run_task_with_cancel(task, || false).await
}

/// Runs one Hermes task with a cancellation check; cancelling stops the remote run and reports Cancelled.
pub(crate) async fn run_task_with_cancel<C>(task: &str, cancel: C) -> Result<String, String>
where
    C: Fn() -> bool + Send + Sync,
{
    let run_id = start_task(task).await?;
    follow_task(&run_id, None, None, |_| {}, cancel).await
}

/// Starts one long task in Hermes and returns its run id, which finds the answer again after a restart.
pub(crate) async fn start_task(task: &str) -> Result<String, String> {
    start_run(&require()?, task, &uuid::Uuid::new_v4().to_string()).await
}

/// Waits for a started run and returns its output; cancelling stops the remote run and reports Cancelled.
pub(crate) async fn follow_task<P, C>(run_id: &str, job_id: Option<&str>, session: Option<u64>, on_progress: P, cancel: C) -> Result<String, String>
where
    P: FnMut(String) + Send,
    C: Fn() -> bool + Send + Sync,
{
    follow(&require()?, run_id, job_id, session, on_progress, cancel).await
}

async fn follow<P, C>(config: &Config, run_id: &str, job_id: Option<&str>, session: Option<u64>, mut on_progress: P, cancel: C) -> Result<String, String>
where
    P: FnMut(String) + Send,
    C: Fn() -> bool + Send + Sync,
{
    let result = match wait_for_run(config, run_id, job_id, session, &mut on_progress, &cancel).await {
        Ok(Some(output)) => Ok(output),
        Ok(None) => poll_run(config, run_id, job_id, session, &cancel).await,
        Err(error) => Err(error),
    };
    if result.is_err() && cancel() {
        let _ = tokio::time::timeout(Duration::from_secs(3), stop_run(config, run_id)).await;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers each request in turn with a status and a body, and gives back the paths that were asked for.
    fn server(replies: Vec<(u16, String)>) -> (Config, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = std::thread::spawn(move || {
            let mut paths = Vec::new();
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut head = [0u8; 4096];
                let read = stream.read(&mut head).unwrap();
                paths.push(String::from_utf8_lossy(&head[..read]).split(' ').nth(1).unwrap_or_default().to_owned());
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
            paths
        });
        (Config { url, key: "k".into() }, asked)
    }

    fn followed(replies: Vec<(u16, String)>) -> (Result<String, String>, Vec<String>) {
        let (config, asked) = server(replies);
        let answer = tauri::async_runtime::block_on(follow(&config, "r1", None, None, |_| {}, || false));
        (answer, asked.join().unwrap())
    }

    #[test]
    fn a_lost_stream_still_brings_the_answer() {
        let (answer, asked) = followed(vec![
            (200, "data: {\"event\":\"tool.started\",\"tool\":\"web\"}\n\n".into()),
            (200, json!({ "status": "running" }).to_string()),
            (503, String::new()),
            (200, json!({ "status": "completed", "output": "Three models." }).to_string()),
        ]);
        assert_eq!(answer, Ok("Three models.".into()));
        assert_eq!(asked, ["/v1/runs/r1/events", "/v1/runs/r1", "/v1/runs/r1", "/v1/runs/r1"]);
    }

    #[test]
    fn a_question_answered_before_is_not_asked_again() {
        let events = "data: {\"event\":\"approval.request\",\"request_id\":\"q\",\"text\":\"Go on?\"}\n\ndata: {\"event\":\"run.completed\",\"output\":\"Done.\"}\n\n";
        assert_eq!(followed(vec![(200, events.into()), (200, json!({ "status": "running" }).to_string())]).0, Ok("Done.".into()));
        let waiting = json!({ "status": "waiting_for_approval" }).to_string();
        assert_eq!(followed(vec![(200, events.into()), (200, waiting)]).0, Err("Hermes needs input: Go on?".into()));
    }

    #[test]
    fn an_answer_finished_while_nobody_listened_is_picked_up() {
        let done = json!({ "status": "completed", "output": "Done." }).to_string();
        assert_eq!(followed(vec![(404, String::new()), (200, done)]).0, Ok("Done.".into()));
        let failed = json!({ "status": "failed", "error": "no quota" }).to_string();
        assert_eq!(followed(vec![(404, String::new()), (200, failed)]).0, Err("Hermes run failed: no quota".into()));
        assert_eq!(followed(vec![(404, String::new()), (404, String::new())]).0, Err("Hermes no longer has that job.".into()));
    }

    #[test]
    fn a_saved_connection_is_never_called_missing() {
        assert_eq!(link_state(true, "unconfigured"), "unverified");
        assert_eq!(link_state(true, "connected"), "connected");
        assert_eq!(link_state(false, "connected"), "unconfigured");
    }

    #[test]
    fn sse_skips_comments_and_joins_split_frames() {
        let mut sse = Sse::default();
        assert!(sse.push(": keepalive\n\ndata: {\"event\":\"message.de").is_empty());
        let out = sse.push("lta\",\"delta\":\"Hi\"}\r\n\r\nevent: x\ndata: {\"event\":\"run.completed\",\"output\":\"Done\"}\n\n");
        assert_eq!(out.len(), 2);
        assert_eq!(parse_event(&out[0]), Some(RunEvent::Delta("Hi".into())));
        assert_eq!(parse_event(&out[1]), Some(RunEvent::Completed("Done".into())));
    }

    #[test]
    fn sse_drops_an_unterminated_frame_that_exceeds_the_cap() {
        let mut sse = Sse::default();
        assert!(sse.push(&"x".repeat(MAX_SSE_BYTES + 10)).is_empty());
        assert!(sse.buf.is_empty(), "an endless unterminated frame cannot grow the buffer");
    }

    #[test]
    fn tool_chatter_is_not_an_event() {
        assert_eq!(parse_event(&json!({ "event": "tool.started", "tool": "x" })), None);
        assert_eq!(parse_event(&json!({ "event": "approval.responded", "choice": "once" })), None);
        assert_eq!(progress_line(&json!({ "event": "tool.started", "tool": "terminal" })).as_deref(), Some("Using terminal"));
        assert_eq!(progress_line(&json!({ "event": "tool.completed", "tool": "terminal", "error": true })).as_deref(), Some("Failed terminal"));
        assert_eq!(progress_line(&json!({ "event": "message.interim", "text": "Checking the files now" })).as_deref(), Some("Checking the files now"));
        let long = progress_line(&json!({ "event": "message.interim", "text": "word ".repeat(60) })).unwrap();
        assert!(long.chars().count() <= 121, "{}", long.chars().count());
    }

    #[test]
    fn delegate_reply_validates_args_and_maps_choices() {
        assert!(validate_delegate_reply("", "yes").is_err());
        assert!(validate_delegate_reply("   ", "yes").is_err());
        assert!(validate_delegate_reply("job", "").is_err());
        assert!(validate_delegate_reply("job", "   ").is_err());
        assert!(validate_delegate_reply("job", &"x".repeat(2001)).is_err());
        assert!(validate_delegate_reply("job\nnext", "yes").is_err());
        assert!(validate_delegate_reply("job\0", "yes").is_err());
        assert!(validate_delegate_reply(&"j".repeat(129), "yes").is_err());
        assert!(validate_delegate_reply(&"j".repeat(128), "yes").is_ok());
        assert!(validate_delegate_reply("job", &"é".repeat(2000)).is_ok());
        assert!(validate_delegate_reply("job", &"é".repeat(2001)).is_err(), "answer limit counts characters, not bytes");
        assert_eq!(validate_delegate_reply(" job ", " once ").unwrap(), ("job".into(), "once".into()));
        assert_eq!(validate_delegate_reply("job", "  é  ").unwrap().1, "é");
        let choices = vec!["once".to_string(), "deny".to_string()];
        assert_eq!(resolve_control_answer(&ControlKind::Approval, &choices, "yes").unwrap(), "once");
        assert_eq!(resolve_control_answer(&ControlKind::Approval, &choices, "YES").unwrap(), "once");
        assert_eq!(resolve_control_answer(&ControlKind::Approval, &choices, "no").unwrap(), "deny");
        assert_eq!(resolve_control_answer(&ControlKind::Approval, &choices, "n").unwrap(), "deny");
        assert_eq!(resolve_control_answer(&ControlKind::Approval, &choices, "deny").unwrap(), "deny");
        assert_eq!(resolve_control_answer(&ControlKind::Approval, &choices, " do it ").unwrap(), "once");
        assert!(resolve_control_answer(&ControlKind::Approval, &choices, "maybe").is_err());
        assert!(resolve_control_answer(&ControlKind::Approval, &choices, "").is_err());
        assert!(resolve_control_answer(&ControlKind::Approval, &choices, &"x".repeat(2001)).is_err());
        assert_eq!(resolve_control_answer(&ControlKind::Approval, &[], "whatever").unwrap(), "whatever");
        assert_eq!(resolve_control_answer(&ControlKind::Clarify, &choices, "the blue one").unwrap(), "the blue one");
        assert!(crate::act::stops::text_needs_owner("Enter your password to continue"));
        assert!(crate::act::stops::text_needs_owner("Complete the CAPTCHA"));
        assert!(crate::act::stops::text_needs_owner("Type your card number"));
        assert!(crate::act::stops::text_needs_owner("UAC administrator elevation"));
        assert!(crate::act::stops::text_needs_owner("rm -rf /"));
        assert!(!crate::act::stops::text_needs_owner("Run the project tests"));
        assert_eq!(reply_pending("missing-job", "yes").unwrap_err(), "No Hermes question is waiting for that job.");
        assert_eq!(reply_pending("", "yes").unwrap_err(), "delegate_reply needs a job_id.");
    }

    #[test]
    fn pending_owner_only_question_never_accepts_a_delegate_reply() {
        let job_id = format!("owner-only-{}", uuid::Uuid::new_v4());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        with_pending(|pending| {
            pending.insert(
                job_id.clone(),
                PendingControl {
                    control: Control {
                        request_id: "r1".into(),
                        generation: None,
                        kind: ControlKind::Approval,
                        text: "Type your password to continue".into(),
                        choices: vec!["once".into(), "deny".into()],
                    },
                    tx,
                },
            );
        });
        assert_eq!(reply_pending(&job_id, "yes").unwrap_err(), "needs the owner");
        assert!(rx.try_recv().is_err(), "no answer is sent to Hermes");
        cancel_pending(&job_id);
        assert!(matches!(rx.try_recv(), Ok(Err(error)) if error == "Cancelled."));
        assert_eq!(reply_pending(&job_id, "yes").unwrap_err(), "No Hermes question is waiting for that job.");
    }

    #[test]
    fn approval_and_clarify_become_controls() {
        let approval = parse_event(&json!({ "event": "approval.request", "request_id": "p1", "execution_generation": 3, "command": "rm x", "choices": ["once", "deny"] }));
        assert_eq!(
            approval,
            Some(RunEvent::Control(Control { request_id: "p1".into(), generation: Some(3), kind: ControlKind::Approval, text: "rm x".into(), choices: vec!["once".into(), "deny".into()] }))
        );
        let clarify = parse_event(&json!({ "event": "clarify.request", "prompt_id": "c1", "question": "Which one?" }));
        assert!(matches!(clarify, Some(RunEvent::Control(Control { kind: ControlKind::Clarify, ref text, .. })) if text == "Which one?"));
        assert_eq!(parse_event(&json!({ "event": "approval.request" })), None);
    }
}
