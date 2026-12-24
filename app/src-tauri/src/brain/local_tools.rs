//! Local models act through native tool calls. Small models follow a tool list far better than Charlie's JSON line
//! grammar: asked to act in that grammar, they say "click 8" aloud instead of filling in the action.

use std::future::Future;

use serde_json::{json, Map, Value};

use super::Line;
use crate::act::ActResult;

pub(super) const PROMPT: &str = concat!(include_str!("../persona/soul.md"), "\n", include_str!("prompt_local.md"));
/// Local models send one step per round, so they get more rounds than a brain that sends up to ten steps at once.
const ROUNDS: usize = 12;
/// The same call sent this many times in a row is a loop, not progress.
const SAME_CALL_LIMIT: usize = 3;
const MAX_TOKENS: u32 = 1200;
/// The first request may have to wait for the local server to load the model into memory, which took 74 s when measured.
const LOAD_DEADLINE: std::time::Duration = std::time::Duration::from_secs(120);
const UNUSABLE: &str = "This local model didn't give a usable answer. Pick a model that supports tool use in Settings → Brain.";

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ToolCall {
    id: String,
    name: String,
    arguments: String,
}

/// Adds one streamed chunk's tool-call pieces; a call arrives as a name followed by argument fragments.
pub(super) fn collect_calls(calls: &mut Vec<ToolCall>, chunk: &Value) {
    for piece in chunk.pointer("/choices/0/delta/tool_calls").and_then(Value::as_array).into_iter().flatten() {
        let index = piece["index"].as_u64().unwrap_or(calls.len() as u64) as usize;
        if index >= 16 {
            continue;
        }
        if calls.len() <= index {
            calls.resize(index + 1, ToolCall::default());
        }
        let call = &mut calls[index];
        if let Some(id) = piece["id"].as_str().filter(|id| !id.is_empty()) {
            call.id = id.to_string();
        }
        if let Some(name) = piece.pointer("/function/name").and_then(Value::as_str) {
            call.name.push_str(name);
        }
        if let Some(arguments) = piece.pointer("/function/arguments").and_then(Value::as_str) {
            call.arguments.push_str(arguments);
        }
    }
}

/// The tools a local model gets. `click_picture` needs the pointer model, which finds unlabeled things by sight.
fn declarations(pointer: bool) -> Value {
    let text = || json!({ "type": "string" });
    let whole = || json!({ "type": "integer" });
    let one_of = |values: &[&str]| json!({ "type": "string", "enum": values });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({ "type": "function", "function": { "name": name, "description": description, "parameters": { "type": "object", "properties": properties, "required": required } } })
    };
    let mut tools = vec![
        tool("click", "Click one item of the screen list.", json!({ "id": whole(), "name": { "type": "string", "description": "The item's exact name from the list" }, "how": one_of(&["click", "double_click", "right_click"]) }), &["id", "name"]),
        tool("type_text", "Type text the user asked to have typed. Give id and name to type into a listed field, or leave them out for the focused one.", json!({ "text": text(), "id": whole(), "name": text() }), &["text"]),
        tool("press_keys", "Press one keyboard shortcut, such as [\"ctrl\",\"s\"] to save, [\"alt\",\"left\"] to go back a page or [\"enter\"].", json!({ "keys": { "type": "array", "items": text() } }), &["keys"]),
        tool("scroll", "Scroll the front window.", json!({ "direction": one_of(&["up", "down", "left", "right"]) }), &["direction"]),
        tool("open_app", "Open an app, or bring it to the front.", json!({ "app": text() }), &["app"]),
        tool("open_website", "Open a web address in the browser.", json!({ "url": text() }), &["url"]),
        tool("move_window", "Minimize, maximize, restore or snap a window. Leave app out for the front window.", json!({ "state": one_of(&["minimize", "maximize", "restore", "left", "right"]), "app": text() }), &["state"]),
        tool("resize_window", "Make a window bigger or smaller, a small floating video too. percent 120 is a bit bigger, 80 a bit smaller. Leave app out for the front window.", json!({ "percent": whole(), "app": text() }), &["percent"]),
        tool("volume", "Change the PC's sound volume.", json!({ "state": one_of(&["set", "up", "down", "mute", "unmute"]), "percent": whole() }), &["state"]),
        tool("media", "Control the music or video that is playing.", json!({ "state": one_of(&["play", "pause", "next", "previous", "stop"]) }), &["state"]),
        tool("timer", "Start a timer.", json!({ "seconds": whole(), "label": text() }), &["seconds"]),
        tool("web_search", "Look up current facts: weather, news, prices, scores.", json!({ "query": text() }), &["query"]),
        tool("remember", "Save a fact the user asks you to remember.", json!({ "text": text() }), &["text"]),
        tool("point_at", "Show the user where one item of the screen list is, without clicking it.", json!({ "id": whole(), "name": text() }), &["id"]),
    ];
    if pointer {
        tools.push(tool("click_picture", "Click something you can see on the screen that is missing from the screen list, such as an icon without a name.", json!({ "description": { "type": "string", "description": "What it looks like, in a few words" } }), &["description"]));
    }
    Value::Array(tools)
}

/// What one tool call does: steps for the shared act runner, or a mark that only shows the user something.
#[derive(Debug, PartialEq)]
enum Effect {
    Step(Value),
    Point(u64),
}

/// The name of a numbered item in the newest screen list.
fn listed_name(list: &str, id: u64) -> Option<String> {
    let tag = format!("[{id}] ");
    let line = list.lines().map(str::trim).rev().find_map(|line| line.strip_prefix(&tag))?;
    let inner = line.split_once('"')?.1;
    let end = inner.find("\" = \"").or_else(|| inner.rfind('"'))?;
    Some(inner[..end].to_string())
}

/// Small models copy the whole list entry (`button "Save"`) where only the name belongs.
fn plain_name(raw: &str) -> String {
    let text = raw.trim().replace("\\\"", "\"");
    match text.split_once('"') {
        Some((role, rest)) if !role.trim().is_empty() && role.trim().chars().all(char::is_alphabetic) => rest.rsplit_once('"').map_or(rest, |(name, _)| name).to_string(),
        _ => text,
    }
}

/// Pure: the effect of one call, or what was wrong with it in words the model can act on.
fn effect(call: &ToolCall, list: &str) -> Result<Effect, String> {
    let parsed: Map<String, Value> = serde_json::from_str(if call.arguments.trim().is_empty() { "{}" } else { &call.arguments })
        .map_err(|_| format!("{} was not run: its arguments were not valid JSON.", call.name))?;
    let text = |key: &str| parsed.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty());
    let need = |key: &str| text(key).ok_or_else(|| format!("{} was not run: it needs {key}.", call.name));
    let whole = |key: &str| parsed.get(key).and_then(|value| value.as_u64().or_else(|| value.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64)).or_else(|| value.as_str()?.trim().parse().ok()));
    let target = |step: &mut Value| {
        let id = whole("id");
        // The list decides the name: an id with a miscopied name would otherwise be refused.
        let name = text("name").map(plain_name).or_else(|| listed_name(list, id?));
        if let Some(name) = name {
            step["name"] = json!(name.chars().take(120).collect::<String>());
            if let Some(id) = id {
                step["id"] = json!(id);
            }
        }
    };
    let step = match call.name.as_str() {
        "click" => {
            let how = text("how").filter(|how| matches!(*how, "double_click" | "right_click")).unwrap_or("click");
            let mut step = json!({ "action": how });
            target(&mut step);
            if step.get("name").is_none() {
                return Err("click was not run: it needs the id and name of a listed item.".into());
            }
            step
        }
        "click_picture" => json!({ "action": "click", "role": "image", "name": need("description")?.chars().take(120).collect::<String>() }),
        "type_text" => {
            // Untrimmed: leading and trailing spaces and line breaks can be part of what the user dictated.
            let typed = parsed.get("text").and_then(Value::as_str).filter(|value| !value.is_empty()).ok_or("type_text was not run: it needs text.")?;
            let mut step = json!({ "action": "type", "text": typed });
            target(&mut step);
            step
        }
        "press_keys" => {
            let raw = match parsed.get("keys") {
                Some(Value::Array(keys)) => keys.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("+"),
                Some(Value::String(keys)) => keys.clone(),
                _ => String::new(),
            };
            let keys: Vec<String> = raw.split('+').map(|key| key.trim().to_ascii_lowercase()).filter(|key| !key.is_empty()).collect();
            if keys.is_empty() {
                return Err("press_keys was not run: it needs keys.".into());
            }
            json!({ "action": "key", "keys": keys })
        }
        "scroll" => json!({ "action": "scroll", "direction": need("direction")? }),
        "open_app" => json!({ "action": "open", "app": need("app")? }),
        "open_website" => {
            let url = need("url")?;
            let url = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
            json!({ "action": "open", "app": "browser", "text": url })
        }
        "move_window" => {
            let mut step = json!({ "action": "snap", "state": need("state")? });
            if let Some(app) = text("app") {
                step["window"] = json!(app.trim_end_matches(".exe"));
            }
            step
        }
        "resize_window" => {
            let percent = whole("percent").ok_or("resize_window was not run: it needs percent.")?;
            let mut step = json!({ "action": "resize", "percent": percent.clamp(20, 400) });
            if let Some(app) = text("app") {
                step["window"] = json!(app.trim_end_matches(".exe"));
            }
            step
        }
        "volume" => {
            let mut args = json!({ "op": "volume", "state": need("state")? });
            if let Some(percent) = whole("percent") {
                args["percent"] = json!(percent.min(100));
            }
            json!({ "action": "system", "args": args })
        }
        "media" => json!({ "action": "system", "args": { "op": "media", "state": if need("state")? == "play_pause" { "toggle" } else { need("state")? } } }),
        "timer" => {
            let mut args = json!({ "action": "timer", "seconds": whole("seconds").ok_or("timer was not run: it needs seconds.")? });
            if let Some(label) = text("label") {
                args["label"] = json!(label);
            }
            json!({ "action": "assist", "args": args })
        }
        "web_search" => json!({ "action": "assist", "args": { "action": "search", "text": need("query")? } }),
        "remember" => json!({ "action": "assist", "args": { "action": "remember", "text": need("text")? } }),
        "point_at" => return whole("id").filter(|id| listed_name(list, *id).is_some()).map(Effect::Point).ok_or_else(|| "point_at was not run: that id is not on the screen list.".into()),
        other => return Err(format!("There is no tool named {other}.")),
    };
    Ok(Effect::Step(step))
}

/// Some models trained for screen control write their click as text ("click 8") even when given tools. It is run only
/// when the item's name shares a word with the request, because such models also write it for plain conversation.
fn written_click(text: &str, goal: &str, list: &str) -> Option<Result<Value, String>> {
    let lower = text.trim().to_ascii_lowercase();
    let first = lower.lines().next()?.trim_end_matches('.');
    let rest = ["i can ", "i will ", "i'll ", "let me "].iter().find_map(|lead| first.strip_prefix(lead)).unwrap_or(first);
    let id: u64 = rest.strip_prefix("click ")?.trim_start_matches("on ").trim_start_matches("item ").trim_matches(['[', ']', '#', ' ']).parse().ok()?;
    let words = |text: &str| -> Vec<String> { text.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() > 2).map(str::to_lowercase).collect() };
    let asked = words(goal);
    let name = listed_name(list, id).filter(|name| !crate::tts_text::asked_question(goal) && words(name).iter().any(|word| asked.contains(word)));
    Some(name.map(|name| json!({ "action": "click", "id": id, "name": name })).ok_or_else(|| UNUSABLE.to_string()))
}

/// Turns "it is item 25" into "it is right here" plus the item to point at: list numbers mean nothing when heard.
fn without_item_numbers(text: &str) -> (String, Option<u64>) {
    let words: Vec<&str> = text.split_whitespace().collect();
    let (mut out, mut found, mut index) = (Vec::<String>::new(), None, 0);
    while index < words.len() {
        let label = words[index].trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase();
        let number = words.get(index + 1).map(|word| (word.trim_matches(|c: char| !c.is_ascii_digit()), word.trim_start_matches(|c: char| !c.is_ascii_digit()).trim_start_matches(|c: char| c.is_ascii_digit())));
        match number {
            Some((digits, tail)) if matches!(label.as_str(), "item" | "id") && !digits.is_empty() && tail.chars().all(|c| !c.is_alphanumeric()) => {
                if out.last().is_some_and(|word| matches!(word.as_str(), "at" | "as")) {
                    out.pop();
                }
                found = found.or_else(|| digits.parse().ok());
                out.push(format!("right here{}", tail.trim_matches([')', ']', '"', '*'])));
                index += 2;
            }
            _ => {
                out.push(words[index].to_string());
                index += 1;
            }
        }
    }
    (out.join(" "), found)
}

/// Pure: whether a server or model refused the request because it cannot take tools.
fn tools_refused(status: u16, detail: &str) -> bool {
    matches!(status, 400 | 404 | 422 | 500 | 501) && detail.to_ascii_lowercase().contains("tool")
}

fn point_line(say: String, id: u64) -> Line {
    let draw = serde_json::from_value(json!({ "kind": "point", "id": id })).into_iter().collect();
    Line { say, draw, act: Vec::new(), next: Vec::new(), task: None }
}

pub(super) struct Session<'a> {
    pub base: &'a str,
    pub model: &'a str,
    pub key: Option<String>,
    pub messages: Vec<Value>,
    pub goal: &'a str,
    /// The newest numbered screen list, as the model saw it.
    pub list: String,
    pub pointer: bool,
    /// Read-only turns answer without tools.
    pub read_only: bool,
}

#[derive(Debug, PartialEq)]
pub(super) enum Ended {
    Answered,
    /// The server cannot take tools; nothing was said or done, so the JSON grammar can still answer.
    Unsupported,
}

impl Session<'_> {
    async fn reply(&mut self, round: usize, live: &impl Fn() -> bool) -> Result<Option<(String, Vec<ToolCall>)>, String> {
        let deadline = std::time::Instant::now() + if round == 1 { LOAD_DEADLINE } else { super::turn_deadline(true) };
        let mut images_dropped = false;
        let mut response = loop {
            if super::text_only_model(self.model) {
                super::strip_images(&mut self.messages);
            }
            let mut body = json!({
                "model": self.model, "stream": true, "messages": self.messages, "max_tokens": MAX_TOKENS, "temperature": 0,
                "reasoning_effort": "none", "chat_template_kwargs": { "enable_thinking": false },
            });
            if !self.read_only {
                body["tools"] = declarations(self.pointer);
                if round == ROUNDS {
                    body["tool_choice"] = json!("none");
                }
            }
            let request = super::with_key(super::http().post(format!("{}/chat/completions", self.base)).json(&body), self.key.clone(), self.base);
            let sending = super::before_deadline(deadline, true, request.send());
            let Some(sent) = until_cancelled(sending, live).await else { return Ok(Some((String::new(), Vec::new()))) };
            let response = sent?.map_err(|error| format!("Could not reach the brain: {error}"))?;
            if response.status().is_success() {
                break response;
            }
            let refused = super::before_deadline(deadline, true, super::refusal(response)).await?;
            if !images_dropped && super::images_refused(&refused.detail) {
                images_dropped = true;
                super::remember_text_only(self.model);
            } else if tools_refused(refused.status, &refused.detail) {
                return Ok(None);
            } else {
                return Err(refused.message);
            }
        };
        let (mut sse, mut text, mut calls) = (super::Sse::default(), String::new(), Vec::new());
        while let Some(chunk) = super::before_deadline(deadline, true, response.chunk()).await?.map_err(|error| format!("The brain stream broke: {error}"))? {
            if !live() {
                break;
            }
            text.push_str(&sse.push_with(&chunk, |event| collect_calls(&mut calls, event)));
        }
        calls.retain(|call| !call.name.is_empty());
        Ok(Some((text, calls)))
    }

    /// Runs the question to its end: call a tool, read the result, go on, then speak once.
    pub(super) async fn run<R, F>(mut self, gate: &mut crate::frame_gate::FrameGate, live: impl Fn() -> bool, mut act: R, mut on_line: impl FnMut(Line)) -> Result<Ended, String>
    where
        R: FnMut(Vec<Value>) -> F,
        F: Future<Output = ActResult>,
    {
        let mut verified = None;
        let (mut previous, mut repeats) = (Vec::new(), 0);
        for round in 1..=ROUNDS {
            let Some((text, calls)) = self.reply(round, &live).await? else {
                return if round == 1 { Ok(Ended::Unsupported) } else { Err(UNUSABLE.into()) };
            };
            if !live() {
                return Ok(Ended::Answered);
            }
            let (mut steps, mut problems, mut points) = (Vec::new(), Vec::new(), Vec::new());
            for call in &calls {
                match effect(call, &self.list) {
                    Ok(Effect::Step(step)) => steps.push(step),
                    Ok(Effect::Point(id)) => points.push(id),
                    Err(problem) => problems.push(problem),
                }
            }
            if calls.is_empty() {
                match written_click(&text, self.goal, &self.list).filter(|_| !self.read_only) {
                    // Such a model cannot read a result, so its one click ends the turn with the checked outcome.
                    Some(Ok(step)) if round == 1 => {
                        let outcome = act(vec![step]).await.outcome;
                        on_line(Line { say: crate::act::gate_success_speech("Done.", outcome), draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None });
                        return Ok(Ended::Answered);
                    }
                    Some(_) => return Err(UNUSABLE.into()),
                    None => {}
                }
                let spoken: Vec<String> = super::reply_lines(&text).into_iter().map(|line| line.say).filter(|say| !say.is_empty()).collect();
                let (say, shown) = without_item_numbers(&spoken.join(" "));
                if say.is_empty() {
                    return if round == 1 { Err(UNUSABLE.into()) } else { Ok(Ended::Answered) };
                }
                let say = crate::act::gate_success_speech(&say, verified);
                on_line(match shown.filter(|id| listed_name(&self.list, *id).is_some()) {
                    Some(id) => point_line(say, id),
                    None => Line { say, draw: Vec::new(), act: Vec::new(), next: Vec::new(), task: None },
                });
                return Ok(Ended::Answered);
            }
            if steps.is_empty() && problems.is_empty() {
                let words: Vec<String> = super::reply_lines(&text).into_iter().map(|line| line.say).filter(|say| !say.is_empty()).collect();
                let say = without_item_numbers(&words.join(" ")).0;
                let say = if say.is_empty() { listed_name(&self.list, points[0]).unwrap_or_default() } else { say };
                on_line(point_line(say, points[0]));
                return Ok(Ended::Answered);
            }
            let signature: Vec<(String, String)> = calls.iter().map(|call| (call.name.clone(), call.arguments.clone())).collect();
            repeats = if signature == previous { repeats + 1 } else { 1 };
            previous = signature;
            if repeats >= SAME_CALL_LIMIT {
                return Err("The local model kept repeating the same step, so Charlie stopped. Try saying it another way.".into());
            }
            let mut content = Vec::new();
            if !steps.is_empty() {
                let result = act(steps).await;
                if !live() {
                    return Ok(Ended::Answered);
                }
                verified = result.outcome;
                if let Some(at) = result.report.rfind("Items (point at") {
                    self.list = result.report[at..].to_string();
                } else if let Some(screen) = &result.screen {
                    self.list = crate::frame_gate::screen_list(&screen.items);
                }
                content = super::round_content_with(gate, &result, false, round + 1 == ROUNDS, true);
            }
            let mut report = problems;
            report.extend(content.iter().filter_map(|part| part["text"].as_str()).map(str::to_string));
            self.messages.push(json!({
                "role": "assistant", "content": text,
                "tool_calls": calls.iter().enumerate().map(|(index, call)| json!({ "id": call_id(call, round, index), "type": "function", "function": { "name": call.name, "arguments": if call.arguments.trim().is_empty() { "{}" } else { &call.arguments } } })).collect::<Vec<_>>(),
            }));
            for (index, call) in calls.iter().enumerate() {
                let content = if index + 1 == calls.len() { report.join("\n") } else { "See the last result.".to_string() };
                self.messages.push(json!({ "role": "tool", "tool_call_id": call_id(call, round, index), "content": content }));
            }
            // Tool results carry text only, so a changed picture follows as its own message.
            if let Some(image) = content.into_iter().find(|part| part["type"] == "image_url") {
                self.messages.push(json!({ "role": "user", "content": [{ "type": "text", "text": "The screen now. Go on with my request, or say in one short sentence that it is done." }, image] }));
            }
        }
        Ok(Ended::Answered)
    }
}

/// None once the user moves on, so a slow model load never keeps an old question alive.
async fn until_cancelled<F: Future>(future: F, live: &impl Fn() -> bool) -> Option<F::Output> {
    let mut future = std::pin::pin!(future);
    loop {
        if let Ok(output) = tokio::time::timeout(std::time::Duration::from_millis(200), &mut future).await {
            return Some(output);
        }
        if !live() {
            return None;
        }
    }
}

fn call_id(call: &ToolCall, round: usize, index: usize) -> String {
    if call.id.is_empty() { format!("call_{round}_{index}") } else { call.id.clone() }
}

#[cfg(test)]
#[path = "local_tools_tests.rs"]
mod tests;
