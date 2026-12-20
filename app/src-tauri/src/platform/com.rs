//! COM work on dedicated threads so runtime/blocking-pool threads never get an apartment mode they
//! later clash with (cpal opens audio devices as STA on the calling thread).

/// Runs `f` on a fresh dedicated thread, with COM initialized as MTA on Windows.
/// The thread only uninitializes COM when its own `CoInitializeEx` succeeded.
pub(crate) fn on_com_thread<F, R>(f: F) -> R
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    run_on_com_thread(false, f)
}

/// Runs `f` on a fresh dedicated STA thread (for shell dialogs). Windows only.
#[cfg(windows)]
pub(crate) fn on_sta_thread<F, R>(f: F) -> R
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    run_on_com_thread(true, f)
}

fn run_on_com_thread<F, R>(sta: bool, f: F) -> R
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("charlie-com".into())
            .spawn_scoped(scope, move || {
                #[cfg(windows)]
                let _guard = ComInitGuard::enter(if sta {
                    windows::Win32::System::Com::COINIT_APARTMENTTHREADED
                } else {
                    windows::Win32::System::Com::COINIT_MULTITHREADED
                });
                #[cfg(not(windows))]
                let _ = sta;
                f()
            })
            .expect("spawn COM thread");
        match handle.join() {
            Ok(value) => value,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

#[cfg(windows)]
struct ComInitGuard(bool);

#[cfg(windows)]
impl ComInitGuard {
    fn enter(mode: windows::Win32::System::Com::COINIT) -> Self {
        use windows::Win32::System::Com::CoInitializeEx;
        let hr = unsafe { CoInitializeEx(None, mode) };
        Self(hr.is_ok())
    }
}

#[cfg(windows)]
impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// True when an audio/COM error is `RPC_E_CHANGED_MODE` (0x80010106, signed -2147417850).
pub(crate) fn is_changed_mode_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("changed_mode")
        || lower.contains("cannot change thread mode after it is set")
        || lower.contains("-2147417850")
        || lower.contains("80010106")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_com_thread_runs_work_off_caller_thread_and_returns_result() {
        let caller = std::thread::current().id();
        let (worker, value) = on_com_thread(move || (std::thread::current().id(), 21 * 2));
        assert_ne!(worker, caller, "COM work must not run on the caller's thread");
        assert_eq!(value, 42);
    }

    #[test]
    fn on_com_thread_supports_borrowed_input_and_propagates_panics() {
        let input = String::from("borrowed");
        let output = on_com_thread(|| input.clone().to_uppercase());
        assert_eq!(output, "BORROWED");
        let panicked = std::panic::catch_unwind(|| on_com_thread(|| -> u8 { panic!("worker failed") }));
        assert!(panicked.is_err());
    }

    #[test]
    fn changed_mode_error_text_is_recognized() {
        assert!(is_changed_mode_error(
            "The microphone is unavailable: Failed to get audio client: Cannot change thread mode after it is set. (os error -2147417850)"
        ));
        assert!(is_changed_mode_error("HRESULT 0x80010106"));
        assert!(is_changed_mode_error("RPC_E_CHANGED_MODE"));
        assert!(!is_changed_mode_error("The microphone is unavailable: device not found"));
    }

    #[cfg(windows)]
    #[test]
    fn on_com_thread_avoids_changed_mode_when_caller_is_sta() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED};
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                    let hr = on_com_thread(|| unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) });
                    assert!(hr.is_ok(), "helper worker must be MTA, not RPC_E_CHANGED_MODE: {hr:?}");
                })
                .join()
                .unwrap();
        });
    }
}
