//! Shared-bank memory tool handlers for the assist action dispatcher.

use serde_json::Value;

use super::{id_arg, match_arg, required_text_arg, SENSITIVE_REFUSAL};

const MEMORY_TOOLS_OFF: &str = "Memory tools are off in \"context\" mode.";

fn memory_tools_available() -> bool {
    crate::memory::hindsight::memory_tools_enabled()
}

fn tags_arg(args: &Value, key: &str) -> Result<Vec<String>, String> {
    let raw: Vec<String> = match args.get(key) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::String(text)) => text.split(',').map(|tag| tag.trim().to_string()).filter(|tag| !tag.is_empty()).collect(),
        Some(Value::Array(items)) => {
            let mut tags = Vec::new();
            for item in items {
                let Some(tag) = item.as_str() else {
                    return Err(format!("{key} must be text."));
                };
                let tag = tag.trim();
                if !tag.is_empty() {
                    tags.push(tag.to_string());
                }
            }
            tags
        }
        Some(_) => return Err(format!("{key} must be text.")),
    };
    if raw.len() > 20 {
        return Err(format!("{key} must have at most 20 tags."));
    }
    for tag in &raw {
        if tag.chars().count() > 64 {
            return Err(format!("{key} tags must be at most 64 characters."));
        }
        if crate::memory::looks_sensitive(tag) {
            return Err(SENSITIVE_REFUSAL.into());
        }
    }
    Ok(raw)
}

fn offset_arg(args: &Value) -> Result<u64, String> {
    match args.get("offset") {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(number)) => number
            .as_u64()
            .or_else(|| number.as_f64().filter(|value| value.is_finite() && *value >= 0.0 && value.fract() == 0.0).map(|value| value as u64))
            .ok_or_else(|| "offset must be a whole number.".to_string()),
        Some(_) => Err("offset must be a whole number.".into()),
    }
}

fn limit_arg(args: &Value, default: usize, max: usize) -> Result<usize, String> {
    match args.get("limit") {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(number)) => number
            .as_u64()
            .or_else(|| number.as_f64().filter(|value| value.is_finite() && *value >= 1.0 && value.fract() == 0.0).map(|value| value as u64))
            .map(|value| (value as usize).clamp(1, max))
            .ok_or_else(|| "limit must be a whole number.".to_string()),
        Some(_) => Err("limit must be a whole number.".into()),
    }
}

pub(super) async fn recall(args: &Value) -> String {
    let query = match required_text_arg(args, "Recall") {
        Ok(query) => query,
        Err(error) => return error,
    };
    if !memory_tools_available() {
        return MEMORY_TOOLS_OFF.into();
    }
    let reply = crate::memory::recall_tool(&query).await;
    let reply = reply.trim();
    if reply.is_empty() {
        "Nothing remembered about that.".to_string()
    } else {
        reply.to_string()
    }
}

pub(super) fn remember(args: &Value) -> String {
    let text = match required_text_arg(args, "Remember") {
        Ok(text) => text,
        Err(error) => return error,
    };
    if !memory_tools_available() {
        return MEMORY_TOOLS_OFF.into();
    }
    let tags = match tags_arg(args, "tags") {
        Ok(tags) => tags,
        Err(error) => return error,
    };
    match crate::memory::add_fact_with_tags(&text, &tags) {
        Ok(()) => "Saved.".to_string(),
        Err(error) => error,
    }
}

/// Saves a lesson from the user's correction; local memory is always on, so this works in every memory mode.
pub(super) fn learn(args: &Value) -> String {
    let text = match required_text_arg(args, "Learn") {
        Ok(text) => text,
        Err(error) => return error,
    };
    match crate::memory::add_lesson(&text) {
        Ok(()) => "Learned. It counts from now on, over anything you said or learned before.".to_string(),
        Err(error) => error,
    }
}

pub(super) async fn reflect(args: &Value) -> String {
    let query = match required_text_arg(args, "Reflect") {
        Ok(query) => query,
        Err(error) => return error,
    };
    if !memory_tools_available() {
        return MEMORY_TOOLS_OFF.into();
    }
    match crate::memory::hindsight::assist_reflect(&query).await {
        Ok(reply) => reply,
        Err(error) => error,
    }
}

pub(super) async fn list_documents(args: &Value) -> String {
    if !memory_tools_available() {
        return MEMORY_TOOLS_OFF.into();
    }
    let tags = match tags_arg(args, "tags") {
        Ok(tags) => tags,
        Err(error) => return error,
    };
    let offset = match offset_arg(args) {
        Ok(offset) => offset,
        Err(error) => return error,
    };
    let limit = match limit_arg(args, 20, 50) {
        Ok(limit) => limit,
        Err(error) => return error,
    };
    match crate::memory::hindsight::assist_list_documents(&tags, offset, limit).await {
        Ok(reply) => reply,
        Err(error) => error,
    }
}

pub(super) async fn forget(args: &Value) -> String {
    let id = match id_arg(args, "id") {
        Ok(id) => id,
        Err(error) => return error,
    };
    let text = match match_arg(args, "text") {
        Ok(text) => text,
        Err(error) => return error,
    };
    if text.as_deref().is_some_and(crate::memory::looks_sensitive) {
        return SENSITIVE_REFUSAL.into();
    }
    if !memory_tools_available() {
        return MEMORY_TOOLS_OFF.into();
    }
    if id.is_none() && text.is_none() {
        return "forget needs an id or text match.".into();
    }
    match crate::memory::agent::assist_forget_memory(id.as_deref(), text.as_deref()).await {
        Ok(reply) => reply,
        Err(error) => error,
    }
}

pub(super) async fn edit_memory(args: &Value) -> String {
    let id = match id_arg(args, "id") {
        Ok(Some(id)) => id,
        Ok(None) => return "edit_memory needs an id.".into(),
        Err(error) => return error,
    };
    let text = match required_text_arg(args, "Edit memory") {
        Ok(text) => text,
        Err(error) => return error,
    };
    if !memory_tools_available() {
        return MEMORY_TOOLS_OFF.into();
    }
    match crate::memory::agent::assist_edit_memory(&id, &text).await {
        Ok(reply) => reply,
        Err(error) => error,
    }
}

pub(super) async fn undo_memory() -> String {
    if !memory_tools_available() {
        return MEMORY_TOOLS_OFF.into();
    }
    match crate::memory::agent::assist_undo_memory().await {
        Ok(reply) => reply,
        Err(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn memory_tool_args_validate_tags_offsets_and_limits() {
        assert_eq!(tags_arg(&json!({ "tags": "one, two ,," }), "tags").unwrap(), vec!["one", "two"]);
        assert_eq!(tags_arg(&json!({ "tags": ["alpha", " beta "] }), "tags").unwrap(), vec!["alpha", "beta"]);
        assert!(tags_arg(&json!({ "tags": ["x".repeat(65)] }), "tags").is_err());
        assert!(tags_arg(&json!({ "tags": 5 }), "tags").is_err());
        assert!(tags_arg(&json!({ "tags": "my password is placeholder" }), "tags").is_err());
        assert_eq!(offset_arg(&json!({ "offset": 5 })).unwrap(), 5);
        assert_eq!(offset_arg(&json!({})).unwrap(), 0);
        assert!(offset_arg(&json!({ "offset": -1 })).is_err());
        assert_eq!(limit_arg(&json!({ "limit": 100 }), 20, 50).unwrap(), 50);
        assert_eq!(limit_arg(&json!({}), 20, 50).unwrap(), 20);
        assert_eq!(limit_arg(&json!({ "limit": 0 }), 20, 50).unwrap(), 1);
    }

    #[test]
    fn memory_tools_validate_before_network() {
        assert_eq!(tauri::async_runtime::block_on(recall(&json!({ "text": "  " }))), "Recall needs text.");
        assert_eq!(tauri::async_runtime::block_on(recall(&json!({ "text": "my password is placeholder" }))), SENSITIVE_REFUSAL);
        assert_eq!(remember(&json!({ "text": "  " })), "Remember needs text.");
        assert_eq!(remember(&json!({ "text": "my password is placeholder" })), SENSITIVE_REFUSAL);
        assert_eq!(tauri::async_runtime::block_on(reflect(&json!({ "text": "  " }))), "Reflect needs text.");
        assert_eq!(tauri::async_runtime::block_on(reflect(&json!({ "text": "my password is placeholder" }))), SENSITIVE_REFUSAL);
        assert_eq!(tauri::async_runtime::block_on(edit_memory(&json!({ "text": "x" }))), "edit_memory needs an id.");
        assert_eq!(tauri::async_runtime::block_on(forget(&json!({}))), "forget needs an id or text match.");
    }
}
