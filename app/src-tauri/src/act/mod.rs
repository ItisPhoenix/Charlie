//! Acting on the PC: Buddy's UI Automation step runner and SendInput layer, wrapped in Charlie's rules. No approval cards: a real mouse movement or Esc stops it, and passwords, CAPTCHAs, payments and admin windows hand control back.

mod desktop;
pub(crate) mod input;
mod stops;

#[cfg(test)]
pub(crate) use desktop::item_line;
pub(crate) use desktop::{item_rect, screen_items, use_items, Step, MAX_STEPS};

use std::sync::OnceLock;

/// What Charlie shows in the notch while acting.
pub(crate) enum Status {
    /// Doing one step, described in a few words.
    Doing(String),
    /// Control handed back, with the reason.
    HandBack(String),
}

/// Folder for the per-app lessons file, set once at startup.
static NOTES_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

pub(crate) fn set_notes_dir(dir: std::path::PathBuf) {
    let _ = NOTES_DIR.set(dir);
}

fn notes_path() -> Option<std::path::PathBuf> {
    NOTES_DIR.get().map(|dir| dir.join("computer-notes.jsonl"))
}

/// The user takes the mouse back by moving it: Charlie remembers where it last put the pointer and stops when it is somewhere else.
pub(crate) mod take_back {
    use std::sync::Mutex;

    /// Movement smaller than this is a hand resting on the mouse, not taking it back.
    const SLACK: i32 = 4;
    static PLACED: Mutex<Option<(i32, i32)>> = Mutex::new(None);

    /// Pure: whether the pointer has left where Charlie put it.
    pub(crate) fn moved(placed: (i32, i32), now: (i32, i32)) -> bool {
        (placed.0 - now.0).abs() > SLACK || (placed.1 - now.1).abs() > SLACK
    }

    pub(crate) fn start() {
        *crate::lock_recovering(&PLACED) = cursor();
    }

    pub(crate) fn placed(x: i32, y: i32) {
        *crate::lock_recovering(&PLACED) = Some((x, y));
    }

    pub(crate) fn check() -> Result<(), String> {
        match (*crate::lock_recovering(&PLACED), cursor()) {
            (Some(placed), Some(now)) if moved(placed, now) => Err("you moved the mouse, so Charlie stopped".into()),
            _ => Ok(()),
        }
    }

    #[cfg(windows)]
    fn cursor() -> Option<(i32, i32)> {
        let mut point = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        (unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
    }

    #[cfg(not(windows))]
    fn cursor() -> Option<(i32, i32)> {
        None
    }
}

/// Pure: a point on the 1280x720 canvas of one monitor's screenshot, on the step runner's 0..1000 scale across the whole desktop.
fn canvas_to_desktop((cx, cy): (f64, f64), (mx, my, mw, mh): (i32, i32, u32, u32), vs: input::VirtualScreen) -> (f64, f64) {
    let px = f64::from(mx) + cx.clamp(0.0, 1280.0) / 1280.0 * f64::from(mw);
    let py = f64::from(my) + cy.clamp(0.0, 720.0) / 720.0 * f64::from(mh);
    let scale = |p: f64, origin: i32, span: u32| ((p - f64::from(origin)) / f64::from(span.max(1)) * 1000.0).clamp(0.0, 1000.0);
    (scale(px, vs.x, vs.width), scale(py, vs.y, vs.height))
}

/// The model points at the screenshot it saw; its x,y move onto the desktop scale for the monitor that screenshot came from.
pub(crate) fn on_monitor(mut steps: Vec<Step>, monitor: (i32, i32, u32, u32)) -> Vec<Step> {
    let Some(vs) = input::virtual_screen() else { return steps };
    for step in &mut steps {
        if let (Some(x), Some(y)) = (step.x, step.y) {
            let (x, y) = canvas_to_desktop((x, y), monitor, vs);
            (step.x, step.y) = (Some(x), Some(y));
        }
        if let (Some(x), Some(y)) = (step.to_x, step.to_y) {
            let (x, y) = canvas_to_desktop((x, y), monitor, vs);
            (step.to_x, step.to_y) = (Some(x), Some(y));
        }
    }
    steps
}

/// Where and how a question may act: the monitor its screenshot shows (physical x, y, width, height), and the notch status line.
pub(crate) struct Hands<S> {
    pub monitor: (i32, i32, u32, u32),
    /// The question's generation, so Esc stops this question's acting and no other.
    pub generation: u64,
    pub status: S,
}

/// When Charlie last pressed keys itself, as ms since an arbitrary start; its own Esc must not read as the user's.
static KEYS_SENT_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static CLOCK: OnceLock<std::time::Instant> = OnceLock::new();

fn now_ms() -> u64 {
    CLOCK.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

pub(crate) fn keys_sent() {
    KEYS_SENT_MS.store(now_ms(), std::sync::atomic::Ordering::Release);
}

/// Pressed keys show in `GetAsyncKeyState` a moment after `SendInput` returns.
pub(crate) fn sent_keys_lately() -> bool {
    let sent = KEYS_SENT_MS.load(std::sync::atomic::Ordering::Acquire);
    sent != 0 && now_ms().saturating_sub(sent) < 300
}

/// Runs one model request to act off the async threads: the report the model reads next, and a fresh screenshot to check it by.
pub(crate) async fn call<L, S>(steps: &serde_json::Value, live: L, hands: &Hands<S>) -> (String, Option<Vec<u8>>)
where
    L: Fn() -> bool + Send + 'static,
    S: Fn(Status) + Clone + Send + 'static,
{
    let parsed = steps.as_array().map(|steps| steps.iter().take(MAX_STEPS + 1).map(|s| serde_json::from_value::<Step>(s.clone())).collect::<Result<Vec<_>, _>>());
    let steps = match parsed {
        Some(Ok(steps)) if !steps.is_empty() && steps.len() <= MAX_STEPS => steps,
        Some(Ok(_)) | None => return (format!("act needs 1 to {MAX_STEPS} steps"), None),
        Some(Err(error)) => return (format!("a step was malformed: {error}"), None),
    };
    let steps = on_monitor(steps, hands.monitor);
    let (status, monitor) = (hands.status.clone(), hands.monitor);
    crate::companion::acting(hands.generation);
    let ran = tauri::async_runtime::spawn_blocking(move || {
        let report = run(&steps, &|| !live(), &status);
        let photo = crate::platform::screen_capture::capture_monitor_frame(monitor).ok().filter(|(_, mime)| *mime == "image/jpeg").map(|(bytes, _)| bytes);
        (report, photo)
    })
    .await;
    match ran {
        Ok((Ok(report), photo)) => (report, photo),
        Ok((Err(error), photo)) => (format!("Not done: {error}."), photo),
        Err(error) => (format!("Not done: {error}."), None),
    }
}

/// Steps that touch the front window, and so pass the hard-stop check first.
fn touches_window(step: &Step) -> bool {
    matches!(step.action.as_str(), "click" | "double_click" | "right_click" | "type" | "key" | "drag" | "scroll")
}

fn describe(step: &Step) -> String {
    let what = step.name.clone().or_else(|| step.text.clone().map(|t| format!("\"{}\"", t.chars().take(24).collect::<String>()))).or_else(|| step.app.clone()).or_else(|| step.window.clone()).or_else(|| (!step.keys.is_empty()).then(|| step.keys.join("+")));
    let verb = step.action.replace('_', " ");
    let verb = verb[..1].to_uppercase() + &verb[1..];
    what.map_or(verb.clone(), |what| format!("{verb} {what}"))
}

/// Runs the steps on a blocking thread's behalf: the report the model reads next, and the hand-back if one happened.
pub(crate) fn run(steps: &[Step], stop: &dyn Fn() -> bool, status: &dyn Fn(Status)) -> Result<String, String> {
    take_back::start();
    let mut handed_back = None;
    let report = desktop::run(steps, &|| stop(), &mut |step| {
        take_back::check().inspect_err(|reason| handed_back = Some(format!("Paused: {reason}.")))?;
        if touches_window(step) {
            if let Some(hard) = stops::classify(&stops::read_front(desktop::front_elements()), &step.action, desktop::target_name(step).as_deref()) {
                handed_back = Some(hard.say().to_string());
                return Err(stops::refusal(hard));
            }
        }
        status(Status::Doing(describe(step)));
        Ok(())
    });
    if let Some(reason) = handed_back.or_else(|| stops::take_password_stop().map(|stop| stop.say().to_string())) {
        status(Status::HandBack(reason));
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_points_land_on_their_own_monitor() {
        let vs = input::VirtualScreen { x: -1920, y: 0, width: 3840, height: 1080 };
        assert_eq!(canvas_to_desktop((640.0, 360.0), (0, 0, 1920, 1080), vs), (750.0, 500.0));
        assert_eq!(canvas_to_desktop((0.0, 0.0), (-1920, 0, 1920, 1080), vs), (0.0, 0.0));
    }

    #[test]
    fn the_mouse_is_taken_back_only_by_real_movement() {
        assert!(!take_back::moved((100, 100), (103, 98)));
        assert!(take_back::moved((100, 100), (130, 100)));
    }

    #[test]
    fn steps_read_as_short_status_lines() {
        let step: Step = serde_json::from_value(serde_json::json!({ "action": "double_click", "name": "Save" })).unwrap();
        assert_eq!(describe(&step), "Double click Save");
        let keys: Step = serde_json::from_value(serde_json::json!({ "action": "key", "keys": ["ctrl", "s"] })).unwrap();
        assert_eq!(describe(&keys), "Key ctrl+s");
    }
}
