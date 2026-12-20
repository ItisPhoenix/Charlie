//! Watches the system state the island shows as short popups: output volume,
//! default output device and Caps Lock. Brightness and the microphone mode
//! are pushed by their setters through `emit_change`. Everything arrives at
//! the island as `island://system-change` `{ kind, value }`.

use std::sync::OnceLock;
#[cfg(windows)]
use std::time::{Duration, Instant};

use serde_json::{json, Value};
#[cfg(windows)]
use tauri::Emitter;
use tauri::{AppHandle, Runtime};

/// Tracks the last value of one watched setting. The first reading is the
/// baseline, so nothing fires at startup.
pub(crate) struct Changes<T> {
    last: Option<T>,
}

impl<T: PartialEq> Changes<T> {
    pub(crate) const fn new() -> Self {
        Self { last: None }
    }

    /// True only when a previous value existed and differs from `value`.
    pub(crate) fn observe(&mut self, value: T) -> bool {
        let changed = self.last.as_ref().is_some_and(|last| *last != value);
        self.last = Some(value);
        changed
    }
}

static EMIT: OnceLock<Box<dyn Fn(&str, Value) + Send + Sync>> = OnceLock::new();

/// Sends an event to the island window; a no-op before the watcher starts.
pub(crate) fn emit_island(event: &str, payload: Value) {
    if let Some(emit) = EMIT.get() {
        emit(event, payload);
    }
}

/// Sends one system change to the island.
pub(crate) fn emit_change(kind: &str, value: Value) {
    emit_island("island://system-change", json!({ "kind": kind, "value": value }));
}

#[cfg(windows)]
fn caps_lock_on() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CAPITAL};
    (unsafe { GetKeyState(VK_CAPITAL as i32) } & 1) != 0
}

#[cfg(not(windows))]
fn caps_lock_on() -> bool {
    false
}

/// Battery state from `GetSystemPowerStatus`; None without a battery or with an unknown reading.
pub(crate) fn battery_from_status(ac_line: u8, flag: u8, percent: u8) -> Option<Battery> {
    if flag == 128 || flag == 255 || percent == 255 || percent > 100 {
        return None;
    }
    Some(Battery { percent: u32::from(percent), charging: ac_line == 1 })
}

#[cfg(windows)]
fn read_battery() -> Option<Battery> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return None;
    }
    battery_from_status(status.ACLineStatus, status.BatteryFlag, status.BatteryLifePercent)
}

#[cfg(not(windows))]
fn read_battery() -> Option<Battery> {
    None
}

/// Wi-Fi is connected only on a Wi-Fi profile; the name is kept only while connected.
pub(crate) fn wifi_state(is_wlan: Option<bool>, name: Option<String>) -> (bool, Option<String>) {
    if is_wlan == Some(true) {
        (true, name)
    } else {
        (false, None)
    }
}

#[cfg(windows)]
fn read_wifi() -> (bool, Option<String>) {
    use windows::Networking::Connectivity::NetworkInformation;
    let profile = NetworkInformation::GetInternetConnectionProfile().ok();
    let is_wlan = profile.as_ref().and_then(|profile| profile.IsWlanConnectionProfile().ok());
    let name = profile
        .as_ref()
        .and_then(|profile| profile.ProfileName().ok())
        .map(|name| name.to_string())
        .filter(|name| !name.is_empty());
    wifi_state(is_wlan, name)
}

#[cfg(not(windows))]
fn read_wifi() -> (bool, Option<String>) {
    (false, None)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Battery {
    pub percent: u32,
    pub charging: bool,
}

/// Charge levels that each announce once per discharge, highest first.
const BATTERY_LEVELS: [u32; 3] = [20, 10, 5];

fn passed_levels(percent: u32) -> [bool; 3] {
    BATTERY_LEVELS.map(|level| percent <= level)
}

/// Battery popups: each plug or unplug, and each low level once per discharge.
pub(crate) struct BatteryWatch {
    last: Option<Battery>,
    announced: [bool; 3],
}

impl BatteryWatch {
    pub(crate) const fn new() -> Self {
        Self { last: None, announced: [false; 3] }
    }

    /// The reading to announce now, if any.
    pub(crate) fn observe(&mut self, now: Battery) -> Option<Battery> {
        let Some(last) = self.last.replace(now) else {
            // The first reading is a baseline: levels already passed never announce.
            self.announced = passed_levels(now.percent);
            return None;
        };
        if last.charging != now.charging {
            self.announced = if now.charging { [false; 3] } else { passed_levels(now.percent) };
            return Some(now);
        }
        if now.charging {
            return None;
        }
        let mut crossed = false;
        for (announced, level) in self.announced.iter_mut().zip(BATTERY_LEVELS) {
            if !*announced && now.percent <= level {
                *announced = true;
                crossed = true;
            }
        }
        crossed.then_some(now)
    }
}

#[cfg(windows)]
pub(crate) fn spawn_watch<R: Runtime>(app: AppHandle<R>) {
    let audio_events = app.clone();
    let _ = EMIT.set(Box::new(move |event, payload| {
        let _ = app.emit_to("island", event, payload);
    }));
    std::thread::Builder::new()
        .name("charlie-system-watch".into())
        .spawn(move || {
            let mut volume = Changes::new();
            let mut device = Changes::new();
            let mut caps = Changes::new();
            let mut battery = BatteryWatch::new();
            let mut wifi = Changes::new();
            let mut tick: u32 = 0;
            loop {
                // 50 ms base tick: Caps Lock every 150 ms, the detected output every
                // 200 ms (debounced 300 ms before emitting), volume every 500 ms and
                // the output device popup every 2000 ms.
                if tick % 4 == 0 {
                    if let Some(output) = crate::platform::audio_output::poll_output(Instant::now()) {
                        let _ = audio_events.emit("audio://output", &output);
                    }
                }
                if tick % 3 == 0 {
                    let on = caps_lock_on();
                    if caps.observe(on) {
                        emit_change("caps-lock", json!(on));
                    }
                }
                if tick % 10 == 0 {
                    let read = crate::system::system_control::default_render_snapshot();
                    if let Some(snapshot) = &read {
                        if volume.observe((snapshot.percent, snapshot.muted)) {
                            emit_change("volume", json!({ "percent": snapshot.percent, "muted": snapshot.muted }));
                        }
                        if tick % 40 == 0 && device.observe(snapshot.device.clone()) {
                            emit_change("audio-device", json!(snapshot.device));
                        }
                    }
                }
                if tick == 0 {
                    if let Some(now) = read_battery().and_then(|reading| battery.observe(reading)) {
                        emit_change("battery", json!({ "percent": now.percent, "charging": now.charging }));
                    }
                    let (connected, name) = read_wifi();
                    if wifi.observe((connected, name.clone())) {
                        emit_change("wifi", json!({ "connected": connected, "name": name }));
                    }
                }
                tick = tick.wrapping_add(1) % 40;
                std::thread::sleep(Duration::from_millis(50));
            }
        })
        .ok();
}

#[cfg(not(windows))]
pub(crate) fn spawn_watch<R: Runtime>(_app: AppHandle<R>) {}

#[cfg(test)]
mod tests {
    use super::{battery_from_status, wifi_state, Battery, BatteryWatch, Changes};

    fn battery(percent: u32, charging: bool) -> Battery {
        Battery { percent, charging }
    }

    #[test]
    fn no_battery_or_an_unknown_reading_is_not_a_battery() {
        assert_eq!(battery_from_status(1, 128, 50), None);
        assert_eq!(battery_from_status(0, 255, 50), None);
        assert_eq!(battery_from_status(0, 1, 255), None);
    }

    #[test]
    fn a_battery_reports_its_charge_and_whether_the_charger_is_connected() {
        assert_eq!(battery_from_status(1, 8, 64), Some(battery(64, true)));
        assert_eq!(battery_from_status(0, 2, 19), Some(battery(19, false)));
    }

    #[test]
    fn the_first_battery_reading_is_only_a_baseline() {
        let mut watch = BatteryWatch::new();
        assert_eq!(watch.observe(battery(15, false)), None);
    }

    #[test]
    fn each_low_level_is_announced_once_per_discharge() {
        let mut watch = BatteryWatch::new();
        watch.observe(battery(40, false));
        assert_eq!(watch.observe(battery(20, false)), Some(battery(20, false)));
        assert_eq!(watch.observe(battery(19, false)), None);
        assert_eq!(watch.observe(battery(10, false)), Some(battery(10, false)));
        assert_eq!(watch.observe(battery(5, false)), Some(battery(5, false)));
        assert_eq!(watch.observe(battery(4, false)), None);
    }

    #[test]
    fn plugging_in_and_out_is_announced_and_rearms_the_levels() {
        let mut watch = BatteryWatch::new();
        watch.observe(battery(40, false));
        assert_eq!(watch.observe(battery(30, true)), Some(battery(30, true)));
        assert_eq!(watch.observe(battery(20, true)), None);
        assert_eq!(watch.observe(battery(19, false)), Some(battery(19, false)));
        assert_eq!(watch.observe(battery(10, false)), Some(battery(10, false)));
    }

    #[test]
    fn a_level_already_passed_at_the_baseline_is_not_announced_later() {
        let mut watch = BatteryWatch::new();
        watch.observe(battery(15, false));
        assert_eq!(watch.observe(battery(14, false)), None);
    }

    #[test]
    fn wifi_is_connected_only_on_a_wlan_profile() {
        assert_eq!(wifi_state(Some(true), Some("Home".into())), (true, Some("Home".into())));
        assert_eq!(wifi_state(Some(false), Some("Wired".into())), (false, None));
        assert_eq!(wifi_state(None, None), (false, None));
    }

    #[test]
    fn the_first_reading_is_only_a_baseline() {
        let mut changes = Changes::new();
        assert!(!changes.observe(40));
    }

    #[test]
    fn only_a_different_value_counts_as_a_change() {
        let mut changes = Changes::new();
        changes.observe((40, false));
        assert!(!changes.observe((40, false)));
        assert!(changes.observe((41, false)));
        assert!(changes.observe((41, true)));
        assert!(!changes.observe((41, true)));
    }
}
