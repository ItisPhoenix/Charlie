//! ChatGPT and Claude as Classic brains, through the user's own Codex CLI and Claude Code sign-ins. Provider picks the brain: any OpenAI-compatible endpoint (the default) or a signed-in CLI. Each round runs the CLI once with its tools off, so it only writes the reply grammar; model-written code never runs.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default] Compatible,
    Codex,
    Claude,
    Antigravity,
    Grok,
}

impl<'de> Deserialize<'de> for Provider {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        match raw.trim().to_ascii_lowercase().as_str() {
            "compatible" | "" => Ok(Self::Compatible),
            "codex" => Ok(Self::Codex),
            "claude" => Ok(Self::Claude),
            // Migrate saved Gemini CLI configs to Antigravity, which covers Gemini sign-in.
            "antigravity" | "geminicli" => Ok(Self::Antigravity),
            "grok" => Ok(Self::Grok),
            other => Err(serde::de::Error::unknown_variant(other, &["compatible", "codex", "claude", "antigravity", "grok"])),
        }
    }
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

/// Pure: searches `dirs` in order for the given executable filenames.
fn find_in(dirs: impl IntoIterator<Item = PathBuf>, exes: &[&str]) -> Option<PathBuf> {
    for dir in dirs {
        for exe in exes {
            let candidate = dir.join(exe);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The CLI's executable: preferred install directory first (when given), else PATH.
fn find(provider: Provider) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path_dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    match provider {
        Provider::Codex => {
            let fallback = local.map(|d| d.join(r"Programs\OpenAI\Codex\bin"));
            find_in(path_dirs.into_iter().chain(fallback), &["codex.exe"])
        }
        Provider::Claude => {
            let fallback = profile.map(|d| d.join(r".local\bin"));
            find_in(path_dirs.into_iter().chain(fallback), &["claude.exe"])
        }
        Provider::Antigravity => {
            let preferred = local.map(|d| d.join(r"agy\bin"));
            find_in(preferred.into_iter().chain(path_dirs), &["agy.exe"])
        }
        Provider::Grok => find_in(path_dirs, &["grok.exe", "grok.cmd"]),
        Provider::Compatible => None,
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

/// Pure: an account from `agy login --status`, which exits 0 only when signed in and prints "Signed in as <email> (<method>).".
pub(crate) fn antigravity_account(ok: bool, said: &str) -> Account {
    let line = said
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("Signed in"))
        .unwrap_or_default();
    let who = line
        .strip_prefix("Signed in as ")
        .map_or_else(String::new, |rest| rest.trim_end_matches('.').to_string());
    Account { installed: true, signed_in: ok && line.starts_with("Signed in"), who, connected: false }
}

/// Pure: an account from `grok auth status` / `grok login status`.
pub(crate) fn grok_account(ok: bool, said: &str) -> Account {
    let line = said.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let signed_in = ok && !line.is_empty() && !line.to_ascii_lowercase().contains("not logged in") && !line.to_ascii_lowercase().contains("not signed in");
    Account { installed: true, signed_in, who: if signed_in { line.to_string() } else { String::new() }, connected: false }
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
            Provider::Codex => account_command(provider, &["login", "status"]).map(|(ok, said)| codex_account(ok, &said)),
            Provider::Antigravity => account_command(provider, &["login", "--status"]).map(|(ok, said)| antigravity_account(ok, &said)),
            Provider::Grok => account_command(provider, &["login", "status"]).map(|(ok, said)| grok_account(ok, &said)),
            Provider::Compatible => Ok(Account::default()),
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

/// A model option returned by a sign-in CLI's own listing command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CliModelOption {
    pub value: String,
    pub label: String,
}

/// Pure: parses tab-separated `<id>\t<label>` lines printed by `agy models`.
pub(crate) fn parse_agy_models(said: &str) -> Vec<CliModelOption> {
    said.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let (id, label) = trimmed.split_once('\t')?;
            let value = id.trim();
            let label = label.trim();
            if value.is_empty() || value.contains(' ') {
                return None;
            }
            Some(CliModelOption {
                value: value.to_string(),
                label: if label.is_empty() { value.to_string() } else { label.to_string() },
            })
        })
        .collect()
}

/// Returns models listed by the sign-in CLI itself when it provides a list command.
#[tauri::command]
pub async fn cli_models(provider: Provider) -> Result<Vec<CliModelOption>, String> {
    match provider {
        Provider::Antigravity => {
            let (ok, said) = tauri::async_runtime::spawn_blocking(move || account_command(Provider::Antigravity, &["models"]))
                .await
                .map_err(|e| e.to_string())??;
            if !ok {
                return Err(super::redact(said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("Couldn't list Antigravity models.")));
            }
            Ok(parse_agy_models(&said))
        }
        _ => Ok(Vec::new()),
    }
}

/// Connect (and Switch account): reuses an existing Antigravity sign-in when valid; otherwise opens the provider's own sign-in page, then remembers the brain as connected.
#[tauri::command]
pub async fn brain_cli_connect(app: tauri::AppHandle, provider: Provider) -> Result<Account, String> {
    let existing = account(provider).await;
    if provider == Provider::Antigravity && existing.signed_in {
        let mut settings = super::load_settings(&app);
        if !settings.connected.contains(&provider) {
            settings.connected.push(provider);
            super::save(&app, &settings, None)?;
        }
        return Ok(brain_cli_account(app, provider).await);
    }
    let args: &[&str] = match provider {
        Provider::Claude => &["auth", "login", "--claudeai"],
        Provider::Codex | Provider::Antigravity | Provider::Grok => &["login"],
        Provider::Compatible => return Err("Choose a CLI brain first.".into()),
    };
    let finished = tokio::time::timeout(Duration::from_secs(600), tauri::async_runtime::spawn_blocking(move || account_command(provider, args))).await;
    match finished {
        Ok(Ok(Ok((true, _)))) => {}
        Ok(Ok(Ok((false, said)))) => {
            // Re-check status in case the CLI completed auth on stderr or exited non-zero after signing in.
            if provider == Provider::Antigravity && account(provider).await.signed_in {
                // Already signed in; proceed to mark connected.
            } else {
                return Err(super::redact(said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("Sign-in did not finish.")));
            }
        }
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

/// Measures the existing CLI connection check (`login status` / `auth status`) without starting a model turn.
#[tauri::command]
pub async fn cli_ping(provider: Provider) -> super::PingResult {
    let started = std::time::Instant::now();
    if provider == Provider::Compatible {
        return super::PingResult::failed(0, "Choose a CLI brain first.");
    }
    let found = account(provider).await;
    let ms = started.elapsed().as_millis() as u64;
    if !found.installed {
        return super::PingResult::failed(ms, missing(provider));
    }
    if !found.signed_in {
        let sign_in = match provider {
            Provider::Claude => "Sign in to Claude Code first.",
            Provider::Antigravity => "Sign in to Antigravity first.",
            Provider::Grok => "Sign in to Grok CLI first.",
            _ => "Sign in to Codex first.",
        };
        return super::PingResult::failed(ms, sign_in);
    }
    super::PingResult { ok: true, ms, error: None }
}

fn missing(provider: Provider) -> String {
    match provider {
        Provider::Codex => "Install the Codex CLI and sign in with ChatGPT first.".into(),
        Provider::Claude => "Install Claude Code and sign in first.".into(),
        Provider::Antigravity => "Install Antigravity CLI (`agy.exe`) and sign in first.".into(),
        Provider::Grok => "Install Grok CLI (`grok`) on PATH and sign in first.".into(),
        Provider::Compatible => "Choose a CLI brain first.".into(),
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
        // Shapes observed from `agy --output-format stream-json`: replies stream as `agent_response` text_delta steps;
        // any other step kind is a tool and fails the turn; a final `result` with status ERROR carries the error.
        Provider::Antigravity => match event["event"].as_str() {
            Some("step_update") => {
                let step = &event["step_update"];
                match step["step_type"].as_str() {
                    Some("user_input" | "system_message" | "thinking") | None => Event::Nothing,
                    Some("agent_response") => {
                        let delta = step["text_delta"].as_str().unwrap_or_default();
                        if delta.is_empty() { Event::Nothing } else { Event::Text(delta.to_string()) }
                    }
                    Some(_) => Event::Fail(TOOL.into()),
                }
            }
            Some("result") if event["result"]["status"] == "ERROR" => {
                Event::Fail(event["result"]["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("Antigravity failed.").to_string())
            }
            _ => Event::Nothing,
        },
        Provider::Grok => match event["type"].as_str() {
            Some("text" | "content_block_delta") => {
                let content = event["text"].as_str().or_else(|| event["delta"]["text"].as_str()).unwrap_or_default();
                if content.is_empty() { Event::Nothing } else { Event::Text(content.to_string()) }
            }
            Some("tool_use" | "tool_call" | "command_execution") => Event::Fail(TOOL.into()),
            Some("error") => Event::Fail(event["message"].as_str().unwrap_or("Grok CLI failed.").to_string()),
            _ => Event::Nothing,
        },
        Provider::Codex | Provider::Compatible => match (event["type"].as_str(), event["item"]["type"].as_str()) {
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

fn command(provider: Provider, exe: PathBuf, model: &str, dir: &std::path::Path, image: Option<&std::path::Path>, system_prompt: &str) -> Command {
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
            cmd.args(["--tools", "", "--strict-mcp-config", "--setting-sources", "project", "--no-session-persistence", "--system-prompt", system_prompt]);
        }
        Provider::Antigravity => {
            // Keep slash commands enabled so `--mode plan` stays enforced (agy warns it is ignored when disabled).
            cmd.args(["--input-format", "stream-json", "--output-format", "stream-json", "--mode", "plan", "--sandbox"]);
        }
        Provider::Grok => {
            cmd.args(["--print", "--output-format", "stream-json", "--sandbox", "read-only"]);
        }
        Provider::Codex | Provider::Compatible => {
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
        let path = path.clone();
        let jpeg = jpeg.clone();
        tauri::async_runtime::spawn_blocking(move || std::fs::write(&path, &jpeg))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
    }
    let outcome = run(provider, exe, model, &dir, shot.as_deref(), prompt, image, live, feed, super::PROMPT).await;
    if let Some(path) = shot {
        let _ = tauri::async_runtime::spawn_blocking(move || std::fs::remove_file(path)).await;
    }
    outcome
}

/// One planning round: the CLI runs with a small planner system prompt and returns its JSON text.
pub(crate) async fn plan(
    provider: Provider,
    model: &str,
    data: &std::path::Path,
    system_prompt: &str,
    prompt: &str,
    feed: &mut impl FnMut(&str),
) -> Result<(), String> {
    let exe = find(provider).ok_or_else(|| missing(provider))?;
    let dir = quiet_dir(data)?;
    run(provider, exe, model, &dir, None, prompt.to_string(), None, &|| true, feed, system_prompt).await
}

#[allow(clippy::too_many_arguments)]
async fn run(provider: Provider, exe: PathBuf, model: &str, dir: &std::path::Path, shot: Option<&std::path::Path>, prompt: String, image: Option<Vec<u8>>, live: &impl Fn() -> bool, feed: &mut impl FnMut(&str), system_prompt: &str) -> Result<(), String> {
    let mut child = command(provider, exe, model, dir, shot, system_prompt).spawn().map_err(|e| format!("Could not start the brain: {e}"))?;
    let tree = job::Tree::hold(&child);
    let stdin = match provider {
        Provider::Claude => {
            let mut content = vec![json!({ "type": "text", "text": prompt })];
            if let Some(jpeg) = &image {
                content.push(json!({ "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": base64::engine::general_purpose::STANDARD.encode(jpeg) } }));
            }
            format!("{}\n", json!({ "type": "user", "message": { "role": "user", "content": content } }))
        }
        Provider::Antigravity => {
            format!("{}\n", json!({ "event": "user", "message": { "role": "user", "content": format!("{system_prompt}\n\n{prompt}") } }))
        }
        _ => format!("{system_prompt}\n\n{prompt}"),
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
        let agy = antigravity_account(true, "Fetching status...\nSigned in as user@example.com (Google OAuth).\n");
        assert_eq!(agy, Account { installed: true, signed_in: true, who: "user@example.com (Google OAuth)".into(), connected: false });
        assert!(!antigravity_account(false, "Not signed in").signed_in);
        assert!(grok_account(true, "Logged in as x@example.com").signed_in);
        assert!(!grok_account(false, "Not logged in").signed_in);
    }

    #[test]
    fn geminicli_migrates_to_antigravity_and_agy_models_parse() {
        let migrated: Provider = serde_json::from_str("\"geminicli\"").unwrap();
        assert_eq!(migrated, Provider::Antigravity);
        assert_eq!(serde_json::to_string(&migrated).unwrap(), "\"antigravity\"");
        let parsed = parse_agy_models("Fetching available models...\n\ngemini-helium-high\tGemini Helium (High)\ngemini-4-hydrogen-low\tGemini Hydrogen (Low)\n");
        assert_eq!(
            parsed,
            vec![
                CliModelOption { value: "gemini-helium-high".into(), label: "Gemini Helium (High)".into() },
                CliModelOption { value: "gemini-4-hydrogen-low".into(), label: "Gemini Hydrogen (Low)".into() },
            ]
        );
    }

    #[test]
    fn new_cli_providers_use_read_only_flags_and_fail_on_tools() {
        let dir = PathBuf::from(".");
        let args = |provider: Provider, model: &str| -> Vec<String> {
            let cmd = command(provider, PathBuf::from("bin"), model, &dir, None, "sys");
            cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
        };
        let agy_args = args(Provider::Antigravity, "gemini-2.5-pro");
        assert!(agy_args.windows(2).any(|w| w == ["--mode", "plan"]));
        assert!(agy_args.contains(&"--sandbox".to_string()));
        assert!(!agy_args.contains(&"--dangerously-skip-permissions".to_string()));
        assert!(!agy_args.contains(&"--disable-slash-commands".to_string()));
        assert!(agy_args.windows(2).any(|w| w == ["--model", "gemini-2.5-pro"]));
        assert_eq!(text_of(Provider::Antigravity, &json!({ "event": "step_update", "step_update": { "step_type": "run_command" } }).to_string()), Event::Fail(TOOL.into()));
        assert_eq!(text_of(Provider::Antigravity, &json!({ "event": "step_update", "step_update": { "step_type": "agent_response", "text_delta": "hi" } }).to_string()), Event::Text("hi".into()));
        assert_eq!(text_of(Provider::Antigravity, &json!({ "event": "step_update", "step_update": { "step_type": "system_message" } }).to_string()), Event::Nothing);
        assert_eq!(text_of(Provider::Antigravity, &json!({ "event": "result", "result": { "status": "ERROR", "error": "empty prompt" } }).to_string()), Event::Fail("empty prompt".into()));

        let grok_args = args(Provider::Grok, "");
        assert!(grok_args.windows(2).any(|w| w == ["--sandbox", "read-only"]));
        assert_eq!(text_of(Provider::Grok, &json!({ "type": "tool_call", "name": "bash" }).to_string()), Event::Fail(TOOL.into()));

        let temp = std::env::temp_dir().join(format!("charlie-cli-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        let first = temp.join("first");
        let second = temp.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let exe = second.join("agy.exe");
        std::fs::write(&exe, "").unwrap();
        assert_eq!(find_in([first.clone(), second.clone()], &["agy.exe"]), Some(exe));
        assert_eq!(find_in([first], &["missing.exe"]), None);
        let _ = std::fs::remove_dir_all(&temp);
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
        let input = super::super::TurnInput { history: Vec::new(), text: Some(ask), wav: None, jpeg: Some(jpeg), circled: None, items: Some(items), pixel_signature: None, screen: None, streamed: false, read_only: false, notices: Vec::new() };
        let messages = super::super::messages_for(&input, "", "", "", false);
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
