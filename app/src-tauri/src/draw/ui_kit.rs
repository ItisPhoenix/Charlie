//! Live UI kit schema shared by Gemini Live (`ui` tool) and Classic (`"ui"` reply lines).
//! The model sends only typed `{op, id, component, data}` ops; local generators render them.

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const MAX_UI_OPS: usize = 8;
pub const MAX_UI_ID_CHARS: usize = 40;
pub const MAX_UI_TITLE_CHARS: usize = 80;
pub const MAX_UI_TEXT_CHARS: usize = 4000;
pub const MAX_UI_BULLETS: usize = 12;
pub const MAX_UI_BULLET_CHARS: usize = 240;
pub const MAX_UI_ROWS: usize = 12;
pub const MAX_UI_ROW_CHARS: usize = 160;
pub const MAX_UI_CHART_POINTS: usize = 200;
pub const MAX_UI_CHART_LABEL_CHARS: usize = 48;
pub const MAX_UI_STEPS: usize = 20;
pub const MAX_UI_STEP_CHARS: usize = 220;
pub const MAX_UI_SOURCES: usize = 4;
pub const MAX_UI_SOURCE_CHARS: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiComponent {
    Note,
    Card,
    Chart,
    Steps,
    Object3d,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiOpKind {
    Create,
    Update,
    Append,
    #[serde(alias = "close")]
    Remove,
    Focus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawUiOp {
    pub op: UiOpKind,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub component: Option<UiComponent>,
    #[serde(default)]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ValidatedUiOp {
    pub op: UiOpKind,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<UiComponent>,
    pub data: Value,
}

fn clip(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

fn string_field(data: &Value, field: &str, max: usize, label: &str) -> Result<Option<String>, String> {
    match data.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(clip(value, max))),
        Some(_) => Err(format!("{label} {field} must be text.")),
    }
}

fn bool_field(data: &Value, field: &str, label: &str) -> Result<Option<bool>, String> {
    match data.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(format!("{label} {field} must be true or false.")),
    }
}

fn string_list(value: Option<&Value>, field: &str, max_items: usize, max_chars: usize, label: &str) -> Result<Option<Vec<String>>, String> {
    let Some(value) = value else { return Ok(None) };
    if value.is_null() {
        return Ok(None);
    }
    let Some(items) = value.as_array() else {
        return Err(format!("{label} {field} must be a list of strings."));
    };
    if items.len() > max_items {
        return Err(format!("{label} {field} has too many items (max {max_items})."));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str() else {
            return Err(format!("{label} {field} must be a list of strings."));
        };
        let clean = clip(text, max_chars);
        if !clean.is_empty() {
            out.push(clean);
        }
    }
    Ok(Some(out))
}

fn checklist(value: Option<&Value>, label: &str) -> Result<Option<Vec<Value>>, String> {
    let Some(value) = value else { return Ok(None) };
    if value.is_null() {
        return Ok(None);
    }
    let Some(items) = value.as_array() else {
        return Err(format!("{label} checklist must be a list."));
    };
    if items.len() > MAX_UI_BULLETS {
        return Err(format!("{label} checklist has too many items (max {MAX_UI_BULLETS})."));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let (text, done) = match item {
            Value::String(text) => (clip(text, MAX_UI_BULLET_CHARS), false),
            Value::Object(_) => {
                let Some(text) = item.get("text").and_then(Value::as_str) else {
                    return Err(format!("{label} checklist item needs text."));
                };
                let done = match item.get("done") {
                    None | Some(Value::Null) => false,
                    Some(Value::Bool(done)) => *done,
                    Some(_) => return Err(format!("{label} checklist done must be true or false.")),
                };
                (clip(text, MAX_UI_BULLET_CHARS), done)
            }
            _ => return Err(format!("{label} checklist items must be text or {{text, done}}.")),
        };
        if !text.is_empty() {
            out.push(json!({ "text": text, "done": done }));
        }
    }
    Ok(Some(out))
}

fn data_object(data: &Value, label: &str) -> Result<(), String> {
    if data.is_object() {
        Ok(())
    } else {
        Err(format!("{label} needs an object."))
    }
}

fn normalize_note(data: &Value, append: bool) -> Result<Value, String> {
    const LABEL: &str = "Note";
    data_object(data, LABEL)?;
    // Note bullets/checklists are text arrays; checklist entries may be strings or {text, done}.
    let mut out = serde_json::Map::new();
    if let Some(title) = string_field(data, "title", MAX_UI_TITLE_CHARS, LABEL)? {
        out.insert("title".into(), json!(title));
    }
    if let Some(text) = string_field(data, "text", MAX_UI_TEXT_CHARS, LABEL)? {
        if !text.is_empty() {
            out.insert("text".into(), json!(text));
        }
    }
    if let Some(bullets) = string_list(data.get("bullets"), "bullets", MAX_UI_BULLETS, MAX_UI_BULLET_CHARS, LABEL)? {
        out.insert("bullets".into(), json!(bullets));
    }
    if let Some(items) = checklist(data.get("checklist"), LABEL)? {
        out.insert("checklist".into(), json!(items));
    }
    if let Some(pinned) = bool_field(data, "pinned", LABEL)? {
        out.insert("pinned".into(), json!(pinned));
    }
    if append {
        let has_content = out.get("text").is_some_and(|value| value.as_str().is_some_and(|text| !text.is_empty()))
            || out.get("bullets").is_some_and(|value| value.as_array().is_some_and(|items| !items.is_empty()))
            || out.get("checklist").is_some_and(|value| value.as_array().is_some_and(|items| !items.is_empty()));
        if !has_content {
            return Err("Note append needs text or list items.".into());
        }
        out.remove("title");
        out.remove("pinned");
    }
    if out.is_empty() {
        return Err("Note needs a title or text.".into());
    }
    Ok(Value::Object(out))
}

fn normalize_card(data: &Value) -> Result<Value, String> {
    const LABEL: &str = "Card";
    data_object(data, LABEL)?;
    let mut out = serde_json::Map::new();
    if let Some(title) = string_field(data, "title", MAX_UI_TITLE_CHARS, LABEL)? {
        out.insert("title".into(), json!(title));
    }
    if let Some(text) = string_field(data, "text", MAX_UI_TEXT_CHARS, LABEL)? {
        if !text.is_empty() {
            out.insert("text".into(), json!(text));
        }
    }
    if let Some(bullets) = string_list(data.get("bullets"), "bullets", MAX_UI_BULLETS, MAX_UI_BULLET_CHARS, LABEL)? {
        out.insert("bullets".into(), json!(bullets));
    }
    if let Some(rows) = data.get("rows").filter(|value| !value.is_null()) {
        let Some(items) = rows.as_array() else {
            return Err("Card rows must be a list of {label, value}.".into());
        };
        if items.len() > MAX_UI_ROWS {
            return Err(format!("Card rows has too many items (max {MAX_UI_ROWS})."));
        }
        let mut clean = Vec::new();
        for item in items {
            let Some(object) = item.as_object() else {
                return Err("Card rows must be a list of {label, value}.".into());
            };
            let label = object.get("label").or_else(|| object.get("key")).and_then(Value::as_str).map(|text| clip(text, MAX_UI_ROW_CHARS)).unwrap_or_default();
            let value = object.get("value").and_then(Value::as_str).map(|text| clip(text, MAX_UI_ROW_CHARS)).unwrap_or_default();
            if !label.is_empty() || !value.is_empty() {
                clean.push(json!({ "label": label, "value": value }));
            }
        }
        out.insert("rows".into(), json!(clean));
    }
    if let Some(image) = data.get("image").filter(|value| !value.is_null()) {
        let Some(object) = image.as_object() else {
            return Err("Card image must be {x, y, w, h}.".into());
        };
        let number = |field: &str| -> Result<f64, String> {
            let value = object.get(field).and_then(Value::as_f64).ok_or_else(|| format!("Card image needs numeric {field}."))?;
            if !value.is_finite() {
                return Err(format!("Card image {field} must be a finite number."));
            }
            if value.abs() > 1_000_000.0 {
                return Err(format!("Card image {field} is too large."));
            }
            Ok(value)
        };
        let (x, y, w, h) = (number("x")?, number("y")?, number("w")?, number("h")?);
        if w <= 0.0 || h <= 0.0 {
            return Err("Card image needs positive width and height.".into());
        }
        out.insert(
            "image".into(),
            json!({
                "x": x.clamp(0.0, crate::draw::draw_ops::CANVAS_WIDTH - 1.0),
                "y": y.clamp(0.0, crate::draw::draw_ops::CANVAS_HEIGHT - 1.0),
                "w": w.clamp(1.0, crate::draw::draw_ops::CANVAS_WIDTH),
                "h": h.clamp(1.0, crate::draw::draw_ops::CANVAS_HEIGHT),
            }),
        );
    }
    if let Some(sources) = string_list(data.get("sources"), "sources", MAX_UI_SOURCES, MAX_UI_SOURCE_CHARS, LABEL)? {
        out.insert("sources".into(), json!(sources));
    }
    if out.is_empty() {
        return Err("Card needs a title or text.".into());
    }
    Ok(Value::Object(out))
}

fn normalize_chart(data: &Value, append: bool) -> Result<Value, String> {
    const LABEL: &str = "Chart";
    data_object(data, LABEL)?;
    let mut out = serde_json::Map::new();
    if let Some(kind) = data.get("kind") {
        if !kind.is_null() {
            let Some(kind) = kind.as_str() else {
                return Err("Chart kind must be bar, line, pie, donut or area.".into());
            };
            if !matches!(kind, "bar" | "line" | "pie" | "donut" | "area") {
                return Err("Chart kind must be bar, line, pie, donut or area.".into());
            }
            out.insert("kind".into(), json!(kind));
        }
    }
    if let Some(title) = string_field(data, "title", MAX_UI_TITLE_CHARS, LABEL)? {
        out.insert("title".into(), json!(title));
    }
    if let Some(units) = string_field(data, "units", 16, LABEL)? {
        out.insert("units".into(), json!(units));
    }
    if let Some(values) = data.get("labels").filter(|value| !value.is_null()) {
        let Some(items) = values.as_array() else {
            return Err("Chart labels must be a list of text.".into());
        };
        if items.len() > MAX_UI_CHART_POINTS {
            return Err(format!("Chart has too many points (max {MAX_UI_CHART_POINTS})."));
        }
        let mut clean = Vec::with_capacity(items.len());
        for item in items {
            let text = match item {
                Value::String(text) => text.as_str(),
                Value::Object(_) => item.get("text").and_then(Value::as_str).ok_or("Chart labels must be text.")?,
                _ => return Err("Chart labels must be text.".into()),
            };
            clean.push(clip(text, MAX_UI_CHART_LABEL_CHARS));
        }
        out.insert("labels".into(), json!(clean));
    }
    if let Some(values) = data.get("values") {
        if !values.is_null() {
            let Some(items) = values.as_array() else {
                return Err("Chart values must be a list of numbers.".into());
            };
            if items.len() > MAX_UI_CHART_POINTS {
                return Err(format!("Chart has too many points (max {MAX_UI_CHART_POINTS})."));
            }
            if items.is_empty() && !append {
                return Err("Chart needs values.".into());
            }
            let mut clean = Vec::with_capacity(items.len());
            for item in items {
                let Some(value) = item.as_f64() else {
                    return Err("Chart values must be a list of numbers.".into());
                };
                if !value.is_finite() {
                    return Err("Chart values must be finite numbers.".into());
                }
                if value.abs() > 1e12 {
                    return Err("Chart value is too large.".into());
                }
                clean.push(json!(value));
            }
            out.insert("values".into(), json!(clean));
        }
    }
    if let Some(sources) = string_list(data.get("sources"), "sources", MAX_UI_SOURCES, MAX_UI_SOURCE_CHARS, LABEL)? {
        out.insert("sources".into(), json!(sources));
    }
    if append {
        let has_points = out.get("values").and_then(Value::as_array).is_some_and(|items| !items.is_empty())
            || out.get("labels").and_then(Value::as_array).is_some_and(|items| !items.is_empty());
        if !has_points {
            return Err("Chart append needs labels or values.".into());
        }
        out.remove("kind");
        out.remove("title");
        out.remove("units");
    } else if out.get("values").and_then(Value::as_array).is_none_or(|items| items.is_empty()) {
        return Err("Chart needs values.".into());
    }
    Ok(Value::Object(out))
}

fn normalize_steps(data: &Value, append: bool) -> Result<Value, String> {
    const LABEL: &str = "Steps";
    data_object(data, LABEL)?;
    let mut out = serde_json::Map::new();
    if let Some(title) = string_field(data, "title", MAX_UI_TITLE_CHARS, LABEL)? {
        if !append {
            out.insert("title".into(), json!(title));
        }
    }
    if let Some(items) = data.get("steps").filter(|value| !value.is_null()) {
        let Some(items) = items.as_array() else {
            return Err("Steps steps must be a list.".into());
        };
        if items.len() > MAX_UI_STEPS {
            return Err(format!("Steps has too many steps (max {MAX_UI_STEPS})."));
        }
        let mut clean = Vec::with_capacity(items.len());
        for item in items {
            let (text, detail) = match item {
                Value::String(text) => (clip(text, MAX_UI_STEP_CHARS), String::new()),
                Value::Object(_) => {
                    let Some(text) = item.get("text").and_then(Value::as_str) else {
                        return Err("Steps step needs text.".into());
                    };
                    let detail = match item.get("detail") {
                        None | Some(Value::Null) => String::new(),
                        Some(Value::String(text)) => clip(text, MAX_UI_STEP_CHARS),
                        Some(_) => return Err("Steps step detail must be text.".into()),
                    };
                    (clip(text, MAX_UI_STEP_CHARS), detail)
                }
                _ => return Err("Steps steps must be text or {text, detail}.".into()),
            };
            if !text.is_empty() {
                clean.push(json!({ "text": text, "detail": detail }));
            }
        }
        if clean.is_empty() {
            return Err("Steps needs at least one step.".into());
        }
        out.insert("steps".into(), json!(clean));
    } else if !append {
        return Err("Steps needs at least one step.".into());
    }
    if append {
        if out.get("steps").and_then(Value::as_array).is_none_or(|items| items.is_empty()) {
            return Err("Steps append needs steps.".into());
        }
    }
    Ok(Value::Object(out))
}

fn normalize_object3d(data: &Value) -> Result<Value, String> {
    data_object(data, "Object3d")?;
    let mut raw_value = data.clone();
    if let Some(object) = raw_value.as_object_mut() {
        object.insert("clear".into(), json!(false));
    }
    let raw: crate::draw::draw_ops::RawScene3d = serde_json::from_value(raw_value).map_err(|_| "Object3d data must be a valid 3D scene.".to_string())?;
    let scene = crate::draw::draw_ops::validate_scene_3d(raw)?;
    serde_json::to_value(scene).map_err(|_| "Object3d scene could not be encoded.".to_string())
}

/// Validate and clamp one shared UI-kit op.
pub fn validate_ui_op(raw: RawUiOp) -> Result<ValidatedUiOp, String> {
    let raw_id = raw.id.unwrap_or_default();
    let id = raw_id.trim().to_string();
    if id.is_empty() {
        return Err("UI op needs an id.".into());
    }
    if id.chars().count() > MAX_UI_ID_CHARS || !id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-') {
        return Err("UI op id must be 1-40 letters, digits, _ or -.".into());
    }
    if matches!(raw.op, UiOpKind::Remove | UiOpKind::Focus) {
        return Ok(ValidatedUiOp { op: raw.op, id, component: raw.component, data: Value::Null });
    }
    let component = raw.component.ok_or("UI op needs a component.")?;
    let data = raw.data.unwrap_or(Value::Null);
    let normalized = match component {
        UiComponent::Note => normalize_note(&data, raw.op == UiOpKind::Append)?,
        UiComponent::Card => normalize_card(&data)?,
        UiComponent::Chart => normalize_chart(&data, raw.op == UiOpKind::Append)?,
        UiComponent::Steps => normalize_steps(&data, raw.op == UiOpKind::Append)?,
        UiComponent::Object3d => {
            if raw.op == UiOpKind::Append {
                return Err("Object3d uses update, not append.".into());
            }
            normalize_object3d(&data)?
        }
    };
    Ok(ValidatedUiOp { op: raw.op, id, component: Some(component), data: normalized })
}

/// Validate a batch of UI-kit ops; reject empty or oversized batches.
pub fn validate_ui_ops(raw: Vec<RawUiOp>) -> Result<Vec<ValidatedUiOp>, String> {
    if raw.is_empty() || raw.len() > MAX_UI_OPS {
        return Err("UI ops count out of range.".into());
    }
    raw.into_iter().map(validate_ui_op).collect()
}

/// Lenient version for model output: drop invalid ops and cap the batch.
pub fn validate_ui_ops_lenient(raw: Vec<RawUiOp>) -> Vec<ValidatedUiOp> {
    raw.into_iter().filter_map(|op| validate_ui_op(op).ok()).take(MAX_UI_OPS).collect()
}

/// Builds the `companion://ui` event payload.
pub fn build_ui_payload(ops: &[ValidatedUiOp]) -> Value {
    json!({ "ops": ops })
}

/// Note files live under `%USERPROFILE%\Documents\Charlie Notes\<title>-<date>.txt`.
pub(crate) fn note_documents_dir() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let documents = PathBuf::from(home).join("Documents");
    Some(documents.join("Charlie Notes"))
}

pub(crate) fn sanitize_note_title(title: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '-' | '_') { ch } else if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let clipped: String = cleaned.chars().take(40).collect();
    if clipped.is_empty() {
        "Note".into()
    } else {
        clipped
    }
}

#[cfg(windows)]
pub(crate) fn local_date() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let time = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02}", time.wYear, time.wMonth, time.wDay)
}

#[cfg(not(windows))]
pub(crate) fn local_date() -> String {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400) as i64;
    // Howard Hinnant's civil_from_days for the UTC fallback on non-Windows hosts.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

pub(crate) fn note_file_path(dir: &Path, title: &str, date: &str) -> PathBuf {
    dir.join(format!("{}-{}.txt", sanitize_note_title(title), date))
}

pub(crate) fn note_text_is_sensitive(title: &str, text: &str) -> bool {
    crate::memory::looks_sensitive(&format!("{title}\n{text}"))
}

/// Auto-saves a live note card to Documents\Charlie Notes; obvious credentials are refused.
#[tauri::command]
pub fn ui_note_save(window: tauri::WebviewWindow, title: String, text: String) -> Result<String, String> {
    if !window.label().starts_with("overlay-") {
        return Err("Not available here.".into());
    }
    let title = clip(&title, MAX_UI_TITLE_CHARS);
    let text: String = text.chars().take(40_000).collect();
    if note_text_is_sensitive(&title, &text) {
        return Err("Charlie does not save passwords or keys in notes.".into());
    }
    let dir = note_documents_dir().ok_or("Could not find the Documents folder.")?;
    std::fs::create_dir_all(&dir).map_err(|error| format!("Could not create the notes folder: {error}"))?;
    let path = note_file_path(&dir, &title, &local_date());
    let content = if title.is_empty() { text } else { format!("{title}\n\n{text}") };
    std::fs::write(&path, content).map_err(|error| format!("Could not save the note: {error}"))?;
    Ok(path.to_string_lossy().to_string())
}

/// Captures a card's optional screen crop (1280x720 canvas rect) on the overlay's monitor as a data URL.
#[tauri::command]
pub async fn ui_card_image(window: tauri::WebviewWindow, x: f64, y: f64, w: f64, h: f64) -> Result<String, String> {
    if !window.label().starts_with("overlay-") {
        return Err("Not available here.".into());
    }
    if ![x, y, w, h].iter().all(|value| value.is_finite() && value.abs() <= 10_000.0) {
        return Err("Card image rect is invalid.".into());
    }
    if w <= 0.0 || h <= 0.0 {
        return Err("Card image needs width and height.".into());
    }
    let label = window.label().to_string();
    let (mx, my, mw, mh) = crate::companion::overlay_rects()
        .into_iter()
        .find(|(name, _)| name == &label)
        .map(|(_, rect)| rect)
        .ok_or("Unknown overlay.")?;
    let left = (f64::from(mx) + (x.clamp(0.0, 1280.0) / 1280.0) * f64::from(mw)).floor() as i32;
    let top = (f64::from(my) + (y.clamp(0.0, 720.0) / 720.0) * f64::from(mh)).floor() as i32;
    let right = (f64::from(mx) + ((x + w).clamp(0.0, 1280.0) / 1280.0) * f64::from(mw)).ceil() as i32;
    let bottom = (f64::from(my) + ((y + h).clamp(0.0, 720.0) / 720.0) * f64::from(mh)).ceil() as i32;
    let width = (right - left).clamp(1, 2400);
    let height = (bottom - top).clamp(1, 2400);
    let photo = tauri::async_runtime::spawn_blocking(move || crate::platform::screen_capture::capture_screen_region_png(left, top, width, height))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("Screen crop failed: {error}"))?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&photo.png);
    Ok(format!("data:{};base64,{encoded}", photo.mime))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(value: Value) -> RawUiOp {
        serde_json::from_value(value).expect("raw ui op")
    }

    #[test]
    fn validates_all_components_and_clamps_lists() {
        let ops = validate_ui_ops(vec![
            op(json!({"op":"create","id":"n1","component":"note","data":{"title":"Plan","text":"Step one","bullets":["A","B"],"checklist":[{"text":"Done","done":true}]}})),
            op(json!({"op":"append","id":"n1","component":"note","data":{"text":" more"}})),
            op(json!({"op":"create","id":"c1","component":"card","data":{"title":"Answer","rows":[{"label":"Free","value":"212 GB"}],"image":{"x":10,"y":20,"w":100,"h":80},"sources":["web"]}})),
            op(json!({"op":"create","id":"ch1","component":"chart","data":{"kind":"bar","labels":[{"text":"A"},"B"],"values":[1,2],"units":"GB"}})),
            op(json!({"op":"append","id":"ch1","component":"chart","data":{"labels":["C"],"values":[3]}})),
            op(json!({"op":"create","id":"s1","component":"steps","data":{"steps":["Open","Type"]}})),
            op(json!({"op":"create","id":"o1","component":"object3d","data":{"parts":[{"shape":"gear","teeth":12,"material":"metal"}],"labels":[{"part":0,"text":"Gear","say":"this gear"}]}})),
            op(json!({"op":"remove","id":"n1"})),
        ])
        .expect("valid ops");
        assert_eq!(ops.len(), 8);
        assert_eq!(ops[0].component, Some(UiComponent::Note));
        assert_eq!(ops[0].data["bullets"], json!(["A", "B"]));
        assert_eq!(ops[3].data["labels"], json!(["A", "B"]));
        assert_eq!(ops[7].op, UiOpKind::Remove);
        let alias: RawUiOp = serde_json::from_value(json!({"op":"close","id":"n1"})).unwrap();
        assert_eq!(alias.op, UiOpKind::Remove);
    }

    #[test]
    fn rejects_bad_ui_ops_and_bounds() {
        assert!(validate_ui_ops(vec![]).is_err());
        let too_many: Vec<RawUiOp> = (0..9).map(|i| op(json!({"op":"focus","id":format!("i{i}")}))).collect();
        assert!(validate_ui_ops(too_many).is_err());
        let values: Vec<f64> = (0..201).map(|i| i as f64).collect();
        assert!(validate_ui_ops(vec![op(json!({"op":"create","id":"ch","component":"chart","data":{"values":values}}))]).is_err());
        for bad in [
            json!({"op":"create","component":"note","data":{"title":"No id"}}),
            json!({"op":"update","id":"","component":"note","data":{"title":"Empty"}}),
            json!({"op":"create","id":"bad id!","component":"note","data":{"title":"x"}}),
            json!({"op":"create","id":"n","data":{"title":"No component"}}),
            json!({"op":"create","id":"n","component":"note","data":{"title":5}}),
            json!({"op":"append","id":"n","component":"note","data":{}}),
            json!({"op":"create","id":"ch","component":"chart","data":{"kind":"radar","values":[1]}}),
            json!({"op":"create","id":"ch","component":"chart","data":{"values":[]}}),
            json!({"op":"create","id":"ch","component":"chart","data":{"values":["not number"]}}),
            json!({"op":"create","id":"s","component":"steps","data":{"steps":[]}}),
            json!({"op":"create","id":"c","component":"card","data":{"image":{"x":0,"y":0,"w":0,"h":5}}}),
            json!({"op":"create","id":"o","component":"object3d","data":{"parts":[{"shape":"gear","teeth":2}]}}),
            json!({"op":"append","id":"o","component":"object3d","data":{"parts":[{"shape":"box"}]}}),
        ] {
            assert!(validate_ui_op(op(bad.clone())).is_err(), "expected rejection: {bad}");
        }
        let kept = validate_ui_ops_lenient(vec![
            op(json!({"op":"focus","id":"ok"})),
            op(json!({"op":"create","id":"bad","component":"steps","data":{}})),
        ]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id, "ok");
    }

    #[test]
    fn note_titles_and_sensitivity_refusal_reuse_memory() {
        assert_eq!(sanitize_note_title("  Q4: budget / plan  "), "Q4 budget plan");
        assert_eq!(sanitize_note_title("***"), "Note");
        assert!(note_file_path(Path::new("C:/Notes"), "Groceries", "2026-12-20").ends_with("Groceries-2026-12-20.txt"));
        assert!(note_text_is_sensitive("Note", "my password is hunter2"));
        assert!(note_text_is_sensitive("API key is abc", ""));
        assert!(!note_text_is_sensitive("Groceries", "milk, eggs, bread"));
        let long = "é".repeat(80);
        assert_eq!(sanitize_note_title(&long).chars().count(), 40);
        assert_eq!(sanitize_note_title("  ../secret\\name  "), "secret name");
        assert_eq!(sanitize_note_title("Café menu"), "Café menu");
        assert!(note_file_path(Path::new("C:/Notes"), "Café/../x", "2026-12-20").ends_with("Café x-2026-12-20.txt"));
        assert!(note_file_path(Path::new("/tmp/notes"), "a", "bad/date").ends_with("a-bad/date.txt"));
    }

    #[test]
    fn ui_ops_ids_batch_limits_and_lenient_cap_hold_at_boundaries() {
        assert!(validate_ui_ops(vec![]).is_err());
        let eight: Vec<RawUiOp> = (0..8).map(|i| op(json!({"op": "focus", "id": format!("i{i}")}))).collect();
        assert_eq!(validate_ui_ops(eight.clone()).unwrap().len(), 8);
        let mut nine = eight.clone();
        nine.push(op(json!({"op": "focus", "id": "i8"})));
        assert!(validate_ui_ops(nine).is_err());
        for id in ["a".repeat(40), "A-b_0".into(), "é".repeat(40)] {
            let result = validate_ui_op(op(json!({"op": "focus", "id": id})));
            assert_eq!(result.is_ok(), id.is_ascii(), "id {id:?}");
        }
        assert!(validate_ui_op(op(json!({"op": "focus", "id": "a".repeat(41)}))).is_err());
        assert!(validate_ui_op(op(json!({"op": "focus", "id": "  trimmed  "}))).is_ok());
        assert_eq!(validate_ui_op(op(json!({"op": "focus", "id": "x", "component": "note", "data": {"bad": 1}}))).unwrap().data, Value::Null);
        let lenient: Vec<RawUiOp> = (0..12)
            .map(|i| if i % 2 == 0 { op(json!({"op": "focus", "id": format!("ok{i}")})) } else { op(json!({"op": "create", "id": format!("bad{i}")})) })
            .collect();
        let kept = validate_ui_ops_lenient(lenient);
        assert_eq!(kept.len(), 6, "invalid ops are dropped");
        assert!(kept.iter().all(|item| item.id.starts_with("ok")));
        assert!(validate_ui_ops_lenient((0..10).map(|i| op(json!({"op": "focus", "id": format!("n{i}")}))).collect()).len() == 8);
    }

    #[test]
    fn note_card_chart_steps_validation_handles_unicode_types_and_caps() {
        let note = validate_ui_op(op(json!({
            "op": "create", "id": "n", "component": "note",
            "data": {"title": "é".repeat(100), "text": "x".repeat(5000), "bullets": [" ", "ok"], "checklist": ["todo", {"text": "done", "done": true}], "pinned": true}
        })))
        .expect("note valid with blank entries dropped");
        assert_eq!(note.data["title"].as_str().unwrap().chars().count(), 80);
        assert_eq!(note.data["text"].as_str().unwrap().chars().count(), 4000);
        assert_eq!(note.data["bullets"], json!(["ok"]));
        assert_eq!(note.data["checklist"], json!([{"text": "todo", "done": false}, {"text": "done", "done": true}]));
        let appended = validate_ui_op(op(json!({"op": "append", "id": "n", "component": "note", "data": {"title": "ignored", "pinned": false, "text": "more"}}))).unwrap();
        assert!(appended.data.get("title").is_none() && appended.data.get("pinned").is_none());
        for bad in [
            json!({"op": "create", "id": "n", "component": "note", "data": "text"}),
            json!({"op": "create", "id": "n", "component": "note", "data": {"title": 5}}),
            json!({"op": "create", "id": "n", "component": "note", "data": {"title": "x", "pinned": "yes"}}),
            json!({"op": "create", "id": "n", "component": "note", "data": {"bullets": (0..13).map(|i| format!("b{i}")).collect::<Vec<_>>()}}),
            json!({"op": "create", "id": "n", "component": "note", "data": {"bullets": ["ok", 7]}}),
            json!({"op": "create", "id": "n", "component": "note", "data": {"checklist": [{"text": 1}]}}),
            json!({"op": "create", "id": "n", "component": "note", "data": {"checklist": [{"text": "x", "done": "yes"}]}}),
            json!({"op": "create", "id": "n", "component": "note", "data": {"bad": 1}}),
            json!({"op": "append", "id": "n", "component": "note", "data": {"title": "only title"}}),
            json!({"op": "create", "id": "c", "component": "card", "data": {"title": "x", "rows": [1]}}),
            json!({"op": "create", "id": "c", "component": "card", "data": {"title": "x", "rows": (0..13).map(|_| json!({"label": "a", "value": "b"})).collect::<Vec<_>>()}}),
            json!({"op": "create", "id": "c", "component": "card", "data": {"title": "x", "image": {"x": 0, "y": 0, "w": 0, "h": 5}}}),
            json!({"op": "create", "id": "c", "component": "card", "data": {"title": "x", "image": {"x": "0", "y": 0, "w": 5, "h": 5}}}),
            json!({"op": "create", "id": "c", "component": "card", "data": {"title": "x", "image": {"x": 1e300, "y": 0, "w": 5, "h": 5}}}),
            json!({"op": "create", "id": "c", "component": "card", "data": {"title": "x", "image": {"x": 1e7, "y": 0, "w": 5, "h": 5}}}),
            json!({"op": "create", "id": "c", "component": "card", "data": {"title": "x", "sources": (0..5).map(|i| format!("s{i}")).collect::<Vec<_>>()}}),
            json!({"op": "create", "id": "c", "component": "card", "data": {"bad": 1}}),
            json!({"op": "create", "id": "ch", "component": "chart", "data": {"values": [1e13]}}),
            json!({"op": "create", "id": "ch", "component": "chart", "data": {"labels": [1], "values": [1]}}),
            json!({"op": "create", "id": "ch", "component": "chart", "data": {"values": [1, "two"]}}),
            json!({"op": "append", "id": "ch", "component": "chart", "data": {"units": "GB"}}),
            json!({"op": "create", "id": "s", "component": "steps", "data": {"steps": [{"text": 5}]}}),
            json!({"op": "create", "id": "s", "component": "steps", "data": {"steps": [{"text": "x", "detail": 5}]}}),
            json!({"op": "create", "id": "s", "component": "steps", "data": {"steps": (0..21).map(|i| format!("s{i}")).collect::<Vec<_>>()}}),
            json!({"op": "append", "id": "s", "component": "steps", "data": {"title": "only title"}}),
        ] {
            assert!(validate_ui_op(op(bad.clone())).is_err(), "expected rejection: {bad}");
        }
        let card = validate_ui_op(op(json!({"op": "create", "id": "c", "component": "card", "data": {"title": "x", "rows": [{"key": "k", "value": "v"}, {"label": "", "value": ""}], "image": {"x": -5, "y": 9999, "w": 9999, "h": 1}}}))).unwrap();
        assert_eq!(card.data["rows"], json!([{"label": "k", "value": "v"}]));
        assert_eq!(card.data["image"], json!({"x": 0.0, "y": 719.0, "w": 1280.0, "h": 1.0}));
        let steps = validate_ui_op(op(json!({"op": "append", "id": "s", "component": "steps", "data": {"title": "drop", "steps": [" ok ", ""]}}))).unwrap();
        assert!(steps.data.get("title").is_none());
        assert_eq!(steps.data["steps"], json!([{"text": "ok", "detail": ""}]));
        let chart = validate_ui_op(op(json!({"op": "create", "id": "ch", "component": "chart", "data": {"kind": "donut", "values": [0, -2, 1e12], "labels": ["a"], "units": "ééééééééééééééééé"}}))).unwrap();
        assert_eq!(chart.data["values"], json!([0.0, -2.0, 1e12]));
        assert_eq!(chart.data["units"].as_str().unwrap().chars().count(), 16);
        let object = validate_ui_op(op(json!({"op": "update", "id": "o", "component": "object3d", "data": {"parts": [{"shape": "box"}], "clear": true}}))).unwrap();
        assert_eq!(object.data["clear"], false);
        assert!(validate_ui_op(op(json!({"op": "update", "id": "o", "component": "object3d", "data": {"parts": []}}))).is_err());
        assert!(validate_ui_op(op(json!({"op": "append", "id": "o", "component": "object3d", "data": {"parts": [{"shape": "box"}]}}))).is_err());
    }
}
