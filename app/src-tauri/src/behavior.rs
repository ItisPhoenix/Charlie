//! User behaviour preferences: how much control Charlie takes and which irreversible actions ask first.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const FILE: &str = "behavior.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    /// Show what would be done; touch nothing.
    DryRun,
    /// Use background UI Automation actions where possible; never move the cursor.
    Background,
    /// Full real mouse and keyboard control, with take-back and confirmations.
    #[default]
    Drive,
    /// Point and instruct; the user performs each action.
    Guide,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Behavior {
    #[serde(default)]
    pub mode: ControlMode,
    #[serde(default = "yes")]
    pub confirm_send: bool,
    #[serde(default = "yes")]
    pub confirm_delete: bool,
    #[serde(default = "yes")]
    pub confirm_pay: bool,
    #[serde(default = "yes")]
    pub confirm_shell: bool,
}

impl Default for Behavior {
    fn default() -> Self {
        Self { mode: ControlMode::Drive, confirm_send: true, confirm_delete: true, confirm_pay: true, confirm_shell: true }
    }
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

pub(crate) fn load() -> Behavior {
    std::fs::read(path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save(behavior: &Behavior) -> Result<(), String> {
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(behavior).map_err(|error| error.to_string())?;
    std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &path).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn behavior_get() -> Behavior {
    load()
}

#[tauri::command]
pub fn behavior_save(window: tauri::WebviewWindow, mode: ControlMode, confirm_send: bool, confirm_delete: bool, confirm_pay: bool, confirm_shell: bool) -> Result<Behavior, String> {
    crate::require_window(&window, &["island"])?;
    let behavior = Behavior { mode, confirm_send, confirm_delete, confirm_pay, confirm_shell };
    save(&behavior)?;
    Ok(behavior)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_drive_with_every_confirmation_on() {
        let behavior = Behavior::default();
        assert_eq!(behavior.mode, ControlMode::Drive);
        assert!(behavior.confirm_send && behavior.confirm_delete && behavior.confirm_pay && behavior.confirm_shell);
    }

    #[test]
    fn missing_fields_tolerate_older_files_and_modes_round_trip() {
        let parsed: Behavior = serde_json::from_str(r#"{"mode":"dry_run"}"#).unwrap();
        assert_eq!(parsed.mode, ControlMode::DryRun);
        assert!(parsed.confirm_send && parsed.confirm_shell);
        for mode in [ControlMode::DryRun, ControlMode::Background, ControlMode::Drive, ControlMode::Guide] {
            let json = serde_json::to_string(&mode).unwrap();
            assert_eq!(serde_json::from_str::<ControlMode>(&json).unwrap(), mode);
        }
    }
}
