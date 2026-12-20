pub mod audio_device;
pub mod audio_loopback;
pub mod audio_output;
pub mod capture_dxgi;
pub mod com;
pub mod foreground;
pub mod frost;
pub mod input_watch;
pub mod keystore;
pub mod linux_backend;
#[cfg(target_os = "linux")]
pub(crate) mod linux;
pub mod monitors;
pub mod ocr;
pub mod screen_capture;
pub mod surroundings;
#[cfg(not(windows))]
pub(crate) mod soft_jpeg;
#[cfg(any(test, not(any(windows, target_os = "linux"))))]
pub(crate) mod stub_backend;
#[cfg(windows)]
pub mod topmost;
pub mod traits;
#[cfg(windows)]
pub mod windows_backend;
