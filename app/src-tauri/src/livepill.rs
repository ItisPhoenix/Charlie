//! Floating Realtime controls and long-task row: a focusless, draggable, always-on-top pill window.
//! Visibility, size and position are owned here from the same notch state stream the island receives.

use serde_json::{json, Map, Value};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize};

const LABEL: &str = "livepill";
/// Logical window width: 280 content + 10 px side padding.
pub(crate) const WINDOW_WIDTH: f64 = 300.0;
/// Logical heights matching the CSS rows: controls only, one job row, or both.
pub(crate) const CONTROLS_HEIGHT: f64 = 52.0;
pub(crate) const JOB_HEIGHT: f64 = 46.0;
pub(crate) const BOTH_HEIGHT: f64 = 88.0;
/// Default inset from the primary monitor work area's bottom-right corner.
const DEFAULT_MARGIN: i32 = 16;

#[derive(Default)]
struct Runtime {
    live_active: bool,
    local_active: bool,
    last_listen: Option<Value>,
    last_live: Option<Value>,
    local_listen: Option<Value>,
    /// Listening-session status/error shown on the pill while always listening is active.
    status: Option<Value>,
    shown: bool,
    rows: (bool, bool),
    /// Logical size the page measured for its pill; the window matches it so no empty margin takes clicks.
    fit: Option<(f64, f64)>,
}

/// Where a listening-session status/error is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateTarget {
    Pill,
    Notch,
}

/// What `on_state` tells `notch::emit_state` to do with the original payload.
pub(crate) enum StateRoute {
    Forward,
    Pill(Option<Value>),
}

static RUNTIME: Mutex<Runtime> = Mutex::new(Runtime { live_active: false, local_active: false, last_listen: None, last_live: None, local_listen: None, status: None, shown: false, rows: (false, false), fit: None });
/// Serializes visibility/row changes so a job event and a state event cannot apply out of order.
static REFRESH: Mutex<()> = Mutex::new(());

/// Pure: whether a state payload is active always listening (Gemini Live or a local/wake loop), mirroring `isAlwaysListening` in TS.
pub(crate) fn is_always_listen(payload: &Value) -> bool {
    payload.get("kind").and_then(Value::as_str) == Some("listen")
        && payload.get("continuous").and_then(Value::as_bool) == Some(true)
        && matches!(payload.get("style").and_then(Value::as_str), Some("always") | Some("wake") | None)
}

/// Pure: Some(true) starts a live state, Some(false) ends it on idle, None is another owner's message.
pub(crate) fn live_activity(payload: &Value) -> Option<bool> {
    if payload.get("from").and_then(Value::as_str) != Some("live") {
        return None;
    }
    match payload.get("kind").and_then(Value::as_str)? {
        "idle" => Some(false),
        "tick" => None,
        _ => Some(true),
    }
}

/// Pure: Some(true) for an active local/wake listen state, Some(false) on idle, None for other listen-owner messages.
pub(crate) fn listen_activity(payload: &Value) -> Option<bool> {
    if payload.get("from").and_then(Value::as_str) != Some("listen") {
        return None;
    }
    match payload.get("kind").and_then(Value::as_str)? {
        "idle" => Some(false),
        _ if is_always_listen(payload) => Some(true),
        _ => None,
    }
}

/// Pure: whether listening controls belong on the floating pill.
pub(crate) fn show_controls(always_listen: bool, live_state_active: bool, realtime_continuous: bool) -> bool {
    always_listen || (live_state_active && realtime_continuous)
}

/// Pure: whether a state payload is a listening-session status/error (Gemini Live or the local loop).
pub(crate) fn is_listening_status(payload: &Value) -> bool {
    let Some(kind) = payload.get("kind").and_then(Value::as_str) else { return false };
    if !matches!(kind, "status" | "reconnecting") {
        return false;
    }
    match payload.get("from").and_then(Value::as_str) {
        Some("live" | "listen") => true,
        Some(_) => false,
        None => {
            kind == "reconnecting"
                || payload.get("reconnecting").and_then(Value::as_bool) == Some(true)
                || payload.get("retry_in_s").is_some()
                || payload.get("caption").and_then(Value::as_str).is_some_and(|caption| caption.starts_with("Gemini Live:") || caption.starts_with("Listening unavailable:"))
        }
    }
}

/// Pure: listening-session status/errors go to the floating pill while it is visible, otherwise to the notch.
pub(crate) fn status_target(payload: &Value, pill_visible: bool) -> StateTarget {
    if pill_visible && is_listening_status(payload) { StateTarget::Pill } else { StateTarget::Notch }
}

/// Pure: the pill is shown while Live controls are active or any job is running.
pub(crate) fn should_show(controls: bool, job_running: bool) -> bool {
    controls || job_running
}

/// Pure: logical window size for the rows currently shown.
pub(crate) fn pill_size(controls: bool, job_running: bool) -> (f64, f64) {
    let height = match (controls, job_running) {
        (true, true) => BOTH_HEIGHT,
        (true, false) => CONTROLS_HEIGHT,
        (false, true) => JOB_HEIGHT,
        (false, false) => 0.0,
    };
    (WINDOW_WIDTH, height)
}

/// Pure: keeps a window's top-left inside a work area; a window larger than the area pins to its origin.
pub(crate) fn clamp_position(pos: (i32, i32), size: (u32, u32), area: (i32, i32, u32, u32)) -> (i32, i32) {
    let (ax, ay, aw, ah) = area;
    let max_x = i64::from(ax) + (i64::from(aw) - i64::from(size.0)).max(0);
    let max_y = i64::from(ay) + (i64::from(ah) - i64::from(size.1)).max(0);
    let clamp = |value: i32, min: i32, max: i64| -> i32 {
        i64::from(value).clamp(i64::from(min), max).min(i64::from(i32::MAX)) as i32
    };
    (clamp(pos.0, ax, max_x), clamp(pos.1, ay, max_y))
}

/// Pure: default bottom-right inset of the primary work area.
pub(crate) fn default_position(size: (u32, u32), area: (i32, i32, u32, u32)) -> (i32, i32) {
    let (ax, ay, aw, ah) = area;
    let desired = |origin: i32, span: u32, length: u32| -> i32 {
        (i64::from(origin) + i64::from(span) - i64::from(length) - i64::from(DEFAULT_MARGIN))
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    };
    clamp_position((desired(ax, aw, size.0), desired(ay, ah, size.1)), size, area)
}

/// Shows the pill hidden and out of captures; visibility follows notch states and jobs.
pub(crate) fn start(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else { return };
    crate::platform::screen_capture::exclude_window_from_capture(&window);
    crate::notch::set_no_activate(&window, true);
    crate::companion::hide_from_taskbar(&window);
    let _ = window.set_always_on_top(true);
    let _ = window.hide();
}

/// Effective listen state shown on the pill while always listening is on, else None (job-only).
fn effective_state(runtime: &Runtime) -> Option<Value> {
    if runtime.local_active {
        return runtime.local_listen.clone();
    }
    if !runtime.live_active {
        return None;
    }
    if let Some(listen) = &runtime.last_listen {
        return Some(listen.clone());
    }
    let last = runtime.last_live.as_ref()?;
    let mut state = Map::new();
    state.insert("kind".into(), Value::String("listen".into()));
    state.insert("continuous".into(), Value::Bool(true));
    state.insert("cloud_audio".into(), Value::Bool(true));
    state.insert("style".into(), last.get("style").cloned().unwrap_or_else(|| Value::String("always".into())));
    state.insert("paused".into(), last.get("paused").cloned().unwrap_or(Value::Bool(false)));
    state.insert("screen_paused".into(), last.get("screen_paused").cloned().unwrap_or(Value::Bool(false)));
    if let Some(output) = last.get("output").or_else(|| last.get("audio_output")) {
        state.insert("output".into(), output.clone());
    }
    state.insert("from".into(), Value::String("live".into()));
    Some(Value::Object(state))
}

fn realtime_continuous(app: &AppHandle) -> bool {
    let settings = crate::brain::load_settings(app);
    settings.brain_kind == crate::brain::BrainKind::GeminiLive
        && crate::listen::effective_style(settings.listen, crate::voice::wake::installed()) != crate::listen::ListenStyle::Hold
        && !crate::listen::listening_stopped(app)
}

fn listening_controls(runtime: &Runtime, realtime_continuous: bool) -> bool {
    let live_listen = runtime.live_active && (runtime.last_listen.is_some() || runtime.last_live.as_ref().is_some_and(is_always_listen));
    let local_listen = runtime.local_active && runtime.local_listen.is_some();
    show_controls(live_listen || local_listen, runtime.live_active, realtime_continuous)
}

fn snapshot(app: &AppHandle) -> (bool, bool, Option<Value>, Option<Value>) {
    let realtime = realtime_continuous(app);
    let runtime = crate::lock_recovering(&RUNTIME);
    let controls = listening_controls(&runtime, realtime) && !crate::quiet::active();
    let state = if controls { effective_state(&runtime) } else { None };
    let status = if controls { runtime.status.clone() } else { None };
    (controls, runtime.shown, state, status)
}

/// Rounds up, so a fractional display scale never makes the window a pixel smaller than the pill and clips its rounded corners.
fn apply_size(window: &tauri::WebviewWindow, width: f64, height: f64) -> (u32, u32) {
    let scale = window.scale_factor().unwrap_or(1.0);
    let physical = ((width * scale).ceil().max(1.0) as u32, (height * scale).ceil().max(1.0) as u32);
    let _ = window.set_size(PhysicalSize::new(physical.0, physical.1));
    physical
}

fn place_first_show(app: &AppHandle, window: &tauri::WebviewWindow, size: (u32, u32)) {
    let area = crate::platform::monitors::primary_work_area(app).unwrap_or((0, 0, 1920, 1080));
    let saved = crate::notch::load_prefs(app).live_pill_pos;
    let pos = saved.map_or_else(|| default_position(size, area), |pos| clamp_position(pos, size, area));
    let _ = window.set_position(PhysicalPosition::new(pos.0, pos.1));
}

fn apply_reposition(window: &tauri::WebviewWindow, size: (u32, u32)) {
    let area = crate::platform::monitors::primary_work_area_for(window).unwrap_or((0, 0, 1920, 1080));
    let current = window.outer_position().map(|position| (position.x, position.y)).unwrap_or((area.0, area.1));
    let pos = clamp_position(current, size, area);
    let _ = window.set_position(PhysicalPosition::new(pos.0, pos.1));
}

/// Hides the finished-job result row once its notice window ends.
pub(crate) fn expire_notice_later(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(crate::jobs::RESULT_NOTICE_MS + 100)).await;
        refresh(&app);
    });
}

/// Recomputes visibility and rows from the latest Live state and jobs; runs on every state and job change.
pub(crate) fn refresh(app: &AppHandle) {
    let _guard = crate::lock_recovering(&REFRESH);
    let (controls, was_shown, state, status) = snapshot(app);
    let job_running = crate::jobs::pill_job_active();
    let visible = should_show(controls, job_running);
    let rows = (controls, job_running);
    let Some(window) = app.get_webview_window(LABEL) else { return };
    let (old_rows, fit) = {
        let runtime = crate::lock_recovering(&RUNTIME);
        (runtime.rows, runtime.fit)
    };
    let _ = app.emit_to(LABEL, "livepill://state", &json!({ "listen": state, "status": status }));
    let _ = app.emit_to(LABEL, "livepill://jobs", ());
    if visible && (!was_shown || rows != old_rows) {
        let (width, height) = fit.unwrap_or_else(|| pill_size(controls, job_running));
        let size = apply_size(&window, width, height);
        if was_shown {
            apply_reposition(&window, size);
        } else {
            place_first_show(app, &window, size);
            let _ = window.set_always_on_top(true);
            if let Err(error) = crate::companion::show_without_focus(&window) {
                eprintln!("charlie livepill: {error}");
            }
            #[cfg(windows)]
            crate::platform::topmost::reassert();
        }
        let mut runtime = crate::lock_recovering(&RUNTIME);
        runtime.shown = true;
        runtime.rows = rows;
        drop(runtime);
        if !was_shown {
            let _ = app.emit_to(LABEL, "livepill://visibility", true);
        }
    } else if visible && was_shown {
        let _ = window.set_always_on_top(true);
        #[cfg(windows)]
        crate::platform::topmost::reassert();
    } else if !visible && was_shown {
        let _ = window.hide();
        let mut runtime = crate::lock_recovering(&RUNTIME);
        runtime.shown = false;
        runtime.rows = (false, false);
        drop(runtime);
        let _ = app.emit_to(LABEL, "livepill://visibility", false);
    }
}

fn apply_state(runtime: &mut Runtime, payload: &Value) {
    let from = payload.get("from").and_then(Value::as_str);
    let kind = payload.get("kind").and_then(Value::as_str);
    let listening_status = is_listening_status(payload);
    if let Some(active) = live_activity(payload) {
        runtime.live_active = active;
        if active {
            runtime.last_live = Some(payload.clone());
            if is_always_listen(payload) {
                runtime.last_listen = Some(payload.clone());
                runtime.status = None;
            } else if listening_status {
                runtime.status = Some(payload.clone());
            } else {
                runtime.status = None;
            }
        } else {
            runtime.last_live = None;
            runtime.last_listen = None;
            runtime.status = None;
        }
    } else if let Some(active) = listen_activity(payload) {
        runtime.local_active = active;
        if active {
            runtime.local_listen = Some(payload.clone());
            runtime.status = None;
        } else {
            runtime.local_listen = None;
            runtime.status = None;
        }
    } else if from == Some("listen") && listening_status {
        if runtime.local_active && runtime.local_listen.is_some() {
            runtime.status = Some(payload.clone());
        }
    } else if matches!(from, Some("live" | "listen")) && kind != Some("tick") {
        // Another state from a listening owner (speak, think, act) clears a stale status row.
        runtime.status = None;
    }
}

/// Consumes every notch state the island gets; live and local/wake listen states drive the floating pill.
/// Returns Pill when a listening-session status/error was taken by the visible pill, with the listening
/// state to keep the island on instead of the status; Forward sends the original payload to the notch.
pub(crate) fn on_state(app: &AppHandle, payload: &Value) -> StateRoute {
    let route = {
        let mut runtime = crate::lock_recovering(&RUNTIME);
        apply_state(&mut runtime, payload);
        let realtime = realtime_continuous(app);
        let controls = listening_controls(&runtime, realtime);
        let stored = runtime.status.as_ref().is_some_and(|status| status == payload);
        if stored && status_target(payload, controls) == StateTarget::Pill {
            StateRoute::Pill(effective_state(&runtime))
        } else {
            StateRoute::Forward
        }
    };
    refresh(app);
    route
}

/// The pill page catches up on load: current visibility and effective controls state.
#[tauri::command]
pub fn live_pill_state(window: tauri::WebviewWindow, app: AppHandle) -> Result<Value, String> {
    crate::require_window(&window, &[LABEL])?;
    let (_, shown, state, status) = snapshot(&app);
    Ok(json!({ "visible": shown, "listen": state, "status": status }))
}

/// Pure: a measured pill size the window may take (a full 20-item goal list still fits).
pub(crate) fn valid_fit(width: f64, height: f64) -> bool {
    (1.0..=600.0).contains(&width) && (1.0..=420.0).contains(&height)
}

/// The page reports its pill's exact size; the window takes it so clicks around the pill reach the app below.
#[tauri::command]
pub fn live_pill_fit(window: tauri::WebviewWindow, width: f64, height: f64) -> Result<(), String> {
    crate::require_window(&window, &[LABEL])?;
    if !valid_fit(width, height) {
        return Err("pill size out of range".into());
    }
    let shown = {
        let mut runtime = crate::lock_recovering(&RUNTIME);
        runtime.fit = Some((width, height));
        runtime.shown
    };
    if shown {
        let size = apply_size(&window, width, height);
        apply_reposition(&window, size);
    }
    Ok(())
}

/// Remembers where the user dragged the pill; the next show clamps it onto the primary work area.
#[tauri::command]
pub fn live_pill_moved(window: tauri::WebviewWindow, app: AppHandle, x: i32, y: i32) -> Result<(), String> {
    crate::require_window(&window, &[LABEL])?;
    let mut prefs = crate::notch::load_prefs(&app);
    prefs.live_pill_pos = Some((x, y));
    crate::notch::save_prefs(&app, &prefs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: (i32, i32, u32, u32) = (0, 0, 1920, 1080);
    const SIZE: (u32, u32) = (300, 52);

    #[test]
    fn a_measured_pill_size_is_bounded() {
        assert!(valid_fit(212.0, 36.0));
        assert!(valid_fit(300.0, 360.0), "a long goal list still fits");
        assert!(!valid_fit(0.0, 36.0));
        assert!(!valid_fit(2000.0, 36.0));
        assert!(!valid_fit(300.0, 500.0));
        assert!(!valid_fit(f64::NAN, 36.0));
    }

    #[test]
    fn visibility_follows_live_or_running_jobs() {
        assert!(!should_show(false, false));
        assert!(should_show(true, false));
        assert!(should_show(false, true));
        assert!(should_show(true, true));
        assert!(show_controls(true, false, false), "a live listening state shows controls on its own");
        assert!(show_controls(false, true, true), "other live states show controls while Realtime is continuous");
        assert!(!show_controls(false, true, false), "other live states hide controls when Realtime is off");
        assert!(!show_controls(false, false, true));
        let listen = json!({ "kind": "listen", "continuous": true, "style": "always", "cloud_audio": true, "from": "live" });
        assert!(is_always_listen(&listen));
        let local = json!({ "kind": "listen", "continuous": true, "style": "wake", "cloud_audio": false, "from": "listen" });
        assert!(is_always_listen(&local), "local and wake loops show the same listening pill");
        assert!(!is_always_listen(&json!({ "kind": "listen", "style": "wake", "from": "listen" })), "not continuous yet");
        assert!(!is_always_listen(&json!({ "kind": "listen", "continuous": true, "style": "hold", "from": "listen" })));
        assert!(is_always_listen(&json!({ "kind": "listen", "continuous": true, "from": "live" })), "missing style is active when continuous");
        assert_eq!(live_activity(&listen), Some(true));
        assert_eq!(live_activity(&json!({ "kind": "idle", "from": "live" })), Some(false));
        assert_eq!(live_activity(&json!({ "kind": "speak", "from": "listen" })), None);
        assert_eq!(listen_activity(&local), Some(true));
        assert_eq!(listen_activity(&json!({ "kind": "idle", "from": "listen" })), Some(false));
        assert_eq!(listen_activity(&json!({ "kind": "tick", "from": "listen" })), None);
        assert_eq!(listen_activity(&json!({ "kind": "speak", "from": "listen" })), None);
        assert_eq!(listen_activity(&json!({ "kind": "status", "error": true, "from": "listen" })), None, "a failure notice without listening never shows controls");
        assert_eq!(listen_activity(&json!({ "kind": "speak", "from": "live" })), None);
        let mut local_runtime = Runtime::default();
        apply_state(&mut local_runtime, &local);
        assert!(local_runtime.local_active && local_runtime.local_listen.as_ref() == Some(&local));
        apply_state(&mut local_runtime, &json!({ "kind": "speak", "caption": "Hi", "from": "listen" }));
        assert_eq!(local_runtime.local_listen.as_ref(), Some(&local), "turn states keep the listening controls");
        apply_state(&mut local_runtime, &json!({ "kind": "idle", "from": "listen" }));
        assert!(!local_runtime.local_active && local_runtime.local_listen.is_none());
    }

    #[test]
    fn pill_sizes_match_the_rendered_rows() {
        assert_eq!(pill_size(true, false), (300.0, 52.0));
        assert_eq!(pill_size(false, true), (300.0, 46.0));
        assert_eq!(pill_size(true, true), (300.0, 88.0));
        assert_eq!(pill_size(false, false), (300.0, 0.0));
    }

    #[test]
    fn position_is_clamped_inside_the_work_area() {
        assert_eq!(clamp_position((100, 200), SIZE, AREA), (100, 200));
        assert_eq!(clamp_position((-50, -20), SIZE, AREA), (0, 0));
        assert_eq!(clamp_position((1900, 1100), SIZE, AREA), (1620, 1028));
        let negative = (-1920, 0, 1920, 1040);
        assert_eq!(clamp_position((-2000, 500), SIZE, negative), (-1920, 500));
        assert_eq!(clamp_position((-400, 900), SIZE, negative), (-400, 900));
        assert_eq!(clamp_position((-100, 900), SIZE, negative), (-300, 900));
        assert_eq!(clamp_position((500, 500), (4000, 3000), AREA), (0, 0), "oversized windows stay at the origin");
    }

    #[test]
    fn default_position_sits_inset_at_the_bottom_right_and_clamps_on_small_areas() {
        assert_eq!(default_position(SIZE, AREA), (1920 - 300 - 16, 1080 - 52 - 16));
        let mixed = (-1920, 0, 1920, 1040);
        let pos = default_position(SIZE, mixed);
        assert!(pos.0 >= -1920 && pos.1 >= 0);
        assert_eq!(pos, (-300 - 16, 1040 - 52 - 16));
        let tiny = (0, 0, 200, 40);
        assert_eq!(default_position(SIZE, tiny), (0, 0));
    }

    #[test]
    fn live_state_payloads_ignore_foreign_owners_and_synthesize_the_listen_state() {
        for payload in [
            json!(null),
            json!("listen"),
            json!([1, 2]),
            json!({ "kind": "listen" }),
            json!({ "kind": "listen", "cloud_audio": false }),
            json!({ "kind": "idle", "cloud_audio": true, "continuous": true }),
        ] {
            assert!(!is_always_listen(&payload), "{payload}");
        }
        assert!(is_always_listen(&json!({ "kind": "listen", "continuous": true, "cloud_audio": true })));
        assert!(!is_always_listen(&json!({ "kind": "listen", "cloud_audio": true })), "continuous is required");
        assert!(is_always_listen(&json!({ "kind": "listen", "cloud_audio": true, "continuous": true, "style": "always" })));
        assert!(!is_always_listen(&json!({ "kind": "listen", "cloud_audio": true, "continuous": false, "style": "always" })));

        assert_eq!(live_activity(&json!({ "kind": "tick", "from": "live" })), None);
        assert_eq!(live_activity(&json!({ "kind": "speak", "from": "live" })), Some(true));
        assert_eq!(live_activity(&json!({ "kind": "idle", "from": "listen" })), None);
        assert_eq!(live_activity(&json!({ "kind": 3, "from": "live" })), None);
        assert_eq!(live_activity(&json!({ "from": "live" })), None);
        assert_eq!(live_activity(&json!([])), None);

        let mut runtime = Runtime::default();
        assert_eq!(effective_state(&runtime), None, "inactive live has no controls state");
        runtime.live_active = true;
        assert_eq!(effective_state(&runtime), None, "active without any state yields nothing");
        let listen = json!({ "kind": "listen", "continuous": true, "cloud_audio": true, "from": "live", "output": "Earphones" });
        runtime.last_listen = Some(listen.clone());
        runtime.last_live = Some(json!({ "kind": "speak", "style": "wake" }));
        assert_eq!(effective_state(&runtime), Some(listen), "the latest listen state wins");
        runtime.last_listen = None;
        let synthesized = effective_state(&runtime).expect("synthesized from last live");
        assert_eq!(synthesized["kind"], "listen");
        assert_eq!(synthesized["cloud_audio"], true);
        assert_eq!(synthesized["continuous"], true);
        assert_eq!(synthesized["style"], "wake");
        assert_eq!(synthesized["paused"], false);
        assert_eq!(synthesized["screen_paused"], false);
        assert_eq!(synthesized["from"], "live");
        assert!(is_always_listen(&synthesized));
        let with_output = Runtime {
            live_active: true,
            last_listen: None,
            last_live: Some(json!({ "paused": true, "screen_paused": true, "audio_output": "Speakers" })),
            ..Runtime::default()
        };
        let state = effective_state(&with_output).expect("synthesized state");
        assert_eq!(state["style"], "always");
        assert_eq!(state["paused"], true);
        assert_eq!(state["screen_paused"], true);
        assert_eq!(state["output"], "Speakers");

        let local = json!({ "kind": "listen", "continuous": true, "style": "wake", "paused": true, "cloud_audio": false, "from": "listen" });
        let local_runtime = Runtime { local_active: true, local_listen: Some(local.clone()), ..Runtime::default() };
        assert_eq!(effective_state(&local_runtime), Some(local), "a local/wake loop drives the pill with no cloud audio");
        assert!(listening_controls(&local_runtime, false), "local always listening shows controls without Realtime");
        assert!(!listening_controls(&Runtime::default(), false), "idle shows no controls");
    }

    #[test]
    fn clamp_position_handles_zero_tiny_oversized_and_extreme_areas() {
        assert_eq!(clamp_position((50, 50), (300, 52), (0, 0, 0, 0)), (0, 0));
        assert_eq!(clamp_position((i32::MAX, i32::MIN), SIZE, AREA), (1620, 0));
        assert_eq!(clamp_position((i32::MAX, i32::MIN), (300, 52), (0, 0, 300, 52)), (0, 0), "exact fit pins at origin");
        let huge = (2_000_000_000, 2_000_000_000, 2_000_000_000, 2_000_000_000);
        let clamped = clamp_position((2_000_000_000, 2_000_000_000), SIZE, huge);
        assert!(clamped.0 >= 2_000_000_000 && clamped.0 <= i32::MAX);
        assert!(clamped.1 >= 2_000_000_000 && clamped.1 <= i32::MAX);
        let placed = default_position(SIZE, huge);
        assert!(placed.0 <= i32::MAX && placed.1 <= i32::MAX);
        let at_min = default_position(SIZE, (i32::MIN, i32::MIN, 100, 40));
        assert_eq!(at_min, (i32::MIN, i32::MIN), "a too-small area pins to its origin");
    }

    #[test]
    fn listening_status_routes_to_the_pill_while_visible() {
        let connecting = json!({ "kind": "status", "caption": "Gemini Live: connecting", "connecting": true, "from": "live" });
        let reconnecting = json!({ "kind": "status", "caption": "Gemini Live: reconnecting in 2 s", "reconnecting": true, "retry_in_s": 2, "from": "live" });
        let refused = json!({ "kind": "status", "caption": "Gemini Live: Gemini Live refused (1008): nope", "error": true, "retry_in_s": 2, "from": "live" });
        let timed_out = json!({ "kind": "status", "caption": "Gemini Live: Gemini Live send timed out.", "error": true, "from": "live" });
        let local_mic = json!({ "kind": "status", "caption": "Listening unavailable: The microphone is unavailable: no device", "error": true, "from": "listen" });
        let local_turn = json!({ "kind": "status", "caption": "offline", "error": true, "from": "listen" });
        let push_to_talk = json!({ "kind": "status", "caption": "Realtime needs the Gemini provider and its key", "error": true, "from": "overlay-0" });
        let legacy = json!({ "kind": "reconnecting", "seconds": 3 });
        for status in [&connecting, &reconnecting, &refused, &timed_out, &local_mic, &local_turn, &legacy] {
            assert!(is_listening_status(status), "{status}");
            assert_eq!(status_target(status, true), StateTarget::Pill, "{status}");
            assert_eq!(status_target(status, false), StateTarget::Notch, "{status}");
        }
        assert!(!is_listening_status(&push_to_talk), "push-to-talk errors from an overlay stay on the notch");
        assert_eq!(status_target(&push_to_talk, true), StateTarget::Notch);
        assert!(!is_listening_status(&json!({ "kind": "listen", "continuous": true, "style": "always", "from": "live" })));
        assert!(!is_listening_status(&json!({ "kind": "tick", "from": "live" })));
        assert!(!is_listening_status(&json!({ "kind": "status", "caption": "Something failed" })), "an unlabelled error without a source is not routed");
        assert!(is_listening_status(&json!({ "kind": "status", "caption": "Gemini Live: connecting" })), "a Gemini caption without a source is still a listening status");
    }

    #[test]
    fn listening_status_lifecycle_tracks_active_listening() {
        let listen = json!({ "kind": "listen", "continuous": true, "style": "always", "cloud_audio": true, "output": "Earphones", "from": "live" });
        let reconnecting = json!({ "kind": "status", "caption": "Gemini Live: reconnecting in 2 s", "reconnecting": true, "retry_in_s": 2, "style": "always", "cloud_audio": true, "output": "Earphones", "from": "live" });
        let failed = json!({ "kind": "status", "caption": "Gemini Live: Gemini Live refused (1008): nope", "error": true, "retry_in_s": 2, "style": "always", "cloud_audio": true, "output": "Earphones", "from": "live" });
        let mut runtime = Runtime::default();
        apply_state(&mut runtime, &listen);
        apply_state(&mut runtime, &reconnecting);
        assert_eq!(runtime.status.as_ref(), Some(&reconnecting));
        assert_eq!(effective_state(&runtime), Some(listen.clone()), "listening controls stay while a status is shown");
        apply_state(&mut runtime, &failed);
        assert_eq!(runtime.status.as_ref(), Some(&failed), "a later failure replaces the retry status");
        apply_state(&mut runtime, &json!({ "kind": "speak", "caption": "Hi", "from": "live" }));
        assert!(runtime.status.is_none(), "a connected state clears the status row");
        apply_state(&mut runtime, &json!({ "kind": "idle", "from": "live" }));
        assert!(!runtime.live_active && runtime.status.is_none());

        let local = json!({ "kind": "status", "caption": "Listening unavailable: The microphone is unavailable", "error": true, "from": "listen" });
        let mut local_runtime = Runtime::default();
        apply_state(&mut local_runtime, &local);
        assert!(!local_runtime.local_active && local_runtime.status.is_none(), "without active listening the local failure stays on the notch");
        let local_listen = json!({ "kind": "listen", "continuous": true, "style": "wake", "cloud_audio": false, "from": "listen" });
        apply_state(&mut local_runtime, &local_listen);
        apply_state(&mut local_runtime, &local);
        assert_eq!(local_runtime.status.as_ref(), Some(&local));
        assert_eq!(effective_state(&local_runtime), Some(local_listen.clone()));
        apply_state(&mut local_runtime, &json!({ "kind": "listen", "continuous": true, "style": "wake", "cloud_audio": false, "from": "listen" }));
        assert!(local_runtime.status.is_none(), "a fresh listening state clears the local failure");
        apply_state(&mut local_runtime, &local);
        apply_state(&mut local_runtime, &json!({ "kind": "idle", "from": "listen" }));
        assert!(!local_runtime.local_active && local_runtime.status.is_none());
    }

    #[test]
    fn paused_and_transient_live_states_keep_the_pill_visible() {
        let paused = json!({ "kind": "listen", "continuous": true, "style": "always", "paused": true, "screen_paused": true, "cloud_audio": true, "from": "live" });
        assert!(is_always_listen(&paused), "a paused always-listening state is still active listening");
        let mut runtime = Runtime::default();
        apply_state(&mut runtime, &paused);
        assert!(listening_controls(&runtime, false), "paused live listening stays visible");
        // A transient speak/status event must not hide controls while last_listen is held.
        apply_state(&mut runtime, &json!({ "kind": "speak", "caption": "Okay", "from": "live" }));
        assert!(listening_controls(&runtime, false), "transient non-listen live state keeps controls when last_listen exists");
        // Only an explicit idle hides the controls.
        apply_state(&mut runtime, &json!({ "kind": "idle", "from": "live" }));
        assert!(!listening_controls(&runtime, false));
    }
}
