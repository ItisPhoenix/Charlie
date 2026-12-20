use super::*;
use serde_json::json;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use super::super::agent::{HistoryRecord, SkillView};
use super::super::{now_ms, Store};

#[derive(Debug, Clone)]
struct CapturedRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Option<Value>,
}

struct MockReply {
    status: u16,
    body: String,
}

impl MockReply {
    fn json(value: Value) -> Self {
        Self { status: 200, body: value.to_string() }
    }
}

struct MockServer {
    endpoint: String,
    requests: Arc<Mutex<Vec<CapturedRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start(handler: impl Fn(&CapturedRequest) -> MockReply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("mock listener");
        let address = listener.local_addr().expect("mock address");
        listener.set_nonblocking(true).expect("nonblocking");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let captured = requests.clone();
        let stopped = stop.clone();
        let handler = Arc::new(handler);
        let handle = std::thread::spawn(move || {
            while !stopped.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        if let Some(request) = read_request(&mut stream) {
                            captured.lock().unwrap().push(request.clone());
                            let reply = handler(&request);
                            write_reply(&mut stream, reply.status, &reply.body);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(2)),
                    Err(_) => break,
                }
            }
        });
        Self { endpoint: format!("http://{address}"), requests, stop, handle: Some(handle) }
    }

    fn requests(&self) -> Vec<CapturedRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<CapturedRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break position;
        }
        if buffer.len() > 64 * 1024 {
            return None;
        }
    };
    let header = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = header.split("\r\n");
    let mut request_line = lines.next()?.split_whitespace();
    let method = request_line.next()?.to_string();
    let path = request_line.next()?.to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            headers.insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let length = headers.get("content-length").and_then(|value| value.parse::<usize>().ok()).unwrap_or(0);
    let body_start = header_end + 4;
    while buffer.len() < body_start + length {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let end = (body_start + length).min(buffer.len());
    let body_bytes = &buffer[body_start..end];
    let body = if body_bytes.is_empty() { None } else { serde_json::from_slice(body_bytes).ok() };
    Some(CapturedRequest { method, path, headers, body })
}

fn write_reply(stream: &mut TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let bytes = body.as_bytes();
    let header = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len());
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(bytes);
    let _ = stream.flush();
}

fn hindsight_config(endpoint: &str) -> HindsightConfig {
    let mut config = HindsightConfig::new(endpoint.to_string(), "my-bank".into(), "placeholder-key".into()).normalize();
    config.recall_filter_mode = "tag_groups".into();
    config
}

fn store() -> Store {
    Store::in_memory().expect("memory store")
}

fn recall_json() -> Value {
    json!({
        "results": [
            { "text": "Charlie note", "document_id": "charlie-note-1", "type": "world", "tags": ["charlie"], "metadata": { "writer": "charlie" }, "scores": { "final": 0.9 } },
            { "text": "Private note", "document_id": "private-note-1", "type": "observation", "tags": ["private"], "metadata": { "writer": "hermes" } },
            { "text": "Hermes note", "document_id": "hermes-note-1", "type": "experience", "tags": ["hermes", "kind:note"] },
            { "text": "Unlabeled note", "document_id": "other-note-1", "type": "observation", "tags": ["misc"] }
        ]
    })
}

#[test]
fn old_config_loads_with_defaults_and_aliases() {
    let old = parse_config_json(r#"{"endpoint":"https://your-hindsight-server","bank":"my-bank","key":"placeholder-key"}"#).expect("old config");
    assert_eq!(old.endpoint, "https://your-hindsight-server");
    assert_eq!(old.bank, "my-bank");
    assert_eq!(old.key, "placeholder-key");
    assert_eq!((old.memory_mode.as_str(), old.auto_retain, old.auto_recall, old.recall_sync), ("hybrid", true, true, false));
    assert_eq!(old.retain_tags, vec!["charlie"]);
    assert_eq!(old.retain_context, "conversation between Charlie and the user");
    assert!(old.recall_tags.is_empty());
    assert_eq!(old.recall_tags_match, "any");
    assert_eq!(old.recall_exclude_tags, vec!["private"]);
    assert_eq!(old.recall_types, vec!["observation", "world", "experience"]);
    assert_eq!((old.recall_budget.as_str(), old.recall_max_tokens, old.recall_max_items), ("low", 1024, 8));
    assert_eq!(old.upload_on_connect, "ask");
    assert!(old.timeline_sync);
    assert_eq!(old.filter_mode(), RecallFilterMode::Client, "unknown probe state falls back to client filtering");

    let aliased = parse_config_json(
        r#"{"api_url":"https://your-hindsight-server/","bank_id":"my-bank","api_key":"placeholder-key","memory_mode":"tools","retain_tags":["team-a"],"recall_tags":["shared"],"recall_budget":"extreme","recall_max_tokens":999999,"recall_max_items":0,"upload_on_connect":"facts_prefs","timeline_sync":false,"recall_filter_mode":"tag_groups"}"#,
    )
    .expect("aliased config");
    assert_eq!(aliased.endpoint, "https://your-hindsight-server");
    assert_eq!(aliased.bank, "my-bank");
    assert_eq!(aliased.key, "placeholder-key");
    assert_eq!(aliased.memory_mode, "tools");
    assert_eq!(aliased.retain_tags, vec!["team-a"]);
    assert_eq!(aliased.recall_tags, vec!["shared"]);
    assert_eq!(aliased.recall_budget, "low");
    assert_eq!(aliased.recall_max_tokens, MAX_RECALL_TOKENS_MAX);
    assert_eq!(aliased.recall_max_items, 8);
    assert_eq!(aliased.upload_on_connect, "facts_prefs");
    assert!(!aliased.timeline_sync);
    assert_eq!(aliased.filter_mode(), RecallFilterMode::TagGroups);
    assert!(!format!("{aliased:?}").contains("placeholder-key"), "Debug output never includes the key");
}

#[test]
fn env_fallback_reads_when_no_saved_file_and_never_persists() {
    let dir = std::env::temp_dir().join(format!("charlie-hindsight-test-{}", uuid::Uuid::new_v4()));
    let path = dir.join("hindsight.dpapi");
    let env = HashMap::from([
        ("HINDSIGHT_API_URL".to_string(), "https://your-hindsight-server".to_string()),
        ("HINDSIGHT_BANK_ID".to_string(), "my-bank".to_string()),
        ("HINDSIGHT_API_KEY".to_string(), "placeholder-key".to_string()),
    ]);
    let (loaded, saved) = load_config_at(&path, |name| env.get(name).cloned());
    let loaded = loaded.expect("env fallback");
    assert!(!saved);
    assert_eq!((loaded.endpoint.as_str(), loaded.bank.as_str(), loaded.key.as_str()), ("https://your-hindsight-server", "my-bank", "placeholder-key"));
    assert!(!path.exists() && !dir.exists(), "env fallback is read only and never persisted");
    let env_raw = |name: &str| match name {
        "HINDSIGHT_API_URL" => Some("https://your-hindsight-server"),
        "HINDSIGHT_BANK_ID" => Some("my-bank"),
        "HINDSIGHT_API_KEY" => Some("placeholder-key"),
        _ => None,
    };
    let corrupt_dir = std::env::temp_dir().join(format!("charlie-hindsight-corrupt-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&corrupt_dir).unwrap();
    let corrupt = corrupt_dir.join("hindsight.dpapi");
    std::fs::write(&corrupt, b"not a dpapi file").unwrap();
    let (blocked, saved_flag) = load_config_at(&corrupt, |name| env_raw(name).map(str::to_string));
    assert!(blocked.is_none() && !saved_flag, "an unreadable saved file never falls back to environment values");
    let _ = std::fs::remove_dir_all(corrupt_dir);
    assert!(!env_config_from(|name| match name { "HINDSIGHT_API_URL" => Some("https://your-hindsight-server".into()), _ => None }).is_some());
    let saved_config = HindsightConfig::new("https://your-hindsight-server".into(), "my-bank".into(), "placeholder-key".into()).normalize();
    let mut env_config = HindsightConfig::new("https://your-hindsight-server".into(), "my-bank".into(), "placeholder-key".into()).normalize();
    env_config.retain_tags = vec!["other-agent".into()];
    assert_eq!(resolve_config(Some(saved_config.clone()), Some(env_config)).unwrap().retain_tags, vec!["charlie"]);
    assert_eq!(resolve_config(None, Some(saved_config)).unwrap().endpoint, "https://your-hindsight-server");
}

#[test]
fn provider_off_sends_nothing() {
    assert!(resolve_config(None, None).is_none());
    assert_eq!(tauri::async_runtime::block_on(flush_hindsight_once(None)), FlushOutcome::NotConfigured);
    assert_eq!(flush_delay(0), FLUSH_IDLE_DELAY);
    assert_eq!(flush_delay(1), Duration::from_secs(5));
    assert_eq!(flush_delay(100), FLUSH_RETRY_MAX);

    let query = "provider off check";
    let local = super::super::local_context(Some(query), 8);
    assert_eq!(tauri::async_runtime::block_on(recall_context_with(None, Some(query))), local);
    let mut config = hindsight_config("http://127.0.0.1:9");
    config.auto_recall = false;
    assert_eq!(tauri::async_runtime::block_on(recall_context_with(Some(&config), Some(query))), local);
    config.auto_recall = true;
    config.memory_mode = "tools".into();
    assert_eq!(tauri::async_runtime::block_on(recall_context_with(Some(&config), Some(query))), local);
}

#[test]
fn sensitive_retain_bodies_are_refused_before_network_or_queue() {
    assert!(body_has_sensitive(&json!({ "items": [{ "content": "my password is hunter2" }] })));
    assert!(body_has_sensitive(&json!({ "items": [{ "content": "token ghp_1234567890abcdefghij1234567890" }] })));
    assert!(!body_has_sensitive(&json!({ "items": [{ "content": "Likes tea" }] })));
    assert!(!body_has_sensitive(&json!({ "document_id": "charlie-fact-1" })));
}

#[test]
fn sensitive_queries_are_not_sent_to_hindsight() {
    let config = hindsight_config("http://127.0.0.1:9");
    assert!(tauri::async_runtime::block_on(recall_hindsight(&config, "my password is hunter2", 8)).is_err());
    assert!(tauri::async_runtime::block_on(reflect_with(&config, "my password is hunter2")).is_err());
    assert_eq!(tauri::async_runtime::block_on(find_hindsight_document(&config, "my password is hunter2")).unwrap(), None);
    assert!(tauri::async_runtime::block_on(list_documents_with(&config, &["my password is hunter2".into()], 0, 20)).is_err());
}

#[test]
fn hindsight_delete_accepts_an_empty_success_body_while_other_calls_require_json() {
    assert_eq!(parse_hindsight_reply(true, "").unwrap(), Value::Null);
    assert_eq!(parse_hindsight_reply(true, "  ").unwrap(), Value::Null);
    assert_eq!(parse_hindsight_reply(true, " {\"ok\":true} ").unwrap(), json!({"ok": true}));
    assert!(parse_hindsight_reply(false, "").is_err(), "GET/POST need a JSON reply");
    assert!(parse_hindsight_reply(false, "not json").is_err());
    assert!(parse_hindsight_reply(true, "not json").is_err());
}

#[test]
fn bank_and_key_validation_refuses_bad_values() {
    assert_eq!(validate_bank(" my-bank ").unwrap(), "my-bank");
    assert!(validate_bank("").is_err());
    assert!(validate_bank("   ").is_err());
    assert!(validate_bank("bad bank name").is_err());
    assert!(validate_bank("bad/bank").is_err());
    assert!(validate_bank("café").is_err(), "bank names are ASCII");
    assert!(validate_bank(&"b".repeat(128)).is_ok());
    assert!(validate_bank(&"b".repeat(129)).is_err());
    assert_eq!(validate_key("placeholder-key").unwrap(), "placeholder-key");
    assert!(validate_key(" ").is_err());
    assert!(validate_key("bad\nkey").is_err());
    assert!(validate_key("bad key").is_err(), "internal whitespace is not graphic");
    assert!(validate_key("café").is_err(), "keys are ASCII graphic characters");
    assert!(validate_key(&"k".repeat(4096)).is_ok());
    assert!(validate_key(&"k".repeat(4097)).is_err());
}

#[test]
fn sync_items_cover_facts_chats_prefs_skills_and_timeline() {
    let store = store();
    let fact = store.add_fact("Likes tea", "user").unwrap();
    store.add_chat("Hi", "Hello").unwrap();
    store.add_chat("[Long task via Hermes] tidy files", "Done.").unwrap();
    store.set_preference("style", "short").unwrap();
    let steps = serde_json::to_string(&vec![json!({"action": "click", "name": "Save"})]).unwrap();
    let skill = store.skill_record_success("example.test", "save page", &steps, 100).unwrap();
    store.timeline_insert(1_800_000_000_000, "editor", "notes", "focus").unwrap();
    let items = sync_items(&store, "all", true).unwrap();
    let by_doc = |doc: &str| items.iter().find(|item| item.document_id == doc).unwrap_or_else(|| panic!("missing {doc}"));
    let fact_item = by_doc(&format!("charlie-fact-{}", fact.id));
    assert_eq!(fact_item.content, "Likes tea");
    assert_eq!(fact_item.extra_tags, vec!["kind:fact"]);
    assert_eq!(by_doc("charlie-chat-1").extra_tags, Vec::<String>::new());
    assert_eq!(by_doc("charlie-chat-2").extra_tags, vec!["kind:task"]);
    assert_eq!(by_doc("charlie-pref-style").content, "style: short");
    assert_eq!(by_doc("charlie-pref-style").extra_tags, vec!["kind:pref"]);
    assert_eq!(by_doc(&format!("charlie-skill-{}", skill.id)).extra_tags, vec!["kind:skill"]);
    let timeline = by_doc("charlie-timeline-1800000000000");
    assert_eq!(timeline.extra_tags, vec!["kind:timeline"]);
    assert!(timeline.content.contains("editor - notes"));

    let facts_prefs = sync_items(&store, "facts_prefs", true).unwrap();
    assert!(facts_prefs.iter().all(|item| matches!(item.extra_tags.first().map(String::as_str), Some("kind:fact" | "kind:pref"))));
    assert!(facts_prefs.iter().any(|item| item.document_id == format!("charlie-fact-{}", fact.id)));
    assert!(facts_prefs.iter().any(|item| item.document_id == "charlie-pref-style"));
    assert!(sync_items(&store, "all", false).unwrap().iter().all(|item| item.extra_tags != vec!["kind:timeline"]));
    assert!(sync_items(&store, "nothing", true).unwrap().is_empty());

    let bodies = upload_bodies(&hindsight_config("https://your-hindsight-server"), sync_items(&store, "all", true).unwrap());
    let timeline_body = bodies.iter().find(|body| body["document_id"] == "charlie-timeline-1800000000000").unwrap();
    assert_eq!(timeline_body["tags"], json!(["charlie", "kind:timeline"]));
    assert_eq!(timeline_body["context"], "conversation between Charlie and the user");
    assert_eq!(timeline_body["metadata"]["writer"], "charlie");
    assert_eq!(timeline_body["metadata"]["app_version"], env!("CARGO_PKG_VERSION"));

    let filtered = upload_bodies(
        &hindsight_config("https://your-hindsight-server"),
        vec![
            SyncItem { document_id: "safe".into(), content: "Safe note".into(), extra_tags: vec!["kind:fact".into()] },
            SyncItem { document_id: "secret".into(), content: "my password is placeholder".into(), extra_tags: vec![] },
        ],
    );
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0]["document_id"], "safe");
}

#[test]
fn retain_body_has_tags_context_and_metadata() {
    let server = MockServer::start(|_| MockReply::json(json!({ "success": true, "items_count": 1 })));
    let mut config = hindsight_config(&server.endpoint);
    config.retain_tags = vec!["team-a".into()];
    config.retain_context = "custom context".into();
    tauri::async_runtime::block_on(retain_document(&config, "charlie-fact-7", "Likes green tea", &["kind:fact".into()]));
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/v1/default/banks/my-bank/memories");
    assert_eq!(requests[0].headers.get("authorization").map(String::as_str), Some("Bearer placeholder-key"));
    let body = requests[0].body.as_ref().expect("retain body");
    assert_eq!(body["async"], true);
    assert!(body["operation_id"].as_str().is_some_and(|id| !id.is_empty()));
    let item = &body["items"][0];
    assert_eq!(item["content"], "Likes green tea");
    assert_eq!(item["document_id"], "charlie-fact-7");
    assert_eq!(item["context"], "custom context");
    assert_eq!(item["tags"], json!(["team-a", "kind:fact"]));
    assert_eq!(item["metadata"], json!({ "writer": "charlie", "app_version": env!("CARGO_PKG_VERSION") }));
}

#[test]
fn sensitive_turns_are_not_sent_and_safe_chats_keep_tags() {
    let server = MockServer::start(|_| MockReply::json(json!({ "success": true })));
    let config = hindsight_config(&server.endpoint);
    assert!(!tauri::async_runtime::block_on(retain_chat_with(&config, 1, "my password is placeholder", "noted")));
    assert!(!tauri::async_runtime::block_on(retain_chat_with(&config, 2, "hello", "api key is sk-abcdef1234567890123456")));
    let mut muted = config.clone();
    muted.auto_retain = false;
    assert!(!tauri::async_runtime::block_on(retain_chat_with(&muted, 3, "hello", "hi")));
    assert!(server.requests().is_empty(), "sensitive or muted turns never reach Hindsight");

    assert!(tauri::async_runtime::block_on(retain_chat_with(&config, 4, "hi", "hello")));
    assert!(tauri::async_runtime::block_on(retain_chat_with(&config, 5, "[Long task via Hermes] tidy files", "Done.")));
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let first = &requests[0].body.as_ref().unwrap()["items"][0];
    assert_eq!(first["document_id"], "charlie-chat-4");
    assert_eq!(first["content"], "User: hi\nCharlie: hello");
    assert_eq!(first["tags"], json!(["charlie"]));
    assert_eq!(first["context"], "conversation between Charlie and the user");
    assert_eq!(first["metadata"]["writer"], "charlie");
    let task = &requests[1].body.as_ref().unwrap()["items"][0];
    assert_eq!(task["document_id"], "charlie-chat-5");
    assert_eq!(task["tags"], json!(["charlie", "kind:task"]));
}

#[test]
fn recall_body_has_private_exclusion_by_default_and_include_filter_only_when_set() {
    let mut config = HindsightConfig::new("https://your-hindsight-server".into(), "my-bank".into(), "placeholder-key".into()).normalize();
    config.recall_filter_mode = "tag_groups".into();
    let body = recall_request_body(&config, "what did we discuss?");
    assert_eq!(body["query"], "what did we discuss?");
    assert_eq!(body["budget"], "low");
    assert_eq!(body["max_tokens"], 1024);
    assert_eq!(body["types"], json!(["observation", "world", "experience"]));
    assert!(body.get("tags").is_none(), "include filter is skipped when recall_tags is empty");
    assert_eq!(body["tag_groups"], json!([{ "not": { "tags": ["private"], "match": "any_strict" } }]));

    config.recall_tags = vec!["charlie".into()];
    let body = recall_request_body(&config, "q");
    assert!(body.get("tags").is_none(), "both filters live in tag_groups");
    assert_eq!(
        body["tag_groups"],
        json!([
            { "tags": ["charlie"], "match": "any" },
            { "not": { "tags": ["private"], "match": "any_strict" } }
        ])
    );

    config.recall_filter_mode = "tags_and_tag_groups".into();
    let body = recall_request_body(&config, "q");
    assert_eq!(body["tags"], json!(["charlie"]));
    assert_eq!(body["tags_match"], "any");
    assert_eq!(body["tag_groups"], json!([{ "not": { "tags": ["private"], "match": "any_strict" } }]));
    config.recall_exclude_tags.clear();
    let body = recall_request_body(&config, "q");
    assert!(body.get("tag_groups").is_none(), "no exclusion groups when recall_exclude_tags is empty");
    assert_eq!(body["tags"], json!(["charlie"]));

    config.recall_filter_mode = "client".into();
    config.recall_exclude_tags = vec!["private".into()];
    let body = recall_request_body(&config, "q");
    assert_eq!(body["tags"], json!(["charlie"]));
    assert!(body.get("tag_groups").is_none(), "client fallback filters exclusions locally");
}

#[test]
fn recall_filter_paths_keep_hit_fields_and_client_fallback_filters_private() {
    let server = MockServer::start(|_| MockReply::json(recall_json()));
    let mut config = hindsight_config(&server.endpoint);
    config.recall_filter_mode = "tags_and_tag_groups".into();
    config.recall_tags = vec!["shared".into()];
    let hits = tauri::async_runtime::block_on(recall_hindsight(&config, "q", 8)).unwrap();
    assert_eq!(hits.len(), 4);
    let first = &hits[0];
    assert_eq!(first.source, "hindsight");
    assert_eq!(first.id.as_deref(), Some("charlie-note-1"));
    assert_eq!(first.doc_type.as_deref(), Some("world"));
    assert_eq!(first.tags, vec!["charlie"]);
    assert_eq!(first.writer.as_deref(), Some("charlie"));
    let body = server.requests()[0].body.clone().unwrap();
    assert_eq!(body["tags"], json!(["shared"]));
    assert_eq!(body["tags_match"], "any");
    assert_eq!(body["tag_groups"], json!([{ "not": { "tags": ["private"], "match": "any_strict" } }]));

    let mut groups = config.clone();
    groups.recall_filter_mode = "tag_groups".into();
    tauri::async_runtime::block_on(recall_hindsight(&groups, "q", 8)).unwrap();
    let body = server.requests()[1].body.clone().unwrap();
    assert!(body.get("tags").is_none());
    assert_eq!(
        body["tag_groups"],
        json!([
            { "tags": ["shared"], "match": "any" },
            { "not": { "tags": ["private"], "match": "any_strict" } }
        ])
    );

    let mut client = config.clone();
    client.recall_filter_mode = "client".into();
    let hits = tauri::async_runtime::block_on(recall_hindsight(&client, "q", 8)).unwrap();
    assert_eq!(hits.len(), 3, "private-tagged hit is filtered client side");
    assert!(hits.iter().all(|hit| hit.text != "Private note"));
    assert_eq!(hits[1].writer.as_deref(), Some("hermes"));
    assert_eq!(hits[2].writer, None, "unknown writer stays unlabeled");
    let body = server.requests()[2].body.clone().unwrap();
    assert!(body.get("tag_groups").is_none());
    assert_eq!(body["tags"], json!(["shared"]));

    let limited = {
        let mut config = client.clone();
        config.recall_max_items = 2;
        let hits = tauri::async_runtime::block_on(recall_hindsight(&config, "q", config.recall_max_items)).unwrap();
        hits.len()
    };
    assert_eq!(limited, 2);
}

fn openapi_fixture(kind: &str) -> Value {
    let recall_path = json!({
        "post": { "requestBody": { "content": { "application/json": { "schema": { "$ref": "#/components/schemas/RecallRequest" } } } } }
    });
    let leaf = json!({ "type": "object", "properties": { "tags": { "type": "array", "items": { "type": "string" } }, "match": { "type": "string" } } });
    match kind {
        "tag_groups" => json!({
            "paths": { "/v1/default/banks/{bank_id}/memories/recall": recall_path },
            "components": { "schemas": {
                "RecallRequest": { "properties": {
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "tags_match": { "type": "string" },
                    "tag_groups": { "type": "array", "items": { "anyOf": [{ "$ref": "#/components/schemas/TagGroupLeaf" }, { "$ref": "#/components/schemas/TagGroupNot-Input" }] } }
                } },
                "TagGroupLeaf": leaf,
                "TagGroupNot-Input": { "type": "object", "properties": { "not": { "$ref": "#/components/schemas/TagGroupLeaf" } }, "required": ["not"] }
            } }
        }),
        "tags_and_tag_groups" => json!({
            "paths": { "/v1/default/banks/{bank_id}/memories/recall": recall_path },
            "components": { "schemas": {
                "RecallRequest": { "properties": {
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "tags_match": { "type": "string" },
                    "tag_groups": { "type": "array", "items": { "anyOf": [
                        leaf.clone(),
                        { "type": "object", "properties": { "not": { "type": "object", "properties": { "tags": { "type": "array", "items": { "type": "string" } }, "match": { "type": "string" } } } } }
                    ] } }
                } }
            } }
        }),
        "client" => json!({
            "paths": { "/v1/default/banks/{bank_id}/memories/recall": recall_path },
            "components": { "schemas": {
                "RecallRequest": { "properties": {
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "tags_match": { "type": "string" },
                    "tag_groups": { "type": "array", "items": leaf }
                } }
            } }
        }),
        _ => json!({}),
    }
}

#[test]
fn openapi_probe_picks_tag_groups_paths_or_client_fallback() {
    assert_eq!(filter_mode_from_openapi(&openapi_fixture("tag_groups")), RecallFilterMode::TagGroups);
    assert_eq!(filter_mode_from_openapi(&openapi_fixture("tags_and_tag_groups")), RecallFilterMode::TagsAndTagGroups);
    assert_eq!(filter_mode_from_openapi(&openapi_fixture("client")), RecallFilterMode::Client);
    assert_eq!(filter_mode_from_openapi(&openapi_fixture("missing")), RecallFilterMode::Client);

    let openapi = openapi_fixture("tag_groups");
    let server = MockServer::start(move |request| {
        if request.method == "GET" && request.path == "/openapi.json" {
            MockReply::json(openapi.clone())
        } else {
            MockReply { status: 404, body: "{}".into() }
        }
    });
    let config = hindsight_config(&server.endpoint);
    let mode = tauri::async_runtime::block_on(probe_recall_filter(&config));
    assert_eq!(mode.as_deref(), Some("tag_groups"));
}

#[test]
fn writer_labels_are_derived_from_metadata_or_tags() {
    assert_eq!(writer_label(Some(&json!({ "writer": "Hermes" })), &[]).as_deref(), Some("hermes"));
    assert_eq!(writer_label(None, &["writer:Claude".into()]).as_deref(), Some("claude"));
    assert_eq!(writer_label(None, &["chatgpt".into(), "kind:note".into()]).as_deref(), Some("chatgpt"));
    assert_eq!(writer_label(None, &["charlie".into()]).as_deref(), Some("charlie"));
    assert_eq!(writer_label(Some(&json!({ "writer": " " })), &["hermes".into()]).as_deref(), Some("hermes"));
    assert_eq!(writer_label(None, &["team-tag".into()]), None);

    let with_writer = MemoryHit {
        source: "hindsight".into(),
        text: "Note text".into(),
        score: 1.0,
        id: Some("hermes-note-1".into()),
        doc_type: None,
        tags: vec![],
        writer: Some("hermes".into()),
    };
    assert_eq!(format_hit_line(&with_writer), "- (hermes) Note text [id: hermes-note-1]");
    let unlabeled = MemoryHit { writer: None, id: None, text: "Plain note".into(), ..with_writer.clone() };
    assert_eq!(format_hit_line(&unlabeled), "- Plain note");
    let no_writer = MemoryHit { writer: None, ..with_writer };
    assert_eq!(format_hit_line(&no_writer), "- Note text [id: hermes-note-1]");
}

#[test]
fn sync_and_prefetch_recall_use_writer_labels_and_local_fallback() {
    let server = MockServer::start(|_| MockReply::json(recall_json()));
    let mut config = hindsight_config(&server.endpoint);
    config.recall_sync = true;
    let reply = tauri::async_runtime::block_on(recall_context_with(Some(&config), Some("what did Hermes write?")));
    assert_eq!(reply, "- (charlie) Charlie note [id: charlie-note-1]\n- (hermes) Private note [id: private-note-1]\n- (hermes) Hermes note [id: hermes-note-1]\n- Unlabeled note [id: other-note-1]");

    let mut client = config.clone();
    client.recall_filter_mode = "client".into();
    let lines = tauri::async_runtime::block_on(prefetch_lines(&client, "next turn question"));
    assert_eq!(lines.len(), 3);
    assert!(lines[1].starts_with("- (hermes) Hermes note"));

    let failing = hindsight_config("http://127.0.0.1:9");
    let mut failing_sync = failing.clone();
    failing_sync.recall_sync = true;
    assert!(tauri::async_runtime::block_on(recall_hindsight(&failing_sync, "q", 8)).is_err(), "closed local port must fail");
    let local = super::super::local_context(Some("fallback query"), 8);
    assert_eq!(tauri::async_runtime::block_on(recall_context_with(Some(&failing_sync), Some("fallback query"))), local);

    let mut background = config;
    background.recall_sync = false;
    *crate::lock_recovering(&PREFETCH) = Some(vec!["- (hermes) Cached from last turn [id: cached-1]".into()]);
    let reply = tauri::async_runtime::block_on(recall_context_with(Some(&background), Some("question for next turn")));
    assert_eq!(reply, "- (hermes) Cached from last turn [id: cached-1]", "background recall result is used on the next turn");
    let mut refreshed = false;
    for _ in 0..200 {
        if server.requests().iter().any(|request| request.body.as_ref().and_then(|body| body.get("query")).and_then(Value::as_str) == Some("question for next turn")) {
            refreshed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(refreshed, "a background recall starts for the next turn");
    for _ in 0..200 {
        if crate::lock_recovering(&PREFETCH).is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let next = tauri::async_runtime::block_on(recall_context_with(Some(&background), Some("following turn")));
    assert!(next.contains("- (charlie) Charlie note"), "prefetched result becomes the next turn context: {next}");
    *crate::lock_recovering(&PREFETCH) = None;
}

#[test]
fn status_never_exposes_key_and_carries_defaults_and_prompt_flag() {
    let config = HindsightConfig::new("https://your-hindsight-server".into(), "my-bank".into(), "placeholder-key".into()).normalize();
    let status = build_status(
        Some(config),
        true,
        3,
        UploadCounts { facts: 2, chats: 1, prefs: 4, skills: 1, timeline: 5 },
        Some(42),
    );
    let value = serde_json::to_value(&status).unwrap();
    let text = value.to_string();
    assert!(!text.contains("placeholder-key"), "key never serialized to status: {text}");
    assert_eq!(value["connected"], true);
    assert_eq!(value["bank"], "my-bank");
    assert_eq!(value["pending"], 3);
    assert_eq!(value["saved"], true);
    assert_eq!(value["key_saved"], true);
    assert_eq!(value["upload_prompt"], true);
    assert_eq!(value["ms"], 42);
    assert_eq!(value["upload_counts"], json!({ "facts": 2, "chats": 1, "prefs": 4, "skills": 1, "timeline": 5 }));
    assert_eq!(value["settings"]["memory_mode"], "hybrid");
    assert_eq!(value["settings"]["retain_tags"], json!(["charlie"]));
    assert_eq!(value["settings"]["recall_exclude_tags"], json!(["private"]));
    assert_eq!(value["settings"]["recall_budget"], "low");
    assert_eq!(value["settings"]["recall_max_tokens"], 1024);
    assert_eq!(value["settings"]["recall_max_items"], 8);
    assert_eq!(value["settings"]["upload_on_connect"], "ask");
    assert_eq!(value["settings"]["timeline_sync"], true);

    let unconfigured = build_status(None, false, 0, UploadCounts::default(), None);
    assert!(!unconfigured.connected && !unconfigured.upload_prompt && !unconfigured.key_saved);
    assert_eq!(unconfigured.settings.memory_mode, "hybrid");
}

#[test]
fn reflect_and_list_documents_map_to_hindsight_endpoints() {
    let server = MockServer::start(|request| {
        if request.method == "POST" && request.path == "/v1/default/banks/my-bank/reflect" {
            MockReply::json(json!({ "text": "Combined answer from the bank" }))
        } else if request.method == "GET" && request.path.starts_with("/v1/default/banks/my-bank/documents?") {
            MockReply::json(json!({
                "items": [
                    { "id": "hermes-note-1", "tags": ["hermes", "kind:note"], "document_metadata": { "writer": "hermes" }, "text_length": 128, "updated_at": "2026-01-01T00:00:00Z" },
                    { "id": "state-doc-2", "tags": ["chatgpt"], "document_metadata": null, "text_length": 64, "updated_at": "2026-01-02T00:00:00Z" }
                ],
                "total": 2,
                "limit": 10,
                "offset": 5
            }))
        } else {
            MockReply { status: 404, body: "{}".into() }
        }
    });
    let config = hindsight_config(&server.endpoint);
    let reflected = tauri::async_runtime::block_on(reflect_with(&config, "what is the plan?")).unwrap();
    assert_eq!(reflected, "Combined answer from the bank");
    let request = &server.requests()[0];
    assert_eq!(request.body.as_ref().unwrap()["query"], "what is the plan?");
    assert_eq!(request.body.as_ref().unwrap()["budget"], "low");
    assert_eq!(request.body.as_ref().unwrap()["max_tokens"], 1024);

    let listed = tauri::async_runtime::block_on(list_documents_with(&config, &["hermes".into(), "kind:note".into()], 5, 10)).unwrap();
    assert!(listed.contains("Documents 5.. (2 of 2):"), "{listed}");
    assert!(listed.contains("- hermes-note-1 (hermes) [hermes, kind:note] 128 chars 2026-01-01T00:00:00Z"), "{listed}");
    assert!(listed.contains("- state-doc-2 (chatgpt) [chatgpt] 64 chars 2026-01-02T00:00:00Z"), "{listed}");
    let list_request = server.requests().into_iter().find(|request| request.method == "GET").unwrap();
    assert_eq!(list_request.path, "/v1/default/banks/my-bank/documents?limit=10&offset=5&tags=hermes&tags=kind%3Anote");
}

#[test]
fn edit_and_delete_of_non_charlie_document_is_undoable() {
    let server = MockServer::start(|request| match (request.method.as_str(), request.path.split('?').next().unwrap_or("")) {
        ("GET", "/v1/default/banks/my-bank/documents/hermes-note-1") => MockReply::json(json!({
            "id": "hermes-note-1",
            "original_text": "Original note from Hermes",
            "tags": ["writer:hermes", "kind:note"],
            "document_metadata": { "writer": "hermes", "app_version": "9.9" }
        })),
        ("DELETE", "/v1/default/banks/my-bank/documents/hermes-note-1") => MockReply { status: 200, body: String::new() },
        ("POST", "/v1/default/banks/my-bank/memories") => MockReply::json(json!({ "success": true })),
        _ => MockReply { status: 404, body: "{}".into() },
    });
    let config = hindsight_config(&server.endpoint);
    let store = store();
    let now = now_ms();

    let old = tauri::async_runtime::block_on(fetch_hindsight_document(&config, "hermes-note-1")).unwrap().expect("document");
    assert_eq!(old.text, "Original note from Hermes");
    assert_eq!(old.tags, vec!["writer:hermes", "kind:note"]);
    assert_eq!(old.metadata.as_ref().unwrap()["writer"], "hermes");

    super::super::agent::record_remote_history(&store, "edit", &old, Some("Updated note from Charlie"), "hermes-note-1").unwrap();
    tauri::async_runtime::block_on(retain_document_exact(&config, "hermes-note-1", "Updated note from Charlie", &old.tags, old.metadata.as_ref()));
    let edit_entry = store.history_take_latest(now).unwrap().expect("edit history");
    assert_eq!(edit_entry.old_text.as_deref(), Some("Original note from Hermes"));
    assert_eq!(edit_entry.old_tags, Some(vec!["writer:hermes".to_string(), "kind:note".to_string()]));
    assert_eq!(edit_entry.old_metadata.as_ref().unwrap()["app_version"], "9.9");
    assert_eq!(edit_entry.document_id.as_deref(), Some("hermes-note-1"));
    let outcome = store.apply_history(&edit_entry).unwrap();
    assert!(outcome.restored.is_none() && outcome.removed.is_none(), "remote docs do not touch local facts");
    tauri::async_runtime::block_on(super::super::agent::restore_history_document_with(&config, &edit_entry, "hermes-note-1", "Original note from Hermes"));
    let posts: Vec<Value> = server.requests().into_iter().filter(|request| request.method == "POST").filter_map(|request| request.body).collect();
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[0]["items"][0]["content"], "Updated note from Charlie");
    assert_eq!(posts[0]["items"][0]["tags"], json!(["writer:hermes", "kind:note"]));
    assert_eq!(posts[0]["items"][0]["metadata"]["writer"], "hermes");
    assert_eq!(posts[1]["items"][0]["content"], "Original note from Hermes");
    assert_eq!(posts[1]["items"][0]["tags"], json!(["writer:hermes", "kind:note"]));
    assert_eq!(posts[1]["items"][0]["metadata"], json!({ "writer": "hermes", "app_version": "9.9" }));

    super::super::agent::record_remote_history(&store, "delete", &old, None, "hermes-note-1").unwrap();
    tauri::async_runtime::block_on(delete_document_now(&config, "hermes-note-1"));
    assert!(server.requests().iter().any(|request| request.method == "DELETE" && request.path.ends_with("/documents/hermes-note-1")));
    let delete_entry = store.history_take_latest(now + 2).unwrap().expect("delete history");
    assert_eq!(delete_entry.old_tags, Some(vec!["writer:hermes".to_string(), "kind:note".to_string()]));
    tauri::async_runtime::block_on(super::super::agent::restore_history_document_with(&config, &delete_entry, "hermes-note-1", "Original note from Hermes"));
    let last_post = server.requests().into_iter().filter(|request| request.method == "POST").filter_map(|request| request.body).last().unwrap();
    assert_eq!(last_post["items"][0]["document_id"], "hermes-note-1");
    assert_eq!(last_post["items"][0]["content"], "Original note from Hermes");
    assert_eq!(last_post["items"][0]["tags"], json!(["writer:hermes", "kind:note"]));
    assert_eq!(last_post["items"][0]["metadata"], json!({ "writer": "hermes", "app_version": "9.9" }));
}

#[test]
fn queue_preserves_new_retain_fields_and_order() {
    let store = store();
    let config = hindsight_config("https://your-hindsight-server");
    let first = retain_body(vec![retain_item(&config, "First note", "charlie-fact-1", &["kind:fact".into()])]);
    let second = retain_body(vec![retain_item(&config, "Second note", "charlie-fact-2", &["kind:fact".into()])]);
    store.queue_add("retain", &first).unwrap();
    store.queue_add("delete_document", &json!({ "document_id": "hermes-note-1" })).unwrap();
    store.queue_add("retain", &second).unwrap();
    let entries = store.queue_list().unwrap();
    assert_eq!(entries.iter().map(|(_, operation, _)| operation.as_str()).collect::<Vec<_>>(), vec!["retain", "delete_document", "retain"]);
    assert!(entries[0].0 < entries[1].0 && entries[1].0 < entries[2].0);
    let payload: Value = serde_json::from_str(&entries[0].2).unwrap();
    let item = &payload["items"][0];
    assert_eq!(item["content"], "First note");
    assert_eq!(item["context"], "conversation between Charlie and the user");
    assert_eq!(item["tags"], json!(["charlie", "kind:fact"]));
    assert_eq!(item["metadata"]["writer"], "charlie");
    store.queue_remove(entries[0].0).unwrap();
    let remaining = store.queue_list().unwrap();
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[0].1, "delete_document");
    store.clear_queue().unwrap();
    assert_eq!(store.queue_count(), 0);
}

#[test]
fn delete_document_treats_404_as_already_gone() {
    let server = MockServer::start(|_| MockReply { status: 404, body: "{}".into() });
    let config = hindsight_config(&server.endpoint);
    assert!(tauri::async_runtime::block_on(delete_hindsight_document(&config, "missing-doc", Duration::from_secs(5))).is_ok());
}

#[test]
fn history_schema_migrates_old_table_with_optional_columns() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE memory_history (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           at_ms INTEGER NOT NULL,
           kind TEXT NOT NULL,
           fact_id INTEGER,
           old_text TEXT,
           old_source TEXT,
           old_created_at INTEGER,
           old_updated_at INTEGER,
           new_text TEXT,
           remote_doc TEXT
         );",
    )
    .unwrap();
    super::super::agent::init_schema(&conn).expect("migrate columns");
    let store = Store::init(conn).unwrap();
    store
        .record_history(HistoryRecord {
            at_ms: now_ms(),
            kind: "edit",
            fact_id: None,
            old_text: Some("old"),
            old_source: None,
            old_created_at: None,
            old_updated_at: None,
            old_tags: Some(&["writer:hermes".into()]),
            old_metadata: Some(&json!({ "writer": "hermes" })),
            new_text: Some("new"),
            document_id: Some("hermes-note-1".into()),
        })
        .unwrap();
    let entry = store.history_list(now_ms()).unwrap().remove(0);
    assert_eq!(entry.old_tags, Some(vec!["writer:hermes".to_string()]));
    assert_eq!(entry.old_metadata.as_ref().unwrap()["writer"], "hermes");
}

#[test]
fn upload_counts_report_local_tables() {
    let store = store();
    store.add_fact("Likes tea", "user").unwrap();
    store.add_chat("Hi", "Hello").unwrap();
    store.set_preference("style", "short").unwrap();
    let steps = serde_json::to_string(&vec![json!({"action": "click", "name": "Save"})]).unwrap();
    store.skill_record_success("example.test", "save page", &steps, 100).unwrap();
    store.timeline_insert(1_800_000_000_000, "editor", "notes", "focus").unwrap();
    let counts = store.upload_counts().unwrap();
    assert_eq!(counts, UploadCounts { facts: 1, chats: 1, prefs: 1, skills: 1, timeline: 1 });
}

#[test]
fn skill_content_and_kind_tags_are_stable() {
    let skill = SkillView {
        id: 3,
        scope: "example.test".into(),
        goal: "save page".into(),
        steps: vec![json!({"action": "click", "name": "Save"})],
        notes: "lesson".into(),
        successes: 1,
        failures: 0,
        updated_ms: 1,
        version: 1,
        stale: false,
    };
    let content = skill_content(&skill);
    assert!(content.contains("Skill in example.test: save page"));
    assert!(content.contains("Save"));
    assert!(content.contains("Notes: lesson"));
    assert_eq!(kind_tag_for_document("charlie-fact-1"), Some("kind:fact"));
    assert_eq!(kind_tag_for_document("charlie-pref-x"), Some("kind:pref"));
    assert_eq!(kind_tag_for_document("charlie-timeline-1"), Some("kind:timeline"));
    assert_eq!(kind_tag_for_document("charlie-skill-1"), Some("kind:skill"));
    assert_eq!(kind_tag_for_document("hermes-note-1"), None);
    let entry = super::super::agent::TimelineEntry { at_ms: 42, app: "editor".into(), title: "notes".into(), kind: "focus".into() };
    assert_eq!(timeline_content(&entry), "Timeline: editor - notes (focus) at 42 ms");
    let config = hindsight_config("https://your-hindsight-server");
    let restored = retain_item_with(&config, "Original", "hermes-note-1", &["writer:hermes".into()], None);
    assert!(restored.get("metadata").is_none(), "a prior document without metadata restores without metadata");
    assert_eq!(restored["tags"], json!(["writer:hermes"]));
}
