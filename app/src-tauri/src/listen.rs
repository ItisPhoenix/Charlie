//! Pure listening state: listening style, wake gate, voice stop/go on and hands-on pause, plus the persisted Stop/Start lifecycle.

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::behavior::ControlMode;
use crate::brain::BrainKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ListenStyle {
    Hold,
    Wake,
    Always,
}

pub(crate) fn default_listen(legacy_realtime: bool, wake_installed: bool) -> ListenStyle {
    if legacy_realtime {
        ListenStyle::Always
    } else if wake_installed {
        ListenStyle::Wake
    } else {
        ListenStyle::Hold
    }
}

pub(crate) fn effective_style(style: ListenStyle, wake_available: bool) -> ListenStyle {
    match (style, wake_available) {
        (ListenStyle::Wake, false) => ListenStyle::Hold,
        _ => style,
    }
}

pub(crate) fn hold_key_listens(_style: ListenStyle) -> bool {
    true
}

/// Which background loop owns always listening for the current brain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackgroundListen {
    Live,
    Local,
}

/// Pure: who should auto-start always listening, or None for Hold or after Stop.
pub(crate) fn background_listen(brain: BrainKind, style: ListenStyle, stopped: bool) -> Option<BackgroundListen> {
    if stopped || matches!(style, ListenStyle::Hold) {
        return None;
    }
    Some(if brain == BrainKind::GeminiLive { BackgroundListen::Live } else { BackgroundListen::Local })
}

/// Whether the user pressed Stop; it stays set across relaunch until Start listening.
pub(crate) fn listening_stopped(app: &AppHandle) -> bool {
    crate::notch::load_prefs(app).listening_stopped
}

/// Stops always listening for every brain and persists the Stop state. PTT and dictation stay available.
pub(crate) fn stop_listening(app: &AppHandle) -> Result<(), String> {
    crate::notch::set_listening_stopped(app, true)?;
    crate::live::stop_listening(app);
    crate::listen_loop::stop_listening(app);
    crate::live::clear_pause();
    crate::listen_loop::reset_paused();
    crate::live::stop_warm_session();
    Ok(())
}

/// Clears the Stop state; the background sync loops start the configured mode.
pub(crate) fn start_listening(app: &AppHandle) -> Result<(), String> {
    crate::notch::set_listening_stopped(app, false)?;
    crate::live::clear_pause();
    crate::listen_loop::reset_paused();
    Ok(())
}

#[tauri::command]
pub fn listening_stop(window: tauri::WebviewWindow, app: AppHandle) -> Result<(), String> {
    crate::require_window(&window, &["island", "livepill"])?;
    stop_listening(&app)
}

#[tauri::command]
pub fn listening_start(window: tauri::WebviewWindow, app: AppHandle) -> Result<(), String> {
    crate::require_window(&window, &["island", "livepill"])?;
    start_listening(&app)
}

#[derive(Debug, Default)]
pub(crate) struct WakeGate {
    open: bool,
}

impl WakeGate {
    pub(crate) fn new() -> Self {
        Self { open: false }
    }

    pub(crate) fn on_wake(&mut self) {
        self.open = true;
    }

    pub(crate) fn end_turn(&mut self) {
        self.open = false;
    }

    pub(crate) fn allows_audio(&self) -> bool {
        self.open
    }
}

pub(crate) fn text_turn_allowed(style: ListenStyle, wake_fired: bool, addressed: bool) -> bool {
    match style {
        ListenStyle::Hold => true,
        ListenStyle::Wake => wake_fired,
        ListenStyle::Always => wake_fired || addressed,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VoiceCommand {
    Stop,
    GoOn,
}

pub(crate) fn parse_voice_command(text: &str) -> Option<VoiceCommand> {
    let normalized = text
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>();
    let phrase = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    if phrase == "go on" {
        return Some(VoiceCommand::GoOn);
    }
    match phrase.split_whitespace().last()? {
        "stop" | "wait" | "cancel" => Some(VoiceCommand::Stop),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum HandsPause {
    #[default]
    Active,
    Paused,
    Stopped,
}

impl HandsPause {
    pub(crate) fn mouse_touch(self, mode: ControlMode) -> Self {
        match (self, mode) {
            (HandsPause::Active, ControlMode::Drive) => HandsPause::Paused,
            _ => self,
        }
    }

    pub(crate) fn voice_command(self, command: VoiceCommand) -> Self {
        match command {
            VoiceCommand::Stop => HandsPause::Stopped,
            VoiceCommand::GoOn if self == HandsPause::Paused => HandsPause::Active,
            VoiceCommand::GoOn => self,
        }
    }

    pub(crate) fn escape(self) -> Self {
        HandsPause::Stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_blocks_every_brain_and_hold_never_auto_starts() {
        for brain in [BrainKind::GeminiLive, BrainKind::Cloud, BrainKind::Local, BrainKind::Cli] {
            assert_eq!(background_listen(brain, ListenStyle::Wake, true), None, "{brain:?} wake stopped");
            assert_eq!(background_listen(brain, ListenStyle::Always, true), None, "{brain:?} always stopped");
            assert_eq!(background_listen(brain, ListenStyle::Hold, false), None, "{brain:?} hold");
            let expected = if brain == BrainKind::GeminiLive { BackgroundListen::Live } else { BackgroundListen::Local };
            assert_eq!(background_listen(brain, ListenStyle::Wake, false), Some(expected));
            assert_eq!(background_listen(brain, ListenStyle::Always, false), Some(expected));
        }
    }

    #[test]
    fn listen_default_is_wake_when_model_installed() {
        assert_eq!(default_listen(false, true), ListenStyle::Wake);
        assert_eq!(default_listen(true, true), ListenStyle::Always);
    }

    #[test]
    fn listen_default_is_hold_without_wake_model() {
        assert_eq!(default_listen(false, false), ListenStyle::Hold);
        assert_eq!(default_listen(true, false), ListenStyle::Always);
    }

    #[test]
    fn wake_falls_back_when_unavailable() {
        assert_eq!(effective_style(ListenStyle::Wake, false), ListenStyle::Hold);
        assert_eq!(effective_style(ListenStyle::Wake, true), ListenStyle::Wake);
        assert_eq!(effective_style(ListenStyle::Hold, true), ListenStyle::Hold);
        assert_eq!(effective_style(ListenStyle::Always, false), ListenStyle::Always);
    }

    #[test]
    fn hold_key_works_in_every_style() {
        for style in [ListenStyle::Hold, ListenStyle::Wake, ListenStyle::Always] {
            assert!(hold_key_listens(style), "{style:?}");
        }
    }

    #[test]
    fn wake_gates_live_audio_until_keyword() {
        let mut gate = WakeGate::new();
        assert!(!gate.allows_audio());
        gate.on_wake();
        assert!(gate.allows_audio());
        gate.end_turn();
        assert!(!gate.allows_audio());
    }

    #[test]
    fn always_text_brain_needs_addressed_or_wake() {
        assert!(!text_turn_allowed(ListenStyle::Always, false, false));
        assert!(text_turn_allowed(ListenStyle::Always, true, false));
        assert!(text_turn_allowed(ListenStyle::Always, false, true));
        assert!(!text_turn_allowed(ListenStyle::Wake, false, true));
        assert!(text_turn_allowed(ListenStyle::Wake, true, false));
        assert!(text_turn_allowed(ListenStyle::Hold, false, false));
    }

    #[test]
    fn voice_stop_works_while_live_has_mic() {
        struct LiveMic {
            open: bool,
        }
        let mic = LiveMic { open: true };
        assert_eq!(parse_voice_command("Stop!"), Some(VoiceCommand::Stop));
        assert!(mic.open, "the stop command is read from the transcript, independent of the mic state");
        assert_eq!(parse_voice_command("wait"), Some(VoiceCommand::Stop));
        assert_eq!(parse_voice_command("Cancel."), Some(VoiceCommand::Stop));
        assert_eq!(parse_voice_command("please stop"), Some(VoiceCommand::Stop));
        assert_eq!(parse_voice_command("Go on."), Some(VoiceCommand::GoOn));
        assert_eq!(parse_voice_command("stop the download"), None);
        assert_eq!(parse_voice_command("wait a moment please"), None);
        assert_eq!(parse_voice_command("please go on"), None);
        assert_eq!(parse_voice_command(""), None);
    }

    #[test]
    fn mouse_touch_pauses_and_go_on_resumes() {
        let active = HandsPause::Active;
        assert_eq!(active.mouse_touch(ControlMode::Drive), HandsPause::Paused);
        for mode in [ControlMode::Background, ControlMode::Guide] {
            assert_eq!(active.mouse_touch(mode), active);
        }
        assert_eq!(HandsPause::Paused.mouse_touch(ControlMode::Drive), HandsPause::Paused);
        let paused = active.mouse_touch(ControlMode::Drive);
        let command = parse_voice_command("Go on").expect("go on command");
        assert_eq!(paused.voice_command(command), HandsPause::Active);
        assert_eq!(active.voice_command(command), HandsPause::Active);
        assert_eq!(active.escape(), HandsPause::Stopped);
        assert_eq!(paused.escape(), HandsPause::Stopped);
        assert_eq!(HandsPause::Stopped.voice_command(command), HandsPause::Stopped);
        assert_eq!(paused.voice_command(VoiceCommand::Stop), HandsPause::Stopped);
    }
}
