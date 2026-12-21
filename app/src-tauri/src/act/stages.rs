//! Per-stage millisecond timing accumulator for each act step.
//!
//! Act runs execute on one COM thread (`platform::com::on_com_thread`), so a
//! thread-local accumulator tracks the current step without cross-thread contention.

use std::cell::RefCell;
use std::time::Instant;

#[derive(Debug, Clone, Copy, Default, serde::Serialize, PartialEq)]
pub(crate) struct StageMs {
    pub see: u64,
    pub read: u64,
    pub resolve: u64,
    pub pointer_ms: u64,
    pub act: u64,
    pub check: u64,
    pub settle: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    See,
    Read,
    Resolve,
    Pointer,
    Act,
    Check,
    Settle,
}

impl StageMs {
    fn add(&mut self, stage: Stage, ms: u64) {
        let slot = match stage {
            Stage::See => &mut self.see,
            Stage::Read => &mut self.read,
            Stage::Resolve => &mut self.resolve,
            Stage::Pointer => &mut self.pointer_ms,
            Stage::Act => &mut self.act,
            Stage::Check => &mut self.check,
            Stage::Settle => &mut self.settle,
        };
        *slot = slot.saturating_add(ms);
    }
}

#[derive(Default)]
struct State {
    active: bool,
    current: StageMs,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

struct ActiveGuard {
    stage: Stage,
    started: Instant,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        let ms = crate::turns::elapsed_ms(self.started);
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.current.add(self.stage, ms);
            state.active = false;
        });
    }
}

/// Runs `f` and adds its elapsed ms to `stage` for the current step.
/// If another timed stage is already running on this thread, `f` runs without double counting.
pub(crate) fn timed<T>(stage: Stage, f: impl FnOnce() -> T) -> T {
    let entered = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.active {
            false
        } else {
            state.active = true;
            true
        }
    });
    if !entered {
        return f();
    }
    let _guard = ActiveGuard { stage, started: Instant::now() };
    f()
}

/// Resets the current thread's accumulator for a new act step.
pub(crate) fn begin_step() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.active = false;
        state.current = StageMs::default();
    });
}

/// Returns the accumulated stage timings with `total` set, then resets the accumulator.
pub(crate) fn end_step(total_ms: u64) -> StageMs {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let mut out = state.current;
        out.total = total_ms;
        state.active = false;
        state.current = StageMs::default();
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn busy_wait(ms: u64) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(ms) {
            std::thread::yield_now();
        }
    }

    #[test]
    fn nesting_does_not_double_count() {
        begin_step();
        let result = timed(Stage::Check, || {
            timed(Stage::Read, || {
                timed(Stage::See, || busy_wait(5));
            });
            42
        });
        assert_eq!(result, 42);
        let ms = end_step(10);
        assert_eq!(ms.read, 0, "inner read stage must not record while check is active");
        assert_eq!(ms.see, 0, "inner see stage must not record while check is active");
        assert!(ms.check >= 4, "outer check stage must record elapsed ms, got {}", ms.check);
        assert_eq!(ms.total, 10);
    }

    #[test]
    fn begin_and_end_reset_accumulator() {
        begin_step();
        timed(Stage::Act, || busy_wait(4));
        let first = end_step(7);
        assert!(first.act >= 3, "expected act timing, got {}", first.act);
        assert_eq!(first.total, 7);

        let after_end = end_step(0);
        assert_eq!(after_end, StageMs::default());

        timed(Stage::See, || busy_wait(4));
        begin_step();
        let after_begin = end_step(3);
        assert_eq!(after_begin, StageMs { total: 3, ..Default::default() });
    }
}
