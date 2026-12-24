//! Quiet in full screen: while a game or a film fills the screen, Charlie waits for its name or the talk keys, takes no pictures and hides its pill.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Emitter};

use crate::listen::ListenStyle;

type Rect = (i32, i32, u32, u32);

const CHECK_EVERY: Duration = Duration::from_millis(500);

static QUIET: AtomicBool = AtomicBool::new(false);

/// A full-screen app is in front and the user wants quiet then.
pub(crate) fn active() -> bool {
    QUIET.load(Ordering::Acquire)
}

/// Pure: how Charlie listens now. In quiet it waits for its name, except during a job, which hears yes, no and stop.
pub(crate) fn ear(style: ListenStyle, quiet: bool, working: bool) -> ListenStyle {
    if style == ListenStyle::Always && quiet && !working { ListenStyle::Wake } else { style }
}

/// Pure: whether a window hides everything else on its monitor. A maximized window can be as large, but keeps its title bar.
pub(crate) fn fills(window: Rect, monitor: Rect, titled: bool) -> bool {
    let end = |rect: Rect| (i64::from(rect.0) + i64::from(rect.2), i64::from(rect.1) + i64::from(rect.3));
    let ((right, bottom), (screen_right, screen_bottom)) = (end(window), end(monitor));
    !titled && window.0 <= monitor.0 && window.1 <= monitor.1 && right >= screen_right && bottom >= screen_bottom
}

/// Pure: the new state once two looks in a row agree, so a window that only passes by changes nothing.
fn settled(quiet: bool, before: bool, now: bool) -> bool {
    if before == now { now } else { quiet }
}

/// Watches the front window. It only looks: nothing is hooked and no input is read.
pub(crate) fn start(app: AppHandle) {
    let spawned = std::thread::Builder::new().name("charlie-quiet".into()).spawn(move || {
        let mut before = false;
        loop {
            std::thread::sleep(CHECK_EVERY);
            let now = crate::platform::monitors::front_is_full_screen() && crate::behavior::load().quiet_full_screen;
            let quiet = settled(active(), std::mem::replace(&mut before, now), now);
            if QUIET.swap(quiet, Ordering::AcqRel) == quiet {
                continue;
            }
            crate::live::log_quiet(quiet);
            crate::livepill::refresh(&app);
            let _ = app.emit_to("island", "notch://quiet", quiet);
        }
    });
    if let Err(error) = spawned {
        eprintln!("charlie quiet: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = (1920, 0, 2560, 1440);

    #[test]
    fn only_a_window_without_a_title_bar_that_fills_its_monitor_is_full_screen() {
        assert!(fills(SCREEN, SCREEN, false));
        assert!(fills((1919, -1, 2562, 1442), SCREEN, false), "a window may reach past the edges");
        assert!(!fills(SCREEN, SCREEN, true), "a maximized window over a hidden taskbar still has its title bar");
        assert!(!fills((1920, 0, 2560, 1439), SCREEN, false), "Charlie's own overlays stop one pixel short");
        assert!(!fills((0, 0, 1920, 1080), SCREEN, false), "another monitor");
    }

    #[test]
    fn a_window_that_only_passes_by_changes_nothing() {
        assert!(!settled(false, false, true));
        assert!(settled(false, true, true));
        assert!(settled(true, true, false));
        assert!(!settled(true, false, false));
    }

    #[test]
    fn quiet_listening_needs_the_name_unless_a_job_runs() {
        assert_eq!(ear(ListenStyle::Always, true, false), ListenStyle::Wake);
        assert_eq!(ear(ListenStyle::Always, true, true), ListenStyle::Always, "yes, no and stop are heard during a job");
        assert_eq!(ear(ListenStyle::Always, false, false), ListenStyle::Always);
        assert_eq!(ear(ListenStyle::Wake, true, true), ListenStyle::Wake);
        assert_eq!(ear(ListenStyle::Hold, true, false), ListenStyle::Hold);
    }
}
