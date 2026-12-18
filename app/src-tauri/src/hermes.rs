//! Hermes Agent connector over its API server (`/v1/runs` plus SSE); URL and API key share one DPAPI file.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const FILE: &str = "hermes.dpapi";
/// One stable Hermes session so long tasks keep their context across turns and restarts.
const SESSION_ID: &str = "charlie";
const CALL_TIMEOUT: Duration = Duration::from_secs(30);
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
}

#[tauri::command]
pub fn hermes_status() -> Status {
    let config = load();
    let state = if config.is_some() { crate::lock_recovering(&LINK).0 } else { "unconfigured" };
    Status { configured: config.is_some(), url: config.map(|c| c.url), state, message: None }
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
pub fn hermes_save(window: tauri::WebviewWindow, url: String, key: String) -> Result<Status, String> {
    crate::require_window(&window, &["island"])?;
    let url = crate::brain::endpoint(&url)?;
    let key = key.trim().to_owned();
    if key.is_empty() || key.len() > 512 || key.chars().any(char::is_control) {
        return Err("Enter the Hermes API key.".into());
    }
    save(&Config { url, key })?;
    note("unverified");
    Ok(hermes_status())
}

#[tauri::command]
pub async fn hermes_test(window: tauri::WebviewWindow) -> Result<Status, String> {
    crate::require_window(&window, &["island"])?;
    let config = load().ok_or_else(|| NOT_CONNECTED.to_string())?;
    probe(&config).await?;
    let mut status = hermes_status();
    status.message = Some("Hermes connected.".into());
    Ok(status)
}

#[tauri::command]
pub fn hermes_disconnect(window: tauri::WebviewWindow) -> Result<Status, String> {
    crate::require_window(&window, &["island"])?;
    match std::fs::remove_file(path()) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Hermes settings could not be removed.".into()),
    }
    note("unconfigured");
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

async fn wait_for_run(config: &Config, run_id: &str) -> Result<String, String> {
    let mut response = request(config, reqwest::Method::GET, &format!("/v1/runs/{run_id}/events"))?
        .header("accept", "text/event-stream")
        .send()
        .await
        .map_err(|error| reach_error(&error))?;
    if !response.status().is_success() {
        return Err(http_error(response.status()));
    }
    let mut sse = Sse::default();
    let mut tail = Vec::new();
    let mut settled: Option<RunEvent> = None;
    while let Some(chunk) = response.chunk().await.map_err(|error| reach_error(&error))? {
        tail.extend_from_slice(&chunk);
        let valid = match std::str::from_utf8(&tail) {
            Ok(text) => text.len(),
            Err(error) => error.valid_up_to(),
        };
        let text = String::from_utf8_lossy(&tail[..valid]).into_owned();
        tail.drain(..valid);
        for value in sse.push(&text) {
            match parse_event(&value) {
                Some(RunEvent::Delta(_)) | None => {}
                Some(event) => {
                    settled = Some(event);
                    break;
                }
            }
        }
        if settled.is_some() {
            break;
        }
    }
    match settled {
        Some(RunEvent::Completed(output)) => Ok(output),
        Some(RunEvent::Failed(error)) => Err(format!("Hermes run failed: {error}")),
        Some(RunEvent::Cancelled) => Err("Hermes run was cancelled.".into()),
        Some(RunEvent::Control(control)) => Err(format!("Hermes needs input: {}", control.text)),
        _ => Err("Hermes closed the run stream before finishing.".into()),
    }
}

/// Runs one long task in Hermes and returns its completed output.
pub(crate) async fn run_task(task: &str) -> Result<String, String> {
    let config = require()?;
    let nonce = uuid::Uuid::new_v4().to_string();
    let run_id = start_run(&config, task, &nonce).await?;
    wait_for_run(&config, &run_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn tool_chatter_is_not_an_event() {
        assert_eq!(parse_event(&json!({ "event": "tool.started", "tool": "x" })), None);
        assert_eq!(parse_event(&json!({ "event": "approval.responded", "choice": "once" })), None);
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
