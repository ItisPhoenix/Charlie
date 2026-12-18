//! Default audio output detection (earphones or speakers) for Gemini Live echo handling.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutputKind {
    Earphones,
    Speakers,
}

impl OutputKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Earphones => "Earphones",
            Self::Speakers => "Speakers",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutputDevice {
    pub id: String,
    pub kind: OutputKind,
}

/// Pure: Windows endpoint form factor (EndpointFormFactor: speakers=1, line=2, headphones=3, headset=5) to earphones or speakers.
pub(crate) fn form_factor_kind(form_factor: i32) -> OutputKind {
    match form_factor {
        3 | 5 => OutputKind::Earphones,
        _ => OutputKind::Speakers,
    }
}

/// Pure: the output choice from Settings (`auto`, `earphones`, `speakers`).
pub(crate) fn effective_output(setting: &str, detected: Option<&OutputDevice>) -> OutputKind {
    match setting.trim().to_ascii_lowercase().as_str() {
        "earphones" => OutputKind::Earphones,
        "speakers" => OutputKind::Speakers,
        _ => detected.map_or(OutputKind::Speakers, |device| device.kind),
    }
}

/// Pure: with earphones the model cannot hear itself, so no echo tail is needed; speakers keep the configured tail.
pub(crate) fn echo_tail_ms(kind: OutputKind, configured_ms: u32) -> u32 {
    match kind {
        OutputKind::Earphones => 0,
        OutputKind::Speakers => configured_ms,
    }
}

/// Pure: earphones cannot feed the model its own voice, so the microphone stays open for barge-in.
/// Speakers keep the microphone closed while Charlie is speaking, so a live model never hears itself and loops.
pub(crate) fn voice_barge_in_allowed(kind: OutputKind, _aec_running: bool) -> bool {
    matches!(kind, OutputKind::Earphones)
}

/// Tracks the default output; returns the new device when the default id or kind changed.
#[derive(Debug, Default)]
pub(crate) struct OutputWatcher {
    last: Option<OutputDevice>,
}

impl OutputWatcher {
    pub(crate) fn observe(&mut self, device: Option<OutputDevice>) -> Option<OutputDevice> {
        let changed = match (&self.last, &device) {
            (Some(old), Some(new)) => old.id != new.id || old.kind != new.kind,
            (None, None) => false,
            _ => true,
        };
        if let Some(ref device) = device {
            self.last = Some(device.clone());
        }
        changed.then_some(device).flatten()
    }
}

/// Re-checks the default device through `OutputWatcher` and applies the Settings override.
pub(crate) struct OutputTracker {
    watcher: OutputWatcher,
    device: Option<OutputDevice>,
    setting: Option<String>,
    kind: OutputKind,
}

impl Default for OutputTracker {
    fn default() -> Self {
        Self { watcher: OutputWatcher::default(), device: None, setting: None, kind: OutputKind::Speakers }
    }
}

impl OutputTracker {
    /// Returns the new effective kind only when it changed.
    pub(crate) fn refresh(&mut self, setting: &str, detected: Option<OutputDevice>) -> Option<OutputKind> {
        let observed = self.watcher.observe(detected.clone());
        let device_changed = observed.is_some() || self.device != detected;
        let setting_changed = self.setting.as_deref() != Some(setting);
        if !device_changed && !setting_changed {
            return None;
        }
        self.device = detected;
        self.setting = Some(setting.to_string());
        let next = effective_output(setting, self.device.as_ref());
        let changed = self.kind != next;
        self.kind = next;
        changed.then_some(next)
    }

    pub(crate) fn kind(&self) -> OutputKind {
        self.kind
    }
}

#[cfg(windows)]
pub(crate) fn default_output() -> Option<OutputDevice> {
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, PKEY_AudioEndpoint_FormFactor};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let id_pwstr = device.GetId().ok()?;
        let id = id_pwstr.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id_pwstr.0.cast()));
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let variant = store.GetValue(&PKEY_AudioEndpoint_FormFactor).ok()?;
        let raw = variant.as_raw();
        if raw.Anonymous.Anonymous.vt != 19 {
            return Some(OutputDevice { id, kind: OutputKind::Speakers });
        }
        let form_factor = raw.Anonymous.Anonymous.Anonymous.ulVal as i32;
        Some(OutputDevice { id, kind: form_factor_kind(form_factor) })
    }
}

#[cfg(not(windows))]
pub(crate) fn default_output() -> Option<OutputDevice> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, kind: OutputKind) -> OutputDevice {
        OutputDevice { id: id.into(), kind }
    }

    #[test]
    fn headset_form_factor_detected_as_earphones() {
        assert_eq!(form_factor_kind(5), OutputKind::Earphones);
        assert_eq!(form_factor_kind(3), OutputKind::Earphones);
        assert_eq!(form_factor_kind(1), OutputKind::Speakers);
        assert_eq!(form_factor_kind(2), OutputKind::Speakers);
        assert_eq!(form_factor_kind(0), OutputKind::Speakers);
        assert_eq!(form_factor_kind(99), OutputKind::Speakers);
        assert_eq!(effective_output("auto", Some(&device("a", OutputKind::Earphones))), OutputKind::Earphones);
        assert_eq!(effective_output("auto", None), OutputKind::Speakers);
        assert_eq!(effective_output("speakers", Some(&device("a", OutputKind::Earphones))), OutputKind::Speakers);
        assert_eq!(effective_output("earphones", Some(&device("a", OutputKind::Speakers))), OutputKind::Earphones);
        assert_eq!(OutputKind::Earphones.label(), "Earphones");
        assert_eq!(OutputKind::Speakers.label(), "Speakers");
    }

    #[test]
    fn output_change_rechecks_device() {
        let mut watcher = OutputWatcher::default();
        let first = device("out-1", OutputKind::Speakers);
        assert_eq!(watcher.observe(Some(first.clone())), Some(first.clone()));
        assert_eq!(watcher.observe(Some(first.clone())), None);
        let next = device("out-2", OutputKind::Earphones);
        assert_eq!(watcher.observe(Some(next.clone())), Some(next.clone()));
        assert_eq!(watcher.observe(Some(next.clone())), None);
        let same_id_new_kind = device("out-2", OutputKind::Speakers);
        assert_eq!(watcher.observe(Some(same_id_new_kind.clone())), Some(same_id_new_kind));
    }

    #[test]
    fn output_tracker_rewires_effective_kind_on_device_change_and_manual_override() {
        let mut tracker = OutputTracker::default();
        assert_eq!(tracker.kind(), OutputKind::Speakers);
        let speakers = device("out-1", OutputKind::Speakers);
        assert_eq!(tracker.refresh("auto", Some(speakers.clone())), None);
        assert_eq!(tracker.refresh("auto", Some(speakers)), None);
        let earphones = device("out-2", OutputKind::Earphones);
        assert_eq!(tracker.refresh("auto", Some(earphones.clone())), Some(OutputKind::Earphones));
        assert_eq!(tracker.refresh("auto", Some(earphones.clone())), None);
        assert_eq!(tracker.refresh("speakers", Some(earphones.clone())), Some(OutputKind::Speakers));
        assert_eq!(tracker.refresh("speakers", Some(device("out-3", OutputKind::Earphones))), None);
        assert_eq!(tracker.refresh("earphones", Some(device("out-3", OutputKind::Earphones))), Some(OutputKind::Earphones));
        assert_eq!(tracker.refresh("auto", None), Some(OutputKind::Speakers));
    }

    #[test]
    fn speakers_keep_echo_gate() {
        assert_eq!(echo_tail_ms(OutputKind::Speakers, 600), 600);
        assert_eq!(echo_tail_ms(OutputKind::Earphones, 600), 0);
    }

    #[test]
    fn earphones_allow_voice_barge_in() {
        assert!(voice_barge_in_allowed(OutputKind::Earphones, false));
        assert!(voice_barge_in_allowed(OutputKind::Earphones, true));
    }

    #[test]
    fn speakers_never_barge_in_by_voice() {
        assert!(!voice_barge_in_allowed(OutputKind::Speakers, false));
        assert!(!voice_barge_in_allowed(OutputKind::Speakers, true), "speakers stay closed even with echo cancellation so Live cannot hear itself");
    }
}
