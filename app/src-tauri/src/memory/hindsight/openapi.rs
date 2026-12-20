//! Hindsight openapi probe: chooses the recall include/exclusion filter path.

use serde_json::Value;

use super::config::{HindsightConfig, RecallFilterMode, REQUEST_TIMEOUT};
use super::hindsight_client;

pub(crate) fn pointer<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    let mut node = root;
    for part in reference.strip_prefix("#/")?.split('/') {
        node = node.get(part.replace("~1", "/").replace("~0", "~"))?;
    }
    Some(node)
}

pub(crate) fn resolve_schema<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    let mut node = schema;
    for _ in 0..8 {
        let Some(reference) = node.get("$ref").and_then(Value::as_str) else { break };
        let Some(next) = pointer(root, reference) else { break };
        node = next;
    }
    node
}

pub(crate) fn schema_has_property(root: &Value, schema: &Value, name: &str, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    let schema = resolve_schema(root, schema);
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        if properties.contains_key(name) {
            return true;
        }
        if properties.values().any(|child| schema_has_property(root, child, name, depth + 1)) {
            return true;
        }
    }
    if let Some(items) = schema.get("items") {
        if schema_has_property(root, items, name, depth + 1) {
            return true;
        }
    }
    for key in ["anyOf", "oneOf", "allOf"] {
        if let Some(options) = schema.get(key).and_then(Value::as_array) {
            if options.iter().any(|child| schema_has_property(root, child, name, depth + 1)) {
                return true;
            }
        }
    }
    false
}

pub(crate) fn schema_mentions(root: &Value, schema: &Value, needle: &str, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    let schema = resolve_schema(root, schema);
    if let Some(text) = schema.get("description").and_then(Value::as_str) {
        if text.to_ascii_lowercase().contains(needle) {
            return true;
        }
    }
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        if properties.values().any(|child| schema_mentions(root, child, needle, depth + 1)) {
            return true;
        }
    }
    for key in ["items", "anyOf", "oneOf", "allOf"] {
        match schema.get(key) {
            Some(Value::Array(options)) => {
                if options.iter().any(|child| schema_mentions(root, child, needle, depth + 1)) {
                    return true;
                }
            }
            Some(child) if key == "items" => {
                if schema_mentions(root, child, needle, depth + 1) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

pub(crate) fn recall_schema<'a>(openapi: &'a Value) -> Option<&'a Value> {
    let from_path = openapi
        .pointer("/paths/~1v1~1default~1banks~1%7Bbank_id%7D~1memories~1recall/post/requestBody/content/application~1json/schema")
        .or_else(|| openapi.pointer("/paths/~1v1~1default~1banks~1{bank_id}~1memories~1recall/post/requestBody/content/application~1json/schema"));
    let schema = from_path.or_else(|| openapi.pointer("/components/schemas/RecallRequest"))?;
    Some(resolve_schema(openapi, schema))
}

/// Reads the server's recall schema to pick the exclusion path it supports:
/// current servers advertise compound `not` groups (TagGroupNot-Input or a "mutually exclusive"
/// marker) and take both filters in `tag_groups`; older `not` schemas combine flat `tags` with
/// `tag_groups`; without `not` support, exclusions are filtered client-side.
pub(crate) fn filter_mode_from_openapi(openapi: &Value) -> RecallFilterMode {
    let Some(schema) = recall_schema(openapi) else { return RecallFilterMode::Client };
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else { return RecallFilterMode::Client };
    let Some(tag_groups) = properties.get("tag_groups") else { return RecallFilterMode::Client };
    let not_supported = schema_has_property(openapi, tag_groups, "not", 0);
    if !not_supported {
        return RecallFilterMode::Client;
    }
    let has_flat_tags = properties.contains_key("tags") && properties.contains_key("tags_match");
    let named_not_group = openapi
        .pointer("/components/schemas")
        .and_then(Value::as_object)
        .is_some_and(|schemas| schemas.keys().any(|key| key.starts_with("TagGroupNot")));
    let exclusive = named_not_group
        || schema_mentions(openapi, tag_groups, "mutually exclusive", 0)
        || schema_mentions(openapi, schema, "mutually exclusive", 0);
    if !has_flat_tags || exclusive {
        RecallFilterMode::TagGroups
    } else {
        RecallFilterMode::TagsAndTagGroups
    }
}

pub(crate) async fn probe_recall_filter(config: &HindsightConfig) -> Option<String> {
    let url = format!("{}/openapi.json", config.endpoint.trim_end_matches('/'));
    let client = hindsight_client(REQUEST_TIMEOUT).ok()?;
    let mut call = client.get(url);
    if !config.key.is_empty() {
        call = call.bearer_auth(&config.key);
    }
    let response = call.send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let text = response.text().await.ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    Some(filter_mode_from_openapi(&value).as_str().to_string())
}

