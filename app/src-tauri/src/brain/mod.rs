//! The Classic brain: an OpenAI-compatible endpoint or a signed-in CLI (`cli`), one streamed reply per round, carrying the screenshot, the user's audio or text, and a line-per-JSON reply grammar.

use std::path::PathBuf;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::draw::draw_ops::{self, RawDrawOp};

pub(crate) mod cli;
pub use cli::Provider;

const PROMPT: &str = include_str!("prompt.md");
const KEY_FILE: &str = "brain.key";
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
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    /// One spoken sentence.
    pub say: String,
    /// The marks shown while it is spoken.
    pub draw: Vec<RawDrawOp>,
    /// Steps to run on the PC after the reply (Classic only; Live acts through its tool).
    pub act: Vec<Value>,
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

fn messages(input: &TurnInput) -> Vec<Value> {
    let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut ask = match (&input.text, &input.wav) {
        (Some(text), _) => text.clone(),
        (None, Some(_)) => "The user's request is in the attached audio.".to_string(),
        (None, None) => "The user asked without words; describe what is on screen that matters.".to_string(),
    };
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
    if let Some(wav) = &input.wav {
        content.push(json!({ "type": "input_audio", "input_audio": { "data": b64(wav), "format": "wav" } }));
    }
    let mut messages = vec![json!({ "role": "system", "content": PROMPT })];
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
    }
    match serde_json::from_str::<Wire>(line) {
        Ok(wire) => {
            // One malformed mark never costs the sentence it rides with.
            let draw = wire.draw.into_iter().filter_map(|op| serde_json::from_value(op).ok()).collect();
            (!wire.say.trim().is_empty() || !wire.act.is_empty()).then(|| Line { say: wire.say.trim().to_string(), draw, act: wire.act })
        }
        Err(_) if line.starts_with('{') || !line.chars().any(char::is_alphanumeric) => None,
        Err(_) => Some(Line { say: line.to_string(), draw: Vec::new(), act: Vec::new() }),
    }
}

/// Validated marks as the overlay's draw payload, or None when nothing survives validation.
pub(crate) fn draw_payload(ops: Vec<RawDrawOp>, group: &str) -> Option<Value> {
    let ops = draw_ops::validate_draw_ops(ops).ok()?;
    (!ops.is_empty()).then(|| draw_ops::build_draw_payload(&ops, group))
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

/// The saved key, only when it was saved for Google's endpoint, so a key meant for another host never reaches Gemini Live.
pub(crate) fn google_key(app: &AppHandle) -> Option<String> {
    (origin(&load_settings(app).base_url).as_deref() == Some(GOOGLE)).then(|| load_key(app)).flatten()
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
            .connect_timeout(std::time::Duration::from_secs(10))
            .read_timeout(std::time::Duration::from_secs(60))
            .build()
            .unwrap_or_default()
    })
}

fn with_key(request: reqwest::RequestBuilder, key: Option<String>) -> reqwest::RequestBuilder {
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

/// Streams one turn and calls `on_line` for each complete spoken line as it arrives; act lines run after the reply, and their report goes back for the next round.
pub(crate) async fn turn<L, S>(app: &AppHandle, input: TurnInput, live: L, hands: crate::act::Hands<S>, mut on_line: impl FnMut(Line)) -> Result<(), String>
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
    if !compatible && input.wav.is_some() {
        return Err("ChatGPT and Claude can't hear yet. Type with Ctrl+Alt+Space, or use Realtime.".into());
    }
    let base = if compatible { endpoint(&settings.base_url)? } else { String::new() };
    let data = if compatible { PathBuf::new() } else { data_dir(app)? };
    let (key, mut messages, mut spoken, mut acted) = (load_key(app), messages(&input), 0, false);
    for round in 1..=ACT_ROUNDS {
        let (mut lines, mut reply, mut steps) = (Lines::default(), String::new(), Vec::new());
        let mut take = |mut line: Line| {
            steps.append(&mut line.act);
            if !line.say.is_empty() || !line.draw.is_empty() {
                spoken += 1;
                on_line(line);
            }
        };
        let mut feed = |text: &str| {
            reply.push_str(text);
            lines.push(text).into_iter().for_each(&mut take);
        };
        if compatible {
            let sent = with_key(http().post(format!("{base}/chat/completions")).json(&request_body(&settings.model, &messages)), key.clone()).send().await.map_err(|e| format!("Could not reach the brain: {e}"))?;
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
        let (report, photo) = crate::act::call(&Value::Array(steps), live.clone(), &hands).await;
        if !live() {
            return Ok(());
        }
        let last = if round + 1 == ACT_ROUNDS { "\nThis is your last reply for this question: do not act again; tell the user where you got to." } else { "" };
        let mut result = vec![json!({ "type": "text", "text": format!("Result of your act steps:\n{report}{last}") })];
        if let Some(jpeg) = photo {
            result.push(json!({ "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg)) } }));
        }
        messages.push(json!({ "role": "assistant", "content": reply }));
        messages.push(json!({ "role": "user", "content": result }));
    }
    if spoken == 0 && !acted {
        return Err("The brain sent no reply.".into());
    }
    Ok(())
}

#[derive(Serialize)]
pub struct BrainView {
    #[serde(flatten)]
    settings: BrainSettings,
    has_key: bool,
}

#[tauri::command]
pub fn brain_settings(app: AppHandle) -> BrainView {
    BrainView { settings: load_settings(&app), has_key: load_key(&app).is_some() }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn brain_save(app: AppHandle, base_url: String, model: String, key: Option<String>, mode: Mode, live_model: String, provider: Provider, cli_model: String) -> Result<(), String> {
    // The key is written only when a new one is given and is never read back to the page; a CLI brain needs no endpoint.
    let base_url = if base_url.trim().is_empty() && provider != Provider::Compatible { String::new() } else { endpoint(&base_url)? };
    let connected = load_settings(&app).connected;
    let settings = BrainSettings { base_url, model: model.trim().to_string(), mode, live_model: live_model.trim().to_string(), provider, cli_model: cli_model.trim().to_string(), connected };
    save(&app, &settings, key.as_deref().filter(|k| !k.trim().is_empty()))
}

#[tauri::command]
pub async fn brain_models(app: AppHandle, base_url: String, key: Option<String>) -> Result<Vec<String>, String> {
    // Uses the key typed on the page, else the saved key only when it was saved for this same host.
    let base = endpoint(&base_url)?;
    let saved = (origin(&load_settings(&app).base_url) == origin(&base)).then(|| load_key(&app)).flatten();
    let key = key.filter(|k| !k.trim().is_empty()).or(saved);
    let sent = with_key(http().get(format!("{base}/models")), key).send().await.map_err(|e| format!("Could not reach the endpoint: {e}"))?;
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
    fn live_and_media_models_are_not_offered_for_chat() {
        assert!(chat_capable("gemini-2.5-flash") && chat_capable("gpt-4o"));
        for id in ["gemini-4-live", "gemini-2.5-flash-native-audio-preview", "gemini-2.5-flash-preview-tts", "text-embedding-004", "imagen-4.0-generate-001"] {
            assert!(!chat_capable(id), "{id}");
        }
    }

    #[test]
    fn a_chat_sends_its_latest_exchanges_in_order_and_clipped() {
        let history = (0..12).map(|i| Exchange { ask: format!("q{i}"), reply: if i == 11 { "x".repeat(5000) } else { format!("a{i}") } }).collect();
        let input = TurnInput { history, text: Some("now".into()), wav: None, jpeg: None, circled: None, items: None };
        let messages = request_body("m", &messages(&input))["messages"].as_array().unwrap().clone();
        assert_eq!(messages.len(), 1 + 2 * HISTORY_TURNS + 1);
        assert_eq!(messages[1]["content"], "q2");
        assert_eq!(messages[2]["role"], "assistant");
        assert_eq!(messages[20]["content"].as_str().unwrap().len(), HISTORY_CHARS);
        assert_eq!(messages[21]["content"][0]["text"], "now");
    }

    #[test]
    fn request_carries_screen_audio_and_circled_area() {
        let input = TurnInput { history: Vec::new(), text: None, wav: Some(vec![1, 2]), jpeg: Some(vec![3]), circled: Some((10.0, 20.0, 30.0, 40.0)), items: None };
        let body = request_body("m", &messages(&input));
        let parts = body["messages"][1]["content"].as_array().unwrap();
        assert!(parts[0]["text"].as_str().unwrap().contains("x=10 y=20 w=30 h=40"));
        assert_eq!(parts[1]["image_url"]["url"], "data:image/jpeg;base64,Aw==");
        assert_eq!(parts[2]["input_audio"]["format"], "wav");
        assert_eq!(body["stream"], true);
    }
}
