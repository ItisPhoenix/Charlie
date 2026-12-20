//! SQLite extensions on the shared memory store: learned skills, the 7-day focus timeline and 7-day memory edit history.

use serde::Serialize;
use serde_json::Value;
use rusqlite::{params, Connection};

use super::FactView;

const RETENTION_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const MAX_TIMELINE_ROWS: usize = 5000;
const NOTES_MAX_CHARS: usize = 600;
const NOTES_MAX_LINES: usize = 4;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TimelineEntry {
    pub at_ms: u64,
    pub app: String,
    pub title: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkillView {
    pub id: i64,
    pub scope: String,
    pub goal: String,
    pub steps: Vec<Value>,
    pub notes: String,
    pub successes: u32,
    pub failures: u32,
    pub updated_ms: u64,
    pub version: u32,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MemoryHistoryEntry {
    pub id: i64,
    pub at_ms: u64,
    pub kind: String,
    pub fact_id: Option<i64>,
    pub old_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_created_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_updated_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_metadata: Option<Value>,
    pub new_text: Option<String>,
    pub document_id: Option<String>,
}

pub(crate) struct HistoryRecord<'a> {
    pub at_ms: u64,
    pub kind: &'a str,
    pub fact_id: Option<i64>,
    pub old_text: Option<&'a str>,
    pub old_source: Option<&'a str>,
    pub old_created_at: Option<u64>,
    pub old_updated_at: Option<u64>,
    pub old_tags: Option<&'a [String]>,
    pub old_metadata: Option<&'a Value>,
    pub new_text: Option<&'a str>,
    pub document_id: Option<String>,
}

pub(crate) struct StoredFact {
    pub text: String,
    pub source: String,
    pub created_at: u64,
    pub updated_at: u64,
}

pub(crate) struct UndoOutcome {
    pub restored: Option<FactView>,
    pub removed: Option<FactView>,
}

fn sanitize_line(text: &str, max_chars: usize) -> String {
    let clean = text.chars().filter(|c| !c.is_control()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    clean.chars().take(max_chars).collect()
}

fn parse_steps(raw: &str) -> Vec<Value> {
    serde_json::from_str::<Vec<Value>>(raw).unwrap_or_default()
}

fn skill_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SkillView> {
    let steps_json: String = row.get(3)?;
    let successes: i64 = row.get(5)?;
    let failures: i64 = row.get(6)?;
    let successes = successes.max(0) as u32;
    let failures = failures.max(0) as u32;
    Ok(SkillView {
        id: row.get(0)?,
        scope: row.get(1)?,
        goal: row.get(2)?,
        steps: parse_steps(&steps_json),
        notes: row.get(4)?,
        successes,
        failures,
        updated_ms: row.get::<_, i64>(7)?.max(0) as u64,
        version: row.get::<_, i64>(8)?.max(1) as u32,
        stale: failures >= 2 && successes == 0,
    })
}

pub(crate) fn init_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS timeline (
           at_ms INTEGER NOT NULL,
           app TEXT NOT NULL,
           title TEXT NOT NULL,
           kind TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS timeline_at_ms ON timeline(at_ms);
         CREATE TABLE IF NOT EXISTS skills (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           scope TEXT NOT NULL,
           goal TEXT NOT NULL,
           steps_json TEXT NOT NULL,
           notes TEXT NOT NULL DEFAULT '',
           successes INTEGER NOT NULL DEFAULT 0,
           failures INTEGER NOT NULL DEFAULT 0,
           updated_ms INTEGER NOT NULL,
           version INTEGER NOT NULL DEFAULT 1,
           UNIQUE(scope, goal)
         );
         CREATE TABLE IF NOT EXISTS memory_history (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           at_ms INTEGER NOT NULL,
           kind TEXT NOT NULL,
           fact_id INTEGER,
           old_text TEXT,
           old_source TEXT,
           old_created_at INTEGER,
           old_updated_at INTEGER,
           new_text TEXT,
           remote_doc TEXT,
           old_tags TEXT,
           old_metadata TEXT
         );
         CREATE INDEX IF NOT EXISTS memory_history_at_ms ON memory_history(at_ms);",
    )
    .map_err(|error| format!("Memory database could not be prepared: {error}"))?;
    ensure_history_columns(conn)?;
    let now = super::now_ms();
    conn.execute("DELETE FROM timeline WHERE at_ms < ?1", [now.saturating_sub(RETENTION_MS) as i64]).map_err(|error| error.to_string())?;
    conn.execute("DELETE FROM memory_history WHERE at_ms < ?1", [now.saturating_sub(RETENTION_MS) as i64]).map_err(|error| error.to_string())?;
    Ok(())
}

fn ensure_history_columns(conn: &Connection) -> Result<(), String> {
    let columns: Vec<String> = {
        let mut statement = conn.prepare("PRAGMA table_info(memory_history)").map_err(|error| error.to_string())?;
        let rows = statement.query_map([], |row| row.get::<_, String>(1)).map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())?
    };
    for column in ["old_tags", "old_metadata"] {
        if !columns.iter().any(|name| name.eq_ignore_ascii_case(column)) {
            conn.execute(&format!("ALTER TABLE memory_history ADD COLUMN {column} TEXT"), [])
                .map_err(|error| format!("Memory database could not be migrated: {error}"))?;
        }
    }
    Ok(())
}

fn append_note(notes: &str, lesson: &str) -> String {
    let lesson = sanitize_line(lesson, 200);
    if lesson.is_empty() {
        return notes.to_string();
    }
    let mut lines: Vec<String> = notes.lines().map(str::to_string).filter(|line| !line.trim().is_empty()).collect();
    lines.push(lesson);
    while lines.len() > NOTES_MAX_LINES {
        lines.remove(0);
    }
    let mut joined = lines.join("\n");
    if joined.chars().count() > NOTES_MAX_CHARS {
        joined = joined.chars().skip(joined.chars().count() - NOTES_MAX_CHARS).collect();
    }
    joined
}

impl super::Store {
    pub(crate) fn record_history(&self, record: HistoryRecord<'_>) -> Result<(), String> {
        let document_id = record.document_id.or_else(|| record.fact_id.map(|id| format!("charlie-fact-{id}")));
        let old_tags = record.old_tags.map(serde_json::to_string).transpose().map_err(|error| error.to_string())?;
        let old_metadata = record.old_metadata.map(serde_json::to_string).transpose().map_err(|error| error.to_string())?;
        self.conn
            .execute(
                "INSERT INTO memory_history (at_ms, kind, fact_id, old_text, old_source, old_created_at, old_updated_at, new_text, remote_doc, old_tags, old_metadata)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    record.at_ms as i64,
                    record.kind,
                    record.fact_id,
                    record.old_text,
                    record.old_source,
                    record.old_created_at.map(|value| value as i64),
                    record.old_updated_at.map(|value| value as i64),
                    record.new_text,
                    document_id,
                    old_tags,
                    old_metadata
                ],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub(crate) fn fact_snapshot(&self, id: i64) -> Result<Option<StoredFact>, String> {
        let mut statement = self
            .conn
            .prepare("SELECT text, source, created_at, updated_at FROM facts WHERE id = ?1")
            .map_err(|error| error.to_string())?;
        let mut rows = statement.query([id]).map_err(|error| error.to_string())?;
        let Some(row) = rows.next().map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        Ok(Some(StoredFact {
            text: row.get(0).map_err(|error| error.to_string())?,
            source: row.get(1).map_err(|error| error.to_string())?,
            created_at: row.get::<_, i64>(2).map_err(|error| error.to_string())?.max(0) as u64,
            updated_at: row.get::<_, i64>(3).map_err(|error| error.to_string())?.max(0) as u64,
        }))
    }

    pub(crate) fn purge_expired(&self, now_ms: u64) -> Result<(), String> {
        let cutoff = now_ms.saturating_sub(RETENTION_MS) as i64;
        self.conn.execute("DELETE FROM timeline WHERE at_ms < ?1", [cutoff]).map_err(|error| error.to_string())?;
        self.conn.execute("DELETE FROM memory_history WHERE at_ms < ?1", [cutoff]).map_err(|error| error.to_string())?;
        Ok(())
    }

    pub(crate) fn timeline_insert(&self, at_ms: u64, app: &str, title: &str, kind: &str) -> Result<Option<TimelineEntry>, String> {
        self.purge_expired(at_ms)?;
        let app = sanitize_line(app, 80);
        let title = sanitize_line(title, 160);
        let kind = sanitize_line(kind, 24);
        if app.is_empty() || title.is_empty() || super::looks_sensitive(&format!("{app} {title}")) {
            return Ok(None);
        }
        let mut statement = self
            .conn
            .prepare("SELECT at_ms, app, title FROM timeline ORDER BY at_ms DESC, rowid DESC LIMIT 1")
            .map_err(|error| error.to_string())?;
        let mut rows = statement.query([]).map_err(|error| error.to_string())?;
        let mut at_ms = at_ms;
        if let Some(row) = rows.next().map_err(|error| error.to_string())? {
            let last_at: i64 = row.get(0).map_err(|error| error.to_string())?;
            let last_app: String = row.get(1).map_err(|error| error.to_string())?;
            let last_title: String = row.get(2).map_err(|error| error.to_string())?;
            if last_app == app && last_title == title {
                return Ok(None);
            }
            if last_at.max(0) as u64 >= at_ms {
                at_ms = (last_at.max(0) as u64).saturating_add(1);
            }
        }
        self.conn
            .execute("INSERT INTO timeline (at_ms, app, title, kind) VALUES (?1, ?2, ?3, ?4)", params![at_ms as i64, app, title, kind])
            .map_err(|error| error.to_string())?;
        self.conn
            .execute(
                "DELETE FROM timeline WHERE rowid NOT IN (SELECT rowid FROM timeline ORDER BY at_ms DESC, rowid DESC LIMIT ?1)",
                [MAX_TIMELINE_ROWS as i64],
            )
            .map_err(|error| error.to_string())?;
        Ok(Some(TimelineEntry { at_ms, app, title, kind }))
    }

    pub(crate) fn timeline_entries(&self) -> Result<Vec<TimelineEntry>, String> {
        let mut statement = self
            .conn
            .prepare("SELECT at_ms, app, title, kind FROM timeline ORDER BY at_ms DESC, rowid DESC")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok(TimelineEntry {
                    at_ms: row.get::<_, i64>(0)?.max(0) as u64,
                    app: row.get(1)?,
                    title: row.get(2)?,
                    kind: row.get(3)?,
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())
    }

    pub(crate) fn timeline_clear(&self) -> Result<(), String> {
        self.conn.execute("DELETE FROM timeline", []).map_err(|error| error.to_string())?;
        Ok(())
    }

    pub(crate) fn timeline_sync_items(&self, limit: usize) -> Result<Vec<(String, String)>, String> {
        let entries = self.timeline_entries()?;
        let mut items: Vec<(String, String)> = entries
            .into_iter()
            .take(limit.max(1))
            .map(|entry| {
                let content = format!("Timeline: {} - {} ({}) at {} ms", entry.app, entry.title, entry.kind, entry.at_ms);
                (format!("charlie-timeline-{}", entry.at_ms), content)
            })
            .collect();
        items.reverse();
        Ok(items)
    }

    pub(crate) fn skills_all(&self, scope: Option<&str>) -> Result<Vec<SkillView>, String> {
        let mut out = Vec::new();
        if let Some(scope) = scope.map(str::trim).filter(|scope| !scope.is_empty()) {
            let mut statement = self
                .conn
                .prepare("SELECT id, scope, goal, steps_json, notes, successes, failures, updated_ms, version FROM skills WHERE scope = ?1 ORDER BY updated_ms DESC, id DESC")
                .map_err(|error| error.to_string())?;
            let rows = statement.query_map([scope], |row| skill_from_row(row)).map_err(|error| error.to_string())?;
            for row in rows {
                out.push(row.map_err(|error| error.to_string())?);
            }
        } else {
            let mut statement = self
                .conn
                .prepare("SELECT id, scope, goal, steps_json, notes, successes, failures, updated_ms, version FROM skills ORDER BY updated_ms DESC, id DESC")
                .map_err(|error| error.to_string())?;
            let rows = statement.query_map([], |row| skill_from_row(row)).map_err(|error| error.to_string())?;
            for row in rows {
                out.push(row.map_err(|error| error.to_string())?);
            }
        }
        Ok(out)
    }

    pub(crate) fn skill_get(&self, id: i64) -> Result<Option<SkillView>, String> {
        let mut statement = self
            .conn
            .prepare("SELECT id, scope, goal, steps_json, notes, successes, failures, updated_ms, version FROM skills WHERE id = ?1")
            .map_err(|error| error.to_string())?;
        let mut rows = statement.query([id]).map_err(|error| error.to_string())?;
        let Some(row) = rows.next().map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        Ok(Some(skill_from_row(row).map_err(|error| error.to_string())?))
    }

    fn skill_by_scope_goal(&self, scope: &str, goal: &str) -> Result<Option<SkillView>, String> {
        let mut statement = self
            .conn
            .prepare("SELECT id, scope, goal, steps_json, notes, successes, failures, updated_ms, version FROM skills WHERE scope = ?1 AND goal = ?2")
            .map_err(|error| error.to_string())?;
        let mut rows = statement.query(params![scope, goal]).map_err(|error| error.to_string())?;
        let Some(row) = rows.next().map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        Ok(Some(skill_from_row(row).map_err(|error| error.to_string())?))
    }

    pub(crate) fn skill_record_success(&self, scope: &str, goal: &str, steps_json: &str, at_ms: u64) -> Result<SkillView, String> {
        if let Some(existing) = self.skill_by_scope_goal(scope, goal)? {
            let existing_json = serde_json::to_string(&existing.steps).map_err(|error| error.to_string())?;
            if existing_json == steps_json {
                self.conn
                    .execute(
                        "UPDATE skills SET successes = successes + 1, failures = 0, updated_ms = ?1 WHERE id = ?2",
                        params![at_ms as i64, existing.id],
                    )
                    .map_err(|error| error.to_string())?;
            } else {
                self.conn
                    .execute(
                        "UPDATE skills SET steps_json = ?1, successes = successes + 1, failures = 0, updated_ms = ?2, version = version + 1 WHERE id = ?3",
                        params![steps_json, at_ms as i64, existing.id],
                    )
                    .map_err(|error| error.to_string())?;
            }
            return self.skill_get(existing.id)?.ok_or_else(|| "Skill disappeared while saving.".into());
        }
        self.conn
            .execute(
                "INSERT INTO skills (scope, goal, steps_json, notes, successes, failures, updated_ms, version) VALUES (?1, ?2, ?3, '', 1, 0, ?4, 1)",
                params![scope, goal, steps_json, at_ms as i64],
            )
            .map_err(|error| error.to_string())?;
        let id = self.conn.last_insert_rowid();
        self.skill_get(id)?.ok_or_else(|| "Skill disappeared while saving.".into())
    }

    pub(crate) fn skill_record_failure(&self, scope: &str, goal: &str, steps_json: Option<&str>, lesson: &str, at_ms: u64) -> Result<Option<SkillView>, String> {
        if let Some(existing) = self.skill_by_scope_goal(scope, goal)? {
            let notes = append_note(&existing.notes, lesson);
            self.conn
                .execute(
                    "UPDATE skills SET failures = failures + 1, notes = ?1, updated_ms = ?2 WHERE id = ?3",
                    params![notes, at_ms as i64, existing.id],
                )
                .map_err(|error| error.to_string())?;
            return self.skill_get(existing.id);
        }
        let Some(steps_json) = steps_json.filter(|steps| !steps.trim().is_empty()) else {
            return Ok(None);
        };
        let notes = append_note("", lesson);
        self.conn
            .execute(
                "INSERT INTO skills (scope, goal, steps_json, notes, successes, failures, updated_ms, version) VALUES (?1, ?2, ?3, ?4, 0, 1, ?5, 1)",
                params![scope, goal, steps_json, notes, at_ms as i64],
            )
            .map_err(|error| error.to_string())?;
        let id = self.conn.last_insert_rowid();
        self.skill_get(id)
    }

    pub(crate) fn skill_update(
        &self,
        id: i64,
        goal: Option<&str>,
        steps_json: Option<&str>,
        notes: Option<&str>,
        at_ms: u64,
    ) -> Result<SkillView, String> {
        let existing = self.skill_get(id)?.ok_or_else(|| "That learned skill no longer exists.".to_string())?;
        let goal = goal.unwrap_or(&existing.goal);
        let notes = notes.map(|value| sanitize_line(value, NOTES_MAX_CHARS)).unwrap_or_else(|| existing.notes.clone());
        let steps_changed = steps_json.is_some();
        let steps = steps_json.map(str::to_string).unwrap_or_else(|| serde_json::to_string(&existing.steps).unwrap_or_else(|_| "[]".into()));
        if steps_changed {
            self.conn
                .execute(
                    "UPDATE skills SET goal = ?1, steps_json = ?2, notes = ?3, successes = 0, failures = 0, updated_ms = ?4, version = version + 1 WHERE id = ?5",
                    params![goal, steps, notes, at_ms as i64, id],
                )
                .map_err(|error| error.to_string())?;
        } else {
            self.conn
                .execute(
                    "UPDATE skills SET goal = ?1, notes = ?2, updated_ms = ?3 WHERE id = ?4",
                    params![goal, notes, at_ms as i64, id],
                )
                .map_err(|error| error.to_string())?;
        }
        self.skill_get(id)?.ok_or_else(|| "That learned skill no longer exists.".into())
    }

    pub(crate) fn skill_delete(&self, id: i64) -> Result<bool, String> {
        let deleted = self.conn.execute("DELETE FROM skills WHERE id = ?1", [id]).map_err(|error| error.to_string())?;
        Ok(deleted > 0)
    }

    pub(crate) fn history_list(&self, now_ms: u64) -> Result<Vec<MemoryHistoryEntry>, String> {
        self.purge_expired(now_ms)?;
        let mut statement = self
            .conn
            .prepare("SELECT id, at_ms, kind, fact_id, old_text, old_source, old_created_at, old_updated_at, new_text, remote_doc, old_tags, old_metadata FROM memory_history ORDER BY id DESC")
            .map_err(|error| error.to_string())?;
        let rows = statement
            .query_map([], |row| {
                let old_tags: Option<String> = row.get(10)?;
                let old_metadata: Option<String> = row.get(11)?;
                Ok(MemoryHistoryEntry {
                    id: row.get(0)?,
                    at_ms: row.get::<_, i64>(1)?.max(0) as u64,
                    kind: row.get(2)?,
                    fact_id: row.get(3)?,
                    old_text: row.get(4)?,
                    old_source: row.get(5)?,
                    old_created_at: row.get::<_, Option<i64>>(6)?.map(|value| value.max(0) as u64),
                    old_updated_at: row.get::<_, Option<i64>>(7)?.map(|value| value.max(0) as u64),
                    new_text: row.get(8)?,
                    document_id: row.get(9)?,
                    old_tags: old_tags.and_then(|value| serde_json::from_str(&value).ok()),
                    old_metadata: old_metadata.and_then(|value| serde_json::from_str(&value).ok()),
                })
            })
            .map_err(|error| error.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|error| error.to_string())
    }

    pub(crate) fn history_take_latest(&self, now_ms: u64) -> Result<Option<MemoryHistoryEntry>, String> {
        self.purge_expired(now_ms)?;
        let entries = self.history_list(now_ms)?;
        let Some(entry) = entries.into_iter().next() else {
            return Ok(None);
        };
        self.conn.execute("DELETE FROM memory_history WHERE id = ?1", [entry.id]).map_err(|error| error.to_string())?;
        Ok(Some(entry))
    }

    pub(crate) fn apply_history(&self, entry: &MemoryHistoryEntry) -> Result<UndoOutcome, String> {
        let mut restored = None;
        let mut removed = None;
        match entry.kind.as_str() {
            "add" => {
                if let Some(id) = entry.fact_id {
                    if let Some(fact) = self.fact_snapshot(id)? {
                        self.conn.execute("DELETE FROM facts WHERE id = ?1", [id]).map_err(|error| error.to_string())?;
                        removed = Some(FactView { id, text: fact.text, source: fact.source, updated_at: fact.updated_at });
                    }
                }
            }
            "edit" | "delete" => {
                if let (Some(id), Some(text)) = (entry.fact_id, entry.old_text.as_deref()) {
                    let source = entry.old_source.clone().unwrap_or_else(|| "user".into());
                    let created = entry.old_created_at.unwrap_or(entry.at_ms);
                    let updated = entry.old_updated_at.unwrap_or(entry.at_ms);
                    let embedding = super::encode_embedding(&super::embed(text));
                    self.conn
                        .execute(
                            "INSERT INTO facts (id, text, source, created_at, updated_at, embedding) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                             ON CONFLICT(id) DO UPDATE SET text = excluded.text, source = excluded.source, updated_at = excluded.updated_at, embedding = excluded.embedding",
                            params![id, text, source, created as i64, updated as i64, embedding],
                        )
                        .map_err(|error| error.to_string())?;
                    restored = Some(FactView { id, text: text.to_string(), source, updated_at: updated });
                }
            }
            _ => {}
        }
        Ok(UndoOutcome { restored, removed })
    }
}

/// Records a timeline sample unless it duplicates the previous entry; mirrors it to Hindsight when connected.
pub(crate) fn timeline_record(at_ms: u64, app: &str, title: &str, kind: &str) -> Result<bool, String> {
    let entry = super::with_store(|store| store.timeline_insert(at_ms, app, title, kind))?;
    if let Some(entry) = entry {
        super::hindsight::mirror_timeline(&entry);
        return Ok(true);
    }
    Ok(false)
}

pub(crate) fn timeline_entries(now_ms: u64) -> Result<Vec<TimelineEntry>, String> {
    super::with_store(|store| {
        store.purge_expired(now_ms)?;
        store.timeline_entries()
    })
}

pub(crate) fn timeline_clear() -> Result<(), String> {
    super::with_store(|store| store.timeline_clear())
}

fn one_line(text: &str) -> String {
    let clean = text.chars().filter(|c| !c.is_control()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    clean.chars().take(160).collect()
}

pub(crate) fn parse_fact_id(id: &str) -> Option<i64> {
    let trimmed = id.trim().trim_start_matches('#');
    let numeric = trimmed
        .strip_prefix("charlie-fact-")
        .or_else(|| trimmed.strip_prefix("fact-"))
        .or_else(|| trimmed.strip_prefix("fact:"))
        .unwrap_or(trimmed);
    numeric.parse::<i64>().ok().filter(|id| *id > 0)
}

type RemoteDocument = (super::hindsight::HindsightConfig, String, super::hindsight::FetchedDocument);

async fn fetch_remote_document(id: &str) -> Result<RemoteDocument, String> {
    let config = super::hindsight::load_hindsight().ok_or("No memory matches that id.")?;
    let document_id = super::hindsight::validate_path_segment(id).map_err(|_| "No memory matches that id.".to_string())?;
    let old = super::hindsight::fetch_hindsight_document(&config, &document_id).await?.ok_or("No memory matches that id.")?;
    Ok((config, document_id, old))
}

pub(super) fn record_remote_history(store: &super::Store, kind: &str, old: &super::hindsight::FetchedDocument, new_text: Option<&str>, document_id: &str) -> Result<(), String> {
    store.record_history(HistoryRecord {
        at_ms: super::now_ms(),
        kind,
        fact_id: None,
        old_text: Some(&old.text),
        old_source: None,
        old_created_at: None,
        old_updated_at: None,
        old_tags: Some(&old.tags),
        old_metadata: old.metadata.as_ref(),
        new_text,
        document_id: Some(document_id.to_string()),
    })
}

pub(crate) async fn assist_edit_memory(id: &str, text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 4000 {
        return Err("A fact must be 1 to 4000 characters.".into());
    }
    if super::looks_sensitive(text) {
        return Err("Fact not stored: it appears to contain sensitive material.".into());
    }
    if let Some(fact_id) = parse_fact_id(id) {
        let before = super::with_store_blocking(move |store| store.fact(fact_id)).await?.ok_or("That memory no longer exists.")?;
        let update_text = text.to_string();
        super::with_store_blocking(move |store| store.update_fact(fact_id, &update_text)).await?;
        if let Some(config) = super::hindsight::load_hindsight() {
            let extra = vec!["kind:fact".to_string()];
            super::hindsight::retain_document(&config, &format!("charlie-fact-{fact_id}"), text, &extra).await;
        }
        return Ok(format!("Edited memory #{fact_id} from \"{}\" to \"{}\".", one_line(&before.text), one_line(text)));
    }
    let (config, document_id, old) = fetch_remote_document(id).await?;
    let old_for_history = old.clone();
    let text_for_history = text.to_string();
    let document_for_history = document_id.clone();
    super::with_store_blocking(move |store| record_remote_history(store, "edit", &old_for_history, Some(&text_for_history), &document_for_history)).await?;
    super::hindsight::retain_document_exact(&config, &document_id, text, &old.tags, old.metadata.as_ref()).await;
    Ok(format!("Edited memory \"{}\" to \"{}\".", one_line(&old.text), one_line(text)))
}

pub(crate) async fn assist_forget_memory(id: Option<&str>, text: Option<&str>) -> Result<String, String> {
    if let Some(id) = id {
        if let Some(fact_id) = parse_fact_id(id) {
            let fact = super::with_store_blocking(move |store| store.fact(fact_id)).await?.ok_or("That memory no longer exists.")?;
            super::with_store_blocking(move |store| store.delete_fact(fact_id)).await?;
            super::hindsight::mirror_delete_now(&format!("charlie-fact-{fact_id}")).await;
            return Ok(format!("Forgot memory #{fact_id}: \"{}\".", one_line(&fact.text)));
        }
        let (config, document_id, old) = fetch_remote_document(id).await?;
        let old_for_history = old.clone();
        let document_for_history = document_id.clone();
        super::with_store_blocking(move |store| record_remote_history(store, "delete", &old_for_history, None, &document_for_history)).await?;
        super::hindsight::delete_document_now(&config, &document_id).await;
        return Ok(format!("Forgot memory: \"{}\".", one_line(&old.text)));
    }
    let Some(needle) = text.map(str::trim).filter(|value| !value.is_empty()) else {
        return Err("forget needs an id or text to match.".into());
    };
    let needle_owned = needle.to_string();
    if let Some(fact) = super::with_store_blocking(move |store| store.find_fact(&needle_owned)).await? {
        super::with_store_blocking(move |store| store.delete_fact(fact.id)).await?;
        super::hindsight::mirror_delete_now(&format!("charlie-fact-{}", fact.id)).await;
        return Ok(format!("Forgot memory #{}: \"{}\".", fact.id, one_line(&fact.text)));
    }
    if let Some(config) = super::hindsight::load_hindsight() {
        if let Some((document_id, old)) = super::hindsight::find_hindsight_document(&config, needle).await? {
            let old_for_history = old.clone();
            let document_for_history = document_id.clone();
            super::with_store_blocking(move |store| record_remote_history(store, "delete", &old_for_history, None, &document_for_history)).await?;
            super::hindsight::delete_document_now(&config, &document_id).await;
            return Ok(format!("Forgot memory: \"{}\".", one_line(&old.text)));
        }
    }
    Err(format!("No remembered fact matches \"{}\".", one_line(needle)))
}

pub(super) async fn restore_history_document_with(config: &super::hindsight::HindsightConfig, entry: &MemoryHistoryEntry, document_id: &str, restored: &str) {
    if let Some(tags) = entry.old_tags.as_ref() {
        super::hindsight::retain_document_exact(config, document_id, restored, tags, entry.old_metadata.as_ref()).await;
    } else {
        let extra: Vec<String> = super::hindsight::kind_tag_for_document(document_id).map(|tag| vec![tag.to_string()]).unwrap_or_default();
        super::hindsight::retain_document(config, document_id, restored, &extra).await;
    }
}

async fn restore_history_document(entry: &MemoryHistoryEntry, document_id: &str, restored: &str) {
    if let Some(config) = super::hindsight::load_hindsight() {
        restore_history_document_with(&config, entry, document_id, restored).await;
    }
}

pub(crate) async fn assist_undo_memory() -> Result<String, String> {
    let now = super::now_ms();
    let Some(entry) = super::with_store_blocking(move |store| store.history_take_latest(now)).await? else {
        return Ok("Nothing to undo.".into());
    };
    let entry_for_apply = entry.clone();
    let outcome = super::with_store_blocking(move |store| store.apply_history(&entry_for_apply)).await?;
    let document_id = entry.document_id.clone().or_else(|| entry.fact_id.map(|id| format!("charlie-fact-{id}")));
    match entry.kind.as_str() {
        "add" => {
            if let Some(document_id) = document_id.as_deref() {
                super::hindsight::mirror_delete_now(document_id).await;
            }
            let removed = entry.new_text.clone().or_else(|| outcome.removed.map(|fact| fact.text)).unwrap_or_default();
            Ok(format!("Undid memory add: removed \"{}\".", one_line(&removed)))
        }
        "edit" => {
            let restored = entry.old_text.clone().or_else(|| outcome.restored.map(|fact| fact.text)).unwrap_or_default();
            if let Some(document_id) = document_id.as_deref() {
                restore_history_document(&entry, document_id, &restored).await;
            }
            Ok(format!("Undid memory edit: restored \"{}\".", one_line(&restored)))
        }
        "delete" => {
            let restored = entry.old_text.clone().or_else(|| outcome.restored.map(|fact| fact.text)).unwrap_or_default();
            if let Some(document_id) = document_id.as_deref() {
                restore_history_document(&entry, document_id, &restored).await;
            }
            Ok(format!("Undid memory forget: restored \"{}\".", one_line(&restored)))
        }
        _ => Ok("Undid memory change.".into()),
    }
}

#[tauri::command]
pub fn memory_history_list() -> Result<Vec<MemoryHistoryEntry>, String> {
    memory_history_list_entries(super::now_ms())
}

pub(crate) fn memory_history_list_entries(now_ms: u64) -> Result<Vec<MemoryHistoryEntry>, String> {
    super::with_store(|store| store.history_list(now_ms))
}

/// True while a recent memory change can be restored with "undo that".
pub(crate) fn has_recent_undo() -> bool {
    memory_history_list_entries(super::now_ms()).is_ok_and(|entries| !entries.is_empty())
}

#[tauri::command]
pub async fn memory_history_undo() -> Result<String, String> {
    assist_undo_memory().await
}

pub(crate) fn skills_list(scope: Option<&str>) -> Result<Vec<SkillView>, String> {
    super::with_store(|store| store.skills_all(scope))
}

pub(crate) fn skill_record_success(scope: &str, goal: &str, steps_json: &str, at_ms: u64) -> Result<SkillView, String> {
    let skill = super::with_store(|store| store.skill_record_success(scope, goal, steps_json, at_ms))?;
    super::hindsight::mirror_skill_in_background(&skill);
    Ok(skill)
}

pub(crate) fn skill_record_failure(scope: &str, goal: &str, steps_json: Option<&str>, lesson: &str, at_ms: u64) -> Result<Option<SkillView>, String> {
    let skill = super::with_store(|store| store.skill_record_failure(scope, goal, steps_json, lesson, at_ms))?;
    if let Some(skill) = &skill {
        super::hindsight::mirror_skill_in_background(skill);
    }
    Ok(skill)
}

pub(crate) fn skill_update(id: i64, goal: Option<&str>, steps_json: Option<&str>, notes: Option<&str>, at_ms: u64) -> Result<SkillView, String> {
    let skill = super::with_store(|store| store.skill_update(id, goal, steps_json, notes, at_ms))?;
    super::hindsight::mirror_skill_in_background(&skill);
    Ok(skill)
}

pub(crate) fn skill_delete(id: i64) -> Result<bool, String> {
    let deleted = super::with_store(|store| store.skill_delete(id))?;
    if deleted {
        super::hindsight::mirror_delete_in_background(format!("charlie-skill-{id}"));
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store() -> super::super::Store {
        super::super::Store::in_memory().expect("memory store")
    }

    #[test]
    fn skills_merge_successes_record_failures_lessons_and_mark_stale() {
        let store = store();
        let first = serde_json::to_string(&vec![json!({"action":"click","name":"Save"})]).unwrap();
        let created = store.skill_record_success("board.test", "save board", &first, 100).unwrap();
        assert_eq!((created.successes, created.failures, created.version, created.stale), (1, 0, 1, false));
        let repeated = store.skill_record_success("board.test", "save board", &first, 110).unwrap();
        assert_eq!((repeated.successes, repeated.failures, repeated.version), (2, 0, 1));
        let better = serde_json::to_string(&vec![json!({"action":"key","keys":["ctrl","s"]})]).unwrap();
        let corrected = store.skill_record_success("board.test", "save board", &better, 120).unwrap();
        assert_eq!((corrected.id, corrected.successes, corrected.version), (created.id, 3, 2));
        assert!(corrected.steps.iter().any(|step| step["action"] == "key"));
        let one_fail = store.skill_record_failure("board.test", "save board", None, "changed_elsewhere: wrong target", 130).unwrap().unwrap();
        assert_eq!((one_fail.failures, one_fail.successes, one_fail.stale), (1, 3, false));
        assert!(one_fail.notes.contains("changed_elsewhere"), "{}", one_fail.notes);
        let two_fail = store.skill_record_failure("board.test", "save board", None, "no_change", 140).unwrap().unwrap();
        assert_eq!(two_fail.failures, 2);
        assert!(!two_fail.stale, "a skill with successes is not stale");
        assert!(two_fail.notes.contains("no_change"), "{}", two_fail.notes);

        let fresh_fail = store.skill_record_failure("other.test", "try once", Some(&first), "target_lost", 150).unwrap().unwrap();
        assert_eq!((fresh_fail.successes, fresh_fail.failures, fresh_fail.stale), (0, 1, false));
        let stale = store.skill_record_failure("other.test", "try once", Some(&first), "target_lost again", 160).unwrap().unwrap();
        assert_eq!((stale.successes, stale.failures, stale.stale), (0, 2, true));
        assert!(store.skill_record_failure("unknown.test", "nothing", None, "x", 1).unwrap().is_none());

        let edited = store.skill_update(stale.id, Some("try better"), Some(&better), Some("manual note"), 170).unwrap();
        assert_eq!((edited.version, edited.successes, edited.failures, edited.stale), (2, 0, 0, false));
        assert_eq!(edited.goal, "try better");
        assert_eq!(store.skills_all(Some("board.test")).unwrap().len(), 1);
        assert!(store.skill_delete(stale.id).unwrap());
        assert!(!store.skill_delete(stale.id).unwrap());
    }

    #[test]
    fn verified_act_plan_on_new_site_saves_skill_and_next_similar_request_recalls_it() {
        let store = store();
        let scope = crate::learning::derive_scope("charlie-demo.exe", "Demo Board", Some("https://board.demo.test/whiteboard/1"));
        assert_eq!(scope, "board.demo.test", "scope derives from the runtime address");
        let steps = vec![
            json!({"action": "click", "name": "New board"}),
            json!({"action": "type", "name": "Title", "text": "Sprint plan"}),
            json!({"action": "key", "keys": ["ctrl", "s"]}),
        ];
        let goal = "Create a board called Sprint plan";
        crate::learning::record_act_result_with(
            &scope,
            goal,
            &steps,
            Some(crate::act::VerifyOutcome::Changed),
            false,
            "Step 1 clicked New board.",
            |scope, goal, steps_json| store.skill_record_success(scope, goal, steps_json, 100).is_ok(),
        );
        let saved = store.skills_all(Some(&scope)).unwrap();
        assert_eq!(saved.len(), 1, "{saved:?}");
        assert_eq!((saved[0].goal.as_str(), saved[0].successes), ("create a board called sprint plan", 1));
        let recalled = crate::learning::rank_skills(&scope, Some("create a board called sprint plan again"), saved, 3);
        assert_eq!(recalled.len(), 1, "{recalled:?}");
        let prompt = crate::learning::render_skills(&scope, &recalled);
        assert!(prompt.starts_with("Learned in board.demo.test: create a board called sprint plan -> "), "{prompt}");
        assert!(prompt.contains("\"action\":\"click\"") && prompt.contains("\"action\":\"type\"") && prompt.contains("Sprint plan"), "{prompt}");
    }

    #[test]
    fn timeline_dedupes_consecutive_focus_and_purges_older_than_seven_days() {
        let store = store();
        let day = 86_400_000u64;
        let start = 1_800_000_000_000u64;
        assert!(store.timeline_insert(start, "editor", "notes.txt", "focus").unwrap().is_some());
        assert!(store.timeline_insert(start + 10, "editor", "notes.txt", "focus").unwrap().is_none(), "consecutive duplicate skipped");
        assert!(store.timeline_insert(start + 15, "editor", "my password is hunter2", "focus").unwrap().is_none(), "sensitive titles never enter memory");
        assert!(store.timeline_insert(start + 20, "browser", "docs", "focus").unwrap().is_some());
        assert!(store.timeline_insert(start + 30, "browser", "docs", "focus").unwrap().is_none());
        assert_eq!(store.timeline_entries().unwrap().len(), 2);
        let future = start + 8 * day;
        let entry = store.timeline_insert(future, "other", "page", "focus").unwrap().unwrap();
        let remaining = store.timeline_entries().unwrap();
        assert_eq!(remaining.len(), 1, "older than seven days purged");
        assert_eq!(remaining[0].at_ms, entry.at_ms);
        store.timeline_clear().unwrap();
        assert!(store.timeline_entries().unwrap().is_empty());
    }

    #[test]
    fn timeline_keeps_only_the_newest_capped_rows() {
        let store = store();
        let start = 1_800_000_000_000u64;
        for index in 0..(MAX_TIMELINE_ROWS + 5) {
            let title = format!("page-{index}");
            store.timeline_insert(start + index as u64, "browser", &title, "focus").unwrap();
        }
        let entries = store.timeline_entries().unwrap();
        assert_eq!(entries.len(), MAX_TIMELINE_ROWS);
        assert_eq!(entries[0].title, format!("page-{}", MAX_TIMELINE_ROWS + 4));
        assert!(entries.iter().all(|entry| entry.title != "page-0"), "oldest rows were trimmed");
    }

    #[test]
    fn memory_edit_delete_and_add_history_restore_each_version() {
        let store = store();
        let now = super::super::now_ms();
        let fact = store.add_fact("Favorite color is blue", "user").unwrap();
        let edited = store.history_take_latest(now).unwrap().unwrap();
        assert_eq!((edited.kind.as_str(), edited.fact_id, edited.new_text.as_deref()), ("add", Some(fact.id), Some("Favorite color is blue")));
        let undone_add = store.apply_history(&edited).unwrap();
        assert!(undone_add.removed.is_some());
        assert!(store.facts().unwrap().is_empty(), "undo add removes the fact");

        let fact = store.add_fact("Favorite color is blue", "user").unwrap();
        store.update_fact(fact.id, "Favorite color is green").unwrap();
        let edit = store.history_take_latest(now).unwrap().unwrap();
        assert_eq!((edit.kind.as_str(), edit.old_text.as_deref(), edit.new_text.as_deref()), ("edit", Some("Favorite color is blue"), Some("Favorite color is green")));
        let restored = store.apply_history(&edit).unwrap();
        assert_eq!(restored.restored.unwrap().text, "Favorite color is blue");
        assert_eq!(store.facts().unwrap()[0].text, "Favorite color is blue", "undo edit restores old text");

        store.delete_fact(fact.id).unwrap();
        let deleted = store.history_take_latest(now).unwrap().unwrap();
        assert_eq!((deleted.kind.as_str(), deleted.fact_id, deleted.old_text.as_deref()), ("delete", Some(fact.id), Some("Favorite color is blue")));
        let restored = store.apply_history(&deleted).unwrap();
        assert_eq!(restored.restored.unwrap().id, fact.id);
        let facts = store.facts().unwrap();
        assert_eq!((facts.len(), facts[0].id, facts[0].text.as_str()), (1, fact.id, "Favorite color is blue"));

        let searched = store.find_fact("green").unwrap();
        assert!(searched.is_none(), "text was restored to blue");
        assert_eq!(store.find_fact("blue").unwrap().unwrap().id, fact.id);
    }

    #[test]
    fn memory_history_keeps_only_seven_days() {
        let store = store();
        let now = super::super::now_ms();
        let old = now.saturating_sub(8 * 86_400_000);
        store
            .record_history(HistoryRecord {
                at_ms: old,
                kind: "add",
                fact_id: None,
                old_text: None,
                old_source: None,
                old_created_at: None,
                old_updated_at: None,
                old_tags: None,
                old_metadata: None,
                new_text: Some("old"),
                document_id: None,
            })
            .unwrap();
        assert!(store.history_list(now).unwrap().is_empty(), "history older than 7 days purged");
        store
            .record_history(HistoryRecord {
                at_ms: now,
                kind: "add",
                fact_id: None,
                old_text: None,
                old_source: None,
                old_created_at: None,
                old_updated_at: None,
                old_tags: None,
                old_metadata: None,
                new_text: Some("recent"),
                document_id: None,
            })
            .unwrap();
        assert_eq!(store.history_list(now).unwrap().len(), 1);
    }
}
