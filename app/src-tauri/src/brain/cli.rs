//! ChatGPT and Claude as Classic brains, through the user's own Codex CLI and Claude Code sign-ins. Provider picks the brain: any OpenAI-compatible endpoint (the default) or a signed-in CLI. Each round runs the CLI once with its tools off, so it only writes the reply grammar; model-written code never runs.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default] Compatible,
    Codex,
    Claude,
}

/// The Claude models Claude Code runs, as (id, name, note); the first is preselected.
const CLAUDE_MODELS: [(&str, &str, &str); 4] = [
    ("claude-sonnet-5-5", "Claude Sonnet 5.5", "Balanced speed and smarts"),
    ("claude-opus-5-5", "Claude Opus 5.5", "Most capable, slower"),
    ("claude-haiku-5-5", "Claude Haiku 5.5", "Fastest"),
    ("claude-fable-5-2", "Claude Fable 5.2", "Needs usage credits on your plan"),
];

/// One model a CLI brain offers, as Settings lists it.
#[derive(Debug, PartialEq, Serialize)]
pub struct ModelChoice {
    pub id: String,
    pub name: String,
    pub note: String,
}

/// Codex features that would let the model run commands, browse, start helpers or pull in the user's skills, hooks and memories; any tool it still uses stops the turn (`text_of`).
const CODEX_OFF: [&str; 26] = [
    "shell_tool", "unified_exec", "unified_exec_tty", "shell_snapshot", "hooks", "memories", "apps", "plugins", "remote_plugin",
    "skill_search", "skill_mcp_dependency_install", "image_generation", "browser_use", "browser_use_external",
    "browser_use_full_cdp_access", "browser_annotation_api", "in_app_browser", "in_app_local_automation", "computer_use",
    "tool_suggest", "view_image", "sleep_tool", "code_mode_host", "multi_agent", "goals", "workspace_dependencies",
];

/// Codex settings that turn off web search and the project instructions files.
const CODEX_CONFIG: [&str; 2] = ["web_search=\"disabled\"", "project_doc_max_bytes=0"];

/// A CLI that never answers is given up on, so a question cannot hang.
const CLI_LIMIT: Duration = Duration::from_secs(120);

fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".codex")))
}

/// The CLI's executable: on PATH, else where its installer puts it.
fn find(provider: Provider) -> Option<PathBuf> {
    let (exe, fallback) = match provider {
        Provider::Codex => ("codex.exe", std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Programs\OpenAI\Codex\bin"))),
        Provider::Claude => ("claude.exe", std::env::var_os("USERPROFILE").map(|d| PathBuf::from(d).join(r".local\bin"))),
        Provider::Compatible => return None,
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).chain(fallback).map(|dir| dir.join(exe)).find(|candidate| candidate.is_file())
}

/// Pure: the image-capable models Codex lists for this account, from its own model cache, in its own order.
pub(crate) fn codex_models(cache: &Value) -> Vec<ModelChoice> {
    let mut models: Vec<&Value> = cache["models"].as_array().into_iter().flatten()
        .filter(|m| m["visibility"] == "list" && m["input_modalities"].as_array().is_some_and(|kinds| kinds.iter().any(|k| k == "image")))
        .collect();
    models.sort_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
    models
        .into_iter()
        .filter_map(|m| {
            let id = m["slug"].as_str()?.to_string();
            let name = m["display_name"].as_str().map_or_else(|| id.clone(), |n| n.replace('-', " "));
            Some(ModelChoice { id, name, note: m["description"].as_str().unwrap_or_default().trim_end_matches('.').to_string() })
        })
        .collect()
}

#[tauri::command]
pub fn brain_cli_models(provider: Provider) -> Result<Vec<ModelChoice>, String> {
    find(provider).ok_or_else(|| missing(provider))?;
    match provider {
        Provider::Claude => Ok(CLAUDE_MODELS.iter().map(|(id, name, note)| ModelChoice { id: id.to_string(), name: name.to_string(), note: note.to_string() }).collect()),
        Provider::Codex => {
            let cache = codex_home().map(|home| home.join("models_cache.json")).and_then(|path| std::fs::read_to_string(path).ok());
            let cache: Value = cache.and_then(|text| serde_json::from_str(&text).ok()).ok_or("Open Codex once and sign in, so it lists your models.")?;
            Ok(codex_models(&cache))
        }
        Provider::Compatible => Err("That brain lists models through its endpoint.".into()),
    }
}

/// Whether a CLI brain is installed and signed in, and as whom, for Settings.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Account {
    pub installed: bool,
    pub signed_in: bool,
    /// The user connected this brain to Charlie (Connect in Settings), which a signed-in CLI alone does not do.
    pub connected: bool,
    /// The plan and email when the CLI says, else how it is signed in.
    pub who: String,
}

/// Pure: an account from what `claude auth status --json` prints.
pub(crate) fn claude_account(json: &str) -> Account {
    let status: Value = serde_json::from_str(json).unwrap_or_default();
    let plan = status["subscriptionType"].as_str().map(|p| {
        let mut chars = p.chars();
        let first = chars.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
        format!("Claude {first}{}", chars.as_str())
    });
    let who = [plan, status["email"].as_str().map(str::to_string)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    Account { installed: true, signed_in: status["loggedIn"] == true, who, connected: false }
}

/// Pure: an account from `codex login status`, which prints one line and exits 0 only when signed in.
pub(crate) fn codex_account(ok: bool, said: &str) -> Account {
    let line = said.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let who = line.strip_prefix("Logged in using ").map_or_else(String::new, |how| format!("Signed in with {how}"));
    Account { installed: true, signed_in: ok && line.starts_with("Logged in"), who, connected: false }
}

/// Runs a CLI's own account command, hidden, and returns whether it succeeded and everything it printed.
fn account_command(provider: Provider, args: &[&str]) -> Result<(bool, String), String> {
    let exe = find(provider).ok_or_else(|| missing(provider))?;
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("Could not start the brain: {e}"))?;
    Ok((out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))))
}

async fn account(provider: Provider) -> Account {
    tauri::async_runtime::spawn_blocking(move || {
        if find(provider).is_none() {
            return Account::default();
        }
        match provider {
            Provider::Claude => account_command(provider, &["auth", "status", "--json"]).map(|(_, said)| claude_account(&said)),
            _ => account_command(provider, &["login", "status"]).map(|(ok, said)| codex_account(ok, &said)),
        }
        .unwrap_or(Account { installed: true, ..Account::default() })
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
pub async fn brain_cli_account(app: tauri::AppHandle, provider: Provider) -> Account {
    let connected = super::load_settings(&app).connected.contains(&provider);
    let found = account(provider).await;
    Account { connected: connected && found.signed_in, ..found }
}

/// Connect (and Switch account): always opens the provider's own sign-in page in the browser, so the user approves the account Charlie will use, then remembers the brain as connected.
#[tauri::command]
pub async fn brain_cli_connect(app: tauri::AppHandle, provider: Provider) -> Result<Account, String> {
    let args: &[&str] = if provider == Provider::Claude { &["auth", "login", "--claudeai"] } else { &["login"] };
    let finished = tokio::time::timeout(Duration::from_secs(600), tauri::async_runtime::spawn_blocking(move || account_command(provider, args))).await;
    match finished {
        Ok(Ok(Ok((true, _)))) => {}
        Ok(Ok(Ok((false, said)))) => return Err(super::redact(said.trim().lines().last().unwrap_or("Sign-in did not finish."))),
        Ok(Ok(Err(error))) => return Err(error),
        _ => return Err("Sign-in did not finish.".into()),
    }
    let mut settings = super::load_settings(&app);
    if !settings.connected.contains(&provider) {
        settings.connected.push(provider);
        super::save(&app, &settings, None)?;
    }
    Ok(brain_cli_account(app, provider).await)
}

/// Disconnect from Charlie only: the CLI stays signed in for its own use elsewhere on this PC.
#[tauri::command]
pub async fn brain_cli_disconnect(app: tauri::AppHandle, provider: Provider) -> Result<Account, String> {
    let mut settings = super::load_settings(&app);
    settings.connected.retain(|p| *p != provider);
    super::save(&app, &settings, None)?;
    Ok(brain_cli_account(app, provider).await)
}

fn missing(provider: Provider) -> String {
    match provider {
        Provider::Codex => "Install the Codex CLI and sign in with ChatGPT first.".into(),
        _ => "Install Claude Code and sign in first.".into(),
    }
}

/// Pure: the chat so far as one prompt, since a CLI takes a single message; the latest screenshot goes alongside as an image.
pub(crate) fn transcript(messages: &[Value]) -> (String, Option<Vec<u8>>) {
    let mut text = String::new();
    let mut image = None;
    for message in messages.iter().filter(|m| m["role"] != "system") {
        let who = if message["role"] == "assistant" { "Charlie" } else { "User" };
        let parts = match &message["content"] {
            Value::String(s) => vec![s.clone()],
            Value::Array(parts) => parts
                .iter()
                .filter_map(|part| {
                    if let Some(url) = part["image_url"]["url"].as_str() {
                        image = url.split_once("base64,").and_then(|(_, data)| base64::engine::general_purpose::STANDARD.decode(data).ok());
                        return Some(SHOT.to_string());
                    }
                    part["text"].as_str().map(str::to_string)
                })
                .collect(),
            _ => Vec::new(),
        };
        text.push_str(&format!("{who}: {}\n\n", parts.join("\n")));
    }
    // Only the latest screenshot goes along; earlier ones are named so the model knows which one it sees.
    let text = match text.rfind(SHOT) {
        Some(last) => format!("{}[the attached screenshot]{}", text[..last].replace(SHOT, "[an earlier screenshot, not attached]"), &text[last + SHOT.len()..]),
        None => text,
    };
    (text.trim_end().to_string(), image)
}

const SHOT: &str = "\u{0}screenshot\u{0}";

/// What one stdout line of a CLI means for the turn.
#[derive(Debug, PartialEq)]
pub(crate) enum Event {
    Text(String),
    /// A notice that may explain a later failure.
    Warn(String),
    Fail(String),
    Nothing,
}

/// Pure: what one stdout line of either CLI says. Any tool use fails the turn, so the CLI is stopped before a tool could run again.
pub(crate) fn text_of(provider: Provider, line: &str) -> Event {
    let Ok(event) = serde_json::from_str::<Value>(line) else { return Event::Nothing };
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    match provider {
        Provider::Claude => match (event["type"].as_str(), event["event"]["type"].as_str()) {
            (Some("stream_event"), Some("content_block_delta")) if event["event"]["delta"]["type"] == "text_delta" => Event::Text(text(&event["event"]["delta"]["text"])),
            (Some("stream_event"), Some("content_block_start")) if event["event"]["content_block"]["type"] == "tool_use" => Event::Fail(TOOL.into()),
            (Some("result"), _) if event["is_error"] == true => Event::Fail(event["result"].as_str().unwrap_or("Claude Code failed.").to_string()),
            _ => Event::Nothing,
        },
        _ => match (event["type"].as_str(), event["item"]["type"].as_str()) {
            (Some("item.completed"), Some("agent_message")) => Event::Text(format!("{}\n", text(&event["item"]["text"]))),
            (Some("item.started" | "item.updated" | "item.completed"), Some("agent_message" | "reasoning")) => Event::Nothing,
            (Some("item.started" | "item.updated" | "item.completed"), Some("error")) => Event::Warn(text(&event["item"]["message"])),
            (Some("item.started" | "item.updated" | "item.completed"), Some(_)) => Event::Fail(TOOL.into()),
            (Some("error"), _) => Event::Warn(text(&event["message"])),
            (Some("turn.failed"), _) => Event::Fail(event["error"]["message"].as_str().unwrap_or("Codex failed.").to_string()),
            _ => Event::Nothing,
        },
    }
}

const TOOL: &str = "The brain tried to use a tool, so Charlie stopped it.";

/// An empty folder to run in, so neither CLI picks up a project's settings, rules or files.
fn quiet_dir(data: &std::path::Path) -> Result<PathBuf, String> {
    let dir = data.join("cli");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn command(provider: Provider, exe: PathBuf, model: &str, dir: &std::path::Path, image: Option<&std::path::Path>) -> Command {
    let mut cmd = Command::new(exe);
    cmd.current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match provider {
        Provider::Claude => {
            cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
            cmd.args(["--tools", "", "--strict-mcp-config", "--setting-sources", "project", "--no-session-persistence", "--system-prompt", super::PROMPT]);
        }
        _ => {
            cmd.args(["exec", "--json", "--ephemeral", "--skip-git-repo-check", "--ignore-user-config", "--ignore-rules", "--sandbox", "read-only"]);
            for feature in CODEX_OFF {
                cmd.args(["--disable", feature]);
            }
            for setting in CODEX_CONFIG {
                cmd.args(["-c", setting]);
            }
            cmd.arg("-C").arg(dir);
        }
    }
    if !model.is_empty() {
        cmd.args(["--model", model]);
    }
    if provider == Provider::Codex {
        // The prompt comes on stdin; the image flag takes several values, so it goes last and joined to its value.
        cmd.arg("-");
        if let Some(image) = image {
            let mut flag = std::ffi::OsString::from("--image=");
            flag.push(image);
            cmd.arg(flag);
        }
    }
    cmd
}

/// One round: runs the CLI on the chat so far and feeds its reply text as it arrives. Returns early, killing the CLI and anything it started, once the question is no longer live.
pub(crate) async fn reply(provider: Provider, model: &str, data: &std::path::Path, messages: &[Value], live: &impl Fn() -> bool, feed: &mut impl FnMut(&str)) -> Result<(), String> {
    let exe = find(provider).ok_or_else(|| missing(provider))?;
    let dir = quiet_dir(data)?;
    let (prompt, image) = transcript(messages);
    // Codex reads the screenshot from a file, removed when the round ends; Claude gets it on stdin.
    let shot = (provider == Provider::Codex).then(|| image.as_ref().map(|_| dir.join("screen.jpg"))).flatten();
    if let (Some(path), Some(jpeg)) = (&shot, &image) {
        std::fs::write(path, jpeg).map_err(|e| e.to_string())?;
    }
    let outcome = run(provider, exe, model, &dir, shot.as_deref(), prompt, image, live, feed).await;
    if let Some(path) = shot {
        let _ = std::fs::remove_file(path);
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
async fn run(provider: Provider, exe: PathBuf, model: &str, dir: &std::path::Path, shot: Option<&std::path::Path>, prompt: String, image: Option<Vec<u8>>, live: &impl Fn() -> bool, feed: &mut impl FnMut(&str)) -> Result<(), String> {
    let mut child = command(provider, exe, model, dir, shot).spawn().map_err(|e| format!("Could not start the brain: {e}"))?;
    let tree = job::Tree::hold(&child);
    let stdin = match provider {
        Provider::Claude => {
            let mut content = vec![json!({ "type": "text", "text": prompt })];
            if let Some(jpeg) = &image {
                content.push(json!({ "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": base64::engine::general_purpose::STANDARD.encode(jpeg) } }));
            }
            format!("{}\n", json!({ "type": "user", "message": { "role": "user", "content": content } }))
        }
        _ => format!("{}\n\n{prompt}", super::PROMPT),
    };
    let mut pipe = child.stdin.take().ok_or("The brain has no input.")?;
    let stdout = child.stdout.take().ok_or("The brain has no output.")?;
    let stderr = child.stderr.take().ok_or("The brain has no output.")?;
    let (lines, arrived) = mpsc::channel();
    std::thread::spawn(move || {
        // Written off the async threads: a large screenshot can fill the pipe before the CLI reads it.
        let _ = pipe.write_all(stdin.as_bytes());
        drop(pipe);
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let complaint = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut std::io::Read::take(stderr, 64 * 1024), &mut text);
        text
    });
    let (started, mut warned) = (std::time::Instant::now(), String::new());
    let outcome = loop {
        if !live() {
            break Ok(());
        }
        if started.elapsed() > CLI_LIMIT {
            break Err("The brain took too long to answer.".to_string());
        }
        match arrived.try_recv() {
            Ok(line) => match text_of(provider, &line) {
                Event::Text(text) => feed(&text),
                Event::Warn(message) => warned = message,
                Event::Fail(error) => break Err(error),
                Event::Nothing => {}
            },
            Err(mpsc::TryRecvError::Empty) => tokio::time::sleep(Duration::from_millis(30)).await,
            Err(mpsc::TryRecvError::Disconnected) => break Ok(()),
        }
    };
    let _ = child.kill();
    let status = tauri::async_runtime::spawn_blocking(move || child.wait()).await.ok().and_then(Result::ok);
    // Closing the job ends anything the CLI started, which also closes its stderr for the read below.
    drop(tree);
    let failed = outcome.is_ok() && live() && status.is_some_and(|s| !s.success());
    let outcome = if failed {
        // A CLI that exits badly without a JSON error explains itself on stderr, if anywhere.
        let said = complaint.join().unwrap_or_default();
        let reason = [warned.as_str(), said.trim()].into_iter().find(|r| !r.is_empty()).map_or_else(|| "The brain stopped without answering.".to_string(), |r| r.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect());
        Err(reason)
    } else {
        outcome
    };
    outcome.map_err(|e| super::redact(&e))
}

/// Ties a CLI and every process it starts to one Windows job, so stopping a question stops all of them.
mod job {
    pub(super) struct Tree(#[cfg(windows)] isize);

    impl Tree {
        #[cfg(windows)]
        pub(super) fn hold(child: &std::process::Child) -> Self {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::JobObjects::*;
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if !job.is_null() {
                    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                    SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), std::mem::size_of_val(&limits) as u32);
                    AssignProcessToJobObject(job, child.as_raw_handle() as _);
                }
                Self(job as isize)
            }
        }

        #[cfg(not(windows))]
        pub(super) fn hold(_child: &std::process::Child) -> Self {
            Self()
        }
    }

    #[cfg(windows)]
    impl Drop for Tree {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_lists_only_listed_image_models() {
        let cache = json!({ "models": [
            { "slug": "gpt-old", "visibility": "list", "priority": 4, "display_name": "GPT-Old", "input_modalities": ["text", "image"] },
            { "slug": "gpt-6-luna", "visibility": "list", "priority": 2, "display_name": "GPT-6-Luna", "description": "Fast model.", "input_modalities": ["text", "image"] },
            { "slug": "gpt-reserve", "visibility": "hide", "input_modalities": ["text", "image"] },
            { "slug": "text-only", "visibility": "list", "input_modalities": ["text"] },
        ] });
        let models = codex_models(&cache);
        assert_eq!(models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["gpt-6-luna", "gpt-old"]);
        assert_eq!((models[0].name.as_str(), models[0].note.as_str()), ("GPT 6 Luna", "Fast model"));
    }

    #[test]
    fn the_chat_becomes_one_prompt_with_the_latest_screenshot() {
        let jpeg = base64::engine::general_purpose::STANDARD.encode([1u8, 2]);
        let messages = [
            json!({ "role": "system", "content": "rules" }),
            json!({ "role": "user", "content": "hi" }),
            json!({ "role": "assistant", "content": "{\"say\":\"hello\"}" }),
            json!({ "role": "user", "content": [{ "type": "text", "text": "click save" }, { "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{jpeg}") } }] }),
        ];
        let (prompt, image) = transcript(&messages);
        assert_eq!(prompt, "User: hi\n\nCharlie: {\"say\":\"hello\"}\n\nUser: click save\n[the attached screenshot]");
        assert_eq!(image, Some(vec![1, 2]));
    }

    #[test]
    fn reply_text_comes_out_and_any_tool_use_fails_the_turn() {
        let line = |event: Value| event.to_string();
        let delta = line(json!({ "type": "stream_event", "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": "{\"say\"" } } }));
        assert_eq!(text_of(Provider::Claude, &delta), Event::Text("{\"say\"".into()));
        let tool = line(json!({ "type": "stream_event", "event": { "type": "content_block_start", "content_block": { "type": "tool_use" } } }));
        assert_eq!(text_of(Provider::Claude, &tool), Event::Fail(TOOL.into()));
        assert!(matches!(text_of(Provider::Claude, &line(json!({ "type": "result", "is_error": true, "result": "Not logged in" }))), Event::Fail(_)));
        let message = line(json!({ "type": "item.completed", "item": { "type": "agent_message", "text": "{\"say\":\"hi\"}" } }));
        assert_eq!(text_of(Provider::Codex, &message), Event::Text("{\"say\":\"hi\"}\n".into()));
        assert_eq!(text_of(Provider::Codex, &line(json!({ "type": "item.started", "item": { "type": "command_execution" } }))), Event::Fail(TOOL.into()));
        assert_eq!(text_of(Provider::Codex, &line(json!({ "type": "item.completed", "item": { "type": "error", "message": "skills budget" } }))), Event::Warn("skills budget".into()));
        assert_eq!(text_of(Provider::Codex, &line(json!({ "type": "error", "message": "reconnecting" }))), Event::Warn("reconnecting".into()));
        assert!(matches!(text_of(Provider::Codex, &line(json!({ "type": "turn.failed", "error": { "message": "auth" } }))), Event::Fail(_)));
        assert_eq!(text_of(Provider::Codex, "not json"), Event::Nothing);
    }

    #[test]
    fn accounts_read_from_each_cli() {
        let claude = claude_account(r#"{"loggedIn": true, "email": "a@b.c", "subscriptionType": "pro"}"#);
        assert_eq!(claude, Account { installed: true, signed_in: true, who: "Claude Pro · a@b.c".into(), connected: false });
        assert_eq!(claude_account(r#"{"loggedIn": true, "subscriptionType": "é"}"#).who, "Claude É");
        assert_eq!(claude_account(r#"{"loggedIn": true, "subscriptionType": ""}"#).who, "Claude ");
        assert!(!claude_account(r#"{"loggedIn": false}"#).signed_in);
        assert_eq!(codex_account(true, "Logged in using ChatGPT\n").who, "Signed in with ChatGPT");
        assert!(!codex_account(false, "Not logged in").signed_in);
    }

    #[test]
    fn only_the_latest_screenshot_is_called_attached() {
        let shot = json!({ "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,AQ==" } });
        let messages = [json!({ "role": "user", "content": [{ "type": "text", "text": "q" }, shot] }), json!({ "role": "user", "content": [{ "type": "text", "text": "result" }] })];
        assert_eq!(transcript(&messages).0, "User: q\n[the attached screenshot]\n\nUser: result");
        let messages = [messages[0].clone(), messages[0].clone()];
        assert!(transcript(&messages).0.starts_with("User: q\n[an earlier screenshot, not attached]"));
    }

    /// Real CLIs on a real screenshot: CHARLIE_CLI=codex or claude, optional CHARLIE_CLI_MODEL.
    #[test]
    #[ignore = "runs the signed-in Codex or Claude CLI"]
    fn cli_smoke() {
        let provider = if std::env::var("CHARLIE_CLI").as_deref() == Ok("codex") { Provider::Codex } else { Provider::Claude };
        let model = std::env::var("CHARLIE_CLI_MODEL").unwrap_or_default();
        let monitor = crate::platform::monitors::active_monitor_rect().expect("monitor");
        let (jpeg, _, frame) = crate::platform::screen_capture::capture_question(monitor).expect("capture");
        let items = crate::act::use_items(Some(crate::act::screen_items(monitor, frame.as_ref(), &crate::act::Focus::default()))).unwrap();
        let ask = std::env::var("CHARLIE_ASK").unwrap_or_else(|_| "Name one thing you see on my screen and circle it.".into());
        let input = super::super::TurnInput { history: Vec::new(), text: Some(ask), wav: None, jpeg: Some(jpeg), circled: None, items: Some(items), pixel_signature: None, screen: None, streamed: false, read_only: false };
        let messages = super::super::messages(&input, "");
        let data = std::env::temp_dir().join("charlie-cli-smoke");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
        let (mut text, started) = (String::new(), std::time::Instant::now());
        runtime.block_on(reply(provider, &model, &data, &messages, &|| true, &mut |t| text.push_str(t))).unwrap();
        let mut lines = text.lines().filter_map(super::super::parse_line).collect::<Vec<_>>();
        // Marks only, as the model gave them and as placed: the spoken text describes the user's screen.
        println!("{provider:?} {} ms", started.elapsed().as_millis());
        for line in &mut lines {
            for op in &line.draw {
                let named = |id: Option<usize>| id.and_then(|id| crate::act::item_line(id)).unwrap_or_default();
                println!("given  {:?} id {:?} = {} to_id {:?} = {}", op.kind, op.id, named(op.id), op.to_id, named(op.to_id));
            }
            crate::draw::draw_ops::place_on_items(&mut line.draw, monitor, crate::act::item_rect);
            println!("placed {:?}", line.draw.iter().map(|op| (op.x, op.y, op.w, op.h, op.to_x, op.to_y)).collect::<Vec<_>>());
        }
        assert!(!lines.is_empty() && lines.iter().any(|l| !l.say.is_empty()));
    }
}
