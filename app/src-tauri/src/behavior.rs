//! User behaviour preferences: how much control Charlie takes.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const FILE: &str = "behavior.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    /// Use background UI Automation actions where possible; never move the cursor.
    Background,
    /// Full real mouse and keyboard control, with take-back.
    #[default]
    #[serde(alias = "dry_run", alias = "guide")]
    Drive,
}

fn yes() -> bool {
    true
}

fn default_frame_threshold() -> f32 {
    crate::frame_gate::DEFAULT_THRESHOLD
}

fn default_judge_click_top() -> f32 {
    0.85
}

fn default_judge_click_margin() -> f32 {
    0.05
}

fn default_judge_absent() -> f32 {
    0.5
}

fn default_judge_done() -> f32 {
    0.8
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredBehavior")]
pub(crate) struct Behavior {
    #[serde(default)]
    pub mode: ControlMode,
    /// Screen-change threshold on the 0..255 luma grid.
    #[serde(default = "default_frame_threshold")]
    pub frame_threshold: f32,
    /// Check before every click: lets the local judge use its optional backends.
    #[serde(default = "yes")]
    pub judge_enabled: bool,
    /// Ask before paying, deleting for good, or sending or deleting what the user did not ask for.
    #[serde(default = "yes")]
    pub ask_first: bool,
    /// While an app fills the screen, wait for the name, take no pictures and hide the pill.
    #[serde(default = "yes")]
    pub quiet_full_screen: bool,
    #[serde(default = "default_judge_click_top")]
    pub judge_click_top: f32,
    #[serde(default = "default_judge_click_margin")]
    pub judge_click_margin: f32,
    #[serde(default = "default_judge_absent")]
    pub judge_absent: f32,
    #[serde(default = "default_judge_done")]
    pub judge_done: f32,
}

#[derive(Deserialize)]
struct StoredBehavior {
    #[serde(default)]
    mode: ControlMode,
    #[serde(default = "default_frame_threshold")]
    frame_threshold: f32,
    #[serde(default = "yes")]
    judge_enabled: bool,
    #[serde(default = "yes")]
    ask_first: bool,
    #[serde(default = "yes")]
    quiet_full_screen: bool,
    #[serde(default = "default_judge_click_top")]
    judge_click_top: f32,
    #[serde(default = "default_judge_click_margin")]
    judge_click_margin: f32,
    #[serde(default = "default_judge_absent")]
    judge_absent: f32,
    #[serde(default = "default_judge_done")]
    judge_done: f32,
}

impl From<StoredBehavior> for Behavior {
    fn from(stored: StoredBehavior) -> Self {
        Self {
            mode: stored.mode,
            frame_threshold: stored.frame_threshold,
            judge_enabled: stored.judge_enabled,
            ask_first: stored.ask_first,
            quiet_full_screen: stored.quiet_full_screen,
            judge_click_top: stored.judge_click_top,
            judge_click_margin: stored.judge_click_margin,
            judge_absent: stored.judge_absent,
            judge_done: stored.judge_done,
        }
    }
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            mode: ControlMode::Drive,
            frame_threshold: default_frame_threshold(),
            judge_enabled: true,
            ask_first: true,
            quiet_full_screen: true,
            judge_click_top: default_judge_click_top(),
            judge_click_margin: default_judge_click_margin(),
            judge_absent: default_judge_absent(),
            judge_done: default_judge_done(),
        }
    }
}

fn path() -> PathBuf {
    crate::downloads::app_data_dir().join(FILE)
}

fn load_from(path: &PathBuf) -> Behavior {
    std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub(crate) fn load() -> Behavior {
    load_from(&path())
}

pub(crate) fn frame_threshold() -> f32 {
    load().frame_threshold
}

pub(crate) fn judge_thresholds() -> crate::brain::judge::JudgeThresholds {
    crate::brain::judge::JudgeThresholds::from_behavior(&load())
}

fn save(behavior: &Behavior) -> Result<(), String> {
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&behavior).map_err(|error| error.to_string())?;
    std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &path).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn behavior_get() -> Behavior {
    load()
}

#[tauri::command]
pub fn behavior_save(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    mode: ControlMode,
    judge_enabled: Option<bool>,
    ask_first: Option<bool>,
    quiet_full_screen: Option<bool>,
) -> Result<Behavior, String> {
    crate::require_window(&window, &["island"])?;
    let previous = load();
    let behavior = Behavior {
        mode,
        judge_enabled: judge_enabled.unwrap_or(previous.judge_enabled),
        ask_first: ask_first.unwrap_or(previous.ask_first),
        quiet_full_screen: quiet_full_screen.unwrap_or(previous.quiet_full_screen),
        ..previous
    };
    save(&behavior)?;
    crate::capabilities::changed(&app);
    Ok(behavior)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_drive_with_judge_on() {
        let behavior = Behavior::default();
        assert_eq!(behavior.mode, ControlMode::Drive);
        assert_eq!(behavior.frame_threshold, 2.0);
        assert!(behavior.judge_enabled);
        assert_eq!((behavior.judge_click_top, behavior.judge_click_margin, behavior.judge_absent, behavior.judge_done), (0.85, 0.05, 0.5, 0.8));
    }

    #[test]
    fn missing_fields_tolerate_older_files_and_modes_round_trip() {
        let parsed: Behavior = serde_json::from_str(r#"{"mode":"drive"}"#).unwrap();
        assert_eq!(parsed.mode, ControlMode::Drive);
        assert_eq!(parsed.frame_threshold, 2.0);
        assert!(parsed.judge_enabled);
        assert_eq!(parsed.judge_click_top, 0.85);
        let tuned: Behavior = serde_json::from_str(r#"{"mode":"drive","frame_threshold":7.5,"judge_enabled":false,"judge_click_top":0.9,"judge_click_margin":0.08,"judge_absent":0.6,"judge_done":0.75}"#).unwrap();
        assert_eq!(tuned.frame_threshold, 7.5);
        assert!(!tuned.judge_enabled);
        assert!(parsed.ask_first && tuned.ask_first, "a file saved before the setting existed asks");
        assert!(!serde_json::from_str::<Behavior>(r#"{"ask_first":false}"#).unwrap().ask_first);
        assert!(parsed.quiet_full_screen, "a file saved before the setting existed stays quiet in full screen");
        assert!(!serde_json::from_str::<Behavior>(r#"{"quiet_full_screen":false}"#).unwrap().quiet_full_screen);
        assert_eq!((tuned.judge_click_top, tuned.judge_click_margin, tuned.judge_absent, tuned.judge_done), (0.9, 0.08, 0.6, 0.75));
        for mode in [ControlMode::Background, ControlMode::Drive] {
            let json = serde_json::to_string(&mode).unwrap();
            assert_eq!(serde_json::from_str::<ControlMode>(&json).unwrap(), mode);
        }
    }

    #[test]
    fn saved_guide_loads_as_hands_on() {
        let guide: Behavior = serde_json::from_str(r#"{"mode":"guide"}"#).unwrap();
        assert_eq!(guide.mode, ControlMode::Drive);
        let guide_dry: Behavior = serde_json::from_str(r#"{"mode":"guide","dry_run":true}"#).unwrap();
        assert_eq!(guide_dry.mode, ControlMode::Drive);
    }

    #[test]
    fn legacy_dry_run_files_load_as_hands_on() {
        let legacy: Behavior = serde_json::from_str(r#"{"mode":"dry_run"}"#).unwrap();
        assert_eq!(legacy.mode, ControlMode::Drive);
        assert_eq!(serde_json::from_str::<ControlMode>(r#""dry_run""#).unwrap(), ControlMode::Drive);
        for (mode, json_mode) in [(ControlMode::Drive, "drive"), (ControlMode::Background, "background")] {
            let saved: Behavior = serde_json::from_str(&format!(r#"{{"mode":"{json_mode}","dry_run":true,"confirm_send":false,"confirm_delete":false,"confirm_pay":false,"confirm_shell":false}}"#)).unwrap();
            assert_eq!(saved.mode, mode);
            let path = std::env::temp_dir().join(format!("charlie-behavior-{}.json", uuid::Uuid::new_v4()));
            std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
            let loaded = load_from(&path);
            let _ = std::fs::remove_file(&path);
            assert_eq!(loaded.mode, mode);
        }
    }

    #[test]
    fn thresholds_load_from_behavior_json() {
        let path = std::env::temp_dir().join(format!("charlie-behavior-{}.json", uuid::Uuid::new_v4()));
        std::fs::write(&path, r#"{"mode":"drive","judge_enabled":false,"judge_click_top":0.91,"judge_click_margin":0.07,"judge_absent":0.55,"judge_done":0.82,"frame_threshold":4.25}"#).unwrap();
        let behavior = load_from(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(behavior.mode, ControlMode::Drive);
        assert!(!behavior.judge_enabled);
        assert_eq!((behavior.judge_click_top, behavior.judge_click_margin, behavior.judge_absent, behavior.judge_done), (0.91, 0.07, 0.55, 0.82));
        assert_eq!(behavior.frame_threshold, 4.25);
    }
}
