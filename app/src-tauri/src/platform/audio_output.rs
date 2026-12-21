//! Default audio output detection (earphones or speakers) for Gemini Live echo handling.

use serde::Serialize;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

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
    pub name: String,
    pub bluetooth: bool,
}

/// Event and Settings payload for the current default output; no endpoint id is exposed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OutputState {
    pub kind: OutputKind,
    pub name: String,
    pub bluetooth: bool,
}

impl OutputState {
    fn from_device(device: Option<&OutputDevice>) -> Self {
        match device {
            Some(device) => Self { kind: device.kind, name: device.name.clone(), bluetooth: device.bluetooth },
            None => Self { kind: OutputKind::Speakers, name: String::new(), bluetooth: false },
        }
    }
}

/// Windows endpoint form factor values (mmdeviceapi.h EndpointFormFactor).
const FORM_FACTOR_SPEAKERS: i32 = 1;
const FORM_FACTOR_LINE_LEVEL: i32 = 2;
const FORM_FACTOR_HEADPHONES: i32 = 3;
const FORM_FACTOR_HEADSET: i32 = 5;
const FORM_FACTOR_HANDSET: i32 = 6;
const FORM_FACTOR_DIGITAL_PASSTHROUGH: i32 = 7;
const FORM_FACTOR_SPDIF: i32 = 8;
const FORM_FACTOR_DIGITAL_DISPLAY: i32 = 9;

/// Last-resort friendly-name words; generic hardware words only, never brand names.
const HEADPHONE_NAME_WORDS: [&str; 11] = ["headphone", "headset", "earphone", "earbud", "ear bud", "buds", "hands-free", "hands free", "in-ear", "on-ear", "over-ear"];

/// Pure: the bus enumerator says Bluetooth audio (A2DP, hands-free or LE).
pub(crate) fn is_bluetooth_bus(enumerator: &str) -> bool {
    let bus = enumerator.trim().to_ascii_lowercase();
    bus.starts_with("bthenum") || bus.starts_with("bthhfenum") || bus.starts_with("bthle")
}

fn is_bluetooth_hands_free(enumerator: &str) -> bool {
    enumerator.trim().to_ascii_lowercase().starts_with("bthhfenum")
}

fn name_suggests_headphones(friendly_name: &str) -> bool {
    let name = friendly_name.to_ascii_lowercase();
    HEADPHONE_NAME_WORDS.iter().any(|word| name.contains(word))
}

/// Pure: Windows endpoint form factor (speakers=1, line=2, headphones=3, headset=5, handset=6) to earphones or speakers.
pub(crate) fn form_factor_kind(form_factor: i32) -> OutputKind {
    match form_factor {
        FORM_FACTOR_HEADPHONES | FORM_FACTOR_HEADSET | FORM_FACTOR_HANDSET => OutputKind::Earphones,
        _ => OutputKind::Speakers,
    }
}

/// Pure mapping from the default endpoint's form factor, bus enumerator and friendly name.
/// Form factor and bus come first; the friendly name is consulted only when those are
/// inconclusive, using generic headphone/headset/earbud words. A Bluetooth endpoint whose name
/// says headphones/earbuds is treated as earphones even when Windows reports a speaker form
/// factor, because Bluetooth headsets commonly expose the A2DP sink as "Speakers". Unknown
/// endpoints stay on Speakers, the safe choice for echo handling.
pub(crate) fn output_kind(form_factor: i32, enumerator: &str, friendly_name: &str) -> OutputKind {
    if is_bluetooth_hands_free(enumerator) {
        return OutputKind::Earphones;
    }
    if is_bluetooth_bus(enumerator) && name_suggests_headphones(friendly_name) {
        return OutputKind::Earphones;
    }
    match form_factor {
        FORM_FACTOR_HEADPHONES | FORM_FACTOR_HEADSET | FORM_FACTOR_HANDSET => return OutputKind::Earphones,
        FORM_FACTOR_SPEAKERS
        | FORM_FACTOR_LINE_LEVEL
        | FORM_FACTOR_DIGITAL_PASSTHROUGH
        | FORM_FACTOR_SPDIF
        | FORM_FACTOR_DIGITAL_DISPLAY => return OutputKind::Speakers,
        _ => {}
    }
    if name_suggests_headphones(friendly_name) {
        OutputKind::Earphones
    } else {
        OutputKind::Speakers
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

/// Pure: start-of-speech VAD sensitivity. Barge-in needs a quick start where the microphone stays
/// open while Charlie speaks (earphones, or speakers with echo cancellation); elsewhere the
/// configured sensitivity is kept for the end of speech and the start follows the same setting.
pub(crate) fn start_speech_sensitivity(kind: OutputKind, aec_running: bool, configured: &str) -> &'static str {
    if voice_barge_in_allowed(kind, aec_running) || aec_running || configured.trim().eq_ignore_ascii_case("high") {
        "START_SENSITIVITY_HIGH"
    } else {
        "START_SENSITIVITY_LOW"
    }
}

/// Pure: whether local voice-activity barge-in may stop Charlie's own playback. Earphones never
/// echo Charlie back; with echo cancellation speakers are safe too. Plain speakers stay server-only,
/// because a local detector would hear Charlie's own voice.
pub(crate) fn local_barge_in_allowed(kind: OutputKind, aec_running: bool) -> bool {
    matches!(kind, OutputKind::Earphones) || aec_running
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

/// Pure debounce used for output-change events: the first reading is the baseline,
/// and a different reading commits only after it has stayed unchanged for `window`.
/// Flapping back before the window expires cancels the pending change.
#[derive(Debug)]
pub(crate) struct Debounce<T> {
    window: Duration,
    committed: Option<T>,
    pending: Option<(T, Instant)>,
}

impl<T: Clone + PartialEq> Debounce<T> {
    pub(crate) fn new(window: Duration) -> Self {
        Self { window, committed: None, pending: None }
    }

    pub(crate) fn committed(&self) -> Option<&T> {
        self.committed.as_ref()
    }

    pub(crate) fn observe(&mut self, now: Instant, value: T) -> Option<T> {
        if self.committed.is_none() {
            self.committed = Some(value);
            return None;
        }
        if self.committed.as_ref() == Some(&value) {
            self.pending = None;
            return None;
        }
        match &self.pending {
            Some((pending, since)) if pending == &value => {
                if now.saturating_duration_since(*since) >= self.window {
                    self.pending = None;
                    self.committed = Some(value.clone());
                    Some(value)
                } else {
                    None
                }
            }
            _ => {
                self.pending = Some((value, now));
                None
            }
        }
    }
}

const OUTPUT_DEBOUNCE: Duration = Duration::from_millis(300);

struct OutputRuntime {
    debounce: Debounce<Option<OutputDevice>>,
    initialized: bool,
    cached: Option<OutputDevice>,
}

impl OutputRuntime {
    fn new() -> Self {
        Self { debounce: Debounce::new(OUTPUT_DEBOUNCE), initialized: false, cached: None }
    }
}

static RUNTIME: OnceLock<Mutex<OutputRuntime>> = OnceLock::new();

fn runtime() -> &'static Mutex<OutputRuntime> {
    RUNTIME.get_or_init(|| Mutex::new(OutputRuntime::new()))
}

/// Cheap cached getter for the default output. Probes once if the watcher has not
/// run yet; afterwards it returns the last committed (debounced) reading.
pub(crate) fn default_output() -> Option<OutputDevice> {
    {
        let state = crate::lock_recovering(runtime());
        if state.initialized {
            return state.cached.clone();
        }
    }
    let probed = probe_output();
    let mut state = crate::lock_recovering(runtime());
    if !state.initialized {
        state.initialized = true;
        state.cached = probed;
    }
    state.cached.clone()
}

/// Current default output in the event/Settings payload shape.
pub(crate) fn current_state() -> OutputState {
    OutputState::from_device(default_output().as_ref())
}

/// One watcher poll: probes the default endpoint, updates the cache for the baseline
/// or a settled change, and returns the event payload only when a real change has
/// stayed unchanged for the 300 ms debounce window. The first reading is the baseline.
pub(crate) fn poll_output(now: Instant) -> Option<OutputState> {
    let probed = probe_output();
    let mut state = crate::lock_recovering(runtime());
    let had_baseline = state.debounce.committed().is_some();
    let changed = state.debounce.observe(now, probed);
    if !had_baseline {
        state.cached = state.debounce.committed().cloned().flatten();
        state.initialized = true;
        return None;
    }
    let next = changed?;
    state.cached = next.clone();
    state.initialized = true;
    Some(OutputState::from_device(next.as_ref()))
}

#[cfg(windows)]
fn device_key(pid: u32) -> windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY {
    windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid,
    }
}

#[cfg(windows)]
fn property_string(store: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore, key: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY) -> Option<String> {
    let variant = unsafe { store.GetValue(key) }.ok()?;
    let raw = variant.as_raw();
    unsafe {
        if raw.Anonymous.Anonymous.vt != 31 {
            return None;
        }
        let ptr = raw.Anonymous.Anonymous.Anonymous.pwszVal;
        if ptr.is_null() {
            return None;
        }
        let text = windows::core::PWSTR(ptr).to_string().ok()?;
        let text = text.trim().to_string();
        (!text.is_empty()).then_some(text)
    }
}

#[cfg(windows)]
fn property_u32(store: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore, key: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY) -> Option<u32> {
    let variant = unsafe { store.GetValue(key) }.ok()?;
    let raw = variant.as_raw();
    unsafe {
        if raw.Anonymous.Anonymous.vt != 19 {
            return None;
        }
        Some(raw.Anonymous.Anonymous.Anonymous.ulVal)
    }
}

#[cfg(windows)]
fn probe_output() -> Option<OutputDevice> {
    crate::platform::com::on_com_thread(probe_output_on_com)
}

#[cfg(windows)]
fn probe_output_on_com() -> Option<OutputDevice> {
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, PKEY_AudioEndpoint_FormFactor};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};

    let enumerator: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.ok()?;
    let id_pwstr = unsafe { device.GetId() }.ok()?;
    let id = unsafe { id_pwstr.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(id_pwstr.0.cast())) };
    let (form_factor, name, enumerator_name) = match unsafe { device.OpenPropertyStore(STGM_READ) } {
        Ok(store) => {
            let form_factor = property_u32(&store, &PKEY_AudioEndpoint_FormFactor).map_or(-1, |value| value as i32);
            let name = property_string(&store, &device_key(14)).unwrap_or_default();
            let enumerator_name = property_string(&store, &device_key(24)).unwrap_or_default();
            (form_factor, name, enumerator_name)
        }
        Err(_) => (-1, String::new(), String::new()),
    };
    let kind = output_kind(form_factor, &enumerator_name, &name);
    let bluetooth = is_bluetooth_bus(&enumerator_name);
    Some(OutputDevice { id, kind, name, bluetooth })
}

#[cfg(not(windows))]
fn probe_output() -> Option<OutputDevice> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, kind: OutputKind) -> OutputDevice {
        OutputDevice { id: id.into(), kind, name: String::new(), bluetooth: false }
    }

    fn named(id: &str, kind: OutputKind, name: &str, bluetooth: bool) -> OutputDevice {
        OutputDevice { id: id.into(), kind, name: name.into(), bluetooth }
    }

    #[test]
    fn headset_form_factor_detected_as_earphones() {
        assert_eq!(form_factor_kind(6), OutputKind::Earphones);
        assert_eq!(form_factor_kind(5), OutputKind::Earphones);
        assert_eq!(form_factor_kind(3), OutputKind::Earphones);
        assert_eq!(form_factor_kind(1), OutputKind::Speakers);
        assert_eq!(form_factor_kind(2), OutputKind::Speakers);
        assert_eq!(form_factor_kind(9), OutputKind::Speakers);
        assert_eq!(form_factor_kind(0), OutputKind::Speakers);
        assert_eq!(form_factor_kind(99), OutputKind::Speakers);
        assert_eq!(effective_output("auto", Some(&device("a", OutputKind::Earphones))), OutputKind::Earphones);
        assert_eq!(effective_output("auto", None), OutputKind::Speakers);
        assert_eq!(effective_output("speakers", Some(&device("a", OutputKind::Earphones))), OutputKind::Speakers);
        assert_eq!(effective_output("earphones", Some(&device("a", OutputKind::Speakers))), OutputKind::Earphones);
        assert_eq!(effective_output("earphones", None), OutputKind::Earphones);
        assert_eq!(effective_output("Earphones", Some(&device("a", OutputKind::Speakers))), OutputKind::Earphones);
        assert_eq!(effective_output("legacy", Some(&device("a", OutputKind::Earphones))), OutputKind::Earphones);
        assert_eq!(OutputKind::Earphones.label(), "Earphones");
        assert_eq!(OutputKind::Speakers.label(), "Speakers");
    }

    #[test]
    fn output_kind_maps_wired_bluetooth_usb_hdmi_speakers_and_unknown() {
        // Wired headphones and headset.
        assert_eq!(output_kind(3, "HDAUDIO", "Headphones (Realtek Audio)"), OutputKind::Earphones);
        assert_eq!(output_kind(5, "HDAUDIO", "Headset (Realtek Audio)"), OutputKind::Earphones);
        assert_eq!(output_kind(6, "HDAUDIO", "Handset"), OutputKind::Earphones);
        // Bluetooth A2DP headphones/earbuds.
        assert_eq!(output_kind(3, "BTHENUM", "Wireless Headphones"), OutputKind::Earphones);
        assert_eq!(output_kind(0, "BTHENUM", "Wireless Earbuds"), OutputKind::Earphones);
        assert_eq!(output_kind(0, "BTHENUM", "My Buds"), OutputKind::Earphones);
        // A Bluetooth headset often reports a speaker form factor for its A2DP sink; its name still says earphones.
        assert_eq!(output_kind(1, "BTHENUM", "Wireless Earbuds"), OutputKind::Earphones);
        assert_eq!(output_kind(1, "BTHENUM", "Bluetooth Speaker"), OutputKind::Speakers, "a speaker stays a speaker");
        // Bluetooth hands-free profile is always a headset, even with an odd form factor.
        assert_eq!(output_kind(0, "BTHHFENUM", "Hands-Free AG Audio"), OutputKind::Earphones);
        assert_eq!(output_kind(1, "BTHHFENUM", "Headset"), OutputKind::Earphones);
        // USB headsets (form factor or generic name fallback).
        assert_eq!(output_kind(5, "USB", "USB Audio"), OutputKind::Earphones);
        assert_eq!(output_kind(0, "USB", "USB Headset"), OutputKind::Earphones);
        // HDMI/monitor and digital speakers.
        assert_eq!(output_kind(9, "HDAUDIO", "Digital Audio (HDMI)"), OutputKind::Speakers);
        assert_eq!(output_kind(8, "HDAUDIO", "Digital Output (S/PDIF)"), OutputKind::Speakers);
        // Built-in and external speakers, including Bluetooth speakers.
        assert_eq!(output_kind(1, "HDAUDIO", "Speakers (Realtek Audio)"), OutputKind::Speakers);
        assert_eq!(output_kind(2, "HDAUDIO", "Line Out"), OutputKind::Speakers);
        assert_eq!(output_kind(1, "USB", "Speakers (USB Audio)"), OutputKind::Speakers);
        assert_eq!(output_kind(1, "BTHENUM", "Bluetooth Speaker"), OutputKind::Speakers);
        // Unknown devices stay on Speakers; no brand-name recognition.
        assert_eq!(output_kind(10, "HDAUDIO", "Book Audio"), OutputKind::Speakers);
        assert_eq!(output_kind(0, "BTHENUM", "Mystery Audio"), OutputKind::Speakers);
        assert_eq!(output_kind(-1, "", ""), OutputKind::Speakers);
    }

    #[test]
    fn bluetooth_bus_detected_from_enumerator() {
        assert!(is_bluetooth_bus("BTHENUM"));
        assert!(is_bluetooth_bus("BTHHFENUM"));
        assert!(is_bluetooth_bus(" bthhfenum "));
        assert!(!is_bluetooth_bus("USB"));
        assert!(!is_bluetooth_bus("HDAUDIO"));
        assert!(!is_bluetooth_bus(""));
    }

    #[test]
    fn output_state_serializes_event_payload() {
        let device = named("out-1", OutputKind::Earphones, "Headphones (Bluetooth)", true);
        let state = OutputState::from_device(Some(&device));
        assert_eq!(
            serde_json::to_value(&state).unwrap(),
            serde_json::json!({ "kind": "earphones", "name": "Headphones (Bluetooth)", "bluetooth": true })
        );
        let missing = OutputState::from_device(None);
        assert_eq!(
            serde_json::to_value(&missing).unwrap(),
            serde_json::json!({ "kind": "speakers", "name": "", "bluetooth": false })
        );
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
    fn debounce_baseline_and_only_commits_a_settled_change() {
        let start = Instant::now();
        let mut debounce: Debounce<Option<OutputDevice>> = Debounce::new(Duration::from_millis(300));
        let speakers = Some(device("out-1", OutputKind::Speakers));
        let earphones = Some(device("out-2", OutputKind::Earphones));
        assert_eq!(debounce.observe(start, speakers.clone()), None);
        assert_eq!(debounce.committed(), Some(&speakers));
        assert_eq!(debounce.observe(start + Duration::from_millis(100), speakers.clone()), None);
        assert_eq!(debounce.observe(start + Duration::from_millis(1000), earphones.clone()), None);
        assert_eq!(debounce.committed(), Some(&speakers));
        assert_eq!(debounce.observe(start + Duration::from_millis(1299), earphones.clone()), None);
        assert_eq!(debounce.observe(start + Duration::from_millis(1300), earphones.clone()), Some(earphones.clone()));
        assert_eq!(debounce.committed(), Some(&earphones));
        assert_eq!(debounce.observe(start + Duration::from_millis(2000), earphones), None);
    }

    #[test]
    fn debounce_drops_a_flap_and_commits_missing_device_after_window() {
        let start = Instant::now();
        let mut debounce: Debounce<Option<OutputDevice>> = Debounce::new(Duration::from_millis(300));
        let speakers = Some(device("out-1", OutputKind::Speakers));
        let earphones = Some(device("out-2", OutputKind::Earphones));
        assert_eq!(debounce.observe(start, speakers.clone()), None);
        // Flap to earphones and back before the debounce window completes.
        assert_eq!(debounce.observe(start + Duration::from_millis(100), earphones.clone()), None);
        assert_eq!(debounce.observe(start + Duration::from_millis(250), speakers.clone()), None);
        assert_eq!(debounce.observe(start + Duration::from_millis(500), earphones.clone()), None);
        assert_eq!(debounce.committed(), Some(&speakers));
        assert_eq!(debounce.observe(start + Duration::from_millis(800), earphones.clone()), Some(earphones));
        // The default endpoint disappearing is also a settled change.
        assert_eq!(debounce.observe(start + Duration::from_millis(900), None), None);
        assert_eq!(debounce.observe(start + Duration::from_millis(1200), None), Some(None));
        assert_eq!(debounce.committed().cloned().flatten(), None);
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

    #[test]
    fn start_of_speech_is_quick_for_barge_in_outputs() {
        // Earphones: the mic stays open, so a quick start lets the user talk over Charlie.
        assert_eq!(start_speech_sensitivity(OutputKind::Earphones, false, "low"), "START_SENSITIVITY_HIGH");
        // Speakers with echo cancellation can also hear the user while Charlie speaks.
        assert_eq!(start_speech_sensitivity(OutputKind::Speakers, true, "low"), "START_SENSITIVITY_HIGH");
        // Plain speakers keep the user's setting; the mic is closed during playback anyway.
        assert_eq!(start_speech_sensitivity(OutputKind::Speakers, false, "low"), "START_SENSITIVITY_LOW");
        assert_eq!(start_speech_sensitivity(OutputKind::Speakers, false, "high"), "START_SENSITIVITY_HIGH");
        assert_eq!(start_speech_sensitivity(OutputKind::Speakers, false, ""), "START_SENSITIVITY_LOW");
    }

    #[test]
    fn local_barge_in_follows_what_the_microphone_can_hear_cleanly() {
        assert!(local_barge_in_allowed(OutputKind::Earphones, false), "earphones never echo Charlie back");
        assert!(local_barge_in_allowed(OutputKind::Speakers, true), "echo cancellation makes speakers safe");
        assert!(!local_barge_in_allowed(OutputKind::Speakers, false), "a local detector on plain speakers would hear Charlie");
    }
}
