//! Hindsight shared-bank client: HTTP calls, retain/recall, shared-bank tools and Settings commands.

use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{local_context_async, looks_sensitive, with_store, with_store_blocking, MemoryHit};

mod config;
mod openapi;

pub(crate) use config::*;
pub(crate) use openapi::*;

static PREFETCH: Mutex<Option<Vec<String>>> = Mutex::new(None);

fn hindsight_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|_| "Hindsight connection could not start.".into())
}

/// Success responses are JSON, except a DELETE may answer 204/empty; other calls require a readable JSON reply.
fn parse_hindsight_reply(is_delete: bool, text: &str) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() {
        return if is_delete { Ok(Value::Null) } else { Err("Hindsight sent an unreadable reply.".into()) };
    }
    serde_json::from_str(text).map_err(|_| "Hindsight sent an unreadable reply.".to_string())
}

async fn hindsight_request(config: &HindsightConfig, method: reqwest::Method, tail: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, String> {
    let url = format!("{}/v1/default/banks/{}/{tail}", config.endpoint.trim_end_matches('/'), config.bank);
    let client = hindsight_client(timeout)?;
    let is_delete = method == reqwest::Method::DELETE;
    let mut call = client.request(method, url);
    if !config.key.is_empty() {
        call = call.bearer_auth(&config.key);
    }
    if let Some(body) = body {
        call = call.json(body);
    }
    let response = call.send().await.map_err(|error| format!("Hindsight could not be reached: {}", crate::brain::redact(&error.to_string())))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("Hindsight answered {status}."));
    }
    let text = response.text().await.map_err(|_| "Hindsight sent an unreadable reply.".to_string())?;
    parse_hindsight_reply(is_delete, &text)
}

async fn probe_hindsight(config: &HindsightConfig) -> Result<(), String> {
    let value = hindsight_request(config, reqwest::Method::GET, "stats", None, TEST_TIMEOUT).await?;
    if let Some(bank_id) = value.get("bank_id").and_then(Value::as_str) {
        if bank_id != config.bank {
            return Err("Hindsight returned a different bank than requested.".into());
        }
    }
    Ok(())
}

fn default_metadata() -> Value {
    json!({ "writer": "charlie", "app_version": env!("CARGO_PKG_VERSION") })
}

fn merge_tags(base: &[String], extra: &[String]) -> Vec<String> {
    let mut tags = base.to_vec();
    for tag in extra {
        let tag = tag.trim();
        if !tag.is_empty() && !tags.iter().any(|existing| existing == tag) {
            tags.push(tag.to_string());
        }
    }
    tags
}

fn retain_item_with(config: &HindsightConfig, content: &str, document_id: &str, tags: &[String], metadata: Option<&Value>) -> Value {
    let mut item = json!({
        "content": content,
        "document_id": document_id,
        "context": config.retain_context,
        "tags": tags,
    });
    if let Some(metadata) = metadata {
        item["metadata"] = metadata.clone();
    }
    item
}

fn retain_item(config: &HindsightConfig, content: &str, document_id: &str, extra_tags: &[String]) -> Value {
    let tags = merge_tags(&config.retain_tags, extra_tags);
    let metadata = default_metadata();
    retain_item_with(config, content, document_id, &tags, Some(&metadata))
}

fn retain_body(items: Vec<Value>) -> Value {
    json!({ "async": true, "operation_id": uuid::Uuid::new_v4().to_string(), "items": items })
}

fn skip_sensitive() {
    eprintln!("charlie memory: retain skipped: sensitive");
}

fn body_has_sensitive(body: &Value) -> bool {
    body.get("items")
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().any(|item| item.get("content").and_then(Value::as_str).is_some_and(looks_sensitive)))
}

async fn post_retain_or_queue(config: &HindsightConfig, body: &Value) {
    if body_has_sensitive(body) {
        skip_sensitive();
        return;
    }
    if hindsight_request(config, reqwest::Method::POST, "memories", Some(body), RETAIN_TIMEOUT).await.is_err() {
        let body = body.clone();
        let _ = with_store_blocking(move |store| store.queue_add("retain", &body)).await;
    }
}

pub(super) async fn retain_document(config: &HindsightConfig, document_id: &str, content: &str, extra_tags: &[String]) {
    let body = retain_body(vec![retain_item(config, content, document_id, extra_tags)]);
    post_retain_or_queue(config, &body).await;
}

pub(super) fn kind_tag_for_document(document_id: &str) -> Option<&'static str> {
    if document_id.starts_with("charlie-fact-") {
        Some("kind:fact")
    } else if document_id.starts_with("charlie-pref-") {
        Some("kind:pref")
    } else if document_id.starts_with("charlie-timeline-") {
        Some("kind:timeline")
    } else if document_id.starts_with("charlie-skill-") {
        Some("kind:skill")
    } else {
        None
    }
}

pub(super) async fn retain_document_exact(config: &HindsightConfig, document_id: &str, content: &str, tags: &[String], metadata: Option<&Value>) {
    let body = retain_body(vec![retain_item_with(config, content, document_id, tags, metadata)]);
    post_retain_or_queue(config, &body).await;
}

struct SyncItem {
    document_id: String,
    content: String,
    extra_tags: Vec<String>,
}

fn skill_content(skill: &super::agent::SkillView) -> String {
    format!("Skill in {}: {}\nSteps: {}\nNotes: {}", skill.scope, skill.goal, Value::Array(skill.steps.clone()), skill.notes)
}

fn timeline_content(entry: &super::agent::TimelineEntry) -> String {
    format!("Timeline: {} - {} ({}) at {} ms", entry.app, entry.title, entry.kind, entry.at_ms)
}

fn sync_items(store: &super::Store, choice: &str, include_timeline: bool) -> Result<Vec<SyncItem>, String> {
    let mut items = Vec::new();
    if matches!(choice, "all" | "facts_prefs") {
        for fact in store.facts()? {
            items.push(SyncItem { document_id: format!("charlie-fact-{}", fact.id), content: fact.text, extra_tags: vec!["kind:fact".into()] });
        }
        for preference in store.preferences()? {
            items.push(SyncItem {
                document_id: format!("charlie-pref-{}", preference.key.replace(' ', "-")),
                content: format!("{}: {}", preference.key, preference.value),
                extra_tags: vec!["kind:pref".into()],
            });
        }
    }
    if choice == "all" {
        for chat in store.chats()? {
            let extra_tags = if chat.ask.starts_with("[Long task via ") { vec!["kind:task".into()] } else { Vec::new() };
            items.push(SyncItem { document_id: format!("charlie-chat-{}", chat.id), content: format!("User: {}\nCharlie: {}", chat.ask, chat.reply), extra_tags });
        }
        for skill in store.skills_all(None)? {
            items.push(SyncItem { document_id: format!("charlie-skill-{}", skill.id), content: skill_content(&skill), extra_tags: vec!["kind:skill".into()] });
        }
        if include_timeline {
            for (document_id, content) in store.timeline_sync_items(200)? {
                items.push(SyncItem { document_id, content, extra_tags: vec!["kind:timeline".into()] });
            }
        }
    }
    Ok(items)
}

fn upload_bodies(config: &HindsightConfig, items: Vec<SyncItem>) -> Vec<Value> {
    items
        .into_iter()
        .filter(|item| {
            if looks_sensitive(&item.content) {
                skip_sensitive();
                false
            } else {
                true
            }
        })
        .map(|item| retain_item(config, &item.content, &item.document_id, &item.extra_tags))
        .collect()
}

async fn upload_sync_set(config: &HindsightConfig, choice: &str) -> Result<(), String> {
    if choice == "nothing" {
        return Ok(());
    }
    let timeline_sync = config.timeline_sync;
    let choice_owned = choice.to_string();
    let items = with_store_blocking(move |store| sync_items(store, &choice_owned, timeline_sync)).await?;
    let bodies = upload_bodies(config, items);
    for chunk in bodies.chunks(20) {
        let body = retain_body(chunk.to_vec());
        hindsight_request(config, reqwest::Method::POST, "memories", Some(&body), SYNC_TIMEOUT).await?;
    }
    Ok(())
}

pub(crate) fn mirror_retain_in_background(document_id: String, content: String, extra_tags: &[&str]) {
    let Some(config) = load_hindsight() else { return };
    if looks_sensitive(&content) {
        skip_sensitive();
        return;
    }
    let extra: Vec<String> = extra_tags.iter().map(|tag| tag.to_string()).collect();
    tauri::async_runtime::spawn(async move {
        retain_document(&config, &document_id, &content, &extra).await;
    });
}

pub(crate) fn mirror_timeline(entry: &super::agent::TimelineEntry) {
    let Some(config) = load_hindsight() else { return };
    if !config.timeline_sync {
        return;
    }
    let content = timeline_content(entry);
    if looks_sensitive(&content) {
        skip_sensitive();
        return;
    }
    let document_id = format!("charlie-timeline-{}", entry.at_ms);
    let extra = vec!["kind:timeline".to_string()];
    tauri::async_runtime::spawn(async move {
        retain_document(&config, &document_id, &content, &extra).await;
    });
}

pub(crate) fn mirror_skill_in_background(skill: &super::agent::SkillView) {
    let Some(config) = load_hindsight() else { return };
    let content = skill_content(skill);
    if looks_sensitive(&content) {
        skip_sensitive();
        return;
    }
    let document_id = format!("charlie-skill-{}", skill.id);
    let extra = vec!["kind:skill".to_string()];
    tauri::async_runtime::spawn(async move {
        retain_document(&config, &document_id, &content, &extra).await;
    });
}

/// Stores one finished chat and mirrors it to Hindsight when connected and not sensitive.
pub(crate) fn remember_chat(ask: &str, reply: &str) {
    let ask = ask.trim();
    let reply = reply.trim();
    if ask.is_empty() || reply.is_empty() {
        return;
    }
    let Ok(id) = with_store(|store| store.add_chat(ask, reply)) else { return };
    let Some(config) = load_hindsight() else { return };
    let ask = ask.to_string();
    let reply = reply.to_string();
    tauri::async_runtime::spawn(async move {
        retain_chat_with(&config, id, &ask, &reply).await;
    });
}

pub(super) async fn retain_chat_with(config: &HindsightConfig, id: i64, ask: &str, reply: &str) -> bool {
    if !config.auto_retain {
        return false;
    }
    if looks_sensitive(ask) || looks_sensitive(reply) {
        skip_sensitive();
        return false;
    }
    let content = format!("User: {ask}\nCharlie: {reply}");
    let extra = if ask.starts_with("[Long task via ") { vec!["kind:task".to_string()] } else { Vec::new() };
    retain_document(config, &format!("charlie-chat-{id}"), &content, &extra).await;
    true
}

fn recall_request_body(config: &HindsightConfig, query: &str) -> Value {
    let mut body = json!({
        "query": query.chars().take(1000).collect::<String>(),
        "budget": config.recall_budget,
        "max_tokens": config.recall_max_tokens,
    });
    if !config.recall_types.is_empty() {
        body["types"] = json!(config.recall_types);
    }
    let exclude_group = || json!({ "not": { "tags": config.recall_exclude_tags, "match": "any_strict" } });
    match config.filter_mode() {
        RecallFilterMode::TagsAndTagGroups => {
            if !config.recall_tags.is_empty() {
                body["tags"] = json!(config.recall_tags);
                body["tags_match"] = json!(config.recall_tags_match);
            }
            if !config.recall_exclude_tags.is_empty() {
                body["tag_groups"] = json!([exclude_group()]);
            }
        }
        RecallFilterMode::TagGroups => {
            let mut groups = Vec::new();
            if !config.recall_tags.is_empty() {
                groups.push(json!({ "tags": config.recall_tags, "match": config.recall_tags_match }));
            }
            if !config.recall_exclude_tags.is_empty() {
                groups.push(exclude_group());
            }
            if !groups.is_empty() {
                body["tag_groups"] = json!(groups);
            }
        }
        RecallFilterMode::Client => {
            if !config.recall_tags.is_empty() {
                body["tags"] = json!(config.recall_tags);
                body["tags_match"] = json!(config.recall_tags_match);
            }
        }
    }
    body
}

fn writer_label(metadata: Option<&Value>, tags: &[String]) -> Option<String> {
    let clean = |value: &str| -> Option<String> {
        let value = value.trim().to_ascii_lowercase();
        let value: String = value.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).take(24).collect();
        if value.is_empty() { None } else { Some(value) }
    };
    if let Some(writer) = metadata.and_then(|value| value.get("writer")).and_then(Value::as_str).and_then(clean) {
        return Some(writer);
    }
    for tag in tags {
        let lower = tag.trim().to_ascii_lowercase();
        if let Some(writer) = lower.strip_prefix("writer:").and_then(clean) {
            return Some(writer);
        }
        if matches!(lower.as_str(), "charlie" | "hermes" | "claude" | "chatgpt") {
            return Some(lower);
        }
    }
    None
}

fn parse_recall_results(value: &Value, config: &HindsightConfig, limit: usize) -> Vec<MemoryHit> {
    let limit = limit.clamp(1, 50);
    let mode = config.filter_mode();
    let mut hits = Vec::new();
    let Some(rows) = value.get("results").and_then(Value::as_array) else { return hits };
    for row in rows {
        if hits.len() >= limit {
            break;
        }
        let Some(text) = row.get("text").and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty()) else { continue };
        let tags: Vec<String> = row
            .get("tags")
            .and_then(Value::as_array)
            .map(|tags| tags.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        if mode == RecallFilterMode::Client
            && tags
                .iter()
                .any(|tag| config.recall_exclude_tags.iter().any(|excluded| excluded.eq_ignore_ascii_case(tag)))
        {
            continue;
        }
        let id = row
            .get("document_id")
            .and_then(Value::as_str)
            .or_else(|| row.get("id").and_then(Value::as_str))
            .map(str::to_string);
        let doc_type = row.get("type").and_then(Value::as_str).map(str::to_string);
        let writer = writer_label(row.get("metadata"), &tags);
        let score = row.get("scores").and_then(|scores| scores.get("final")).and_then(Value::as_f64).map_or(1.0, |value| value as f32);
        hits.push(MemoryHit {
            source: "hindsight".into(),
            text: text.chars().take(2000).collect(),
            score,
            id,
            doc_type,
            tags,
            writer,
        });
    }
    hits
}

fn format_hit_line(hit: &MemoryHit) -> String {
    let writer = hit.writer.as_deref().map(|writer| format!("({writer}) ")).unwrap_or_default();
    match hit.id.as_deref() {
        Some(id) => format!("- {writer}{} [id: {id}]", hit.text),
        None => format!("- {writer}{}", hit.text),
    }
}

fn format_hits(hits: &[MemoryHit]) -> String {
    hits.iter().map(format_hit_line).collect::<Vec<_>>().join("\n")
}

pub(super) async fn recall_hindsight(config: &HindsightConfig, query: &str, limit: usize) -> Result<Vec<MemoryHit>, String> {
    if looks_sensitive(query) {
        return Err("Query appears sensitive; not sent.".into());
    }
    let body = recall_request_body(config, query);
    let value = hindsight_request(config, reqwest::Method::POST, "memories/recall", Some(&body), REQUEST_TIMEOUT).await?;
    Ok(parse_recall_results(&value, config, limit))
}

async fn prefetch_lines(config: &HindsightConfig, query: &str) -> Vec<String> {
    match recall_hindsight(config, query, config.recall_max_items).await {
        Ok(hits) => hits.iter().map(format_hit_line).collect(),
        Err(_) => Vec::new(),
    }
}

/// Auto-recall for prompts: hybrid/context modes inject Hindsight results (synchronous or prefetched for the next turn), then local memory.
pub(crate) async fn recall_context_with(config: Option<&HindsightConfig>, query: Option<&str>) -> String {
    let query = query.map(str::trim).filter(|query| !query.is_empty());
    let Some(config) = config else { return local_context_async(query, 8).await };
    if config.memory_mode == "tools" || !config.auto_recall {
        return local_context_async(query, 8).await;
    }
    let Some(query) = query else { return local_context_async(None, 8).await };
    if config.recall_sync {
        if let Ok(hits) = recall_hindsight(config, query, config.recall_max_items).await {
            if !hits.is_empty() {
                return format_hits(&hits);
            }
        }
        return local_context_async(Some(query), 8).await;
    }
    let cached = crate::lock_recovering(&PREFETCH).take();
    let config = config.clone();
    let query_owned = query.to_string();
    tauri::async_runtime::spawn(async move {
        let lines = prefetch_lines(&config, &query_owned).await;
        if !lines.is_empty() {
            *crate::lock_recovering(&PREFETCH) = Some(lines);
        }
    });
    if let Some(lines) = cached.filter(|lines| !lines.is_empty()) {
        return lines.join("\n");
    }
    local_context_async(Some(query), 8).await
}

/// Auto-recall for Classic prompts and Live's delegate Brain fallback.
pub(crate) async fn recall_context(query: Option<&str>) -> String {
    let config = load_hindsight();
    recall_context_with(config.as_ref(), query).await
}

/// Synchronous shared-bank recall for the `assist recall` tool, with local fallback.
pub(crate) async fn recall_tool(query: &str) -> String {
    let config = load_hindsight();
    let local_limit = config.as_ref().map_or(8, |config| config.recall_max_items);
    if let Some(config) = config {
        if config.memory_mode != "context" {
            if let Ok(hits) = recall_hindsight(&config, query, config.recall_max_items).await {
                if !hits.is_empty() {
                    return format_hits(&hits);
                }
            }
        }
    }
    local_context_async(Some(query), local_limit).await
}

fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(*byte as char);
        } else {
            out.push('%');
            out.push_str(&format!("{byte:02X}"));
        }
    }
    out
}

pub(super) fn validate_path_segment(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 200 || !value.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | ':')) {
        return Err("Invalid memory id.".into());
    }
    Ok(value.to_string())
}

pub(super) async fn delete_hindsight_document(config: &HindsightConfig, document_id: &str, timeout: Duration) -> Result<(), String> {
    let document_id = validate_path_segment(document_id)?;
    match hindsight_request(config, reqwest::Method::DELETE, &format!("documents/{document_id}"), None, timeout).await {
        Ok(_) => Ok(()),
        Err(error) if error.contains("404") => Ok(()),
        Err(error) => Err(error),
    }
}

async fn queue_delete_document(config: &HindsightConfig, document_id: String) {
    if delete_hindsight_document(config, &document_id, RETAIN_TIMEOUT).await.is_err() {
        let payload = json!({ "document_id": document_id });
        let _ = with_store_blocking(move |store| store.queue_add("delete_document", &payload)).await;
    }
}

pub(super) async fn delete_document_now(config: &HindsightConfig, document_id: &str) {
    queue_delete_document(config, document_id.to_string()).await;
}

pub(crate) fn mirror_delete_in_background(document_id: String) {
    if let Some(config) = load_hindsight() {
        tauri::async_runtime::spawn(async move {
            queue_delete_document(&config, document_id).await;
        });
    }
}

pub(crate) async fn mirror_delete_now(document_id: &str) {
    if let Some(config) = load_hindsight() {
        queue_delete_document(&config, document_id.to_string()).await;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct FetchedDocument {
    pub text: String,
    pub tags: Vec<String>,
    pub metadata: Option<Value>,
}

fn parse_fetched_document(value: &Value) -> Option<FetchedDocument> {
    let text = value
        .get("original_text")
        .and_then(Value::as_str)
        .or_else(|| value.get("text").and_then(Value::as_str))
        .or_else(|| value.pointer("/document/original_text").and_then(Value::as_str))
        .map(str::to_string)?;
    let tags = value
        .get("tags")
        .and_then(Value::as_array)
        .map(|tags| tags.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let metadata = value.get("document_metadata").filter(|metadata| !metadata.is_null()).cloned();
    Some(FetchedDocument { text, tags, metadata })
}

pub(super) async fn fetch_hindsight_document(config: &HindsightConfig, document_id: &str) -> Result<Option<FetchedDocument>, String> {
    let document_id = validate_path_segment(document_id)?;
    let value = match hindsight_request(config, reqwest::Method::GET, &format!("documents/{document_id}"), None, REQUEST_TIMEOUT).await {
        Ok(value) => value,
        Err(error) if error.contains("404") => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(parse_fetched_document(&value))
}

pub(super) async fn find_hindsight_document(config: &HindsightConfig, needle: &str) -> Result<Option<(String, FetchedDocument)>, String> {
    let needle = needle.trim();
    if needle.is_empty() || looks_sensitive(needle) {
        return Ok(None);
    }
    let value = match hindsight_request(config, reqwest::Method::GET, &format!("documents?q={}&limit=5", percent_encode(needle)), None, REQUEST_TIMEOUT).await {
        Ok(value) => value,
        Err(_) => return Ok(None),
    };
    let Some(items) = value.get("items").or_else(|| value.get("documents")).and_then(Value::as_array) else {
        return Ok(None);
    };
    for item in items {
        let Some(document_id) = item.get("id").or_else(|| item.get("document_id")).and_then(Value::as_str) else { continue };
        let text = item
            .get("original_text")
            .and_then(Value::as_str)
            .or_else(|| item.get("text").and_then(Value::as_str))
            .unwrap_or(needle);
        if text.to_lowercase().contains(&needle.to_lowercase()) || document_id.to_lowercase().contains(&needle.to_lowercase()) {
            let tags = item
                .get("tags")
                .and_then(Value::as_array)
                .map(|tags| tags.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let metadata = item.get("document_metadata").filter(|metadata| !metadata.is_null()).cloned();
            let fallback = (document_id.to_string(), FetchedDocument { text: text.to_string(), tags, metadata });
            return Ok(Some(match fetch_hindsight_document(config, document_id).await {
                Ok(Some(full)) => (document_id.to_string(), full),
                _ => fallback,
            }));
        }
    }
    Ok(None)
}

async fn reflect_with(config: &HindsightConfig, query: &str) -> Result<String, String> {
    if looks_sensitive(query) {
        return Err("Query appears sensitive; not sent.".into());
    }
    let body = json!({
        "query": query.chars().take(1000).collect::<String>(),
        "budget": config.recall_budget,
        "max_tokens": config.recall_max_tokens,
    });
    let value = hindsight_request(config, reqwest::Method::POST, "reflect", Some(&body), Duration::from_secs(20)).await?;
    let text = value.get("text").and_then(Value::as_str).unwrap_or("").trim();
    if text.is_empty() {
        Ok("Nothing to reflect on.".into())
    } else {
        Ok(text.chars().take(MAX_TEXT_CHARS).collect())
    }
}

/// Shared-bank `reflect`: synthesizes an answer across the bank.
pub(crate) async fn assist_reflect(query: &str) -> Result<String, String> {
    let config = load_hindsight().ok_or("Hindsight is not connected.")?;
    reflect_with(&config, query).await
}

async fn list_documents_with(config: &HindsightConfig, tags: &[String], offset: u64, limit: usize) -> Result<String, String> {
    if tags.iter().any(|tag| looks_sensitive(tag)) {
        return Err("Tag appears sensitive; not sent.".into());
    }
    let limit = limit.clamp(1, 50);
    let mut tail = format!("documents?limit={limit}&offset={offset}");
    for tag in tags.iter().map(|tag| tag.trim()).filter(|tag| !tag.is_empty()) {
        tail.push_str(&format!("&tags={}", percent_encode(tag)));
    }
    let value = hindsight_request(config, reqwest::Method::GET, &tail, None, TEST_TIMEOUT).await?;
    let items = value.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    if items.is_empty() {
        return Ok("No documents.".into());
    }
    let total = value.get("total").and_then(Value::as_u64).unwrap_or(items.len() as u64);
    let mut lines = vec![format!("Documents {offset}.. ({} of {total}):", items.len())];
    for item in items {
        let id = item.get("id").or_else(|| item.get("document_id")).and_then(Value::as_str).unwrap_or("?");
        let tags: Vec<String> = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|tags| tags.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        let writer = writer_label(item.get("document_metadata"), &tags).map(|writer| format!(" ({writer})")).unwrap_or_default();
        let tags_part = if tags.is_empty() { String::new() } else { format!(" [{}]", tags.join(", ")) };
        let length = item.get("text_length").and_then(Value::as_u64).unwrap_or(0);
        let updated = item.get("updated_at").and_then(Value::as_str).unwrap_or("");
        lines.push(format!("- {id}{writer}{tags_part} {length} chars {updated}").trim_end().to_string());
    }
    Ok(lines.join("\n"))
}

/// Shared-bank `list_documents`: paged document list with an optional tag filter.
pub(crate) async fn assist_list_documents(tags: &[String], offset: u64, limit: usize) -> Result<String, String> {
    let config = load_hindsight().ok_or("Hindsight is not connected.")?;
    list_documents_with(&config, tags, offset, limit).await
}

async fn flush_queue(config: &HindsightConfig) -> Result<u64, String> {
    let entries = with_store_blocking(|store| store.queue_list()).await?;
    let mut sent = 0u64;
    for (id, operation, payload) in entries {
        let result = match operation.as_str() {
            "retain" => {
                let body: Value = serde_json::from_str(&payload).map_err(|error| error.to_string())?;
                hindsight_request(config, reqwest::Method::POST, "memories", Some(&body), TEST_TIMEOUT).await
            }
            "delete_document" => {
                let body: Value = serde_json::from_str(&payload).map_err(|error| error.to_string())?;
                let Some(document_id) = body.get("document_id").and_then(Value::as_str) else {
                    with_store_blocking(move |store| store.queue_remove(id)).await?;
                    continue;
                };
                delete_hindsight_document(config, document_id, TEST_TIMEOUT).await.map(|_| Value::Null)
            }
            _ => {
                with_store_blocking(move |store| store.queue_remove(id)).await?;
                continue;
            }
        };
        match result {
            Ok(_) => {
                with_store_blocking(move |store| store.queue_remove(id)).await?;
                sent += 1;
            }
            Err(error) => return Err(format!("Queued write still pending: {error}")),
        }
    }
    Ok(sent)
}

#[derive(Debug, PartialEq, Eq)]
enum FlushOutcome {
    NotConfigured,
    Idle,
    Flushed,
    Failed(String),
}

async fn flush_hindsight_once(config: Option<HindsightConfig>) -> FlushOutcome {
    let Some(config) = config else { return FlushOutcome::NotConfigured };
    let pending = match with_store_blocking(|store| Ok::<u64, String>(store.queue_count())).await {
        Ok(pending) => pending,
        Err(error) => return FlushOutcome::Failed(error),
    };
    if pending == 0 {
        return FlushOutcome::Idle;
    }
    match flush_queue(&config).await {
        Ok(_) => FlushOutcome::Flushed,
        Err(error) => FlushOutcome::Failed(error),
    }
}

fn flush_delay(failures: u32) -> Duration {
    if failures == 0 {
        FLUSH_IDLE_DELAY
    } else {
        let shift = failures.saturating_sub(1).min(6);
        FLUSH_RETRY_BASE.saturating_mul(1u32 << shift).min(FLUSH_RETRY_MAX)
    }
}

/// Flushes queued Hindsight writes only while a connection is configured, with capped exponential backoff.
pub(crate) fn start_background_flush() {
    tauri::async_runtime::spawn(async move {
        let mut failures = 0u32;
        loop {
            failures = match flush_hindsight_once(load_hindsight()).await {
                FlushOutcome::Failed(error) => {
                    eprintln!("charlie memory: hindsight flush failed: {error}");
                    failures.saturating_add(1)
                }
                _ => 0,
            };
            tokio::time::sleep(flush_delay(failures)).await;
        }
    });
}

fn build_status(config: Option<HindsightConfig>, saved: bool, pending: u64, counts: UploadCounts, ms: Option<u64>) -> HindsightStatus {
    let settings = config.as_ref().map_or_else(
        || HindsightSettingsView::from(&HindsightConfig::new(String::new(), String::new(), String::new())),
        HindsightSettingsView::from,
    );
    let upload_prompt = saved && config.as_ref().is_some_and(|config| config.upload_on_connect == "ask");
    let key_saved = saved && config.as_ref().is_some_and(|config| !config.key.is_empty());
    let key_tail = if key_saved { crate::brain::key_tail(config.as_ref().map(|config| config.key.as_str())) } else { None };
    HindsightStatus {
        connected: config.is_some(),
        endpoint: config.as_ref().map(|config| config.endpoint.clone()),
        bank: config.as_ref().map(|config| config.bank.clone()),
        pending,
        ms,
        saved,
        key_saved,
        key_tail,
        upload_prompt,
        upload_counts: counts,
        settings,
    }
}

fn status_with(config: Option<HindsightConfig>, saved: bool, ms: Option<u64>) -> HindsightStatus {
    let (pending, counts) = with_store(|store| Ok((store.queue_count(), store.upload_counts()?))).unwrap_or_default();
    build_status(config, saved, pending, counts, ms)
}

async fn status_with_async(config: Option<HindsightConfig>, saved: bool, ms: Option<u64>) -> HindsightStatus {
    let (pending, counts) = with_store_blocking(|store| Ok((store.queue_count(), store.upload_counts()?))).await.unwrap_or_default();
    build_status(config, saved, pending, counts, ms)
}

#[tauri::command]
pub fn hindsight_status() -> HindsightStatus {
    let (config, saved) = config_snapshot();
    status_with(config, saved, None)
}

#[tauri::command]
pub async fn hindsight_connect(app: tauri::AppHandle, endpoint: String, bank: String, key: String) -> Result<HindsightStatus, String> {
    let endpoint = crate::brain::endpoint(&endpoint)?;
    let bank = validate_bank(&bank)?;
    let key = validate_key(&key)?;
    let mut config = HindsightConfig::new(endpoint, bank, key);
    probe_hindsight(&config).await?;
    if let Some(mode) = probe_recall_filter(&config).await {
        config.recall_filter_mode = mode;
    }
    if config.upload_on_connect != "ask" && config.upload_on_connect != "nothing" {
        let choice = config.upload_on_connect.clone();
        upload_sync_set(&config, &choice).await?;
    }
    save_hindsight(&config)?;
    let _ = flush_queue(&config).await;
    crate::capabilities::changed(&app);
    Ok(status_with_async(Some(config), true, None).await)
}

#[tauri::command]
pub async fn hindsight_test(app: tauri::AppHandle) -> Result<HindsightStatus, String> {
    let (config, saved) = config_snapshot();
    let config = config.ok_or("Hindsight is not connected.")?;
    let started = Instant::now();
    let tested = async {
        probe_hindsight(&config).await?;
        let mut updated = config.clone();
        if let Some(mode) = probe_recall_filter(&config).await {
            updated.recall_filter_mode = mode;
        }
        if saved && updated != config {
            save_hindsight(&updated)?;
        }
        flush_queue(&updated).await
    }
    .await;
    crate::capabilities::changed(&app);
    tested?;
    let (current, saved) = config_snapshot();
    Ok(status_with_async(current, saved, Some(started.elapsed().as_millis() as u64)).await)
}

#[tauri::command]
pub fn hindsight_disconnect(app: tauri::AppHandle) -> Result<HindsightStatus, String> {
    match std::fs::remove_file(hindsight_path()) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Hindsight settings could not be removed.".into()),
    }
    if with_store(|store| store.clear_queue()).is_ok() {}
    crate::capabilities::changed(&app);
    Ok(hindsight_status())
}

#[tauri::command]
pub fn hindsight_remove_key(app: tauri::AppHandle) -> Result<HindsightStatus, String> {
    let mut config = load_saved_config().ok_or("Hindsight is not connected.")?;
    config.key.clear();
    save_hindsight(&config)?;
    crate::capabilities::changed(&app);
    Ok(status_with(Some(config), true, None))
}

#[tauri::command]
pub fn hindsight_save_settings(app: tauri::AppHandle, settings: HindsightSettingsPatch) -> Result<HindsightStatus, String> {
    let mut config = load_saved_config().ok_or("Connect Hindsight first.")?;
    settings.apply(&mut config);
    save_hindsight(&config)?;
    crate::capabilities::changed(&app);
    Ok(status_with(Some(config), true, None))
}

#[tauri::command]
pub async fn hindsight_upload(app: tauri::AppHandle, choice: String) -> Result<HindsightStatus, String> {
    let choice = match choice.trim().to_ascii_lowercase().as_str() {
        "all" => "all",
        "facts_prefs" => "facts_prefs",
        "nothing" => "nothing",
        _ => return Err("Upload choice must be all, facts_prefs or nothing.".into()),
    };
    let mut config = load_saved_config().ok_or("Connect Hindsight first.")?;
    upload_sync_set(&config, choice).await?;
    config.upload_on_connect = choice.to_string();
    save_hindsight(&config)?;
    crate::capabilities::changed(&app);
    Ok(status_with_async(Some(config), true, None).await)
}

#[cfg(test)]
#[path = "hindsight_tests.rs"]
mod tests;

