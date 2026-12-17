//! Local memory in SQLite: facts, recent chats and preferences with keyword plus hashed local embeddings; optional Hindsight primary sync with an offline queue.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DB_FILE: &str = "memory.db";
const HINDSIGHT_FILE: &str = "hindsight.dpapi";
const EMBED_DIM: usize = 64;
const MAX_FACTS_RETURNED: usize = 200;
const MAX_CHATS_KEPT: usize = 200;
const MAX_UNIQUE_FACTS: usize = 2000;

fn app_data() -> PathBuf {
    crate::downloads::app_data_dir()
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn add_feature(out: &mut [f32], feature: &str, weight: f32) {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in feature.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let bucket = (hash as usize) % out.len();
    let sign = if (hash >> 63) & 1 == 0 { 1.0 } else { -1.0 };
    out[bucket] += sign * weight;
}

/// Deterministic 64-dimension hashed embedding (words and character trigrams), normalized to unit length.
pub(crate) fn embed(text: &str) -> Vec<f32> {
    let mut out = vec![0.0f32; EMBED_DIM];
    let lower = text.to_lowercase();
    for word in lower.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()) {
        add_feature(&mut out, word, 1.0);
        let chars: Vec<char> = word.chars().collect();
        if chars.len() >= 3 {
            for window in chars.windows(3) {
                let trigram: String = window.iter().collect();
                add_feature(&mut out, &trigram, 0.35);
            }
        }
    }
    let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for value in &mut out {
            *value /= norm;
        }
    }
    out
}

fn encode_embedding(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn decode_embedding(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(4).map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])).collect()
}

pub(crate) fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na > 0.0 && nb > 0.0 { dot / (na * nb) } else { 0.0 }
}

fn keyword_score(query: &str, text: &str) -> f32 {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return 0.0;
    }
    let hay = text.to_lowercase();
    if hay.contains(&query) {
        return 1.0;
    }
    let terms: Vec<&str> = query.split_whitespace().filter(|term| term.chars().count() >= 2).collect();
    if terms.is_empty() {
        return 0.0;
    }
    terms.iter().filter(|term| hay.contains(**term)).count() as f32 / terms.len() as f32
}

/// Pure: obvious credentials never enter local or shared memory.
pub(crate) fn looks_sensitive(text: &str) -> bool {
    let lower = text.to_lowercase();
    if ["password is", "passcode is", "api key is", "secret key is", "recovery code is", "private key", "-----begin "].iter().any(|phrase| lower.contains(phrase)) {
        return true;
    }
    text.split_whitespace().any(|word| {
        let cleaned = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_');
        let lower = cleaned.to_ascii_lowercase();
        ["sk-", "ghp_", "github_pat_", "xoxb-", "xoxp-", "akia", "aiza"].iter().any(|prefix| lower.starts_with(prefix) && cleaned.len() >= 16)
            || (cleaned.len() >= 32 && cleaned.chars().filter(|c| c.is_ascii_hexdigit()).count() >= 28)
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FactView {
    pub id: i64,
    pub text: String,
    pub source: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatView {
    pub id: i64,
    pub ask: String,
    pub reply: String,
    pub at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PreferenceView {
    pub key: String,
    pub value: String,
    pub updated_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MemoryHit {
    pub source: String,
    pub text: String,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryView {
    pub facts: Vec<FactView>,
    pub chats: Vec<ChatView>,
    pub preferences: Vec<PreferenceView>,
    pub pending_queue: u64,
    pub hindsight_connected: bool,
    pub hindsight_bank: Option<String>,
    pub hindsight_endpoint: Option<String>,
}

struct Store {
    conn: Connection,
}

impl Store {
    fn init(conn: Connection) -> Result<Self, String> {
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS facts (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               text TEXT NOT NULL,
               source TEXT NOT NULL DEFAULT 'user',
               created_at INTEGER NOT NULL,
               updated_at INTEGER NOT NULL,
               embedding BLOB NOT NULL
             );
             CREATE TABLE IF NOT EXISTS chats (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               ask TEXT NOT NULL,
               reply TEXT NOT NULL,
               at_ms INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS preferences (
               key TEXT PRIMARY KEY,
               value TEXT NOT NULL,
               updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS hindsight_queue (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               operation TEXT NOT NULL,
               payload TEXT NOT NULL,
               created_at INTEGER NOT NULL
             );",
        )
        .map_err(|error| format!("Memory database could not be prepared: {error}"))?;
        Ok(Self { conn })
    }

    fn open() -> Result<Self, String> {
        let dir = app_data();
        std::fs::create_dir_all(&dir).map_err(|error| format!("Memory folder could not be created: {error}"))?;
        let conn = Connection::open(dir.join(DB_FILE)).map_err(|error| format!("Memory database could not open: {error}"))?;
        Self::init(conn)
    }

    #[cfg(test)]
    fn in_memory() -> Result<Self, String> {
        Self::init(Connection::open_in_memory().map_err(|error| error.to_string())?)
    }

    fn facts(&self) -> Result<Vec<FactView>, String> {
        let mut statement = self.conn.prepare("SELECT id, text, source, updated_at FROM facts ORDER BY id DESC LIMIT ?1").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([MAX_FACTS_RETURNED as i64], |row| {
                Ok(FactView { id: row.get(0)?, text: row.get(1)?, source: row.get(2)?, updated_at: row.get::<_, i64>(3)? as u64 })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())
    }

    fn add_fact(&self, text: &str, source: &str) -> Result<FactView, String> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 4000 {
            return Err("A fact must be 1 to 4000 characters.".into());
        }
        if looks_sensitive(text) {
            return Err("Fact not stored: it appears to contain sensitive material.".into());
        }
        let now = now_ms();
        let source = source.trim();
        let source: String = if source.is_empty() { "user".into() } else { source.chars().take(40).collect() };
        let embedding = encode_embedding(&embed(text));
        self.conn
            .execute("INSERT INTO facts (text, source, created_at, updated_at, embedding) VALUES (?1, ?2, ?3, ?3, ?4)", params![text, source, now as i64, embedding])
            .map_err(|error| error.to_string())?;
        let id = self.conn.last_insert_rowid();
        self.conn
            .execute(
                "DELETE FROM facts WHERE id NOT IN (SELECT id FROM facts ORDER BY id DESC LIMIT ?1) AND id < ?2",
                params![MAX_UNIQUE_FACTS as i64, id],
            )
            .map_err(|error| error.to_string())?;
        Ok(FactView { id, text: text.to_string(), source, updated_at: now })
    }

    fn update_fact(&self, id: i64, text: &str) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 4000 {
            return Err("A fact must be 1 to 4000 characters.".into());
        }
        if looks_sensitive(text) {
            return Err("Fact not stored: it appears to contain sensitive material.".into());
        }
        let embedding = encode_embedding(&embed(text));
        let changed = self
            .conn
            .execute("UPDATE facts SET text = ?1, embedding = ?2, updated_at = ?3 WHERE id = ?4", params![text, embedding, now_ms() as i64, id])
            .map_err(|error| error.to_string())?;
        if changed == 0 {
            return Err("That fact no longer exists.".into());
        }
        Ok(())
    }

    fn delete_fact(&self, id: i64) -> Result<(), String> {
        self.conn.execute("DELETE FROM facts WHERE id = ?1", [id]).map_err(|error| error.to_string())?;
        Ok(())
    }

    fn add_chat(&self, ask: &str, reply: &str) -> Result<i64, String> {
        let now = now_ms();
        self.conn
            .execute("INSERT INTO chats (ask, reply, at_ms) VALUES (?1, ?2, ?3)", params![ask, reply, now as i64])
            .map_err(|error| error.to_string())?;
        let id = self.conn.last_insert_rowid();
        self.conn
            .execute("DELETE FROM chats WHERE id NOT IN (SELECT id FROM chats ORDER BY id DESC LIMIT ?1)", [MAX_CHATS_KEPT as i64])
            .map_err(|error| error.to_string())?;
        Ok(id)
    }

    fn chats(&self) -> Result<Vec<ChatView>, String> {
        let mut statement = self.conn.prepare("SELECT id, ask, reply, at_ms FROM chats ORDER BY id DESC LIMIT 50").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| Ok(ChatView { id: row.get(0)?, ask: row.get(1)?, reply: row.get(2)?, at_ms: row.get::<_, i64>(3)? as u64 }))
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())
    }

    fn clear_chats(&self) -> Result<(), String> {
        self.conn.execute("DELETE FROM chats", []).map_err(|error| error.to_string())?;
        Ok(())
    }

    fn preferences(&self) -> Result<Vec<PreferenceView>, String> {
        let mut statement = self.conn.prepare("SELECT key, value, updated_at FROM preferences ORDER BY key").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| Ok(PreferenceView { key: row.get(0)?, value: row.get(1)?, updated_at: row.get::<_, i64>(2)? as u64 }))
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())
    }

    fn set_preference(&self, key: &str, value: &str) -> Result<(), String> {
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() || key.chars().count() > 80 || value.chars().count() > 2000 {
            return Err("A preference needs a short name and a value of at most 2000 characters.".into());
        }
        self.conn
            .execute(
                "INSERT INTO preferences (key, value, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![key, value, now_ms() as i64],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    fn delete_preference(&self, key: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM preferences WHERE key = ?1", [key]).map_err(|error| error.to_string())?;
        Ok(())
    }

    fn search(&self, query: &str, limit: usize) -> Result<Vec<MemoryHit>, String> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let vector = embed(query);
        let mut hits = Vec::new();
        let mut statement = self.conn.prepare("SELECT text, embedding FROM facts ORDER BY id DESC LIMIT ?1").map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([MAX_FACTS_RETURNED as i64], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?)))
            .map_err(|error| error.to_string())?;
        for row in rows {
            let (text, stored) = row.map_err(|error| error.to_string())?;
            let keyword = keyword_score(query, &text);
            let semantic = cosine(&vector, &decode_embedding(&stored)).max(0.0);
            let score = keyword * 1.2 + semantic * 0.6;
            if keyword > 0.0 || semantic >= 0.35 {
                hits.push(MemoryHit { source: "local".into(), text, score });
            }
        }
        for preference in self.preferences()? {
            let text = format!("{}: {}", preference.key, preference.value);
            let keyword = keyword_score(query, &text);
            let semantic = cosine(&vector, &embed(&text)).max(0.0);
            let score = keyword * 1.2 + semantic * 0.6;
            if keyword > 0.0 || semantic >= 0.35 {
                hits.push(MemoryHit { source: "local".into(), text, score });
            }
        }
        hits.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        hits.truncate(limit.clamp(1, 50));
        Ok(hits)
    }

    fn queue_add(&self, operation: &str, payload: &Value) -> Result<(), String> {
        self.conn
            .execute("INSERT INTO hindsight_queue (operation, payload, created_at) VALUES (?1, ?2, ?3)", params![operation, payload.to_string(), now_ms() as i64])
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    fn queue_list(&self) -> Result<Vec<(i64, String, String)>, String> {
        let mut statement = self.conn.prepare("SELECT id, operation, payload FROM hindsight_queue ORDER BY id LIMIT 500").map_err(|error| error.to_string())?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())
    }

    fn queue_remove(&self, id: i64) -> Result<(), String> {
        self.conn.execute("DELETE FROM hindsight_queue WHERE id = ?1", [id]).map_err(|error| error.to_string())?;
        Ok(())
    }

    fn queue_count(&self) -> u64 {
        self.conn.query_row("SELECT COUNT(*) FROM hindsight_queue", [], |row| row.get::<_, i64>(0)).unwrap_or(0).max(0) as u64
    }

    fn clear_queue(&self) -> Result<(), String> {
        self.conn.execute("DELETE FROM hindsight_queue", []).map_err(|error| error.to_string())?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HindsightConfig {
    endpoint: String,
    bank: String,
    key: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HindsightStatus {
    pub connected: bool,
    pub endpoint: Option<String>,
    pub bank: Option<String>,
    pub pending: u64,
}

fn hindsight_path() -> PathBuf {
    app_data().join(HINDSIGHT_FILE)
}

fn load_hindsight() -> Option<HindsightConfig> {
    let raw = std::fs::read(hindsight_path()).ok()?;
    let plain = crate::platform::keystore::dpapi_unprotect(&raw).ok()?;
    serde_json::from_slice(&plain).ok()
}

fn save_hindsight(config: &HindsightConfig) -> Result<(), String> {
    use crate::platform::keystore::{atomic_write, dpapi_protect, restrict_file_acl};
    let plain = serde_json::to_vec(config).map_err(|error| error.to_string())?;
    let sealed = dpapi_protect(&plain).map_err(|error| error.to_string())?;
    let path = hindsight_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    atomic_write(&path, &sealed).map_err(|error| error.to_string())?;
    restrict_file_acl(&path)?;
    Ok(())
}

fn validate_bank(bank: &str) -> Result<String, String> {
    let bank = bank.trim();
    if bank.is_empty() || bank.len() > 128 || !bank.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err("Enter a bank name of letters, numbers, dots, dashes or underscores.".into());
    }
    Ok(bank.to_string())
}

fn validate_key(key: &str) -> Result<String, String> {
    let key = key.trim();
    if key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Enter the Hindsight bank key.".into());
    }
    Ok(key.to_string())
}

fn hindsight_client(_config: &HindsightConfig, timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|_| "Hindsight connection could not start.".into())
}

async fn hindsight_request(config: &HindsightConfig, method: reqwest::Method, tail: &str, body: Option<&Value>, timeout: Duration) -> Result<Value, String> {
    let url = format!("{}/v1/default/banks/{}/{tail}", config.endpoint.trim_end_matches('/'), config.bank);
    let client = hindsight_client(config, timeout)?;
    let mut call = client.request(method, url).bearer_auth(&config.key);
    if let Some(body) = body {
        call = call.json(body);
    }
    let response = call.send().await.map_err(|error| format!("Hindsight could not be reached: {}", crate::brain::redact(&error.to_string())))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("Hindsight answered {status}."));
    }
    response.json::<Value>().await.map_err(|_| "Hindsight sent an unreadable reply.".to_string())
}

async fn probe_hindsight(config: &HindsightConfig) -> Result<(), String> {
    let value = hindsight_request(config, reqwest::Method::GET, "stats", None, Duration::from_secs(8)).await?;
    if let Some(bank_id) = value.get("bank_id").and_then(Value::as_str) {
        if bank_id != config.bank {
            return Err("Hindsight returned a different bank than requested.".into());
        }
    }
    Ok(())
}

fn memory_item(content: &str, document_id: &str) -> Value {
    json!({ "content": content, "document_id": document_id, "context": "Charlie local memory" })
}

fn retain_body(items: Vec<Value>) -> Value {
    json!({ "async": true, "operation_id": uuid::Uuid::new_v4().to_string(), "items": items })
}

fn local_sync_items(store: &Store) -> Result<Vec<(String, String)>, String> {
    let mut items = Vec::new();
    for fact in store.facts()? {
        items.push((format!("charlie-fact-{}", fact.id), fact.text));
    }
    for chat in store.chats()? {
        let content = format!("User: {}\nCharlie: {}", chat.ask, chat.reply);
        items.push((format!("charlie-chat-{}", chat.id), content));
    }
    for preference in store.preferences()? {
        items.push((format!("charlie-pref-{}", preference.key.replace(' ', "-")), format!("{}: {}", preference.key, preference.value)));
    }
    Ok(items)
}

async fn queue_or_send(config: &HindsightConfig, document_id: String, content: String) {
    let body = retain_body(vec![memory_item(&content, &document_id)]);
    if hindsight_request(config, reqwest::Method::POST, "memories", Some(&body), Duration::from_secs(3)).await.is_err() {
        if let Ok(store) = Store::open() {
            let _ = store.queue_add("retain", &body);
        }
    }
}

async fn flush_queue(config: &HindsightConfig) -> Result<u64, String> {
    let entries = Store::open()?.queue_list()?;
    let mut sent = 0u64;
    for (id, operation, payload) in entries {
        if operation != "retain" {
            continue;
        }
        let body: Value = serde_json::from_str(&payload).map_err(|error| error.to_string())?;
        match hindsight_request(config, reqwest::Method::POST, "memories", Some(&body), Duration::from_secs(8)).await {
            Ok(_) => {
                Store::open()?.queue_remove(id)?;
                sent += 1;
            }
            Err(error) => return Err(format!("Queued write still pending: {error}")),
        }
    }
    Ok(sent)
}

async fn recall_hindsight(config: &HindsightConfig, query: &str, limit: usize) -> Result<Vec<MemoryHit>, String> {
    let body = json!({ "query": query.chars().take(1000).collect::<String>(), "budget": "low", "max_tokens": 384 });
    let value = hindsight_request(config, reqwest::Method::POST, "memories/recall", Some(&body), Duration::from_secs(5)).await?;
    let mut hits = Vec::new();
    if let Some(rows) = value.get("results").and_then(Value::as_array) {
        for row in rows.iter().take(limit.clamp(1, 50)) {
            if let Some(text) = row.get("text").and_then(Value::as_str) {
                if !text.trim().is_empty() {
                    hits.push(MemoryHit { source: "hindsight".into(), text: text.chars().take(2000).collect(), score: 1.0 });
                }
            }
        }
    }
    Ok(hits)
}

/// Local context for prompts when Hindsight is not configured.
pub(crate) fn local_context(limit: usize) -> String {
    let Ok(store) = Store::open() else { return String::new() };
    let mut lines = Vec::new();
    for preference in store.preferences().unwrap_or_default().into_iter().take(limit) {
        lines.push(format!("- Preference {}: {}", preference.key, preference.value));
    }
    for fact in store.facts().unwrap_or_default().into_iter().take(limit) {
        lines.push(format!("- Fact: {}", fact.text));
    }
    lines.join("\n")
}

/// Hindsight first when connected, then local memory; never fails the turn.
pub(crate) async fn recall_context(query: Option<&str>) -> String {
    if let Some(config) = load_hindsight() {
        if let Some(query) = query.filter(|q| !q.trim().is_empty()) {
            if let Ok(hits) = recall_hindsight(&config, query, 8).await {
                if !hits.is_empty() {
                    return hits.iter().map(|hit| format!("- {}", hit.text)).collect::<Vec<_>>().join("\n");
                }
            }
        }
    }
    local_context(8)
}

/// Stores one finished chat and mirrors it to Hindsight when connected.
pub(crate) fn remember_chat(ask: &str, reply: &str) {
    let ask = ask.trim();
    let reply = reply.trim();
    if ask.is_empty() || reply.is_empty() {
        return;
    }
    let Ok(store) = Store::open() else { return };
    let Ok(id) = store.add_chat(ask, reply) else { return };
    if let Some(config) = load_hindsight() {
        let content = format!("User: {ask}\nCharlie: {reply}");
        let document_id = format!("charlie-chat-{id}");
        tauri::async_runtime::spawn(async move {
            queue_or_send(&config, document_id, content).await;
        });
    }
}

fn mirror_in_background(document_id: String, content: String) {
    if let Some(config) = load_hindsight() {
        tauri::async_runtime::spawn(async move {
            queue_or_send(&config, document_id, content).await;
        });
    }
}

fn view_from_store(store: &Store) -> Result<MemoryView, String> {
    let config = load_hindsight();
    Ok(MemoryView {
        facts: store.facts()?,
        chats: store.chats()?,
        preferences: store.preferences()?,
        pending_queue: store.queue_count(),
        hindsight_connected: config.is_some(),
        hindsight_bank: config.as_ref().map(|c| c.bank.clone()),
        hindsight_endpoint: config.as_ref().map(|c| c.endpoint.clone()),
    })
}

#[tauri::command]
pub fn memory_view() -> Result<MemoryView, String> {
    view_from_store(&Store::open()?)
}

#[tauri::command]
pub fn memory_add_fact(text: String, source: Option<String>) -> Result<MemoryView, String> {
    let store = Store::open()?;
    let fact = store.add_fact(&text, source.as_deref().unwrap_or("user"))?;
    mirror_in_background(format!("charlie-fact-{}", fact.id), fact.text);
    view_from_store(&store)
}

#[tauri::command]
pub fn memory_update_fact(id: i64, text: String) -> Result<MemoryView, String> {
    let store = Store::open()?;
    store.update_fact(id, &text)?;
    mirror_in_background(format!("charlie-fact-{id}"), text.trim().to_string());
    view_from_store(&store)
}

#[tauri::command]
pub fn memory_delete_fact(id: i64) -> Result<MemoryView, String> {
    let store = Store::open()?;
    store.delete_fact(id)?;
    view_from_store(&store)
}

#[tauri::command]
pub fn memory_set_preference(key: String, value: String) -> Result<MemoryView, String> {
    let store = Store::open()?;
    store.set_preference(&key, &value)?;
    mirror_in_background(format!("charlie-pref-{}", key.trim().replace(' ', "-")), format!("{}: {}", key.trim(), value.trim()));
    view_from_store(&store)
}

#[tauri::command]
pub fn memory_delete_preference(key: String) -> Result<MemoryView, String> {
    let store = Store::open()?;
    store.delete_preference(&key)?;
    view_from_store(&store)
}

#[tauri::command]
pub fn memory_clear_chats() -> Result<MemoryView, String> {
    let store = Store::open()?;
    store.clear_chats()?;
    view_from_store(&store)
}

#[tauri::command]
pub async fn memory_search(query: String, limit: Option<usize>) -> Result<Vec<MemoryHit>, String> {
    let limit = limit.unwrap_or(10).clamp(1, 50);
    if let Some(config) = load_hindsight() {
        if let Ok(hits) = recall_hindsight(&config, &query, limit).await {
            if !hits.is_empty() {
                return Ok(hits);
            }
        }
    }
    Store::open()?.search(&query, limit)
}

#[tauri::command]
pub fn hindsight_status() -> HindsightStatus {
    let config = load_hindsight();
    let pending = Store::open().map(|store| store.queue_count()).unwrap_or(0);
    HindsightStatus {
        connected: config.is_some(),
        endpoint: config.as_ref().map(|c| c.endpoint.clone()),
        bank: config.as_ref().map(|c| c.bank.clone()),
        pending,
    }
}

#[tauri::command]
pub async fn hindsight_connect(endpoint: String, bank: String, key: String) -> Result<HindsightStatus, String> {
    let endpoint = crate::brain::endpoint(&endpoint)?;
    let bank = validate_bank(&bank)?;
    let key = validate_key(&key)?;
    let config = HindsightConfig { endpoint, bank, key };
    probe_hindsight(&config).await?;
    let items = local_sync_items(&Store::open()?)?;
    for chunk in items.chunks(20) {
        let body = retain_body(chunk.iter().map(|(doc, content)| memory_item(content, doc)).collect());
        hindsight_request(&config, reqwest::Method::POST, "memories", Some(&body), Duration::from_secs(15)).await?;
    }
    save_hindsight(&config)?;
    let _ = flush_queue(&config).await;
    Ok(hindsight_status())
}

#[tauri::command]
pub async fn hindsight_test() -> Result<HindsightStatus, String> {
    let config = load_hindsight().ok_or("Hindsight is not connected.")?;
    probe_hindsight(&config).await?;
    flush_queue(&config).await?;
    Ok(hindsight_status())
}

#[tauri::command]
pub fn hindsight_disconnect() -> Result<HindsightStatus, String> {
    match std::fs::remove_file(hindsight_path()) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("Hindsight settings could not be removed.".into()),
    }
    if let Ok(store) = Store::open() {
        let _ = store.clear_queue();
    }
    Ok(hindsight_status())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::in_memory().expect("memory store")
    }

    #[test]
    fn facts_can_be_added_edited_and_deleted() {
        let store = store();
        let fact = store.add_fact("Favorite color is blue", "user").unwrap();
        assert_eq!(store.facts().unwrap(), vec![fact.clone()]);
        store.update_fact(fact.id, "Favorite color is green").unwrap();
        assert_eq!(store.facts().unwrap()[0].text, "Favorite color is green");
        store.delete_fact(fact.id).unwrap();
        assert!(store.facts().unwrap().is_empty());
        assert!(store.add_fact("   ", "user").is_err());
        assert!(store.update_fact(99, "nope").is_err());
    }

    #[test]
    fn keyword_and_embedding_search_rank_the_relevant_fact_first() {
        let store = store();
        store.add_fact("Meeting with Alice tomorrow at noon", "user").unwrap();
        store.add_fact("The user's favorite color is blue", "user").unwrap();
        store.add_fact("Deploy the release on Friday", "user").unwrap();
        let hits = store.search("favorite color", 5).unwrap();
        assert!(hits[0].text.contains("favorite color"), "{hits:?}");
        let hits = store.search("blue", 5).unwrap();
        assert!(hits[0].text.contains("blue"), "{hits:?}");
        let hits = store.search("Alice meeting", 5).unwrap();
        assert!(hits[0].text.contains("Alice"), "{hits:?}");
        assert!(store.search("   ", 5).unwrap().is_empty());
    }

    #[test]
    fn embeddings_are_deterministic_normalized_and_related_texts_score_higher() {
        let a = embed("favorite color blue");
        let b = embed("favorite color blue");
        assert_eq!(a, b);
        assert!((a.iter().map(|v| v * v).sum::<f32>().sqrt() - 1.0).abs() < 1e-4);
        let close = cosine(&a, &embed("my favorite color is blue"));
        let far = cosine(&a, &embed("deploy Friday release"));
        assert!(close > far, "{close} vs {far}");
        assert_eq!(cosine(&a, &embed("")), 0.0);
    }

    #[test]
    fn preferences_upsert_and_delete_and_chats_keep_recent_order() {
        let store = store();
        store.set_preference("tone", "brief").unwrap();
        store.set_preference("tone", "warm").unwrap();
        assert_eq!(store.preferences().unwrap()[0].value, "warm");
        assert!(store.set_preference("", "x").is_err());
        store.delete_preference("tone").unwrap();
        assert!(store.preferences().unwrap().is_empty());
        store.add_chat("first question", "first reply").unwrap();
        store.add_chat("second question", "second reply").unwrap();
        let chats = store.chats().unwrap();
        assert_eq!(chats.len(), 2);
        assert_eq!(chats[0].ask, "second question");
        store.clear_chats().unwrap();
        assert!(store.chats().unwrap().is_empty());
    }

    #[test]
    fn hindsight_queue_keeps_order_and_clears() {
        let store = store();
        assert_eq!(store.queue_count(), 0);
        store.queue_add("retain", &json!({ "items": [{ "content": "one" }] })).unwrap();
        store.queue_add("retain", &json!({ "items": [{ "content": "two" }] })).unwrap();
        let entries = store.queue_list().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].1, "retain");
        store.queue_remove(entries[0].0).unwrap();
        assert_eq!(store.queue_count(), 1);
        store.clear_queue().unwrap();
        assert_eq!(store.queue_count(), 0);
    }

    #[test]
    fn obvious_secrets_are_refused_by_memory() {
        let store = store();
        assert!(store.add_fact("My API key is sk-abcdef1234567890abcdef", "user").is_err());
        assert!(looks_sensitive("token ghp_1234567890abcdefghij1234567890"));
        assert!(looks_sensitive("a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4"));
        assert!(!looks_sensitive("The user prefers dark mode and short answers"));
        assert!(store.add_fact("The user prefers short answers", "user").is_ok());
    }

    #[test]
    fn bank_and_key_validation_refuses_bad_values() {
        assert_eq!(validate_bank(" charlie ").unwrap(), "charlie");
        assert!(validate_bank("").is_err());
        assert!(validate_bank("bad bank name").is_err());
        assert_eq!(validate_key("secret-key").unwrap(), "secret-key");
        assert!(validate_key(" ").is_err());
        assert!(validate_key("bad\nkey").is_err());
    }

    #[test]
    fn sync_items_cover_facts_chats_and_preferences() {
        let store = store();
        let fact = store.add_fact("Likes tea", "user").unwrap();
        store.add_chat("Hi", "Hello").unwrap();
        store.set_preference("style", "short").unwrap();
        let items = local_sync_items(&store).unwrap();
        assert!(items.iter().any(|(doc, content)| doc == &format!("charlie-fact-{}", fact.id) && content == "Likes tea"));
        assert!(items.iter().any(|(doc, content)| doc.contains("charlie-chat-") && content.contains("User: Hi")));
        assert!(items.iter().any(|(doc, _)| doc == "charlie-pref-style"));
    }
}
