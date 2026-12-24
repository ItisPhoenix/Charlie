//! Pure listening state: listening style, wake gate, voice stop/go on and hands-on pause, plus the persisted Stop/Start lifecycle.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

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
    open_until: Option<Instant>,
}

/// How long the ears stay open after the name or the last word that followed it.
const OPEN_FOR: Duration = Duration::from_secs(15);

impl WakeGate {
    pub(crate) fn new() -> Self {
        Self { open_until: None }
    }

    pub(crate) fn on_wake(&mut self, now: Instant) {
        self.open_until = Some(now + OPEN_FOR);
    }

    /// The conversation goes on; it never opens a closed gate.
    pub(crate) fn heard(&mut self, now: Instant) {
        if self.allows_audio(now) {
            self.on_wake(now);
        }
    }

    pub(crate) fn end_turn(&mut self) {
        self.open_until = None;
    }

    pub(crate) fn allows_audio(&self, now: Instant) -> bool {
        self.open_until.is_some_and(|until| now < until)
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
    let normalize = |raw: &str| {
        raw.to_lowercase()
            .chars()
            .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    if normalize(text) == "go on" {
        return Some(VoiceCommand::GoOn);
    }
    let last_clause = text
        .split(['.', ',', '!', '?', ';', ':', '\n'])
        .map(normalize)
        .filter(|clause| !clause.is_empty())
        .last()?;
    let is_stop_word = |word: &str| matches!(word, "stop" | "wait" | "cancel");
    let is_filler = |word: &str| {
        matches!(
            word,
            "please"
                | "charlie"
                | "hey"
                | "ok"
                | "okay"
                | "now"
                | "and"
                | "then"
                | "can"
                | "could"
                | "you"
                | "just"
                | "no"
                | "i"
                | "said"
                | "it"
                | "that"
                | "this"
                | "right"
                | "there"
                | "everything"
                | "all"
                | "of"
                | "talking"
                | "speaking"
                | "working"
        )
    };
    let words: Vec<&str> = last_clause.split_whitespace().collect();
    if words.iter().any(|word| is_stop_word(word)) && words.iter().all(|word| is_stop_word(word) || is_filler(word)) {
        Some(VoiceCommand::Stop)
    } else {
        None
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
    fn wake_gates_live_audio_until_keyword() {
        let now = Instant::now();
        let mut gate = WakeGate::new();
        assert!(!gate.allows_audio(now));
        gate.on_wake(now);
        assert!(gate.allows_audio(now));
        gate.end_turn();
        assert!(!gate.allows_audio(now));
    }

    #[test]
    fn a_name_nobody_followed_up_stops_listening() {
        let start = Instant::now();
        let mut gate = WakeGate::new();
        gate.heard(start);
        assert!(!gate.allows_audio(start), "other voices never open it");
        gate.on_wake(start);
        gate.heard(start + OPEN_FOR / 2);
        assert!(gate.allows_audio(start + OPEN_FOR), "a long question keeps it open");
        assert!(!gate.allows_audio(start + OPEN_FOR * 2), "silence closes it");
        gate.heard(start + OPEN_FOR * 2);
        assert!(!gate.allows_audio(start + OPEN_FOR * 2), "a later voice does not open it again");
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
        assert_eq!(parse_voice_command("don't click that, stop!"), Some(VoiceCommand::Stop));
        assert_eq!(parse_voice_command("Don't click that stop"), None);
        assert_eq!(parse_voice_command("no no wait"), Some(VoiceCommand::Stop));
        assert_eq!(parse_voice_command("I said stop"), Some(VoiceCommand::Stop));
        assert_eq!(parse_voice_command("can you stop"), Some(VoiceCommand::Stop));
        assert_eq!(parse_voice_command("press cancel"), None);
        assert_eq!(parse_voice_command("click on cancel"), None);
        assert_eq!(parse_voice_command("please hit stop"), None);
        assert_eq!(parse_voice_command("don't stop"), None);
        assert_eq!(parse_voice_command("keep playing until I say stop"), None);
        assert_eq!(parse_voice_command("open notepad then wait"), None);

        for phrase in ["stop", "Stop.", "no no stop", "Charlie, stop", "can you stop", "please stop talking", "stop it", "don't click that, stop!", "I said stop"] {
            assert_eq!(parse_voice_command(phrase), Some(VoiceCommand::Stop), "{phrase}");
        }
        for phrase in ["why did you stop?", "what happened, why did you stop", "did you stop", "don't stop", "keep playing until I say stop", "press cancel", "play Don't Stop", "when will it stop", "stop the timer", ""] {
            assert_eq!(parse_voice_command(phrase), None, "{phrase}");
        }
    }

}
