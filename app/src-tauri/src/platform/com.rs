//! COM work on dedicated threads so runtime/blocking-pool threads never get an apartment mode they
//! later clash with (cpal opens audio devices as STA on the calling thread). This is the only
//! module that calls `CoInitializeEx`; callers route MTA work through `on_com_thread` or run it on
//! their own dedicated thread.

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
                let _guard = ApartmentGuard::enter(sta);
                f()
            })
            .expect("spawn COM thread");
        match handle.join() {
            Ok(value) => value,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

/// Holds a COM apartment open on the current thread for as long as the guard lives.
struct ApartmentGuard {
    #[cfg(windows)]
    initialized: bool,
}

impl ApartmentGuard {
    fn enter(sta: bool) -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED};
            let mode = if sta { COINIT_APARTMENTTHREADED } else { COINIT_MULTITHREADED };
            let hr = unsafe { CoInitializeEx(None, mode) };
            Self { initialized: hr.is_ok() }
        }
        #[cfg(not(windows))]
        {
            let _ = sta;
            Self {}
        }
    }
}

impl Drop for ApartmentGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.initialized {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// Whether the caller is on the MTA thread owned by `on_com_thread` (test assertion helper).
#[cfg(all(windows, test))]
pub(crate) fn current_thread_is_mta() -> bool {
    use windows::Win32::System::Com::{CoGetApartmentType, APTTYPE, APTTYPEQUALIFIER, APTTYPE_MTA};
    let (mut apartment, mut qualifier) = (APTTYPE(0), APTTYPEQUALIFIER(0));
    unsafe { CoGetApartmentType(&mut apartment, &mut qualifier).is_ok() && apartment == APTTYPE_MTA }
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

    #[cfg(windows)]
    #[test]
    fn on_com_thread_worker_is_mta_even_when_caller_is_sta() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED};
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                    let worker_is_mta = on_com_thread(current_thread_is_mta);
                    assert!(worker_is_mta, "helper worker must be MTA");
                    let hr = on_com_thread(|| unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) });
                    assert!(hr.is_ok(), "helper worker must accept MTA, not RPC_E_CHANGED_MODE: {hr:?}");
                })
                .join()
                .unwrap();
        });
    }
}
