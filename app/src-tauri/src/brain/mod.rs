//! The Classic brain: an OpenAI-compatible endpoint or a signed-in CLI (`cli`), one streamed reply per round, carrying the screenshot, the user's audio or text, and a line-per-JSON reply grammar.

use std::path::PathBuf;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::draw::draw_ops::{self, RawDrawOp};

pub(crate) mod cli;
pub mod providers;
pub use cli::Provider;

const PROMPT: &str = include_str!("prompt.md");
const KEY_FILE: &str = "brain.key";
const LIVE_KEY_FILE: &str = "live.key";
const SETTINGS_FILE: &str = "brain.json";

/// Classic speaks the brain's text with the Windows voices; Realtime holds a Gemini Live session and speaks in Gemini's own voice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)] #[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Classic,
    Realtime,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BrainSettings {
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub mode: Mode,
    /// The Gemini Live model Realtime uses.
    #[serde(default)]
    pub live_model: String,
    #[serde(default)]
    pub provider: Provider,
    /// The model a CLI brain uses; empty keeps the CLI's own default.
    #[serde(default)]
    pub cli_model: String,
    /// CLI brains the user connected in Settings; a CLI that is merely signed in is not used.
    #[serde(default)]
    pub connected: Vec<Provider>,
    /// Catalog entry for the Classic endpoint (or "custom"); base_url stays authoritative.
    #[serde(default)]
    pub provider_id: String,
}

const GOOGLE: &str = "https://generativelanguage.googleapis.com";

/// Most earlier exchanges a chat sends back, and the most characters kept from each side.
const HISTORY_TURNS: usize = 10;
const HISTORY_CHARS: usize = 2000;

/// One earlier exchange in a cursor chat: what the user asked and what Charlie said.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Exchange {
    pub ask: String,
    pub reply: String,
}

/// What the user gave this turn: typed text and/or spoken audio, the screenshot, an optional circled area on the 1280x720 canvas, and the chat so far.
pub(crate) struct TurnInput {
    pub history: Vec<Exchange>,
    pub text: Option<String>,
    pub wav: Option<Vec<u8>>,
    pub jpeg: Option<Vec<u8>>,
    pub circled: Option<(f64, f64, f64, f64)>,
    /// The numbered screen items, as text for the model.
    pub items: Option<String>,
    /// Pixel grid of the screenshot the turn opened with, so later act rounds can tell whether the screen changed.
    pub pixel_signature: Option<crate::frame_gate::PixelSignature>,
    /// Screen reading the screenshot opened with, so later act rounds can diff the item list.
    pub screen: Option<crate::act::ScreenSummary>,
    /// Voice audio and context were already streamed to the warm Live session while the chord was held.
    pub streamed: bool,
    /// Background jobs answer without acting on the PC.
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    /// One spoken sentence.
    pub say: String,
    /// The marks shown while it is spoken.
    pub draw: Vec<RawDrawOp>,
    /// Steps to run on the PC after the reply (Classic only; Live acts through its tool).
    pub act: Vec<Value>,
    /// Validated 3D figure scenes shown while the sentence is spoken.
    pub scene: Vec<draw_ops::ValidatedScene3d>,
    /// Optional short follow-up suggestions.
    pub next: Vec<String>,
}

/// Accepts https anywhere and plain http only on this PC or the local network; keeps the path (Gemini's lives under /v1beta/openai).
pub(crate) fn endpoint(value: &str) -> Result<String, String> {
    let text = value.trim().trim_end_matches('/');
    let url = reqwest::Url::parse(text).map_err(|_| "Enter a valid endpoint URL.".to_string())?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("The endpoint must not embed credentials.".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("Enter only the endpoint address.".into());
    }
    match url.scheme() {
        "https" => {}
        "http" if url.host_str().is_some_and(is_private_http_host) => {}
        "http" => return Err("Plain HTTP is allowed only on this PC or your local network; use HTTPS for the internet.".into()),
        _ => return Err("The endpoint must use HTTP or HTTPS.".into()),
    }
    Ok(text.to_string())
}

/// Hosts that may use plain HTTP: this machine and the owner's own network.
fn is_private_http_host(host: &str) -> bool {
    let host = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    let local_name = !host.contains('.') && !host.contains(':') || [".local", ".lan", ".home.arpa"].iter().any(|s| host.ends_with(s));
    if host == "localhost" || local_name {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        // 100.64.0.0/10 is carrier-grade NAT, used by Tailscale.
        Ok(std::net::IpAddr::V4(v4)) => v4.is_loopback() || v4.is_private() || (v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1])),
        Ok(std::net::IpAddr::V6(v6)) => v6.is_loopback() || v6.is_unique_local(),
        Err(_) => false,
    }
}

/// The latest exchanges a chat sends back, each side clipped, so a long chat never grows a request without bound.
pub(crate) fn recent(history: &[Exchange]) -> Vec<(String, String)> {
    let clip = |text: &str| text.chars().take(HISTORY_CHARS).collect::<String>();
    history[history.len().saturating_sub(HISTORY_TURNS)..].iter().map(|e| (clip(&e.ask), clip(&e.reply))).collect()
}

pub(crate) fn request_body(model: &str, messages: &[Value]) -> Value {
    json!({ "model": model, "stream": true, "messages": messages })
}

fn messages(input: &TurnInput, memory: &str) -> Vec<Value> {
    let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    // Classic voice is transcribed locally before this point; endpoints get text, screenshot and screen items only.
    let mut ask = input.text.clone().unwrap_or_else(|| "The user asked without words; describe what is on screen that matters.".to_string());
    if let Some((x, y, w, h)) = input.circled {
        ask.push_str(&format!(" They circled the area x={x:.0} y={y:.0} w={w:.0} h={h:.0} on the canvas."));
    }
    if let Some(items) = &input.items {
        ask.push_str(&format!("\n\n{items}"));
    }
    let mut content = vec![json!({ "type": "text", "text": ask })];
    if let Some(jpeg) = &input.jpeg {
        content.push(json!({ "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{}", b64(jpeg)) } }));
    }
    let system = if memory.trim().is_empty() { PROMPT.to_string() } else { format!("{PROMPT}\n\nWhat Charlie remembers (use only when relevant):\n{memory}") };
    let mut messages = vec![json!({ "role": "system", "content": system })];
    for (ask, reply) in recent(&input.history) {
        messages.push(json!({ "role": "user", "content": ask }));
        messages.push(json!({ "role": "assistant", "content": reply }));
    }
    messages.push(json!({ "role": "user", "content": content }));
    messages
}

/// Act-and-check rounds in one Classic turn before Charlie stops and says where it got to.
const ACT_ROUNDS: usize = 6;

#[derive(Default)]
pub(crate) struct Sse {
    /// Unfinished SSE line kept as bytes, so a character split across chunks decodes whole; `push` returns the chat-delta text.
    pending: Vec<u8>,
}

impl Sse {
    pub fn push(&mut self, chunk: &[u8]) -> String {
        self.pending.extend_from_slice(chunk);
        let mut text = String::new();
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let bytes: Vec<u8> = self.pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&bytes);
            let Some(data) = line.trim().strip_prefix("data:") else { continue };
            if let Ok(value) = serde_json::from_str::<Value>(data.trim()) {
                if let Some(delta) = value.pointer("/choices/0/delta/content").and_then(Value::as_str) {
                    text.push_str(delta);
                }
            }
        }
        text
    }
}

#[derive(Default)]
pub(crate) struct Lines {
    /// Reply text not yet ended by a newline; `push` returns the complete grammar lines.
    pending: String,
}

impl Lines {
    pub fn push(&mut self, text: &str) -> Vec<Line> {
        self.pending.push_str(text);
        let mut lines = Vec::new();
        while let Some(end) = self.pending.find('\n') {
            let raw: String = self.pending.drain(..=end).collect();
            lines.extend(parse_line(&raw));
        }
        lines
    }

    pub fn finish(&mut self) -> Option<Line> {
        parse_line(&std::mem::take(&mut self.pending))
    }
}

/// A grammar line, or plain prose spoken as-is when the model ignores the grammar; fences and blanks are dropped.
pub(crate) fn parse_line(raw: &str) -> Option<Line> {
    let line = raw.trim();
    if line.is_empty() || line.starts_with("```") {
        return None;
    }
    #[derive(Deserialize)]
    struct Wire {
        #[serde(default)]
        say: String,
        #[serde(default)]
        draw: Vec<Value>,
        #[serde(default)]
        act: Vec<Value>,
        #[serde(default, alias = "figure3d")]
        scene3d: Vec<Value>,
        #[serde(default)]
        next: Vec<String>,
    }
    match serde_json::from_str::<Wire>(line) {
        Ok(wire) => {
            // One malformed mark never costs the sentence it rides with, but an all-invalid draw list is not visible output.
            let draw: Vec<RawDrawOp> = wire.draw.into_iter().filter_map(|op| serde_json::from_value(op).ok()).filter(draw_ops::raw_mark_is_plausible).collect();
            let has_draw = !draw.is_empty();
            let scene: Vec<draw_ops::ValidatedScene3d> = wire
                .scene3d
                .into_iter()
                .filter_map(|value| serde_json::from_value::<draw_ops::RawScene3d>(value).ok())
                .filter_map(|raw| draw_ops::validate_scene_3d(raw).ok())
                .collect();
            let next: Vec<String> = wire
                .next
                .into_iter()
                .map(|item| item.trim().chars().take(80).collect::<String>())
                .filter(|item| !item.is_empty())
                .take(4)
                .collect();
            (!wire.say.trim().is_empty() || has_draw || !wire.act.is_empty() || !scene.is_empty()).then(|| Line {
                say: wire.say.trim().to_string(),
                draw,
                act: wire.act,
                scene,
                next,
            })
        }
        Err(_) if line.starts_with('{') || !line.chars().any(char::is_alphanumeric) => None,
        Err(_) => Some(Line { say: line.to_string(), draw: Vec::new(), act: Vec::new(), scene: Vec::new(), next: Vec::new() }),
    }
}

/// Validated marks as the overlay's draw payload, or None when nothing survives validation.
pub(crate) fn draw_payload(ops: Vec<RawDrawOp>, group: &str) -> Option<Value> {
    let ops = draw_ops::validate_draw_ops_lenient(ops);
    (!ops.is_empty()).then(|| draw_ops::build_draw_payload(&ops, group))
}

/// A Classic line is shown or spoken when it carries a sentence, marks or a 3D scene; act-only lines just run steps.
fn has_visible_output(line: &Line) -> bool {
    !line.say.is_empty() || !line.draw.is_empty() || !line.scene.is_empty()
}

pub(crate) fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

pub(crate) fn load_settings(app: &AppHandle) -> BrainSettings {
    data_dir(app)
        .ok()
        .and_then(|dir| std::fs::read(dir.join(SETTINGS_FILE)).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Realtime's Gemini key: its own DPAPI-sealed key, or a legacy Google key saved for a Classic Google endpoint.
/// A key saved for a non-Google Classic host never reaches Gemini Live.
pub(crate) fn google_key(app: &AppHandle) -> Option<String> {
    load_live_key(app).or_else(|| (origin(&load_settings(app).base_url).as_deref() == Some(GOOGLE)).then(|| load_key(app)).flatten())
}

/// Pure: typed key, then the saved Realtime key, then a legacy Google key saved for Classic.
fn live_key_from(typed_key: Option<&str>, live_saved: Option<&str>, saved_base_url: &str, classic_saved: Option<&str>) -> Result<String, String> {
    typed_key
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_string)
        .or_else(|| live_saved.map(str::trim).filter(|key| !key.is_empty()).map(str::to_string))
        .or_else(|| (origin(saved_base_url).as_deref() == Some(GOOGLE)).then(|| classic_saved.map(str::trim).filter(|key| !key.is_empty()).map(str::to_string)).flatten())
        .ok_or_else(|| "Enter the Gemini API key, or save it first.".into())
}

/// The Gemini key for the Live model list, using what is on the page before anything is saved.
pub(crate) fn google_live_key_for(app: &AppHandle, base_url: Option<&str>, typed_key: Option<&str>) -> Result<String, String> {
    if let Some(base) = base_url.map(str::trim).filter(|url| !url.is_empty()) {
        if origin(base).as_deref() != Some(GOOGLE) {
            return Err("Realtime uses Gemini Live. Choose the Gemini endpoint and enter its key.".into());
        }
    }
    let settings = load_settings(app);
    live_key_from(typed_key, load_live_key(app).as_deref(), &settings.base_url, load_key(app).as_deref())
}

/// GET with one header, through the shared client and its error handling.
pub(crate) async fn get_json(url: &str, (name, value): (&str, String)) -> Result<Value, String> {
    let sent = http().get(url).header(name, value.trim()).send().await.map_err(|e| format!("Could not reach the endpoint: {e}"))?;
    checked(sent).await?.json().await.map_err(|e| e.to_string())
}

fn load_key(app: &AppHandle) -> Option<String> {
    let sealed = std::fs::read(data_dir(app).ok()?.join(KEY_FILE)).ok()?;
    let raw = crate::platform::keystore::dpapi_unprotect(&sealed).ok()?;
    String::from_utf8(raw).ok().filter(|key| !key.is_empty())
}

fn load_live_key(app: &AppHandle) -> Option<String> {
    let sealed = std::fs::read(data_dir(app).ok()?.join(LIVE_KEY_FILE)).ok()?;
    let raw = crate::platform::keystore::dpapi_unprotect(&sealed).ok()?;
    String::from_utf8(raw).ok().filter(|key| !key.is_empty())
}

fn save_live_key(app: &AppHandle, key: &str) -> Result<(), String> {
    use crate::platform::keystore::{atomic_write, dpapi_protect, restrict_file_acl};
    let path = data_dir(app)?.join(LIVE_KEY_FILE);
    let sealed = dpapi_protect(key.trim().as_bytes()).map_err(|e| format!("{e:?}"))?;
    atomic_write(&path, &sealed).map_err(|e| format!("{e:?}"))?;
    restrict_file_acl(&path)?;
    Ok(())
}

fn save(app: &AppHandle, settings: &BrainSettings, key: Option<&str>) -> Result<(), String> {
    use crate::platform::keystore::{atomic_write, dpapi_protect, restrict_file_acl};
    let dir = data_dir(app)?;
    let path = dir.join(KEY_FILE);
    match key {
        Some(key) => {
            let sealed = dpapi_protect(key.trim().as_bytes()).map_err(|e| format!("{e:?}"))?;
            atomic_write(&path, &sealed).map_err(|e| format!("{e:?}"))?;
            restrict_file_acl(&path)?;
        }
        // A key belongs to the host it was entered for; moving to another host forgets it rather than sending it there.
        None if origin(&load_settings(app).base_url) != origin(&settings.base_url) => {
            let _ = std::fs::remove_file(&path);
        }
        None => {}
    }
    let json = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
    atomic_write(&dir.join(SETTINGS_FILE), &json).map_err(|e| format!("{e:?}"))?;
    Ok(())
}

fn origin(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok().map(|u| u.origin().ascii_serialization())
}

/// One client for every call: no redirects (a redirect could carry the key and screenshot past `endpoint`), and bounded waits.
fn http() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("Charlie/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(10))
            .read_timeout(std::time::Duration::from_secs(60))
            .build()
            .unwrap_or_default()
    })
}

fn is_opencode_go(base_url: &str) -> bool {
    reqwest::Url::parse(base_url).ok().is_some_and(|url| {
        let path = url.path().trim_end_matches('/');
        let go_path = path == "/inference/go" || path.starts_with("/inference/go/") || path == "/zen/go" || path.starts_with("/zen/go/");
        url.host_str() == Some("opencode.ai") && go_path
    })
}

/// OpenCode Go requires a stable `x-opencode-session` id so one conversation routes consistently and keeps its prompt cache warm.
fn opencode_session_id() -> &'static str {
    static SESSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SESSION.get_or_init(|| format!("ses_{}", uuid::Uuid::new_v4().simple()))
}

fn with_key(request: reqwest::RequestBuilder, key: Option<String>, base_url: &str) -> reqwest::RequestBuilder {
    let request = request.header(reqwest::header::USER_AGENT, concat!("Charlie/", env!("CARGO_PKG_VERSION")));
    let request = if is_opencode_go(base_url) {
        request.header("x-opencode-session", opencode_session_id())
    } else {
        request
    };
    match key {
        Some(key) => request.bearer_auth(key.trim()),
        None => request,
    }
}

async fn checked(response: reqwest::Response) -> Result<reqwest::Response, String> {
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status();
    let body: Value = response.json().await.unwrap_or_default();
    let message = body.pointer("/error/message").or_else(|| body.pointer("/0/error/message")).and_then(Value::as_str).unwrap_or("");
    Err(format!("The brain answered {status}. {}", redact(message)).trim().to_string())
}

/// Provider messages sometimes echo the key; long token-like words are masked and the message is kept short.
pub(crate) fn redact(message: &str) -> String {
    let masked: Vec<String> = message
        .split_whitespace()
        .map(|w| if w.len() >= 16 && w.chars().filter(|c| c.is_ascii_alphanumeric()).count() * 10 >= w.len() * 8 { "•••".into() } else { w.into() })
        .collect();
    masked.join(" ").chars().take(160).collect()
}

/// Models the chat endpoint cannot run: realtime voice (Live), speech-out, embeddings and image or video makers.
fn chat_capable(model: &str) -> bool {
    let id = model.to_ascii_lowercase();
    !["live", "native-audio", "tts", "embedding", "imagen", "veo", "image-generation", "aqa"].iter().any(|word| id.contains(word))
}

/// Builds the user message parts after an act round, gated so an unchanged screen sends text only.
fn round_content(gate: &mut crate::frame_gate::FrameGate, fresh: &crate::act::ActResult, forced: bool, last: bool) -> Vec<Value> {
    let bytes = fresh.photo.as_ref().map_or(0, Vec::len);
    let step = gate.observe(crate::frame_gate::GateMode::Text, fresh.pixel_signature.as_ref(), fresh.screen.as_ref(), forced, bytes);
    let tail = if last { "\nThis is your last reply for this question: do not act again; tell the user where you got to." } else { "" };
    let mut content = vec![json!({ "type": "text", "text": format!("Result of your act steps:\n{}{tail}", fresh.report) })];
    if step.full_list {
        if let Some(screen) = &fresh.screen {
            content.push(json!({ "type": "text", "text": format!("Screen items now:\n{}", crate::frame_gate::screen_list(&screen.items)) }));
        }
    } else if let Some(note) = &step.note {
        content.push(json!({ "type": "text", "text": note }));
    }
    if step.send_image {
        if let Some(jpeg) = &fresh.photo {
            content.push(json!({ "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg)) } }));
        }
    }
    content
}

/// Streams one turn and calls `on_line` for each complete spoken line as it arrives; act lines run after the reply, and their report goes back for the next round.
pub(crate) async fn turn<L, S>(app: &AppHandle, mut input: TurnInput, live: L, hands: crate::act::Hands<S>, mut on_line: impl FnMut(Line)) -> Result<(), String>
where
    L: Fn() -> bool + Clone + Send + 'static,
    S: Fn(crate::act::Status) + Clone + Send + 'static,
{
    let settings = load_settings(app);
    let compatible = settings.provider == Provider::Compatible;
    if compatible && (settings.base_url.is_empty() || settings.model.is_empty()) {
        return Err("Connect a brain in Settings first.".into());
    }
    if compatible && !chat_capable(&settings.model) {
        return Err(format!("{} is a realtime or media model. Pick a chat model in Settings → Brain.", settings.model));
    }
    if !compatible && !settings.connected.contains(&settings.provider) {
        return Err("Connect ChatGPT or Claude in Settings → Brain first.".into());
    }
    // Classic voice always goes through the local speech model so local vision LLMs (which reject input_audio)
    // and CLI brains work from the same transcript; Realtime never takes this path.
    if input.wav.is_some() {
        if input.text.is_none() {
            let wav = input.wav.take().unwrap_or_default();
            let text = transcribe_wav(wav).await?;
            input.text = Some(text);
        } else {
            input.wav = None;
        }
    }
    let base = if compatible { endpoint(&settings.base_url)? } else { String::new() };
    let data = if compatible { PathBuf::new() } else { data_dir(app)? };
    let memory = crate::memory::recall_context(input.text.as_deref()).await;
    let (key, mut messages, mut spoken, mut acted) = (load_key(app), messages(&input, &memory), 0, false);
    let mut gate = crate::frame_gate::FrameGate::new(crate::behavior::frame_threshold());
    gate.seed(input.pixel_signature.as_ref(), input.screen.as_ref());
    for round in 1..=ACT_ROUNDS {
        let (mut lines, mut reply, mut steps) = (Lines::default(), String::new(), Vec::new());
        let mut take = |mut line: Line| {
            if !input.read_only {
                steps.append(&mut line.act);
            }
            if has_visible_output(&line) {
                spoken += 1;
                on_line(line);
            }
        };
        let mut feed = |text: &str| {
            reply.push_str(text);
            lines.push(text).into_iter().for_each(&mut take);
        };
        if compatible {
            let sent = with_key(http().post(format!("{base}/chat/completions")).json(&request_body(&settings.model, &messages)), key.clone(), &base).send().await.map_err(|e| format!("Could not reach the brain: {e}"))?;
            let (mut response, mut sse) = (checked(sent).await?, Sse::default());
            while let Some(chunk) = response.chunk().await.map_err(|e| format!("The brain stream broke: {e}"))? {
                if !live() {
                    // Dropping the response closes the connection, so a cancelled reply stops costing tokens.
                    return Ok(());
                }
                feed(&sse.push(&chunk));
            }
        } else {
            cli::reply(settings.provider, &settings.cli_model, &data, &messages, &live, &mut feed).await?;
            if !live() {
                return Ok(());
            }
        }
        lines.finish().into_iter().for_each(&mut take);
        // The last round only speaks: it was told it is out of rounds.
        if steps.is_empty() || round == ACT_ROUNDS {
            break;
        }
        acted = true;
        let forced = steps.iter().any(|step| matches!(step["action"].as_str(), Some("look" | "photo")));
        let result = crate::act::call(&Value::Array(steps), live.clone(), &hands).await;
        if !live() {
            return Ok(());
        }
        let content = round_content(&mut gate, &result, forced, round + 1 == ACT_ROUNDS);
        messages.push(json!({ "role": "assistant", "content": reply }));
        messages.push(json!({ "role": "user", "content": content }));
    }
    if spoken == 0 && !acted {
        return Err("The brain sent no reply.".into());
    }
    Ok(())
}

/// Classic voice transcript: one local STT pass before any brain request.
pub(crate) async fn transcribe_wav(wav: Vec<u8>) -> Result<String, String> {
    if !crate::voice::stt_installed() {
        return Err("Download local speech-to-text in Settings → Downloads to ask by voice in Classic mode.".into());
    }
    let text = tauri::async_runtime::spawn_blocking(move || crate::voice::transcribe_wav(&wav)).await.map_err(|error| error.to_string())??;
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("I couldn't make out the question; try again a little closer to the microphone.".into());
    }
    Ok(text)
}

#[derive(Serialize)]
pub struct BrainView {
    #[serde(flatten)]
    settings: BrainSettings,
    has_key: bool,
    has_live_key: bool,
}

#[tauri::command]
pub fn brain_settings(app: AppHandle) -> BrainView {
    let settings = load_settings(&app);
    let has_live_key = load_live_key(&app).is_some() || (origin(&settings.base_url).as_deref() == Some(GOOGLE) && load_key(&app).is_some());
    BrainView { settings, has_key: load_key(&app).is_some(), has_live_key }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn brain_save(window: tauri::WebviewWindow, app: AppHandle, base_url: String, model: String, key: Option<String>, live_key: Option<String>, mode: Mode, live_model: String, provider: Provider, cli_model: String, provider_id: String) -> Result<(), String> {
    crate::require_window(&window, &["island", "onboarding"])?;
    // Classic and Realtime keep separate connection settings: choosing Realtime never overwrites the Classic endpoint/model.
    let typed_base = base_url.trim();
    let base_url = if typed_base.is_empty() {
        String::new()
    } else {
        match endpoint(typed_base) {
            Ok(url) => url,
            // Realtime/CLI hide the Classic URL; an in-progress invalid URL must not block saving the mode or provider.
            Err(_) if provider != Provider::Compatible || mode == Mode::Realtime => {
                let previous = load_settings(&app).base_url;
                if endpoint(&previous).is_ok() { previous } else { String::new() }
            }
            Err(error) => return Err(error),
        }
    };
    if let Some(live) = live_key.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
        save_live_key(&app, live)?;
    }
    let connected = load_settings(&app).connected;
    let provider_id = providers::normalize_id(&provider_id, &base_url);
    let settings = BrainSettings { base_url, model: model.trim().to_string(), mode, live_model: live_model.trim().to_string(), provider, cli_model: cli_model.trim().to_string(), connected, provider_id };
    save(&app, &settings, key.as_deref().filter(|k| !k.trim().is_empty()))
}

#[tauri::command]
pub async fn brain_models(app: AppHandle, base_url: String, key: Option<String>) -> Result<Vec<String>, String> {
    // Uses the key typed on the page, else the saved key only when it was saved for this same host.
    let base = endpoint(&base_url)?;
    let saved = (origin(&load_settings(&app).base_url) == origin(&base)).then(|| load_key(&app)).flatten();
    let key = key.filter(|k| !k.trim().is_empty()).or(saved);
    let sent = with_key(http().get(format!("{base}/models")), key, &base).send().await.map_err(|e| format!("Could not reach the endpoint: {e}"))?;
    let body: Value = checked(sent).await?.json().await.map_err(|e| e.to_string())?;
    let mut models: Vec<String> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str())
        .map(|id| id.trim_start_matches("models/").to_string())
        .filter(|id| chat_capable(id))
        .collect();
    models.sort();
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_needs_https_off_the_local_network() {
        assert_eq!(endpoint("https://generativelanguage.googleapis.com/v1beta/openai/").unwrap(), "https://generativelanguage.googleapis.com/v1beta/openai");
        assert!(endpoint("http://127.0.0.1:11434/v1").is_ok());
        assert!(endpoint("http://192.168.1.20:1234/v1").is_ok());
        assert!(endpoint("http://100.90.1.2:8080/v1").is_ok());
        assert!(endpoint("http://example.com/v1").is_err());
        assert!(endpoint("https://user:pw@example.com/v1").is_err());
        assert!(endpoint("https://example.com/v1?key=x").is_err());
        assert!(endpoint("ftp://example.com").is_err());
        assert!(endpoint("http://169.254.169.254/v1").is_err());
    }

    #[test]
    fn sse_joins_deltas_across_chunk_boundaries() {
        let mut sse = Sse::default();
        let a = sse.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\ndata: {\"choices\":[{\"del");
        let b = sse.push(b"ta\":{\"content\":\"lo\"}}]}\n\ndata: [DONE]\n");
        assert_eq!(a + &b, "Hello");
    }

    #[test]
    fn sse_keeps_a_character_split_across_chunks() {
        let whole = "data: {\"choices\":[{\"delta\":{\"content\":\"café\"}}]}\n".as_bytes();
        let cut = whole.iter().position(|b| *b == 0xC3).unwrap() + 1;
        let mut sse = Sse::default();
        let text = sse.push(&whole[..cut]) + &sse.push(&whole[cut..]);
        assert_eq!(text, "café");
    }

    #[test]
    fn errors_mask_key_like_words() {
        assert_eq!(redact("Incorrect API key provided: sk-abc123def456ghi789."), "Incorrect API key provided: •••");
        assert_eq!(redact("Model not found"), "Model not found");
    }

    #[test]
    fn grammar_lines_carry_their_marks() {
        let mut lines = Lines::default();
        let mut got = lines.push("{\"say\":\"Click Save.\",\"draw\":[{\"kind\":\"circle\",\"x\":10,\"y\":20,\"w\":30,\"h\":30}]}\n{\"say\":\"Then");
        got.extend(lines.push(" close it.\"}"));
        got.extend(lines.finish());
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].say, "Click Save.");
        assert_eq!(got[0].draw.len(), 1);
        assert_eq!(got[1].say, "Then close it.");
    }

    #[test]
    fn prose_is_spoken_and_fences_or_broken_json_are_dropped() {
        assert_eq!(parse_line("Sure, here it is.").unwrap().say, "Sure, here it is.");
        assert!(parse_line("```json").is_none());
        assert!(parse_line("{\"say\": \"cut off").is_none());
        assert!(parse_line("   ").is_none());
        assert!(parse_line("]").is_none());
    }

    #[test]
    fn a_bad_mark_never_costs_its_sentence() {
        let line = parse_line(r#"{"say":"Here.","draw":[{"kind":"sparkle"},{"kind":"check","x":5,"y":5}]}"#).unwrap();
        assert_eq!(line.draw.len(), 1);
    }

    #[test]
    fn act_lines_carry_steps_even_without_words() {
        let line = parse_line(r#"{"act":[{"action":"look"}]}"#).unwrap();
        assert_eq!((line.say.as_str(), line.act.len()), ("", 1));
        assert!(parse_line(r#"{"say":"","act":[]}"#).is_none());
    }

    #[test]
    fn a_scene_only_line_is_still_visible_but_an_act_only_line_is_not() {
        let mut lines = Lines::default();
        let got = lines.push("{\"scene3d\":[{\"parts\":[{\"shape\":\"box\"}]}]}\n");
        assert_eq!(got.len(), 1);
        assert!(got[0].say.is_empty() && got[0].draw.is_empty());
        assert_eq!(got[0].scene.len(), 1);
        assert!(has_visible_output(&got[0]));
        let act_only = Line { say: String::new(), draw: Vec::new(), act: vec![json!({"action": "look"})], scene: Vec::new(), next: Vec::new() };
        assert!(!has_visible_output(&act_only));
        let marks_only = Line { say: String::new(), draw: vec![json!({"kind": "circle", "x": 10, "y": 10, "w": 20, "h": 20})].into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect(), act: Vec::new(), scene: Vec::new(), next: Vec::new() };
        assert!(has_visible_output(&marks_only));
    }

    #[test]
    fn draw_only_and_partly_invalid_mark_lines_survive() {
        let draw_only = parse_line(r#"{"draw":[{"kind":"circle","x":100,"y":100}]}"#).expect("draw-only line");
        assert_eq!(draw_only.draw.len(), 1);
        assert!(has_visible_output(&draw_only));
        assert!(parse_line(r#"{"draw":[{"kind":"label"}]}"#).is_none());
        assert!(parse_line(r#"{"draw":[{"kind":"path","points":[[1,1]]}]}"#).is_none());
        let connect_only = parse_line(r#"{"draw":[{"kind":"connect","to_id":2}]}"#).expect("item-id connect stays until placement");
        assert!(has_visible_output(&connect_only));
        let payload = draw_payload(vec![
            RawDrawOp { kind: draw_ops::DrawOpKind::Circle, id: None, to_id: None, x: Some(100.0), y: Some(100.0), w: None, h: None, to_x: None, to_y: None, text: None, element: None, to_element: None, color: None, fill: None, closed: None, points: None, line_width: None, delay_ms: None, ttl_ms: None },
            RawDrawOp { kind: draw_ops::DrawOpKind::Label, id: None, to_id: None, x: None, y: None, w: None, h: None, to_x: None, to_y: None, text: None, element: None, to_element: None, color: None, fill: None, closed: None, points: None, line_width: None, delay_ms: None, ttl_ms: None },
        ], "g");
        assert_eq!(payload.expect("one good mark survives")["ops"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn live_and_media_models_are_not_offered_for_chat() {
        assert!(chat_capable("gemini-2.5-flash") && chat_capable("gpt-4o"));
        for id in ["gemini-4-live", "gemini-2.5-flash-native-audio-preview", "gemini-2.5-flash-preview-tts", "text-embedding-004", "imagen-4.0-generate-001"] {
            assert!(!chat_capable(id), "{id}");
        }
    }

    #[test]
    fn a_chat_sends_its_latest_exchanges_in_order_and_clipped() {
        let history = (0..12).map(|i| Exchange { ask: format!("q{i}"), reply: if i == 11 { "x".repeat(5000) } else { format!("a{i}") } }).collect();
        let input = TurnInput { history, text: Some("now".into()), wav: None, jpeg: None, circled: None, items: None, pixel_signature: None, screen: None, streamed: false, read_only: false };
        let messages = request_body("m", &messages(&input, ""))["messages"].as_array().unwrap().clone();
        assert_eq!(messages.len(), 1 + 2 * HISTORY_TURNS + 1);
        assert_eq!(messages[1]["content"], "q2");
        assert_eq!(messages[2]["role"], "assistant");
        assert_eq!(messages[20]["content"].as_str().unwrap().len(), HISTORY_CHARS);
        assert_eq!(messages[21]["content"][0]["text"], "now");
    }

    #[test]
    fn request_carries_screen_and_circled_area_without_raw_audio() {
        let input = TurnInput { history: Vec::new(), text: Some("what is this".into()), wav: None, jpeg: Some(vec![3]), circled: Some((10.0, 20.0, 30.0, 40.0)), items: None, pixel_signature: None, screen: None, streamed: false, read_only: false };
        let body = request_body("m", &messages(&input, ""));
        let parts = body["messages"][1]["content"].as_array().unwrap();
        assert!(parts[0]["text"].as_str().unwrap().contains("x=10 y=20 w=30 h=40"));
        assert_eq!(parts[1]["image_url"]["url"], "data:image/jpeg;base64,Aw==");
        assert!(parts.iter().all(|part| part["type"] != "input_audio"));
        assert_eq!(body["stream"], true);
    }

    #[test]
    fn opencode_go_requests_carry_a_stable_session_header() {
        let go = "https://opencode.ai/inference/go/openai/v1";
        assert!(is_opencode_go(go));
        assert!(is_opencode_go("https://opencode.ai/zen/go/v1"));
        assert!(!is_opencode_go("https://opencode.ai/zen/v1"));
        assert!(!is_opencode_go("https://opencode.ai.evil.test/inference/go/openai/v1"));
        let first = with_key(http().post(format!("{go}/chat/completions")), Some("k".into()), go).build().unwrap();
        let second = with_key(http().get(format!("{go}/models")), None, go).build().unwrap();
        let session = first.headers().get("x-opencode-session").unwrap().to_str().unwrap();
        assert_eq!(second.headers().get("x-opencode-session").unwrap().to_str().unwrap(), session);
        assert!(session.starts_with("ses_") && session.len() == 36 && session[4..].chars().all(|c| c.is_ascii_hexdigit()), "{session}");
        assert_eq!(first.headers().get("authorization").unwrap().to_str().unwrap(), "Bearer k");
        assert_eq!(first.headers().get("user-agent").unwrap().to_str().unwrap(), concat!("Charlie/", env!("CARGO_PKG_VERSION")));
        let other = with_key(http().get("https://api.openai.com/v1/models"), None, "https://api.openai.com/v1").build().unwrap();
        assert!(other.headers().get("x-opencode-session").is_none());
    }

    #[test]
    fn live_key_discovery_prefers_typed_then_saved_live_then_legacy_google_key() {
        let google = "https://generativelanguage.googleapis.com/v1beta/openai";
        let other = "https://openrouter.ai/api/v1";
        assert_eq!(live_key_from(Some(" typed-key "), Some("live-key"), google, Some("classic-key")), Ok("typed-key".into()));
        assert_eq!(live_key_from(None, Some("live-key"), other, Some("classic-key")), Ok("live-key".into()));
        assert_eq!(live_key_from(None, None, google, Some("classic-key")), Ok("classic-key".into()));
        assert_eq!(live_key_from(Some(""), Some(""), google, Some("classic-key")), Ok("classic-key".into()));
        assert!(live_key_from(None, None, other, Some("other-key")).is_err());
        assert!(live_key_from(Some(""), Some(""), google, Some("")).is_err());
    }

    #[test]
    fn text_round_unchanged_sends_text_only() {
        let path = std::env::temp_dir().join(format!("charlie-brain-frames-{}.jsonl", uuid::Uuid::new_v4()));
        let (width, height) = (64u32, 36u32);
        let frame = vec![90u8; (width * height * 4) as usize];
        let pixels = crate::frame_gate::pixel_signature(&frame, width, height);
        let screen = crate::act::ScreenSummary {
            generation: 7,
            items: vec![crate::act::ItemSnapshot { id: 1, source: "uia", role: "button", name: "Save".into(), value: String::new(), rect: (0, 0, 80, 32) }],
            focused: String::new(),
            foreground: 1,
        };
        let mut gate = crate::frame_gate::FrameGate::with_log_path(2.0, path.clone());
        gate.seed(Some(&pixels), Some(&screen));
        let fresh = crate::act::ActResult { report: "Looked.".into(), photo: Some(vec![1, 2, 3]), pixel_signature: Some(pixels), screen: Some(screen) };
        let content = round_content(&mut gate, &fresh, false, false);
        assert!(content.iter().all(|part| part["type"] == "text"), "unchanged round must not attach an image: {content:?}");
        assert!(content.iter().any(|part| part["type"] == "text" && part["text"] == "Screen unchanged since your last look (generation 7)"), "{content:?}");
        assert_eq!(content[0]["text"], "Result of your act steps:\nLooked.");
        let stats = crate::frame_gate::read_stats(&path);
        assert_eq!((stats.considered, stats.sent, stats.skipped), (1, 0, 1));
        let _ = std::fs::remove_file(path);
    }
}
