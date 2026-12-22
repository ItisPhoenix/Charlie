use super::*;

const LIST: &str = "Items (point at or act on by id):\n[1] button \"Tab search\"\n[8] button \"Mute tab\"\n[18] edit \"Address and search bar\" = \"example.com\"\n[25] button \"Search\"";

fn call(name: &str, arguments: Value) -> ToolCall {
    ToolCall { id: "c1".into(), name: name.into(), arguments: arguments.to_string() }
}

fn step(name: &str, arguments: Value) -> Value {
    match effect(&call(name, arguments), LIST).unwrap() {
        Effect::Step(step) => step,
        other => panic!("{other:?}"),
    }
}

#[test]
fn streamed_call_pieces_join_into_whole_calls() {
    let mut calls = Vec::new();
    for piece in [
        json!({ "index": 0, "id": "a", "function": { "name": "click", "arguments": "" } }),
        json!({ "index": 0, "function": { "arguments": "{\"id\":8," } }),
        json!({ "index": 0, "function": { "arguments": "\"name\":\"Mute tab\"}" } }),
        json!({ "index": 1, "id": "b", "function": { "name": "scroll", "arguments": "{\"direction\":\"down\"}" } }),
    ] {
        collect_calls(&mut calls, &json!({ "choices": [{ "delta": { "tool_calls": [piece] } }] }));
    }
    assert_eq!(calls.len(), 2);
    assert_eq!(effect(&calls[0], LIST), Ok(Effect::Step(json!({ "action": "click", "id": 8, "name": "Mute tab" }))));
    assert_eq!(calls[1].name, "scroll");
}

#[test]
fn every_offered_tool_becomes_a_step_the_act_runner_accepts() {
    let cases = [
        ("click", json!({ "id": 8, "name": "button \"Mute tab\"", "how": "" })),
        ("click", json!({ "id": 18 })),
        ("type_text", json!({ "text": "hello world" })),
        ("press_keys", json!({ "keys": ["Ctrl+S"] })),
        ("scroll", json!({ "direction": "down" })),
        ("open_app", json!({ "app": "Notepad" })),
        ("open_website", json!({ "url": "github.com" })),
        ("move_window", json!({ "state": "minimize", "app": "chrome.exe" })),
        ("volume", json!({ "state": "set", "percent": 30 })),
        ("media", json!({ "state": "pause" })),
        ("timer", json!({ "seconds": 300 })),
        ("web_search", json!({ "query": "weather" })),
        ("remember", json!({ "text": "I like tea" })),
        ("click_picture", json!({ "description": "blue star" })),
        ("resize_window", json!({ "percent": 120, "app": "Picture in picture" })),
    ];
    for (name, arguments) in &cases {
        let value = step(name, arguments.clone());
        let parsed = serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{name}: {error}"));
        crate::act::validate_step(&parsed).unwrap_or_else(|error| panic!("{name}: {value} {error}"));
    }
    assert_eq!(step("click", cases[0].1.clone())["name"], "Mute tab");
    assert_eq!(step("click", cases[1].1.clone())["name"], "Address and search bar");
    assert_eq!(step("press_keys", cases[3].1.clone())["keys"], json!(["ctrl", "s"]));
    assert_eq!(step("move_window", cases[7].1.clone())["window"], "chrome");
    let offered: Vec<String> = declarations(true).as_array().unwrap().iter().map(|tool| tool["function"]["name"].as_str().unwrap().to_string()).collect();
    assert!(offered.iter().all(|name| name == "point_at" || cases.iter().any(|(case, _)| case == name)), "{offered:?}");
    assert!(!declarations(false).to_string().contains("click_picture"));
}

#[test]
fn a_bad_call_is_explained_instead_of_run() {
    assert!(effect(&ToolCall { id: String::new(), name: "click".into(), arguments: "{oops".into() }, LIST).unwrap_err().contains("not valid JSON"));
    assert!(effect(&call("click", json!({ "id": 99 })), LIST).is_err());
    assert!(effect(&call("format_disk", json!({})), LIST).unwrap_err().contains("no tool named"));
    assert!(effect(&call("point_at", json!({ "id": 99 })), LIST).is_err());
}

#[test]
fn a_click_written_as_text_runs_only_when_it_fits_the_request() {
    assert_eq!(written_click("click 8", "Uh mute this tab", LIST), Some(Ok(json!({ "action": "click", "id": 8, "name": "Mute tab" }))));
    assert_eq!(written_click("I can click 8", "mute it", LIST).unwrap().unwrap()["id"], 8);
    assert!(written_click("click 25", "How are you doing?", LIST).unwrap().is_err());
    assert!(written_click("click 1", "Open Notepad and type hello", LIST).unwrap().is_err());
    assert!(written_click("I muted the tab.", "mute it", LIST).is_none());
}

#[test]
fn item_numbers_are_never_spoken() {
    assert_eq!(without_item_numbers("The search button is item\u{202f}25."), ("The search button is right here.".into(), Some(25)));
    assert_eq!(without_item_numbers("It is at item 8, near the top."), ("It is right here, near the top.".into(), Some(8)));
    assert_eq!(without_item_numbers("You have 3 items and 2 tabs."), ("You have 3 items and 2 tabs.".into(), None));
}

#[test]
fn only_a_refusal_about_tools_falls_back_to_the_grammar() {
    assert!(tools_refused(400, "registry.example/model does not support tools"));
    assert!(!tools_refused(400, "context length exceeded"));
    assert!(!tools_refused(401, "tools need a key"));
}

/// Serves each reply once as an event stream and records the requests.
fn server(replies: Vec<(u16, String)>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<Value>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for (status, reply) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let (mut bytes, mut buffer) = (Vec::new(), [0u8; 4096]);
            let body = loop {
                let read = stream.read(&mut buffer).unwrap();
                bytes.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&bytes).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length: usize = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length: ").and_then(|n| n.trim().parse().ok())).unwrap_or(0);
                    if body.len() >= length {
                        break body.to_string();
                    }
                }
            };
            log.lock().unwrap().push(serde_json::from_str(&body).unwrap());
            write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        }
    });
    (base, seen)
}

fn calls_reply(name: &str, arguments: Value) -> (u16, String) {
    (200, format!("data: {}\n\ndata: [DONE]\n\n", json!({ "choices": [{ "delta": { "content": "Let me click item 8.", "tool_calls": [{ "index": 0, "id": "c", "function": { "name": name, "arguments": arguments.to_string() } }] } }] })))
}

fn text_reply(text: &str) -> (u16, String) {
    (200, format!("data: {}\n\ndata: [DONE]\n\n", json!({ "choices": [{ "delta": { "content": text } }] })))
}

type Outcome = (Result<Ended, String>, Vec<Vec<Value>>, Vec<Line>, Vec<Value>);

fn converse(goal: &str, replies: Vec<(u16, String)>) -> Outcome {
    let (base, seen) = server(replies);
    let session = Session { base: &base, model: "test-model", key: None, messages: vec![json!({ "role": "user", "content": goal })], goal, list: LIST.into(), pointer: false, read_only: false };
    let (mut ran, mut lines) = (Vec::new(), Vec::new());
    let mut gate = crate::frame_gate::FrameGate::new(0.1);
    let ended = tauri::async_runtime::block_on(session.run(
        &mut gate,
        || true,
        |steps| {
            ran.push(steps);
            async { crate::act::ActResult::report_only("Notepad is in front.\nItems (point at or act on by id):\n[3] document \"Text editor\"".into()) }
        },
        |line| lines.push(line),
    ));
    let seen = seen.lock().unwrap().clone();
    (ended, ran, lines, seen)
}

#[test]
fn a_two_step_request_runs_both_steps_and_speaks_once() {
    let (ended, ran, lines, seen) = converse(
        "Open Notepad and type hello",
        vec![calls_reply("open_app", json!({ "app": "Notepad" })), calls_reply("type_text", json!({ "text": "hello", "id": 3 })), text_reply("Both are finished.")],
    );
    assert_eq!(ended, Ok(Ended::Answered));
    assert_eq!(ran, vec![vec![json!({ "action": "open", "app": "Notepad" })], vec![json!({ "action": "type", "text": "hello", "id": 3, "name": "Text editor" })]]);
    assert_eq!(lines.len(), 1, "words beside a tool call are never spoken: {lines:?}");
    let last = seen[2]["messages"].as_array().unwrap();
    assert!(last.iter().any(|message| message["role"] == "tool" && message["content"].as_str().unwrap().contains("Notepad is in front")));
}

#[test]
fn a_server_without_tools_hands_over_silently() {
    let (ended, ran, lines, _) = converse("hi", vec![(400, json!({ "error": { "message": "this model does not support tools" } }).to_string())]);
    assert_eq!((ended, ran.len(), lines.len()), (Ok(Ended::Unsupported), 0, 0));
}

#[test]
fn a_repeated_call_stops_instead_of_looping() {
    let (ended, ran, _, _) = converse("click search", (0..3).map(|_| calls_reply("click", json!({ "id": 25, "name": "Search" }))).collect());
    assert!(ended.unwrap_err().contains("repeating"));
    assert_eq!(ran.len(), 2);
}

#[test]
#[ignore = "asks the local models in CHARLIE_LOCAL_MODELS (comma separated) through LM Studio at 127.0.0.1:1234; actions are fakes"]
fn probe_local_models_follow_commands() {
    let list = std::env::var("CHARLIE_ITEMS").ok().and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_else(|| LIST.into());
    for model in std::env::var("CHARLIE_LOCAL_MODELS").expect("CHARLIE_LOCAL_MODELS").split(',') {
        println!("== {model}");
        for goal in ["Uh mute this tab", "Go back to the previous page", "Set a timer for five minutes", "Turn the volume down to 30 percent", "How are you doing?", "What do you see on my screen?", "Where is the search button?", "Minimize this window", "Open Notepad and type hello world"] {
            let input = crate::brain::TurnInput { history: Vec::new(), text: Some(goal.into()), wav: None, jpeg: None, circled: None, items: Some(list.clone()), pixel_signature: None, screen: None, streamed: false, read_only: false, notices: Vec::new() };
            let session = Session { base: "http://127.0.0.1:1234/v1", model, key: None, messages: crate::brain::messages_with(PROMPT, &input, "", "", "", true), goal, list: list.clone(), pointer: false, read_only: false };
            let (mut ran, mut said) = (Vec::new(), Vec::new());
            let started = std::time::Instant::now();
            let mut gate = crate::frame_gate::FrameGate::new(0.1);
            let ended = tauri::async_runtime::block_on(session.run(
                &mut gate,
                || true,
                |steps| {
                    let report = if steps[0]["action"] == "open" { "Notepad is in front.\nFront window: \"Untitled - Notepad\" (Notepad.exe). Items (point at or act on by id):\n[1] menuitem \"File\"\n[3] document \"Text editor\"".to_string() } else { "Done. Changed.".to_string() };
                    ran.extend(steps.iter().map(Value::to_string));
                    async move { crate::act::ActResult::report_only(report) }
                },
                |line| said.push(line.say),
            ));
            println!("{:5} ms {goal:?} -> {ran:?} said {said:?} {ended:?}", started.elapsed().as_millis());
        }
    }
}
