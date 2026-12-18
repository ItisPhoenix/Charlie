//! Windows system-control primitives: master and per-app volume, audio
//! output switching, brightness, media keys, display lock and screen off,
//! wallpaper, appearance, Wi-Fi, and the shared COM apartment guard.
//!
//! Live registers only `draw`, `draw3d`, `act` and `delegate`; these system
//! controls are not Live tools. The island's `volume_level` command calls
//! `set_volume` and `default_render_snapshot`; `system_watch` reads the
//! snapshot and shares the COM guard with app control, dock and shelf;
//! `act::desktop` calls `tokenize`. The remaining actions are unit-tested
//! helpers and Windows implementations with no tool handler yet. Failures
//! return the fixed `*_ERROR` strings below (an unmatched app volume adds
//! a bounded list of session names); raw OS errors and stderr never leave
//! this module.

use std::time::Duration;

// ---------------------------------------------------------------------------
// Fixed error strings (mapped to fixed sentences by `live_failure_message`).
// ---------------------------------------------------------------------------

pub(crate) const VOLUME_FAILED_ERROR: &str = "Volume was not confirmed.";
pub(crate) const VOLUME_UNSUPPORTED_ERROR: &str =
    "Volume control is not available: no default audio endpoint was found.";
pub(crate) const MEDIA_FAILED_ERROR: &str = "Media key was not sent.";
pub(crate) const MEDIA_NO_SESSION_ERROR: &str =
    "No media session is available - open the player app first.";
pub(crate) const BRIGHTNESS_UNSUPPORTED_ERROR: &str =
    "Brightness control is not supported on this display (no brightness method).";
pub(crate) const BRIGHTNESS_TIMEOUT_ERROR: &str = "Brightness control timed out and was stopped.";
pub(crate) const BRIGHTNESS_FAILED_ERROR: &str = "Brightness was not confirmed.";
pub(crate) const DISPLAY_FAILED_ERROR: &str = "Display action was not confirmed.";
pub(crate) const APPEARANCE_FAILED_ERROR: &str = "Appearance was not confirmed.";
pub(crate) const NIGHT_LIGHT_UNSUPPORTED_ERROR: &str =
    "Night light control is not available on this Windows build; nothing was changed.";
pub(crate) const WALLPAPER_NOT_FOUND_ERROR: &str = "Wallpaper image was not found.";
pub(crate) const WALLPAPER_FAILED_ERROR: &str = "Wallpaper was not confirmed.";
pub(crate) const AUDIO_OUTPUT_UNSUPPORTED_ERROR: &str =
    "Audio output switching is not available on this Windows build.";
pub(crate) const AUDIO_OUTPUT_NOT_FOUND_ERROR: &str =
    "No audio output device matching that name was found.";
pub(crate) const AUDIO_OUTPUT_FAILED_ERROR: &str = "Audio output was not confirmed switched.";
pub(crate) const WIFI_PROFILE_NOT_FOUND_ERROR: &str = "That saved Wi-Fi profile was not found.";
pub(crate) const WIFI_CONNECT_FAILED_ERROR: &str = "Wi-Fi connection was not confirmed.";
pub(crate) const WIFI_DISCONNECT_FAILED_ERROR: &str = "Wi-Fi disconnect was not confirmed.";
pub(crate) const WIFI_TIMEOUT_ERROR: &str = "Wi-Fi command timed out and was stopped.";
pub(crate) const WIFI_UNAVAILABLE_ERROR: &str = "Wi-Fi control could not be started.";
pub(crate) const APP_VOLUME_FAILED_ERROR: &str = "Per-app volume was not confirmed.";
pub(crate) const APP_VOLUME_UNSUPPORTED_ERROR: &str =
    "Per-app volume control is not available on this Windows build.";

// ---------------------------------------------------------------------------
// Pure helpers.
// ---------------------------------------------------------------------------

/// Canonical loose tokenizer: lowercase, every non-alphanumeric char is a
/// separator. Shared by the Gemini transcript gates and router intent
/// routing; `normalized_words` below is the different whitespace-split
/// variant that keeps internal punctuation.
pub(crate) fn tokenize(value: &str) -> Vec<String> {
    value
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

pub(crate) fn normalized_words(value: &str) -> String {
    value
        .trim()
        .trim_end_matches(['.', '?', '!'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Pure volume target scalar for `set`/`up`/`down`; `None` for mute/unmute
/// (those are boolean endpoint states, not scalars).
pub(crate) fn volume_target_scalar(
    action: &str,
    percent: Option<u32>,
    current: f32,
) -> Option<f32> {
    match action {
        "set" => percent.map(|p| (p as f32 / 100.0).clamp(0.0, 1.0)),
        "up" => Some((current + percent.unwrap_or(5) as f32 / 100.0).clamp(0.0, 1.0)),
        "down" => Some((current - percent.unwrap_or(5) as f32 / 100.0).clamp(0.0, 1.0)),
        _ => None,
    }
}

/// One enumerated audio session, reduced to the fields matching needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppSessionInfo {
    pub exe_name: String,
    pub display_name: String,
}

fn normalized_app_token(value: &str) -> String {
    value
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Match an owner-named app against enumerated sessions by exe stem, full
/// exe name, or session display name (exact normalized equality first;
/// display-name containment only when it singles out one session).
/// Two or more matches refuse as ambiguous with their display names.
/// Every session index the owner-named app matches (exact set first,
/// else display-name containment). App volume applies to all of them:
/// one app commonly owns several audio sessions (tab, PiP, engines).
pub(crate) fn match_app_session_indices(app: &str, sessions: &[AppSessionInfo]) -> Vec<usize> {
    let wanted = normalized_app_token(app);
    if wanted.is_empty() {
        return Vec::new();
    }
    let matches_exact = |session: &AppSessionInfo| {
        let exe_full = session.exe_name.trim().to_lowercase();
        let exe_stem = exe_full.strip_suffix(".exe").unwrap_or(exe_full.as_str());
        wanted == normalized_app_token(exe_stem)
            || wanted == normalized_app_token(&exe_full)
            || wanted == normalized_app_token(&session.display_name)
    };
    let exact: Vec<usize> = sessions
        .iter()
        .enumerate()
        .filter(|(_, session)| matches_exact(session))
        .map(|(index, _)| index)
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    sessions
        .iter()
        .enumerate()
        .filter(|(_, session)| {
            let display = normalized_app_token(&session.display_name);
            !display.is_empty() && display.contains(&wanted)
        })
        .map(|(index, _)| index)
        .collect()
}

/// Bounded owner-facing list of available session app names (≤12,
/// display name preferred, exe name fallback, one line each).
pub(crate) fn app_session_names(sessions: &[AppSessionInfo]) -> Vec<String> {
    sessions
        .iter()
        .take(12)
        .map(|session| {
            let label = if session.display_name.trim().is_empty() {
                session.exe_name.clone()
            } else {
                session.display_name.clone()
            };
            crate::system::media::one_line_capped(&label, 40)
        })
        .collect()
}

/// SSID shape accepted by the `windows_wifi` collect gate: 1..=32 chars on
/// the trimmed value, no control characters and no double quotes (a quote
/// would break the fixed `netsh wlan connect name=<ssid>` argument).
pub(crate) fn valid_wifi_ssid(ssid: &str) -> bool {
    let ssid = ssid.trim();
    !ssid.is_empty()
        && ssid.chars().count() <= 32
        && !ssid.chars().any(|c| c.is_control() || c == '"')
}

/// Wallpaper image extensions the `windows_wallpaper` tool accepts.
pub(crate) fn wallpaper_extension_valid(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "bmp"
            )
        })
}

/// Fixed-template PowerShell for brightness. `percent` is a validated
/// integer (0..=100) interpolated as a number only; no owner text ever
/// enters the command string.
pub(crate) fn brightness_command(percent: u32) -> String {
    format!(
        "(Get-CimInstance -Namespace root/WMI -Class WmiMonitorBrightnessMethods).WmiSetBrightness(1,{percent})"
    )
}

/// Classify a finished brightness PowerShell run into a fixed outcome.
pub(crate) fn brightness_outcome(
    exit_code: i32,
    stdout: &str,
    stderr: &str,
) -> Result<(), &'static str> {
    if exit_code == 0 {
        return Ok(());
    }
    let combined = format!("{stdout} {stderr}").to_lowercase();
    if combined.contains("not implemented")
        || combined.contains("invalid class")
        || combined.contains("unsupported")
        || (combined.contains("wmimonitorbrightnessmethods")
            && (combined.contains("not found") || combined.contains("no instance")))
        || combined.contains("does not support")
    {
        Err(BRIGHTNESS_UNSUPPORTED_ERROR)
    } else {
        Err(BRIGHTNESS_FAILED_ERROR)
    }
}

/// Classify a finished `netsh wlan connect` run into a fixed outcome.
pub(crate) fn wifi_connect_outcome(
    exit_code: i32,
    stdout: &str,
    stderr: &str,
) -> Result<(), &'static str> {
    let combined = format!("{stdout} {stderr}").to_lowercase();
    if combined.contains("is not found")
        || combined.contains("could not be found")
        || combined.contains("no profile")
        || combined.contains("not in profile")
    {
        return Err(WIFI_PROFILE_NOT_FOUND_ERROR);
    }
    if exit_code == 0 {
        Ok(())
    } else {
        Err(WIFI_CONNECT_FAILED_ERROR)
    }
}

/// Pure render-endpoint name match for `windows_audio_output`: the
/// friendly name must contain the keyword for the requested target.
pub(crate) fn audio_output_matches(friendly_name: &str, target: &str) -> bool {
    let name = friendly_name.to_lowercase();
    // "headphones" contains the "headphone" keyword; keep the singular
    // keyword so plurals match while "headset" stays distinct.
    let keyword = match target {
        "speakers" => "speaker",
        "headphones" => "headphone",
        "headset" => "headset",
        _ => return false,
    };
    name.contains(keyword)
}

// ---------------------------------------------------------------------------
// Bounded process runner (brightness PowerShell, netsh). Direct spawn, no
// shell; stdout/stderr read by bounded helper threads like the shell_run
// path; the child is killed at the deadline.
// ---------------------------------------------------------------------------

pub(crate) enum BoundedRunError {
    Spawn,
    Timeout,
}

pub(crate) fn run_bounded(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<(i32, String, String), BoundedRunError> {
    use std::io::Read as _;
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|_| BoundedRunError::Spawn)?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_thread = stdout_pipe.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.by_ref().take(3000).read_to_end(&mut buf);
            buf
        })
    });
    let stderr_thread = stderr_pipe.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.by_ref().take(3000).read_to_end(&mut buf);
            buf
        })
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(handle) = stdout_thread {
                        let _ = handle.join();
                    }
                    if let Some(handle) = stderr_thread {
                        let _ = handle.join();
                    }
                    return Err(BoundedRunError::Timeout);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(handle) = stdout_thread {
                    let _ = handle.join();
                }
                if let Some(handle) = stderr_thread {
                    let _ = handle.join();
                }
                return Err(BoundedRunError::Spawn);
            }
        }
    };
    let stdout = stdout_thread
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = stderr_thread
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    Ok((
        status.code().unwrap_or(-1),
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    ))
}

// ---------------------------------------------------------------------------
// implementations. Each returns a fixed success sentence or one of the
// fixed error constants above.
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub(crate) fn set_brightness(percent: u32) -> Result<String, String> {
    let command = brightness_command(percent);
    match run_bounded(
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-Command", &command],
        Duration::from_secs(10),
    ) {
        Ok((code, stdout, stderr)) => {
            brightness_outcome(code, &stdout, &stderr).map_err(|e| e.to_string())?;
            crate::system::system_watch::emit_change("brightness", serde_json::json!(percent));
            Ok(format!("Brightness set to {percent}%."))
        }
        Err(BoundedRunError::Timeout) => Err(BRIGHTNESS_TIMEOUT_ERROR.into()),
        Err(BoundedRunError::Spawn) => Err(BRIGHTNESS_FAILED_ERROR.into()),
    }
}

#[cfg(not(windows))]
pub(crate) fn set_brightness(_percent: u32) -> Result<String, String> {
    Err(BRIGHTNESS_UNSUPPORTED_ERROR.into())
}

#[cfg(windows)]
pub(crate) fn wifi_action(action: &str, ssid: Option<&str>) -> Result<String, String> {
    let (args, success): (Vec<String>, String) = match action {
        "connect" => (
            vec![
                "wlan".into(),
                "connect".into(),
                format!("name={}", ssid.unwrap_or_default()),
            ],
            "Wi-Fi connection requested for the saved network.".into(),
        ),
        _ => (
            vec!["wlan".into(), "disconnect".into()],
            "Wi-Fi disconnected.".into(),
        ),
    };
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match run_bounded("netsh.exe", &arg_refs, Duration::from_secs(15)) {
        Ok((code, stdout, stderr)) => {
            if action == "connect" {
                wifi_connect_outcome(code, &stdout, &stderr).map_err(|e| e.to_string())?;
            } else if code != 0 {
                return Err(WIFI_DISCONNECT_FAILED_ERROR.into());
            }
            Ok(success)
        }
        Err(BoundedRunError::Timeout) => Err(WIFI_TIMEOUT_ERROR.into()),
        Err(BoundedRunError::Spawn) => Err(WIFI_UNAVAILABLE_ERROR.into()),
    }
}

#[cfg(not(windows))]
pub(crate) fn wifi_action(_action: &str, _ssid: Option<&str>) -> Result<String, String> {
    Err(WIFI_UNAVAILABLE_ERROR.into())
}

#[cfg(windows)]
unsafe extern "system" {
    // User32 entry points used for display lock/wallpaper broadcast fallbacks
    // that windows-sys does not surface for this build (same manual-extern
    // precedent as `PrintWindow` in screen_capture.rs).
    fn LockWorkStation() -> i32;
}

pub(crate) fn display_action(action: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        display_action_windows(action)
    }
    #[cfg(not(windows))]
    {
        let _ = action;
        Err(DISPLAY_FAILED_ERROR.into())
    }
}

#[cfg(windows)]
fn display_action_windows(action: &str) -> Result<String, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SYSCOMMAND,
    };
    match action {
        "lock" => {
            let ok = unsafe { LockWorkStation() };
            if ok != 0 {
                Ok("Screen locked.".into())
            } else {
                Err(DISPLAY_FAILED_ERROR.into())
            }
        }
        // sleep_screen: SC_MONITORPOWER (0xF170) with lParam 2 = power off.
        _ => {
            let mut result: usize = 0;
            let sent = unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SYSCOMMAND,
                    0xF170usize,
                    2,
                    SMTO_ABORTIFHUNG,
                    5000,
                    &mut result,
                )
            };
            if sent != 0 {
                Ok("Screen turned off.".into())
            } else {
                Err(DISPLAY_FAILED_ERROR.into())
            }
        }
    }
}

pub(crate) fn send_media_key(action: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        send_media_key_windows(action)
    }
    #[cfg(not(windows))]
    {
        let _ = action;
        Err(MEDIA_FAILED_ERROR.into())
    }
}

#[cfg(windows)]
fn send_media_key_windows(action: &str) -> Result<String, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP,
    };
    let vk: u16 = match action {
        "play_pause" => VK_MEDIA_PLAY_PAUSE,
        "next" => VK_MEDIA_NEXT_TRACK,
        "previous" => VK_MEDIA_PREV_TRACK,
        "stop" => VK_MEDIA_STOP,
        _ => return Err(MEDIA_FAILED_ERROR.into()),
    };
    let make = |flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [make(0), make(KEYEVENTF_KEYUP)];
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent == inputs.len() as u32 {
        let label = match action {
            "play_pause" => "Play/pause",
            "next" => "Next track",
            "previous" => "Previous track",
            "stop" => "Stop",
            _ => return Err(MEDIA_FAILED_ERROR.into()),
        };
        Ok(format!("Media key sent: {label}."))
    } else {
        Err(MEDIA_FAILED_ERROR.into())
    }
}

pub(crate) fn set_wallpaper(path: &str) -> Result<String, String> {
    if !wallpaper_extension_valid(path) {
        return Err(WALLPAPER_NOT_FOUND_ERROR.into());
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        _ => return Err(WALLPAPER_NOT_FOUND_ERROR.into()),
    }
    #[cfg(windows)]
    {
        set_wallpaper_windows(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(WALLPAPER_FAILED_ERROR.into())
    }
}

#[cfg(windows)]
fn set_wallpaper_windows(path: &str) -> Result<String, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_SETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    // SPIF_UPDATEINIFILE (0x01) | SPIF_SENDCHANGE (0x02) = 3.
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let flags: SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS = 0x0000_0003;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            wide.as_ptr() as *mut std::ffi::c_void,
            flags,
        )
    };
    if ok != 0 {
        Ok("Wallpaper set.".into())
    } else {
        Err(WALLPAPER_FAILED_ERROR.into())
    }
}

pub(crate) fn set_appearance(action: &str) -> Result<String, String> {
    // Night light state lives in binary CloudStore registry blobs with no
    // supported API; rewriting them blindly risks corrupting the owner's
    // settings, so night actions fail honestly instead of guessing.
    if matches!(action, "night_on" | "night_off") {
        return Err(NIGHT_LIGHT_UNSUPPORTED_ERROR.into());
    }
    let light: u32 = if action == "dark" { 0 } else { 1 };
    set_light_theme(light)?;
    broadcast_setting_change("ImmersiveColorSet");
    Ok(if light == 0 {
        "Dark mode set.".into()
    } else {
        "Light mode set.".into()
    })
}

fn set_light_theme(light: u32) -> Result<(), String> {
    let path = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    let key =
        crate::system::registry::hkcu_open(path, true).map_err(|_| APPEARANCE_FAILED_ERROR.to_string())?;
    for name in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
        key.set_dword(name, light)
            .map_err(|_| APPEARANCE_FAILED_ERROR.to_string())?;
        let read_back = key
            .get_dword(name)
            .map_err(|_| APPEARANCE_FAILED_ERROR.to_string())?;
        if read_back != light {
            return Err(APPEARANCE_FAILED_ERROR.into());
        }
    }
    Ok(())
}

#[cfg(windows)]
fn broadcast_setting_change(section: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let wide: Vec<u16> = section.encode_utf16().chain([0]).collect();
    let mut result: usize = 0;
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            wide.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        );
    }
}

#[cfg(not(windows))]
fn broadcast_setting_change(_section: &str) {}

// ---------------------------------------------------------------------------
// CoreAudio (volume + audio-output switch) via the `windows` crate COM
// bindings already vendored offline, plus a manual minimal vtable for the
// undocumented IPolicyConfig used to set the default render endpoint.
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub(crate) struct ComApartment(bool);

#[cfg(windows)]
impl ComApartment {
    pub(crate) fn enter() -> Option<Self> {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if result.0 as u32 == 0 || result.0 as u32 == 1 {
            // S_OK or S_FALSE: initialized on this thread; balance with
            // CoUninitialize on drop.
            Some(Self(true))
        } else if result.0 as u32 == 0x8001_0106 {
            // RPC_E_CHANGED_MODE: already initialized in another mode on
            // this thread; COM calls still work, nothing to balance.
            Some(Self(false))
        } else {
            None
        }
    }
}

#[cfg(windows)]
impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

#[cfg(not(windows))]
pub(crate) struct ComApartment;

#[cfg(not(windows))]
impl ComApartment {
    pub(crate) fn enter() -> Option<Self> {
        None
    }
}

/// What the island's volume and device popups read from the default output.
pub(crate) struct RenderSnapshot {
    pub percent: u32,
    pub muted: bool,
    pub device: String,
}

#[cfg(windows)]
pub(crate) fn default_render_snapshot() -> Option<RenderSnapshot> {
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    let _apartment = ComApartment::enter()?;
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.ok()?;
    let volume = unsafe {
        device.Activate::<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume>(CLSCTX_ALL, None)
    }
    .ok()?;
    let level = unsafe { volume.GetMasterVolumeLevelScalar() }.ok()?;
    let muted = unsafe { volume.GetMute() }.ok()?.as_bool();
    Some(RenderSnapshot {
        percent: (level * 100.0).round() as u32,
        muted,
        device: device_friendly_name(&device)?,
    })
}

#[cfg(not(windows))]
pub(crate) fn default_render_snapshot() -> Option<RenderSnapshot> {
    None
}

pub(crate) fn set_volume(action: &str, percent: Option<u32>) -> Result<String, String> {
    #[cfg(windows)]
    {
        set_volume_windows(action, percent)
    }
    #[cfg(not(windows))]
    {
        let _ = (action, percent);
        Err(VOLUME_UNSUPPORTED_ERROR.into())
    }
}

#[cfg(windows)]
fn default_render_volume() -> Result<
    (
        windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume,
        ComApartment,
    ),
    String,
> {
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    let apartment = ComApartment::enter().ok_or_else(|| VOLUME_UNSUPPORTED_ERROR.to_string())?;
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|_| VOLUME_UNSUPPORTED_ERROR.to_string())?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|_| VOLUME_UNSUPPORTED_ERROR.to_string())?;
    let volume = unsafe {
        device.Activate::<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume>(
            CLSCTX_ALL, None,
        )
    }
    .map_err(|_| VOLUME_UNSUPPORTED_ERROR.to_string())?;
    Ok((volume, apartment))
}

#[cfg(windows)]
fn set_volume_windows(action: &str, percent: Option<u32>) -> Result<String, String> {
    let (volume, _apartment) = default_render_volume()?;
    match action {
        "mute" | "unmute" => {
            let want_muted: u8 = if action == "mute" { 1 } else { 0 };
            unsafe { volume.SetMute(want_muted == 1, std::ptr::null()) }
                .map_err(|_| VOLUME_FAILED_ERROR.to_string())?;
            let muted = unsafe { volume.GetMute() }.map_err(|_| VOLUME_FAILED_ERROR.to_string())?;
            if muted.as_bool() != (want_muted == 1) {
                return Err(VOLUME_FAILED_ERROR.into());
            }
            Ok(if action == "mute" {
                "Volume muted.".into()
            } else {
                "Volume unmuted.".into()
            })
        }
        _ => {
            let current = unsafe { volume.GetMasterVolumeLevelScalar() }
                .map_err(|_| VOLUME_FAILED_ERROR.to_string())?;
            let target = volume_target_scalar(action, percent, current)
                .ok_or_else(|| VOLUME_FAILED_ERROR.to_string())?;
            unsafe { volume.SetMasterVolumeLevelScalar(target, std::ptr::null()) }
                .map_err(|_| VOLUME_FAILED_ERROR.to_string())?;
            let read_back = unsafe { volume.GetMasterVolumeLevelScalar() }
                .map_err(|_| VOLUME_FAILED_ERROR.to_string())?;
            if (read_back - target).abs() > 0.011 {
                return Err(VOLUME_FAILED_ERROR.into());
            }
            let shown = (read_back * 100.0).round() as u32;
            Ok(match action {
                "set" => format!("Volume set to {shown}%."),
                "up" => format!("Volume increased to {shown}%."),
                _ => format!("Volume decreased to {shown}%."),
            })
        }
    }
}

pub(crate) fn set_app_volume(
    app: &str,
    action: &str,
    percent: Option<u32>,
) -> Result<String, String> {
    #[cfg(windows)]
    {
        set_app_volume_windows(app, action, percent)
    }
    #[cfg(not(windows))]
    {
        let _ = (app, action, percent);
        Err(APP_VOLUME_UNSUPPORTED_ERROR.into())
    }
}

/// Per-app volume on the default render endpoint's session manager,
/// mirroring the master-volume COM path (`ComApartment` STA enter/drop
/// balance, read-back verification). Enumeration, matching (pure
/// `match_app_session`), actuation and read-back all happen inside the
/// one apartment scope; ambiguous/no matches refuse with bounded lists.
#[cfg(windows)]
fn set_app_volume_windows(app: &str, action: &str, percent: Option<u32>) -> Result<String, String> {
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2,
        IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
    let _apartment =
        ComApartment::enter().ok_or_else(|| APP_VOLUME_UNSUPPORTED_ERROR.to_string())?;
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|_| APP_VOLUME_UNSUPPORTED_ERROR.to_string())?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|_| APP_VOLUME_UNSUPPORTED_ERROR.to_string())?;
    let manager: IAudioSessionManager2 =
        unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }
            .map_err(|_| APP_VOLUME_UNSUPPORTED_ERROR.to_string())?;
    let session_enum = unsafe { manager.GetSessionEnumerator() }
        .map_err(|_| APP_VOLUME_UNSUPPORTED_ERROR.to_string())?;
    let count = (unsafe { session_enum.GetCount() }
        .map_err(|_| APP_VOLUME_UNSUPPORTED_ERROR.to_string())?)
    .max(0)
    .min(64) as u32;
    let mut sessions: Vec<AppSessionInfo> = Vec::new();
    let mut controls: Vec<IAudioSessionControl> = Vec::new();
    for index in 0..count {
        let Ok(control) = (unsafe { session_enum.GetSession(index as i32) }) else {
            continue;
        };
        let Ok(control2) = windows::core::Interface::cast::<IAudioSessionControl2>(&control) else {
            continue;
        };
        let pid = unsafe { control2.GetProcessId() }.unwrap_or(0);
        let exe_name = crate::system::app_control::process_exe_name(pid);
        let display_name = match unsafe { control.GetDisplayName() } {
            Ok(wide) => {
                let name = unsafe { wide.to_string() }.unwrap_or_default();
                unsafe { CoTaskMemFree(Some(wide.0.cast())) };
                name
            }
            Err(_) => String::new(),
        };
        sessions.push(AppSessionInfo {
            exe_name,
            display_name,
        });
        controls.push(control);
    }
    let matched = match_app_session_indices(app, &sessions);
    if matched.is_empty() {
        let available = app_session_names(&sessions);
        return Err(format!(
            "No audio session for \"{app}\". Available sessions: {}. Nothing was changed.",
            if available.is_empty() {
                "none".to_string()
            } else {
                available.join(", ")
            }
        ));
    }
    let mut last_shown: Option<u32> = None;
    let mut applied = 0usize;
    for index in &matched {
        let volume: ISimpleAudioVolume =
            windows::core::Interface::cast::<ISimpleAudioVolume>(&controls[*index])
                .map_err(|_| APP_VOLUME_FAILED_ERROR.to_string())?;
        match action {
            "mute" | "unmute" => {
                let want_muted = action == "mute";
                unsafe { volume.SetMute(want_muted, std::ptr::null()) }
                    .map_err(|_| APP_VOLUME_FAILED_ERROR.to_string())?;
                let muted =
                    unsafe { volume.GetMute() }.map_err(|_| APP_VOLUME_FAILED_ERROR.to_string())?;
                if muted.as_bool() != want_muted {
                    return Err(APP_VOLUME_FAILED_ERROR.into());
                }
            }
            _ => {
                let current = unsafe { volume.GetMasterVolume() }
                    .map_err(|_| APP_VOLUME_FAILED_ERROR.to_string())?;
                let target = volume_target_scalar(action, percent, current)
                    .ok_or_else(|| APP_VOLUME_FAILED_ERROR.to_string())?;
                unsafe { volume.SetMasterVolume(target, std::ptr::null()) }
                    .map_err(|_| APP_VOLUME_FAILED_ERROR.to_string())?;
                let read_back = unsafe { volume.GetMasterVolume() }
                    .map_err(|_| APP_VOLUME_FAILED_ERROR.to_string())?;
                if (read_back - target).abs() > 0.011 {
                    return Err(APP_VOLUME_FAILED_ERROR.into());
                }
                last_shown = Some((read_back * 100.0).round() as u32);
            }
        }
        applied += 1;
    }
    let sessions_note = if applied > 1 {
        format!(" ({} audio sessions)", applied)
    } else {
        String::new()
    };
    Ok(match action {
        "mute" => format!("{app} muted{sessions_note}."),
        "unmute" => format!("{app} unmuted{sessions_note}."),
        "up" => format!(
            "{app} volume increased to {}%{sessions_note}.",
            last_shown.unwrap_or_default()
        ),
        "down" => format!(
            "{app} volume decreased to {}%{sessions_note}.",
            last_shown.unwrap_or_default()
        ),
        _ => format!(
            "{app} volume set to {}%{sessions_note}.",
            last_shown.unwrap_or_default()
        ),
    })
}

pub(crate) fn switch_audio_output(target: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        switch_audio_output_windows(target)
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        Err(AUDIO_OUTPUT_UNSUPPORTED_ERROR.into())
    }
}

#[cfg(windows)]
fn switch_audio_output_windows(target: &str) -> Result<String, String> {
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
    let _apartment =
        ComApartment::enter().ok_or_else(|| AUDIO_OUTPUT_UNSUPPORTED_ERROR.to_string())?;
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|_| AUDIO_OUTPUT_UNSUPPORTED_ERROR.to_string())?;
    let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
        .map_err(|_| AUDIO_OUTPUT_UNSUPPORTED_ERROR.to_string())?;
    let count = (unsafe { collection.GetCount() }
        .map_err(|_| AUDIO_OUTPUT_UNSUPPORTED_ERROR.to_string())?)
    .min(32);
    let mut matched_id: Option<String> = None;
    for index in 0..count {
        let Ok(device) = (unsafe { collection.Item(index) }) else {
            continue;
        };
        let Ok(id_pwstr) = (unsafe { device.GetId() }) else {
            continue;
        };
        let id = unsafe { id_pwstr.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(id_pwstr.0.cast())) };
        if id.is_empty() {
            continue;
        }
        let Some(friendly) = device_friendly_name(&device) else {
            continue;
        };
        if audio_output_matches(&friendly, target) {
            matched_id = Some(id);
            break;
        }
    }
    let Some(device_id) = matched_id else {
        return Err(AUDIO_OUTPUT_NOT_FOUND_ERROR.into());
    };
    let policy =
        PolicyConfig::create().ok_or_else(|| AUDIO_OUTPUT_UNSUPPORTED_ERROR.to_string())?;
    // Roles: eConsole 0, eMultimedia 1, eCommunications 2.
    for role in [0u32, 1, 2] {
        if !policy.set_default_endpoint(&device_id, role) {
            return Err(AUDIO_OUTPUT_FAILED_ERROR.into());
        }
    }
    // Verify: the default render endpoint for the console role must now
    // be the matched device.
    let current = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|_| AUDIO_OUTPUT_FAILED_ERROR.to_string())?;
    let current_id_pwstr =
        unsafe { current.GetId() }.map_err(|_| AUDIO_OUTPUT_FAILED_ERROR.to_string())?;
    let current_id = unsafe { current_id_pwstr.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(current_id_pwstr.0.cast())) };
    if current_id != device_id {
        return Err(AUDIO_OUTPUT_FAILED_ERROR.into());
    }
    let label = match target {
        "headphones" => "headphones",
        "headset" => "headset",
        _ => "speakers",
    };
    Ok(format!("Audio output switched to {label}."))
}

#[cfg(windows)]
fn device_friendly_name(device: &windows::Win32::Media::Audio::IMMDevice) -> Option<String> {
    use windows::Win32::System::Com::STGM_READ;
    use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
    // DEVPKEY_Device_FriendlyName: fmtid {A45C254E-DF1C-4EFD-8020-67D146A850E0}, pid 14.
    let key = PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let variant = unsafe { store.GetValue(&key) }.ok()?;
    // Variant must be VT_LPWSTR (31). windows_core::PROPVARIANT frees its
    // own string on drop, so copy out before it goes out of scope.
    if unsafe { variant.as_raw().Anonymous.Anonymous.vt } != 31 {
        return None;
    }
    let pwstr = unsafe { variant.as_raw().Anonymous.Anonymous.Anonymous.pwszVal };
    if pwstr.is_null() {
        return None;
    }
    let text = unsafe { windows::core::PWSTR(pwstr).to_string() }.ok()?;
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Minimal manual COM wrapper for the undocumented `IPolicyConfig`
/// (mmdevapi policy config). CLSID `{870AF99C-171D-4F9E-AF0D-E63DF40C2BC9}`,
/// IID `{F8679F50-850A-41CF-9C72-430F290290C8}`; `SetDefaultEndpoint` is
/// vtable index 13 (IUnknown 0-2, then GetMixFormat, GetDeviceFormat,
/// ResetDeviceFormat, SetDeviceFormat, GetProcessingPeriod,
/// SetProcessingPeriod, GetShareMode, SetShareMode, GetPropertyValue,
/// SetPropertyValue, SetDefaultEndpoint).
#[cfg(windows)]
struct PolicyConfig(*mut std::ffi::c_void);

#[cfg(windows)]
#[repr(C)]
struct PolicyConfigVtbl {
    query_interface: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const u8,
        *mut *mut std::ffi::c_void,
    ) -> i32,
    add_ref: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    _unused: [usize; 10],
    set_default_endpoint: unsafe extern "system" fn(*mut std::ffi::c_void, *const u16, u32) -> i32,
}

#[cfg(windows)]
impl PolicyConfig {
    fn create() -> Option<Self> {
        use windows_sys::core::GUID;
        use windows_sys::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
        let clsid = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
        let iid = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
        let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let hr =
            unsafe { CoCreateInstance(&clsid, std::ptr::null_mut(), CLSCTX_ALL, &iid, &mut ptr) };
        if hr < 0 || ptr.is_null() {
            return None;
        }
        Some(Self(ptr))
    }

    fn vtbl(&self) -> *const PolicyConfigVtbl {
        unsafe { *(self.0 as *const *const PolicyConfigVtbl) }
    }

    fn set_default_endpoint(&self, device_id: &str, role: u32) -> bool {
        let wide: Vec<u16> = device_id.encode_utf16().chain([0]).collect();
        let call = unsafe { (*self.vtbl()).set_default_endpoint };
        let hr = unsafe { call(self.0, wide.as_ptr(), role) };
        hr >= 0
    }
}

#[cfg(windows)]
impl Drop for PolicyConfig {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let release = unsafe { (*self.vtbl()).release };
            unsafe { release(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_volume_matches_all_sessions_of_one_app() {
        let sessions = vec![
            AppSessionInfo {
                exe_name: "app-a.exe".into(),
                display_name: "app-a.exe".into(),
            },
            AppSessionInfo {
                exe_name: "app-a.exe".into(),
                display_name: "app-a.exe".into(),
            },
            AppSessionInfo {
                exe_name: "app-b.exe".into(),
                display_name: "App B".into(),
            },
        ];
        assert_eq!(match_app_session_indices("App A", &sessions), vec![0, 1]);
        assert_eq!(match_app_session_indices("app b", &sessions), vec![2]);
        assert!(match_app_session_indices("nothing", &sessions).is_empty());
    }

    #[test]
    fn volume_target_scalar_computes_set_up_down_with_clamping() {
        assert_eq!(volume_target_scalar("set", Some(40), 0.9), Some(0.4));
        assert_eq!(volume_target_scalar("up", None, 0.5), Some(0.55));
        assert_eq!(volume_target_scalar("up", Some(10), 0.97), Some(1.0));
        assert_eq!(volume_target_scalar("down", Some(10), 0.05), Some(0.0));
        assert_eq!(volume_target_scalar("down", None, 0.5), Some(0.45));
        assert_eq!(volume_target_scalar("mute", None, 0.5), None);
        assert_eq!(volume_target_scalar("unmute", Some(20), 0.5), None);
    }

    #[test]
    fn app_volume_session_matching_is_generic() {
        let session = |exe: &str, display: &str| AppSessionInfo {
            exe_name: exe.into(),
            display_name: display.into(),
        };
        let sessions = vec![
            session("browser.exe", "Video Site - Browser"),
            session("player.exe", "Media Player"),
            session("music.exe", ""),
        ];
        // Exe stem, full exe (case-insensitive), display exact, display contains.
        assert_eq!(match_app_session_indices("music", &sessions), vec![2]);
        assert_eq!(match_app_session_indices("player.EXE", &sessions), vec![1]);
        assert_eq!(
            match_app_session_indices("Media Player", &sessions),
            vec![1]
        );
        assert_eq!(match_app_session_indices("Video Site", &sessions), vec![0]);
        // Fabricated app and empty app never match.
        assert!(match_app_session_indices("NotARealApp", &sessions).is_empty());
        assert!(match_app_session_indices("", &sessions).is_empty());
        assert!(match_app_session_indices("  ", &sessions).is_empty());
        // Two sessions for the same app both match (app volume applies to all).
        let dup = vec![
            session("browser.exe", "Tab One"),
            session("browser.exe", "Tab Two"),
        ];
        assert_eq!(match_app_session_indices("browser", &dup), vec![0, 1]);
        // Available-names listing is bounded at 12 with exe fallback.
        let many: Vec<AppSessionInfo> = (0..20)
            .map(|i| session(&format!("app{i}.exe"), ""))
            .collect();
        let names = app_session_names(&many);
        assert_eq!(names.len(), 12);
        assert_eq!(names[0], "app0.exe");
    }

    #[test]
    fn wallpaper_extension_rules() {
        assert!(wallpaper_extension_valid(r"C:\pics\wall.jpg"));
        assert!(wallpaper_extension_valid(r"C:\pics\WALL.JPEG"));
        assert!(wallpaper_extension_valid(r"C:\pics\a.png"));
        assert!(wallpaper_extension_valid(r"C:\pics\a.bmp"));
        assert!(!wallpaper_extension_valid(r"C:\pics\a.gif"));
        assert!(!wallpaper_extension_valid(r"C:\pics\a.jpg.exe"));
        assert!(!wallpaper_extension_valid(r"C:\pics\noext"));
    }

    #[test]
    fn brightness_command_is_fixed_template_with_integer_only() {
        assert_eq!(
            brightness_command(65),
            "(Get-CimInstance -Namespace root/WMI -Class WmiMonitorBrightnessMethods).WmiSetBrightness(1,65)"
        );
        assert_eq!(
            brightness_command(0),
            "(Get-CimInstance -Namespace root/WMI -Class WmiMonitorBrightnessMethods).WmiSetBrightness(1,0)"
        );
    }

    #[test]
    fn brightness_outcome_classifies_fixed_strings() {
        assert!(brightness_outcome(0, "", "").is_ok());
        assert_eq!(
            brightness_outcome(1, "", "Invalid class WmiMonitorBrightnessMethods"),
            Err(BRIGHTNESS_UNSUPPORTED_ERROR)
        );
        assert_eq!(
            brightness_outcome(1, "", "The requested operation is not implemented"),
            Err(BRIGHTNESS_UNSUPPORTED_ERROR)
        );
        assert_eq!(
            brightness_outcome(1, "boom", "something else"),
            Err(BRIGHTNESS_FAILED_ERROR)
        );
    }

    #[test]
    fn wifi_connect_outcome_classifies_fixed_strings() {
        assert!(
            wifi_connect_outcome(0, "Connection request was completed successfully.", "").is_ok()
        );
        assert_eq!(
            wifi_connect_outcome(1, "Profile HomeNet is not found on this system.", ""),
            Err(WIFI_PROFILE_NOT_FOUND_ERROR)
        );
        assert_eq!(
            wifi_connect_outcome(1, "", "access denied"),
            Err(WIFI_CONNECT_FAILED_ERROR)
        );
    }

    #[test]
    fn audio_output_name_matching() {
        assert!(audio_output_matches("Speakers (Realtek Audio)", "speakers"));
        assert!(audio_output_matches(
            "Headphones (WH-1000XM5)",
            "headphones"
        ));
        assert!(audio_output_matches("Headset (USB Audio)", "headset"));
        assert!(!audio_output_matches("Headphones (WH-1000XM5)", "headset"));
        assert!(!audio_output_matches(
            "Speakers (Realtek Audio)",
            "headphones"
        ));
        assert!(!audio_output_matches("Digital Output", "speakers"));
        assert!(!audio_output_matches("Speakers", "microphone"));
    }
}
