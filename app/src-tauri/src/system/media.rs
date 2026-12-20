//! Real Windows media sessions through the System Media Transport Controls API.
//!
//! Read-only discovery plus the supported transport controls. Nothing is
//! fabricated: when no session exists the state is explicitly unavailable.

use serde::Serialize;
#[cfg(windows)]
use std::sync::Mutex;
#[cfg(windows)]
use std::time::{Duration, Instant};
#[cfg(windows)]
use windows::core::RuntimeType;
#[cfg(windows)]
use windows::Foundation::{AsyncStatus, IAsyncOperation, TimeSpan};
#[cfg(windows)]
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
};

/// The media service can stall for good; no read waits longer than this, so polling never freezes.
#[cfg(windows)]
const WAIT: Duration = Duration::from_millis(1500);

/// The finished result of a WinRT call, or None when it fails or is still running after `limit`.
#[cfg(windows)]
fn wait<T: RuntimeType + 'static>(operation: &IAsyncOperation<T>, limit: Duration) -> Option<T> {
    let start = Instant::now();
    loop {
        match operation.Status().ok()? {
            AsyncStatus::Completed => return operation.GetResults().ok(),
            AsyncStatus::Started if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => return None,
        }
    }
}

/// A stalled request for the session manager is replaced by a fresh one after this long.
#[cfg(windows)]
const RETRY_STALLED: Duration = Duration::from_secs(10);

#[cfg(windows)]
type ManagerRequest = (IAsyncOperation<GlobalSystemMediaTransportControlsSessionManager>, Instant);

/// One request for the session manager, kept and reused once it answers; while it stalls it is waited on, not repeated every poll.
#[cfg(windows)]
static MANAGER: Mutex<Option<ManagerRequest>> = Mutex::new(None);

#[cfg(windows)]
fn manager() -> Option<GlobalSystemMediaTransportControlsSessionManager> {
    let mut request = MANAGER.lock().ok()?;
    let stalled = request.as_ref().is_some_and(|(operation, since)| {
        since.elapsed() > RETRY_STALLED && matches!(operation.Status(), Ok(AsyncStatus::Started))
    });
    if request.is_none() || stalled {
        *request = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().ok().map(|operation| (operation, Instant::now()));
    }
    let (operation, _) = request.as_ref()?;
    let manager = wait(operation, WAIT);
    if manager.is_none() && !matches!(operation.Status(), Ok(AsyncStatus::Started)) {
        *request = None;
    }
    manager
}

#[cfg(windows)]
fn is_playing(session: &GlobalSystemMediaTransportControlsSession) -> bool {
    // 4 = Playing in GlobalSystemMediaTransportControlsSessionPlaybackStatus.
    session.GetPlaybackInfo().and_then(|info| info.PlaybackStatus()).is_ok_and(|status| status.0 == 4)
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MediaState {
    pub available: bool,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub playing: Option<bool>,
    pub position_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    /// Source app user-model id of the session, when the OS reports one.
    pub source_app: Option<String>,
}

impl MediaState {
    pub fn unavailable() -> Self {
        Self {
            available: false,
            title: None,
            artist: None,
            playing: None,
            position_ms: None,
            duration_ms: None,
            source_app: None,
        }
    }
}

/// The session Windows calls current when it is playing, else any playing one (a browser tab behind a paused player), else the current one.
#[cfg(windows)]
fn session() -> Option<GlobalSystemMediaTransportControlsSession> {
    let manager = manager()?;
    let current = manager.GetCurrentSession().ok();
    if current.as_ref().is_some_and(is_playing) {
        return current;
    }
    let sessions = manager.GetSessions().ok()?;
    sessions.into_iter().find(is_playing).or(current)
}

#[cfg(windows)]
fn ticks_to_ms(ticks: TimeSpan) -> i64 {
    ticks.Duration / 10_000
}

#[cfg(windows)]
fn session_source(session: &GlobalSystemMediaTransportControlsSession) -> Option<String> {
    let source = session.SourceAppUserModelId().ok()?.to_string();
    let source = source.trim();
    (!source.is_empty()).then(|| source.to_string())
}

#[cfg(windows)]
fn state_from(session: &GlobalSystemMediaTransportControlsSession) -> MediaState {
    let mut out = MediaState::unavailable();
    out.available = true;
    out.source_app = session_source(session);
    if let Some(properties) = session.TryGetMediaPropertiesAsync().ok().and_then(|op| wait(&op, WAIT)) {
        if let Ok(title) = properties.Title() {
            let value = title.to_string();
            if !value.is_empty() {
                out.title = Some(value);
            }
        }
        if let Ok(artist) = properties.Artist() {
            let value = artist.to_string();
            if !value.is_empty() {
                out.artist = Some(value);
            }
        }
    }
    if session.GetPlaybackInfo().is_ok() {
        out.playing = Some(is_playing(session));
    }
    if let Ok(timeline) = session.GetTimelineProperties() {
        let end = timeline.EndTime().map(|t| ticks_to_ms(t)).unwrap_or(0);
        let position = timeline.Position().map(|t| ticks_to_ms(t)).unwrap_or(0);
        if end > 0 {
            out.duration_ms = Some(end);
            out.position_ms = Some(position.clamp(0, end));
        }
    }
    out
}

/// Image types the island may show as cover art.
#[cfg(windows)]
const COVER_TYPES: [&str; 5] = [
    "image/png",
    "image/jpeg",
    "image/bmp",
    "image/gif",
    "image/webp",
];
#[cfg(windows)]
const COVER_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The playing session's cover (a song's art or a video's thumbnail) as a data URL, when it has one.
#[cfg(windows)]
pub fn thumbnail() -> Option<String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use windows::Storage::Streams::DataReader;
    let properties = wait(&session()?.TryGetMediaPropertiesAsync().ok()?, WAIT)?;
    let stream = wait(&properties.Thumbnail().ok()?.OpenReadAsync().ok()?, WAIT)?;
    let size = stream.Size().ok()?;
    if size == 0 || size > COVER_MAX_BYTES {
        return None;
    }
    let kind = stream
        .ContentType()
        .ok()
        .map(|t| t.to_string().to_ascii_lowercase())
        .filter(|t| COVER_TYPES.contains(&t.as_str()))
        .unwrap_or_else(|| "image/png".into());
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size as u32).ok()?.get().ok()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(format!("data:{kind};base64,{}", STANDARD.encode(bytes)))
}

#[cfg(not(windows))]
pub fn thumbnail() -> Option<String> {
    None
}

#[cfg(windows)]
pub fn state() -> MediaState {
    let Some(session) = session() else {
        return MediaState::unavailable();
    };
    state_from(&session)
}

#[cfg(not(windows))]
pub fn state() -> MediaState {
    MediaState::unavailable()
}

/// Every live SMTC session (current and background/PiP sessions alike).
#[cfg(windows)]
fn all_sessions() -> Vec<GlobalSystemMediaTransportControlsSession> {
    let Some(manager) = manager() else {
        return Vec::new();
    };
    let Ok(sessions) = manager.GetSessions() else {
        return Vec::new();
    };
    let count = sessions.Size().unwrap_or(0).min(64);
    (0..count)
        .filter_map(|index| sessions.GetAt(index).ok())
        .collect()
}

/// Session-targeting outcome for `control_session`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionControlError {
    NoMatch(Vec<String>),
    Ambiguous(Vec<String>),
    Refused,
    Unsupported,
}

/// Pure source matcher: the owner token (normalized) matches a source
/// AUMID when it equals the whole normalized id or any dot/segment word,
/// or is a prefix of a segment (e.g. a vendor-prefixed music app id).
/// Two or more matching sessions refuse as ambiguous.
pub(crate) fn match_media_source(
    token: &str,
    sources: &[String],
) -> Result<usize, SessionControlError> {
    let wanted: String = token
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if wanted.len() < 3 {
        return Err(SessionControlError::NoMatch(sources.to_vec()));
    }
    let mut matched: Vec<usize> = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let normalized: String = source
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let hit = normalized == wanted
            || normalized
                .split_whitespace()
                .any(|segment| segment.contains(&wanted));
        if hit {
            matched.push(index);
        }
    }
    match matched.len() {
        0 => Err(SessionControlError::NoMatch(sources.to_vec())),
        1 => Ok(matched[0]),
        _ => Err(SessionControlError::Ambiguous(
            matched.iter().map(|&i| sources[i].clone()).collect(),
        )),
    }
}

/// Play/pause/skip on the session whose source app matches the owner's
/// named app token — never implicitly the current (possibly PiP) session.
#[cfg(windows)]
pub fn control_session(app_token: &str, action: &str) -> Result<MediaState, SessionControlError> {
    let sessions = all_sessions();
    let sources: Vec<String> = sessions
        .iter()
        .map(|session| session_source(session).unwrap_or_default())
        .collect();
    let states: Vec<MediaState> = sessions.iter().map(state_from).collect();
    // A site playing inside a browser is named by the owner ("YouTube"),
    // not by the session source (brave.exe); fall back to the track
    // title/artist only when the source match found nothing.
    let index = match match_media_source(app_token, &sources) {
        Ok(index) => index,
        Err(SessionControlError::NoMatch(_)) => {
            let wanted: String = app_token
                .to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let hits: Vec<usize> = sessions
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    let state = &states[*i];
                    let hay = format!(
                        "{} {}",
                        state.title.clone().unwrap_or_default(),
                        state.artist.clone().unwrap_or_default()
                    )
                    .to_lowercase();
                    !wanted.is_empty() && hay.contains(&wanted)
                })
                .map(|(i, _)| i)
                .collect();
            match hits.len() {
                1 => hits[0],
                _ => {
                    // Site named, title without the site: the sole
                    // default-browser session is the plausible target.
                    let browser_process = crate::system::default_browser::process_name();
                    let browser_hits: Vec<usize> = match &browser_process {
                        Some(process) => {
                            let stem = process.strip_suffix(".exe").unwrap_or(process);
                            sessions
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| {
                                    let source = sources[*i].to_lowercase();
                                    let tail = source
                                        .rsplit(['.', '\\', '/'])
                                        .next()
                                        .unwrap_or(&source)
                                        .to_string();
                                    tail == stem || source == *process
                                })
                                .map(|(i, _)| i)
                                .collect()
                        }
                        None => Vec::new(),
                    };
                    if browser_hits.len() == 1 && crate::system::app_control::resolve(app_token).is_err() {
                        return control_on_session(&sessions[browser_hits[0]], action);
                    }
                    let labeled: Vec<String> = sources
                        .iter()
                        .zip(states.iter())
                        .map(|(source, state)| {
                            let title = state.title.clone().unwrap_or_default();
                            let title = title.trim();
                            if title.is_empty() {
                                source.clone()
                            } else {
                                format!("{source} — {title}")
                            }
                        })
                        .collect();
                    return Err(SessionControlError::NoMatch(labeled));
                }
            }
        }
        Err(other) => return Err(other),
    };
    control_on_session(&sessions[index], action)
}

#[cfg(not(windows))]
pub fn control_session(_app_token: &str, _action: &str) -> Result<MediaState, SessionControlError> {
    Err(SessionControlError::Unsupported)
}

#[cfg(windows)]
fn control_on_session(
    session: &GlobalSystemMediaTransportControlsSession,
    action: &str,
) -> Result<MediaState, SessionControlError> {
    // Named play_pause toggles THIS session only (read its own state
    // first); the legacy key toggle stays on the no-app path.
    let effective = if action == "play_pause" {
        if state_from(session).playing == Some(true) {
            "pause"
        } else {
            "play"
        }
    } else {
        action
    };
    let ok = match effective {
        "play" => session.TryPlayAsync().and_then(|op| op.get()),
        "pause" => session.TryPauseAsync().and_then(|op| op.get()),
        "next" => session.TrySkipNextAsync().and_then(|op| op.get()),
        "previous" => session.TrySkipPreviousAsync().and_then(|op| op.get()),
        _ => return Err(SessionControlError::Unsupported),
    }
    .map_err(|_| SessionControlError::Refused)?;
    if !ok {
        return Err(SessionControlError::Refused);
    }
    Ok(state_from(session))
}

/// Exact reply when no Windows media session exists.
pub const MEDIA_UNAVAILABLE_TEXT: &str = "No Windows media session is available right now.";

/// Format a millisecond count as `m:ss` (or `h:mm:ss` past an hour);
/// negative input clamps to zero.
fn fmt_ms(ms: i64) -> String {
    let total = (ms.max(0) / 1000) as u64;
    let seconds = total % 60;
    let minutes = (total / 60) % 60;
    let hours = total / 3600;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// One-line, length-capped rendering of an untrusted-ish session string.
pub(crate) fn one_line_capped(value: &str, cap: usize) -> String {
    let collapsed: String = value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    collapsed
        .chars()
        .take(cap)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Bounded owner-facing now-playing sentence for a media state. Unavailable
/// sessions return the exact `MEDIA_UNAVAILABLE_TEXT`; available sessions
/// name the track/artist when present, the playing state, and the
/// position/duration when the timeline is known.
pub fn now_playing_text(state: &MediaState) -> String {
    if !state.available {
        return MEDIA_UNAVAILABLE_TEXT.to_string();
    }
    let title = state
        .title
        .as_deref()
        .map(|t| one_line_capped(t, 120))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "Unknown track".to_string());
    let mut text = title;
    if let Some(artist) = state
        .artist
        .as_deref()
        .map(|a| one_line_capped(a, 120))
        .filter(|a| !a.is_empty())
    {
        text = format!("{text} by {artist}");
    }
    let position = match (state.position_ms, state.duration_ms) {
        (Some(position), Some(duration)) if duration > 0 => {
            format!(" ({}/{}).", fmt_ms(position), fmt_ms(duration))
        }
        _ => ".".to_string(),
    };
    let source_suffix = state
        .source_app
        .as_deref()
        .map(|s| one_line_capped(s, 60))
        .filter(|s| !s.is_empty())
        .map(|s| format!(" [{s}]"))
        .unwrap_or_default();
    match state.playing {
        Some(true) => format!("Playing: {text}{source_suffix}{position}"),
        Some(false) => format!("Paused: {text}{source_suffix}{position}"),
        None => format!("{text}{source_suffix} (playback state unknown){position}"),
    }
}

/// Jumps the playing session to a place in the track; players that do not allow seeking refuse.
#[cfg(windows)]
pub fn seek(position_ms: i64) -> Result<(), String> {
    let session = session().ok_or("no media session")?;
    let moved = session
        .TryChangePlaybackPositionAsync(position_ms.max(0) * 10_000)
        .and_then(|operation| operation.get())
        .map_err(|_| "media session refused the seek".to_string())?;
    if moved {
        Ok(())
    } else {
        Err("this player does not allow seeking".into())
    }
}

#[cfg(not(windows))]
pub fn seek(_position_ms: i64) -> Result<(), String> {
    Err("media control is not available on this platform".into())
}

#[cfg(windows)]
pub fn control(action: &str) -> Result<MediaState, String> {
    let session = session().ok_or("no media session")?;
    control_on_session(&session, action).map_err(|error| match error {
        SessionControlError::Unsupported => "unsupported media action".to_string(),
        _ => "media session refused the command".to_string(),
    })
}

#[cfg(not(windows))]
pub fn control(_action: &str) -> Result<MediaState, String> {
    Err("media control is not available on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_media_never_blocks_on_a_stalled_service() {
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let _ = super::state();
            assert!(start.elapsed() < std::time::Duration::from_secs(4), "media read took {:?}", start.elapsed());
        }
    }

    fn state(
        available: bool,
        title: Option<&str>,
        artist: Option<&str>,
        playing: Option<bool>,
        position_ms: Option<i64>,
        duration_ms: Option<i64>,
    ) -> MediaState {
        MediaState {
            available,
            title: title.map(str::to_owned),
            artist: artist.map(str::to_owned),
            playing,
            position_ms,
            duration_ms,
            source_app: None,
        }
    }

    #[test]
    fn now_playing_unavailable_is_exact() {
        assert_eq!(
            now_playing_text(&state(false, None, None, None, None, None)),
            MEDIA_UNAVAILABLE_TEXT
        );
        assert_eq!(
            now_playing_text(&MediaState::unavailable()),
            "No Windows media session is available right now."
        );
    }

    #[test]
    fn now_playing_formats_title_artist_status_and_position() {
        assert_eq!(
            now_playing_text(&state(
                true,
                Some("Blue in Green"),
                Some("Miles Davis"),
                Some(true),
                Some(83_000),
                Some(225_000)
            )),
            "Playing: Blue in Green by Miles Davis (1:23/3:45)."
        );
        assert_eq!(
            now_playing_text(&state(true, Some("Song"), None, Some(false), None, None)),
            "Paused: Song."
        );
        assert_eq!(
            now_playing_text(&state(true, None, None, None, None, None)),
            "Unknown track (playback state unknown)."
        );
    }

    #[test]
    fn media_source_matching_is_generic_and_ambiguous_refuses() {
        let sources = vec![
            "Chrome".to_string(),
            "SpotifyAB.SpotifyMusic_8wekyb3d8bbwe!App".to_string(),
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!App".to_string(),
        ];
        assert_eq!(match_media_source("spotify", &sources), Ok(1));
        assert_eq!(match_media_source("Chrome", &sources), Ok(0));
        assert_eq!(
            match_media_source("music", &sources),
            Err(SessionControlError::Ambiguous(vec![
                "SpotifyAB.SpotifyMusic_8wekyb3d8bbwe!App".to_string(),
                "Microsoft.ZuneMusic_8wekyb3d8bbwe!App".to_string(),
            ]))
        );
        assert!(matches!(
            match_media_source("notanapp", &sources),
            Err(SessionControlError::NoMatch(_))
        ));
        assert!(matches!(
            match_media_source("x", &sources),
            Err(SessionControlError::NoMatch(_))
        ));
        // Source app id surfaces in the now-playing sentence when present.
        let mut with_source = state(true, Some("Song"), None, Some(true), None, None);
        with_source.source_app = Some("SpotifyAB.SpotifyMusic_8wekyb3d8bbwe!App".into());
        assert_eq!(
            now_playing_text(&with_source),
            "Playing: Song [SpotifyAB.SpotifyMusic_8wekyb3d8bbwe!App]."
        );
    }

    #[test]
    fn now_playing_formats_hours_and_sanitizes() {
        assert_eq!(
            now_playing_text(&state(
                true,
                Some("Long\n\tMix"),
                Some("DJ"),
                Some(true),
                Some(3_723_000),
                Some(7_200_000)
            )),
            "Playing: Long Mix by DJ (1:02:03/2:00:00)."
        );
        let long = "x".repeat(200);
        let text = now_playing_text(&state(true, Some(&long), None, Some(true), None, None));
        assert_eq!(text.chars().count(), "Playing: ".len() + 120 + 1);
    }
}

#[cfg(test)]
mod property_tests {
    use super::*;

    fn lcg(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *state >> 11
    }

    #[test]
    fn one_line_capped_invariants_over_generated_strings() {
        let alphabet: Vec<char> = "ab \t\n\r\0é🎵xy".chars().collect();
        let mut state = 0x51ab_3f19_77d2_1c4bu64;
        for _ in 0..2000 {
            let len = (lcg(&mut state) % 80) as usize;
            let text: String = (0..len)
                .map(|_| alphabet[(lcg(&mut state) as usize) % alphabet.len()])
                .collect();
            let cap = (lcg(&mut state) % 40) as usize;
            let out = one_line_capped(&text, cap);
            assert!(
                out.chars().count() <= cap,
                "char cap {cap}: {out:?} from {text:?}"
            );
            assert!(
                !out.chars().any(|c| c.is_control()),
                "no control chars survive: {out:?}"
            );
            assert!(!out.contains("  "), "whitespace collapsed: {out:?}");
            assert_eq!(out, out.trim(), "no edge whitespace: {out:?}");
            // Idempotent once capped: re-capping the output is a no-op.
            assert_eq!(one_line_capped(&out, cap), out);
            // Full-length pass is the identity on already-clean input.
            if !text.chars().any(|c| c.is_control()) && !text.contains("  ") && text == text.trim()
            {
                assert_eq!(one_line_capped(&text, usize::MAX), text);
            }
        }
        assert_eq!(one_line_capped("anything", 0), "");
        assert_eq!(one_line_capped("", 10), "");
        assert_eq!(one_line_capped("  a\t b\n", 10), "a b");
        // Truncation after a space leaves no trailing blank.
        assert_eq!(one_line_capped("ab cd", 3), "ab");
    }
}
