//! Per-turn stage timing log. One JSON line per turn; timings and enum names only, never screen data or text.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::brain::BrainKind;
use crate::listen::ListenStyle;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct TurnTiming {
    pub brain: BrainKind,
    pub listen: ListenStyle,
    #[serde(default)]
    pub fast_lane: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_action_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_ms: Option<u64>,
}

#[allow(dead_code)]
pub(crate) fn path() -> PathBuf {
    crate::downloads::app_data_dir().join("turns.jsonl")
}

pub(crate) fn log_turn_to(file: &Path, entry: &TurnTiming) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut line = serde_json::to_string(entry).map_err(|error| error.to_string())?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .map_err(|error| error.to_string())?;
    file.write_all(line.as_bytes()).map_err(|error| error.to_string())
}

#[allow(dead_code)]
pub(crate) fn log_turn(entry: &TurnTiming) {
    let _ = log_turn_to(&path(), entry);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn sample() -> TurnTiming {
        TurnTiming {
            brain: BrainKind::Local,
            listen: ListenStyle::Wake,
            fast_lane: true,
            first_action_ms: Some(212),
            snapshot_ms: Some(90),
            brain_ms: Some(120),
            judge_ms: Some(9),
            act_ms: Some(35),
            verify_ms: Some(41),
            stop_ms: Some(18),
        }
    }

    #[test]
    fn turns_log_has_stage_timings() {
        let path = std::env::temp_dir().join(format!("charlie-turns-{}.jsonl", uuid::Uuid::new_v4()));
        log_turn_to(&path, &sample()).unwrap();
        let mut without_stop = sample();
        without_stop.stop_ms = None;
        log_turn_to(&path, &without_stop).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let lines: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        for key in ["brain", "listen", "fast_lane", "first_action_ms", "snapshot_ms", "brain_ms", "judge_ms", "act_ms", "verify_ms", "stop_ms"] {
            assert!(lines[0].get(key).is_some(), "{key}");
        }
        assert_eq!(lines[0]["brain"], "local");
        assert_eq!(lines[0]["listen"], "wake");
        assert_eq!(lines[0]["fast_lane"], true);
        assert_eq!(lines[0]["first_action_ms"], 212);
        assert_eq!(lines[0]["snapshot_ms"], 90);
        assert_eq!(lines[0]["brain_ms"], 120);
        assert_eq!(lines[0]["judge_ms"], 9);
        assert_eq!(lines[0]["act_ms"], 35);
        assert_eq!(lines[0]["verify_ms"], 41);
        assert_eq!(lines[0]["stop_ms"], 18);
        assert!(lines[1].get("stop_ms").is_none());
    }

    #[test]
    fn turns_log_has_no_text_or_images() {
        let entry = sample();
        let value = serde_json::to_value(&entry).unwrap();
        let object = value.as_object().unwrap();
        let allowed = [
            "brain", "listen", "fast_lane", "first_action_ms", "snapshot_ms", "brain_ms", "judge_ms", "act_ms",
            "verify_ms", "stop_ms",
        ];
        assert!(object.keys().all(|key| allowed.contains(&key.as_str())), "{object:?}");
        for forbidden in ["text", "typed", "say", "spoken", "transcript", "image", "screenshot", "prompt", "audio", "goal"] {
            assert!(object.get(forbidden).is_none(), "{forbidden}");
        }
        assert!(object.values().all(|field| field.is_boolean() || field.is_number() || field.is_string()));
        let line = serde_json::to_string(&entry).unwrap();
        assert!(!line.contains("data:image") && line.len() < 512, "{line}");
    }
}
