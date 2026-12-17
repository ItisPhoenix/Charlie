//! Realtime mode: one Gemini Live session per question, with the screenshot, the recorded question and the chat so far going in, and Gemini's own voice, its words and its marks coming back as they happen.

mod playback;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tauri::AppHandle;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, http::HeaderValue, Message};

use crate::brain::{Line, TurnInput};
use crate::draw::draw_ops::RawDrawOp;

const URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const MODELS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000";
const PROMPT: &str = include_str!("prompt.md");
/// Longest silence from Live before the question is given up.
const QUIET_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);
/// Longest wait for the connection to open.
const CONNECT_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a turn that ended on a tool call waits for the spoken reply after it.
const AFTER_TOOL_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
/// Kept open after the last sample so a slow output device still plays it.
const SPEAKER_TAIL: std::time::Duration = std::time::Duration::from_millis(400);
/// How often a quiet connection checks whether the user has moved on.
const TICK: std::time::Duration = std::time::Duration::from_millis(100);
/// Audio sent per message: one second of 16-bit mono at 16 kHz.
const AUDIO_CHUNK: usize = 32_000;

/// Sentences finished so far in the running transcript; the unfinished rest stays in `text`.
fn take_sentences(text: &mut String) -> Vec<String> {
    let mut out = Vec::new();
    while let Some(end) = text.char_indices().find(|(i, c)| matches!(c, '.' | '!' | '?') && text[i + c.len_utf8()..].starts_with(char::is_whitespace)).map(|(i, c)| i + c.len_utf8()) {
        let sentence = text[..end].trim().to_string();
        *text = text[end..].trim_start().to_string();
        if !sentence.is_empty() {
            out.push(sentence);
        }
    }
    out
}

/// The draw tool's marks; a malformed mark is dropped without losing the rest.
fn marks(args: &Value) -> Vec<RawDrawOp> {
    args["marks"].as_array().into_iter().flatten().filter_map(|mark| serde_json::from_value(mark.clone()).ok()).collect()
}

/// PCM samples and rate from the 44-byte WAV the mic produces.
fn pcm(wav: &[u8]) -> Option<(&[u8], u32)> {
    (wav.len() >= 44 && &wav[0..4] == b"RIFF").then(|| (&wav[44..], u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]])))
}

fn setup(model: &str) -> Value {
    let number = json!({ "type": "NUMBER" });
    let mark = json!({
        "type": "OBJECT",
        "properties": {
            "kind": { "type": "STRING", "enum": ["circle", "arrow", "underline", "frame", "label", "target", "check", "cross"] },
            "id": { "type": "INTEGER" }, "to_id": { "type": "INTEGER" },
            "x": number, "y": number, "w": number, "h": number, "to_x": number, "to_y": number,
            "text": { "type": "STRING" },
        },
        "required": ["kind"],
    });
    let text = json!({ "type": "STRING" });
    let step = json!({
        "type": "OBJECT",
        "properties": {
            "action": { "type": "STRING", "enum": ["look", "photo", "open", "focus", "click", "double_click", "right_click", "type", "key", "scroll", "drag", "wait", "learn"] },
            "id": { "type": "INTEGER" }, "to_id": { "type": "INTEGER" }, "amount": { "type": "INTEGER" },
            "name": text, "role": text, "text": text, "app": text, "window": text,
            "direction": { "type": "STRING", "enum": ["up", "down", "left", "right"] },
            "keys": { "type": "ARRAY", "items": text },
            "x": number, "y": number, "to_x": number, "to_y": number,
        },
        "required": ["action"],
    });
    json!({ "setup": {
        "model": format!("models/{model}"),
        "generationConfig": { "responseModalities": ["AUDIO"] },
        "systemInstruction": { "parts": [{ "text": PROMPT }] },
        "tools": [{ "functionDeclarations": [{
            "name": "draw",
            "description": "Shows marks on the user's screen while you talk about them.",
            "parameters": { "type": "OBJECT", "properties": { "marks": { "type": "ARRAY", "items": mark } }, "required": ["marks"] },
        }, {
            "name": "act",
            "description": "Operates the PC with the real mouse and keyboard, step by step, and reports what happened with the front window's controls afterwards.",
            "parameters": { "type": "OBJECT", "properties": { "steps": { "type": "ARRAY", "items": step } }, "required": ["steps"] },
        }] }],
        "outputAudioTranscription": {},
        "realtimeInputConfig": { "automaticActivityDetection": { "disabled": true } },
    } })
}

/// The messages that ask the question: earlier exchanges and the screenshot as context, then typed text or the recording bracketed as one spoken turn.
fn question(input: &TurnInput) -> Vec<Value> {
    let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut turns: Vec<Value> = crate::brain::recent(&input.history)
        .into_iter()
        .flat_map(|(ask, reply)| [json!({ "role": "user", "parts": [{ "text": ask }] }), json!({ "role": "model", "parts": [{ "text": reply }] })])
        .collect();
    let circled = input.circled.map(|(x, y, w, h)| format!("I circled the area x={x:.0} y={y:.0} w={w:.0} h={h:.0} on the canvas."));
    let Some((samples, rate)) = input.wav.as_deref().and_then(pcm) else {
        // Typed: the screenshot, the circled area and the words go as one complete turn after the history.
        let mut parts = Vec::new();
        if let Some(jpeg) = &input.jpeg {
            parts.push(json!({ "inlineData": { "mimeType": "image/jpeg", "data": b64(jpeg) } }));
        }
        parts.extend(circled.map(|text| json!({ "text": text })));
        parts.extend(input.items.as_deref().map(|text| json!({ "text": text })));
        parts.extend(input.text.as_deref().map(|text| json!({ "text": text })));
        turns.push(json!({ "role": "user", "parts": parts }));
        return vec![json!({ "clientContent": { "turns": turns, "turnComplete": true } })];
    };
    // Spoken: history and the numbered items as context, then the screenshot and the recording on the realtime channel, so they arrive in order.
    turns.extend(input.items.as_deref().map(|text| json!({ "role": "user", "parts": [{ "text": text }] })));
    let mut out = Vec::new();
    if !turns.is_empty() {
        out.push(json!({ "clientContent": { "turns": turns, "turnComplete": false } }));
    }
    if let Some(jpeg) = &input.jpeg {
        out.push(json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": b64(jpeg) } } }));
    }
    out.extend(circled.map(|text| json!({ "realtimeInput": { "text": text } })));
    out.push(json!({ "realtimeInput": { "activityStart": {} } }));
    out.extend(samples.chunks(AUDIO_CHUNK).map(|chunk| json!({ "realtimeInput": { "audio": { "mimeType": format!("audio/pcm;rate={rate}"), "data": b64(chunk) } } })));
    out.push(json!({ "realtimeInput": { "activityEnd": {} } }));
    out
}

/// Asks Live one question: its voice plays on the speaker as it streams, each finished sentence and each set of marks goes to `on_line`, and the call returns once the reply has been heard.
pub(crate) async fn turn<L, S>(app: &AppHandle, model: &str, input: TurnInput, live: L, hands: crate::act::Hands<S>, on_line: impl FnMut(Line)) -> Result<(), String>
where
    L: Fn() -> bool + Clone + Send + Sync + 'static,
    S: Fn(crate::act::Status) + Clone + Send + Sync + 'static,
{
    let key = crate::brain::google_key(app).ok_or("Realtime needs the Gemini provider and its key in Settings → Brain.")?;
    if model.is_empty() {
        return Err("Pick a Live model in Settings → Brain.".into());
    }
    ask(&key, model, input, live, Some(hands), on_line).await
}

/// A line held until the voice reaches the point it belongs to, counted in queued samples.
type Held = std::collections::VecDeque<(u64, Line)>;

/// Hands over every held line whose point in the voice has been played.
fn release(held: &mut Held, played: u64, on_line: &mut impl FnMut(Line)) {
    while held.front().is_some_and(|(at, _)| *at <= played) {
        if let Some((_, line)) = held.pop_front() {
            on_line(line);
        }
    }
}


async fn ask<L, S>(key: &str, model: &str, input: TurnInput, live: L, hands: Option<crate::act::Hands<S>>, mut on_line: impl FnMut(Line)) -> Result<(), String>
where
    L: Fn() -> bool + Clone + Send + Sync + 'static,
    S: Fn(crate::act::Status) + Clone + Send + Sync + 'static,
{
    let mut request = URL.into_client_request().map_err(|e| e.to_string())?;
    // The key travels in a header, never in the URL.
    request.headers_mut().insert("x-goog-api-key", HeaderValue::from_str(key.trim()).map_err(|_| "The saved key is not valid.")?);
    let (mut ws, _) = tokio::time::timeout(CONNECT_LIMIT, tokio_tungstenite::connect_async(request))
        .await
        .map_err(|_| "Gemini Live did not answer.".to_string())?
        .map_err(|e| format!("Could not reach Gemini Live: {e}"))?;
    let send = |value: Value| Message::Text(value.to_string().into());
    ws.send(send(setup(model))).await.map_err(|e| e.to_string())?;
    let speaker = tauri::async_runtime::spawn_blocking(playback::Speaker::open).await.map_err(|e| e.to_string())??;
    let queue = |f: &mut dyn FnMut(&mut playback::Queue)| f(&mut crate::lock_recovering(&speaker.queue));
    let mut held = Held::new();
    let mut ready = false;
    let mut transcript = String::new();
    // Where in the voice the sentence being transcribed began.
    let mut sentence_at = 0;
    // A tool call ends Live's turn; the spoken reply usually follows our tool response, so a bare turn end after one waits briefly for it.
    let mut after_tool = false;
    let mut ending: Option<std::time::Instant> = None;
    let mut quiet = std::time::Duration::ZERO;
    loop {
        // Esc, a new talk or a follow-up silences the reply even while Live sends nothing.
        if !live() {
            queue(&mut |q| q.clear());
            return Ok(());
        }
        let (pushed, played) = { let q = crate::lock_recovering(&speaker.queue); (q.pushed, q.played) };
        release(&mut held, played, &mut on_line);
        if ending.is_some_and(|at| std::time::Instant::now() >= at) {
            break;
        }
        let message = match tokio::time::timeout(TICK, ws.next()).await {
            Err(_) if quiet >= QUIET_LIMIT => return Err("Gemini Live stopped answering.".into()),
            Err(_) => {
                quiet += TICK;
                continue;
            }
            Ok(None) => return Err("Gemini Live closed the connection.".into()),
            Ok(Some(message)) => message.map_err(|e| format!("Gemini Live broke off: {e}"))?,
        };
        quiet = std::time::Duration::ZERO;
        let frame: Value = match &message {
            Message::Text(text) => serde_json::from_str(text).unwrap_or_default(),
            Message::Binary(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
            Message::Close(close) => return Err(close.as_ref().map_or_else(|| "Gemini Live closed the connection.".into(), |c| format!("Gemini Live refused: {}", crate::brain::redact(&c.reason)))),
            _ => continue,
        };
        if frame.get("setupComplete").is_some() && !ready {
            ready = true;
            for message in question(&input) {
                ws.send(send(message)).await.map_err(|e| e.to_string())?;
            }
        }
        if let Some(calls) = frame["toolCall"]["functionCalls"].as_array() {
            let mut responses = Vec::new();
            for call in calls {
                let result = match (call["name"].as_str(), &hands) {
                    (Some("draw"), _) => {
                        held.push_back((pushed, Line { say: String::new(), draw: marks(&call["args"]), act: Vec::new() }));
                        "shown".to_string()
                    }
                    (Some("act"), Some(hands)) => {
                        let (report, photo) = crate::act::call(&call["args"]["steps"], live.clone(), hands).await;
                        if let Some(jpeg) = photo {
                            let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                            ws.send(send(json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } }))).await.map_err(|e| e.to_string())?;
                        }
                        report
                    }
                    _ => "That tool is not available here.".to_string(),
                };
                responses.push(json!({ "id": call["id"], "name": call["name"], "response": { "result": result } }));
            }
            ws.send(send(json!({ "toolResponse": { "functionResponses": responses } }))).await.map_err(|e| e.to_string())?;
            after_tool = true;
        }
        let content = &frame["serverContent"];
        if content["modelTurn"].is_object() || content["outputTranscription"].is_object() {
            after_tool = false;
            ending = None;
        }
        for part in content["modelTurn"]["parts"].as_array().into_iter().flatten() {
            if let Some(data) = part["inlineData"]["data"].as_str() {
                let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default();
                queue(&mut |q| q.push_pcm(&bytes));
            }
        }
        if let Some(text) = content["outputTranscription"]["text"].as_str() {
            if transcript.trim().is_empty() {
                sentence_at = played.max(pushed.saturating_sub(playback::RATE as u64 / 2));
            }
            transcript.push_str(text);
            for say in take_sentences(&mut transcript) {
                held.push_back((sentence_at, Line { say, draw: Vec::new(), act: Vec::new() }));
                sentence_at = pushed;
            }
        }
        if content["interrupted"] == true {
            queue(&mut |q| q.clear());
        }
        if content["turnComplete"] == true {
            if after_tool {
                after_tool = false;
                ending = Some(std::time::Instant::now() + AFTER_TOOL_WAIT);
            } else {
                break;
            }
        }
    }
    let _ = ws.close(None).await;
    let rest = transcript.trim().to_string();
    if !rest.is_empty() {
        held.push_back((sentence_at, Line { say: rest, draw: Vec::new(), act: Vec::new() }));
    }
    // The reply has arrived; the call ends once it has been heard, or once a speaker that stopped pulling audio has had time to.
    let left = crate::lock_recovering(&speaker.queue).len();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f64(left as f64 / f64::from(playback::RATE)) + std::time::Duration::from_secs(1);
    loop {
        if !live() {
            queue(&mut |q| q.clear());
            return Ok(());
        }
        let (empty, played) = { let q = crate::lock_recovering(&speaker.queue); (q.len() == 0, q.played) };
        release(&mut held, played, &mut on_line);
        if empty || std::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    release(&mut held, u64::MAX, &mut on_line);
    // Room for the device's own output delay (Bluetooth runs 200 to 300 ms) before the speaker closes.
    tokio::time::sleep(SPEAKER_TAIL).await;
    Ok(())
}

/// Live models that hold a spoken conversation; transcription, translation and robotics models cannot answer a question aloud.
fn conversational(id: &str) -> bool {
    !["transcribe", "translate", "robotics"].iter().any(|word| id.contains(word))
}

/// The Gemini models that can hold a Live session, for Settings.
#[tauri::command]
pub async fn live_models(app: AppHandle) -> Result<Vec<String>, String> {
    let key = crate::brain::google_key(&app).ok_or("Save the Gemini provider and its key first.")?;
    let body: Value = crate::brain::get_json(MODELS_URL, ("x-goog-api-key", key)).await?;
    let mut models: Vec<String> = body["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["supportedGenerationMethods"].as_array().is_some_and(|methods| methods.iter().any(|x| x == "bidiGenerateContent")))
        .filter_map(|m| m["name"].as_str().map(|n| n.trim_start_matches("models/").to_string()))
        .filter(|id| conversational(id))
        .collect();
    models.sort();
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Asks the real Gemini Live with the key saved in Settings: `cargo test --lib live_smoke -- --ignored`, optionally with CHARLIE_LIVE_MODEL.
    #[test]
    #[ignore = "talks to Gemini Live with the saved key"]
    fn live_smoke() {
        let dir = std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app");
        let sealed = std::fs::read(dir.join("brain.key")).unwrap();
        let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let model = std::env::var("CHARLIE_LIVE_MODEL").unwrap_or_else(|_| {
            let body = runtime.block_on(crate::brain::get_json(MODELS_URL, ("x-goog-api-key", key.clone()))).unwrap();
            let names: Vec<String> = body["models"].as_array().unwrap().iter().filter(|m| m["supportedGenerationMethods"].as_array().is_some_and(|x| x.iter().any(|v| v == "bidiGenerateContent"))).map(|m| m["name"].as_str().unwrap().trim_start_matches("models/").to_string()).collect();
            println!("live models: {names:?}");
            names[0].clone()
        });
        println!("using {model}");
        // CHARLIE_LIVE_WAV asks with a 16 kHz mono recording instead of text, as hold-to-talk does.
        let wav = std::env::var("CHARLIE_LIVE_WAV").ok().filter(|path| !path.is_empty()).map(|path| {
            let bytes = std::fs::read(path).unwrap();
            let at = bytes.windows(4).position(|w| w == b"data").unwrap() + 8;
            let samples: Vec<f32> = bytes[at..].as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
            crate::companion::mic_wav(&samples, 16_000)
        });
        let question = std::env::var("CHARLIE_ASK").unwrap_or_else(|_| "Say hello in five words and circle the middle of the screen.".into());
        let text = wav.is_none().then_some(question);
        // The real screen and its numbered items go along, as they do from the overlay.
        let monitor = crate::platform::monitors::active_monitor_rect().expect("monitor");
        let (jpeg, _, frame) = crate::platform::screen_capture::capture_question(monitor).expect("screen capture");
        let items = crate::act::use_items(Some(crate::act::screen_items(monitor, frame.as_ref()))).unwrap();
        let input = TurnInput { history: Vec::new(), text, wav, jpeg: Some(jpeg), circled: None, items: Some(items) };
        let mut lines = Vec::new();
        let no_hands: Option<crate::act::Hands<fn(crate::act::Status)>> = None;
        runtime.block_on(ask(&key, &model, input, || true, no_hands, |line| lines.push(line))).unwrap();
        for line in &lines {
            let named = |id: Option<usize>| id.and_then(crate::act::item_line).unwrap_or_default();
            println!("said {} chars; marks {:?}", line.say.chars().count(), line.draw.iter().map(|op| (op.kind.clone(), op.id, named(op.id), op.x, op.y)).collect::<Vec<_>>());
        }
        assert!(lines.iter().any(|l| !l.say.is_empty()));
    }

    #[test]
    fn only_conversational_live_models_are_offered() {
        assert!(conversational("gemini-4-live") && conversational("gemini-2.5-flash-native-audio-latest"));
        assert!(!conversational("gemini-3.5-transcribe-live") && !conversational("gemini-4-live-translate") && !conversational("gemini-robotics-er-2-streaming-preview"));
    }

    #[test]
    fn held_lines_wait_for_their_point_in_the_voice() {
        let mut held: Held = [(0, Line { say: "a".into(), draw: Vec::new(), act: Vec::new() }), (100, Line { say: "b".into(), draw: Vec::new(), act: Vec::new() })].into();
        let mut out = Vec::new();
        release(&mut held, 50, &mut |line| out.push(line.say));
        assert_eq!(out, ["a"]);
        release(&mut held, 100, &mut |line| out.push(line.say));
        assert_eq!(out, ["a", "b"]);
    }

    #[test]
    fn sentences_are_released_as_they_finish() {
        let mut text = "Sure. The Save button is top left! It".to_string();
        assert_eq!(take_sentences(&mut text), ["Sure.", "The Save button is top left!"]);
        assert_eq!(text, "It");
        let mut version = "Version 2.5 works".to_string();
        assert!(take_sentences(&mut version).is_empty());
    }

    #[test]
    fn a_bad_mark_never_costs_the_others() {
        let args = json!({ "marks": [{ "kind": "circle", "x": 10, "y": 20, "w": 30, "h": 30 }, { "kind": "sparkle" }] });
        assert_eq!(marks(&args).len(), 1);
    }

    #[test]
    fn a_spoken_question_is_one_bracketed_turn_after_its_context() {
        let wav = crate::companion::mic_wav(&[0.1; 72_000], 48_000);
        let input = TurnInput { history: Vec::new(), text: None, wav: Some(wav), jpeg: Some(vec![1]), circled: None, items: None };
        let out = question(&input);
        assert_eq!(out[0]["realtimeInput"]["video"]["mimeType"], "image/jpeg");
        assert!(out[1]["realtimeInput"]["activityStart"].is_object());
        assert_eq!(out[2]["realtimeInput"]["audio"]["mimeType"], "audio/pcm;rate=16000");
        assert_eq!(out.len(), 5, "screenshot, start, two chunks, end");
        assert!(out[4]["realtimeInput"]["activityEnd"].is_object());
    }

    #[test]
    fn a_typed_question_completes_its_turn() {
        let input = TurnInput { history: Vec::new(), text: Some("hi".into()), wav: None, jpeg: None, circled: None, items: None };
        let out = question(&input);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["clientContent"]["turnComplete"], true);
        assert_eq!(out[0]["clientContent"]["turns"][0]["parts"][0]["text"], "hi");
    }
}
