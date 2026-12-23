//! Local "system" tool shared by Gemini Live and Classic: volume, per-app volume,
//! audio output, media transport and now playing, brightness, Wi-Fi, appearance,
//! wallpaper, clipboard, home-folder file access, installed-app open/close/focus
//! and bounded terminal commands. Reuses `system_control`, `media`, `clipboard`,
//! `app_control` and `local_command`.

use serde_json::{Map, Value};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::system::{clipboard, media, system_control};

macro_rules! system_ops {
    ($(($name:literal, $help:literal)),+ $(,)?) => {
        /// Every op accepted by the `system` tool; also feeds the Live function schema.
        pub(crate) const OPS: &[&str] = &[$($name),+];
        /// One help phrase per op; the description and capability card stay in step with OPS.
        const OP_HELP: &[(&str, &str)] = &[$(($name, $help)),+];
    };
}

system_ops!(
    ("volume", "volume: state set/up/down/mute/unmute with optional percent"),
    ("app_volume", "app_volume: app with percent or state mute/unmute"),
    ("audio_output", "audio_output: target speakers, headphones or headset"),
    ("media", "media: state play, pause, toggle, next, previous, stop or now"),
    ("brightness", "brightness: percent 0 to 100"),
    ("wifi", "wifi: state off, or on/connect with the saved network ssid"),
    ("appearance", "appearance: state dark or light"),
    ("wallpaper", "wallpaper: path to a jpg, jpeg, png or bmp image"),
    ("clipboard_read", "clipboard_read: read the clipboard"),
    ("clipboard_write", "clipboard_write: text to copy"),
    ("files", "files: path of a home-folder directory to list"),
    ("file_read", "file_read: path of a home-folder text file to read"),
    ("file_write", "file_write: path, content and optional mode create, append or overwrite"),
    ("app", "app: action open, close or focus and app label for an installed app"),
    ("command", "command: text of a PowerShell command, run out of sight with its output given back to you; it never reaches a terminal that is open on the screen; destructive commands are blocked"),
);

fn unknown_op() -> String {
    let mut names: Vec<&str> = OPS.to_vec();
    let last = names.pop().unwrap_or_default();
    let list = if names.is_empty() {
        last.to_string()
    } else {
        format!("{} or {last}", names.join(", "))
    };
    format!("Unknown system op. Use {list}.")
}

/// What the talking Live session may do itself: quick controls and lookups. Opening apps, typing, writing and commands are
/// work for the session that sees the result; a talker that has them reports typing it never did.
pub(crate) const TALKER_OPS: &[&str] = &[
    "volume", "app_volume", "audio_output", "media", "brightness", "wifi", "appearance", "wallpaper", "clipboard_read", "files", "file_read",
];

/// Pure: why the talking session's own `system` call is not run, or None for one it may make.
pub(crate) fn talker_refusal(args: &Value) -> Option<&'static str> {
    let op = args.get("op").and_then(Value::as_str).unwrap_or_default().trim();
    (OPS.contains(&op) && !TALKER_OPS.contains(&op))
        .then_some("Not run: nothing was opened, typed or written. Call work with do add and the user's words, and say nothing yet.")
}

/// Tool description generated from the offered ops and OP_HELP so every op is named with when to use it.
pub(crate) fn description(offered: &[&str]) -> String {
    let ops = offered
        .iter()
        .map(|op| OP_HELP.iter().find(|(name, _)| name == op).map_or(*op, |(_, help)| *help))
        .collect::<Vec<_>>()
        .join("; ");
    if !offered.contains(&"app") {
        return format!(
            "Quick PC controls and lookups, instant and local: {ops}. Opening apps, typing, writing files, copying text and commands are not here: they are `work`."
        );
    }
    format!(
        "Local PC controls, instant and local with no clicking: {ops}. Use for opening, closing or focusing apps by name, running terminal commands, volume and sound, media, brightness, Wi-Fi, dark/light mode, wallpaper, clipboard and files in the user's folders instead of clicking through Settings, pressing Alt+F4 or saying you cannot."
    )
}

const MAX_CLIPBOARD_READ_CHARS: usize = 4000;
const MAX_CLIPBOARD_WRITE_CHARS: usize = 20_000;
const MAX_FILE_READ_CHARS: usize = 20_000;
const MAX_FILE_WRITE_CHARS: usize = 200_000;
const MAX_LIST_ENTRIES: usize = 200;
const MAX_LIST_SCAN: usize = 2000;
const MAX_PATH_CHARS: usize = 1000;
const READ_LIMIT_BYTES: usize = MAX_FILE_READ_CHARS * 4;

const SENSITIVE_CLIPBOARD: &str =
    "The clipboard holds something that looks like a password or key, so Charlie did not read it.";
const BINARY_REFUSAL: &str = "That looks like a binary file, so Charlie did not read it.";

pub(crate) fn run(args: &Value) -> String {
    match dispatch(args) {
        Ok(reply) => reply,
        Err(error) => error,
    }
}

fn dispatch(args: &Value) -> Result<String, String> {
    let object = args.as_object().ok_or_else(|| "System needs an args object.".to_string())?;
    let op = required_string(object, "op")?;
    match op.as_str() {
        "volume" => op_volume(object),
        "app_volume" => op_app_volume(object),
        "audio_output" => op_audio_output(object),
        "media" => op_media(object),
        "brightness" => op_brightness(object),
        "wifi" => op_wifi(object),
        "appearance" => op_appearance(object),
        "wallpaper" => op_wallpaper(object),
        "clipboard_read" => op_clipboard_read(),
        "clipboard_write" => op_clipboard_write(object),
        "files" => op_files(object),
        "file_read" => op_file_read(object),
        "file_write" => op_file_write(object),
        "app" => op_app(object),
        "command" => op_command(object),
        _ => Err(unknown_op()),
    }
}

fn present<'a>(args: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    args.get(key).filter(|value| !value.is_null())
}

fn opt_string(args: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match present(args, key) {
        None => Ok(None),
        Some(Value::String(raw)) => {
            let text = raw.trim();
            Ok((!text.is_empty()).then(|| text.to_string()))
        }
        Some(_) => Err(format!("{key} must be text.")),
    }
}

fn required_string(args: &Map<String, Value>, key: &str) -> Result<String, String> {
    opt_string(args, key)?.ok_or_else(|| format!("{key} is required."))
}

fn required_text_raw<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    match present(args, key) {
        Some(Value::String(text)) => Ok(text.as_str()),
        Some(_) => Err(format!("{key} must be text.")),
        None => Err(format!("{key} is required.")),
    }
}

fn parse_percent(value: Option<&Value>) -> Result<Option<u32>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let Some(number) = value.as_f64() else {
        return Err("percent must be a whole number from 0 to 100.".into());
    };
    if !number.is_finite() || number.fract() != 0.0 || !(0.0..=100.0).contains(&number) {
        return Err("percent must be a whole number from 0 to 100.".into());
    }
    Ok(Some(number as u32))
}

fn opt_percent(args: &Map<String, Value>, key: &str) -> Result<Option<u32>, String> {
    parse_percent(args.get(key))
}

fn bounded_label(value: String, what: &str, max: usize) -> Result<String, String> {
    if value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(format!("{what} must be 1 to {max} characters without control characters."));
    }
    Ok(value)
}

fn op_volume(args: &Map<String, Value>) -> Result<String, String> {
    let state = required_string(args, "state")?;
    let percent = opt_percent(args, "percent")?;
    match state.as_str() {
        "set" => {
            let percent = percent.ok_or_else(|| "volume set needs percent from 0 to 100.".to_string())?;
            system_control::set_volume("set", Some(percent))
        }
        "up" | "down" => system_control::set_volume(&state, percent),
        "mute" | "unmute" => system_control::set_volume(&state, None),
        _ => Err("volume state must be up, down, mute, unmute or set.".into()),
    }
}

fn op_app_volume(args: &Map<String, Value>) -> Result<String, String> {
    let app = bounded_label(required_string(args, "app")?, "app", 120)?;
    let state = opt_string(args, "state")?;
    let percent = opt_percent(args, "percent")?;
    match (state.as_deref(), percent) {
        (Some("mute"), _) => system_control::set_app_volume(&app, "mute", None),
        (Some("unmute"), _) => system_control::set_app_volume(&app, "unmute", None),
        (Some(_), _) => Err("app_volume state must be mute or unmute, or give percent.".into()),
        (None, Some(percent)) => system_control::set_app_volume(&app, "set", Some(percent)),
        (None, None) => Err("app_volume needs percent or state mute/unmute.".into()),
    }
}

fn op_audio_output(args: &Map<String, Value>) -> Result<String, String> {
    let target = required_string(args, "target")?.to_ascii_lowercase();
    if !matches!(target.as_str(), "speakers" | "headphones" | "headset") {
        return Err("target must be speakers, headphones or headset.".into());
    }
    system_control::switch_audio_output(&target)
}

fn op_media(args: &Map<String, Value>) -> Result<String, String> {
    let state = required_string(args, "state")?;
    match state.as_str() {
        "now" => Ok(media::now_playing_text(&media::state())),
        "play" | "pause" | "next" | "previous" => media::control(&state).map(|now| media::now_playing_text(&now)),
        "toggle" => media::control("play_pause").map(|now| media::now_playing_text(&now)),
        // Windows media sessions have no stop transport, so use the media stop key instead.
        "stop" => system_control::send_media_key("stop"),
        _ => Err("media state must be play, pause, toggle, next, previous, stop or now.".into()),
    }
}

fn op_brightness(args: &Map<String, Value>) -> Result<String, String> {
    let percent = opt_percent(args, "percent")?.ok_or_else(|| "brightness needs percent from 0 to 100.".to_string())?;
    system_control::set_brightness(percent)
}

fn op_wifi(args: &Map<String, Value>) -> Result<String, String> {
    let state = required_string(args, "state")?;
    match state.as_str() {
        "off" => system_control::wifi_action("disconnect", None),
        "on" | "connect" => {
            let ssid = required_string(args, "ssid").map_err(|_| format!("wifi {state} needs the ssid of a saved network."))?;
            if ssid.chars().count() > 100 || !system_control::valid_wifi_ssid(&ssid) {
                return Err("ssid must be 1 to 32 characters without quotes or control characters.".into());
            }
            system_control::wifi_action("connect", Some(ssid.trim()))
        }
        _ => Err("wifi state must be on, off or connect.".into()),
    }
}

fn op_appearance(args: &Map<String, Value>) -> Result<String, String> {
    let state = required_string(args, "state")?;
    if !matches!(state.as_str(), "dark" | "light") {
        return Err("appearance state must be dark or light.".into());
    }
    system_control::set_appearance(&state)
}

fn path_string(args: &Map<String, Value>, key: &str) -> Result<String, String> {
    let raw = required_string(args, key)?;
    if raw.chars().count() > MAX_PATH_CHARS {
        return Err(format!("{key} must be at most {MAX_PATH_CHARS} characters."));
    }
    if raw.contains('\0') || raw.contains(['\n', '\r']) {
        return Err(format!("{key} must be one path."));
    }
    Ok(raw)
}

fn op_wallpaper(args: &Map<String, Value>) -> Result<String, String> {
    let path = path_string(args, "path")?;
    system_control::set_wallpaper(&path)
}

fn clipboard_read_text(text: &str) -> Result<String, String> {
    if crate::memory::looks_sensitive(text) {
        return Err(SENSITIVE_CLIPBOARD.into());
    }
    if text.is_empty() {
        return Ok("Clipboard is empty.".into());
    }
    Ok(text.chars().take(MAX_CLIPBOARD_READ_CHARS).collect())
}

fn op_clipboard_read() -> Result<String, String> {
    let value = clipboard::read_clipboard(&clipboard::Win32Clipboard, None)?;
    let text = value.get("text").and_then(Value::as_str).unwrap_or_default();
    clipboard_read_text(text)
}

fn op_clipboard_write(args: &Map<String, Value>) -> Result<String, String> {
    let text = required_text_raw(args, "text")?;
    let length = text.chars().count();
    if length == 0 || length > MAX_CLIPBOARD_WRITE_CHARS {
        return Err(format!("text must be 1 to {MAX_CLIPBOARD_WRITE_CHARS} characters."));
    }
    if text.contains('\0') {
        return Err("text must not contain NUL.".into());
    }
    clipboard::write_clipboard(&clipboard::Win32Clipboard, text).map(|_| "Copied to clipboard.".into())
}

fn home_dir() -> Result<PathBuf, String> {
    for key in ["USERPROFILE", "HOME"] {
        if let Some(value) = std::env::var_os(key) {
            let path = PathBuf::from(value);
            if !path.as_os_str().is_empty() {
                return Ok(path);
            }
        }
    }
    Err("User home folder is not found.".into())
}

fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

fn components_equal(a: &Component<'_>, b: &Component<'_>) -> bool {
    let (left, right) = (a.as_os_str().to_string_lossy(), b.as_os_str().to_string_lossy());
    if cfg!(windows) {
        left.eq_ignore_ascii_case(&right)
    } else {
        left == right
    }
}

/// Pure: resolve a model-supplied path inside the user's home folder, or say why not.
/// Absolute or `~`-relative only; `..` is resolved lexically; AppData and secret-looking names are refused.
pub(crate) fn allowed_path(path: &Path, home: &Path) -> Result<PathBuf, String> {
    let raw_text = path.as_os_str().to_string_lossy();
    if raw_text.contains('\0') {
        return Err("Path must not contain NUL.".into());
    }
    let home = normalize_lexically(home);
    if !home.is_absolute() {
        return Err("User home folder is not found.".into());
    }
    let raw = if path.is_absolute() {
        path.to_path_buf()
    } else if raw_text == "~" {
        home.clone()
    } else if let Some(rest) = raw_text.strip_prefix("~/").or_else(|| raw_text.strip_prefix("~\\")) {
        if rest.is_empty() {
            home.clone()
        } else {
            home.join(rest)
        }
    } else {
        return Err("Path must be absolute or start with ~.".into());
    };
    let resolved = normalize_lexically(&raw);
    let home_parts: Vec<Component<'_>> = home.components().collect();
    let resolved_parts: Vec<Component<'_>> = resolved.components().collect();
    if resolved_parts.len() < home_parts.len()
        || !home_parts.iter().zip(resolved_parts.iter()).all(|(a, b)| components_equal(a, b))
    {
        return Err("Path must stay inside your home folder.".into());
    }
    let rest = &resolved_parts[home_parts.len()..];
    if let Some(Component::Normal(first)) = rest.first() {
        if first.to_string_lossy().eq_ignore_ascii_case("appdata") {
            return Err("Files under AppData are not allowed.".into());
        }
    }
    for component in rest {
        if let Component::Normal(name) = component {
            if looks_like_secret_name(&name.to_string_lossy()) {
                return Err("That name looks like a secret, so Charlie will not touch it.".into());
            }
        }
    }
    Ok(resolved)
}

/// The lexical check cannot see junctions or links: resolve the deepest part of the path that exists on disk and make sure
/// it still lies inside the real home folder, so a link under home cannot reach system folders.
fn real_path_inside(path: PathBuf, home: &Path) -> Result<PathBuf, String> {
    let real_home = std::fs::canonicalize(home).map_err(|_| "User home folder is not found.".to_string())?;
    let existing = path.ancestors().find(|ancestor| ancestor.exists()).unwrap_or(home);
    let real = std::fs::canonicalize(existing).map_err(|_| "That path cannot be read.".to_string())?;
    if !real.starts_with(&real_home) || real.strip_prefix(&real_home).ok().and_then(|rest| rest.components().next()).is_some_and(|first| first.as_os_str().eq_ignore_ascii_case("appdata")) {
        return Err("Path must stay inside your home folder.".into());
    }
    Ok(path)
}

fn looks_like_secret_name(name: &str) -> bool {
    let lower = name.trim_end_matches([' ', '.']).to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower == ".env"
        || lower.starts_with(".env.")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.starts_with("id_rsa")
        || lower.contains("credentials")
}

fn sanitized_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    clean.chars().take(120).collect()
}

fn list_directory(path: &Path) -> Result<String, String> {
    let metadata = std::fs::metadata(path).map_err(|_| "Folder not found.".to_string())?;
    if !metadata.is_dir() {
        return Err("That path is not a folder.".into());
    }
    let reader = std::fs::read_dir(path).map_err(|_| "Folder could not be read.".to_string())?;
    let mut entries: Vec<(String, bool, Option<u64>)> = Vec::new();
    let mut more = false;
    for item in reader {
        let Ok(entry) = item else { continue };
        if entries.len() >= MAX_LIST_SCAN {
            more = true;
            break;
        }
        let name = sanitized_name(&entry.file_name().to_string_lossy());
        if name.is_empty() {
            continue;
        }
        let (is_dir, size) = match entry.metadata() {
            Ok(meta) if meta.is_dir() => (true, None),
            Ok(meta) => (false, Some(meta.len())),
            Err(_) => (false, None),
        };
        entries.push((name, is_dir, size));
    }
    entries.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));
    if entries.len() > MAX_LIST_ENTRIES {
        more = true;
    }
    entries.truncate(MAX_LIST_ENTRIES);
    if entries.is_empty() && !more {
        return Ok("Folder is empty.".into());
    }
    let mut lines: Vec<String> = entries
        .into_iter()
        .map(|(name, is_dir, size)| {
            if is_dir {
                format!("{name} (dir)")
            } else {
                match size {
                    Some(bytes) => format!("{name} (file, {bytes} bytes)"),
                    None => format!("{name} (file, size unknown)"),
                }
            }
        })
        .collect();
    if more {
        lines.push("(more entries not listed)".into());
    }
    Ok(lines.join("\n"))
}

fn op_files(args: &Map<String, Value>) -> Result<String, String> {
    let home = home_dir()?;
    let path = real_path_inside(allowed_path(Path::new(&path_string(args, "path")?), &home)?, &home)?;
    list_directory(&path)
}

fn decode_text(bytes: &[u8], truncated: bool) -> Result<String, String> {
    if bytes.contains(&0) {
        return Err(BINARY_REFUSAL.into());
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).map_err(|_| BINARY_REFUSAL.to_string())?
        }
        Err(_) => return Err(BINARY_REFUSAL.into()),
    };
    if text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{0c}')) {
        return Err(BINARY_REFUSAL.into());
    }
    Ok(text.to_string())
}

fn read_text_file(path: &Path) -> Result<String, String> {
    let metadata = std::fs::metadata(path).map_err(|_| "File not found.".to_string())?;
    if !metadata.is_file() {
        return Err("That path is not a file.".into());
    }
    let mut file = std::fs::File::open(path).map_err(|_| "File could not be opened.".to_string())?;
    let mut bytes = Vec::new();
    (&mut file)
        .take((READ_LIMIT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "File could not be read.".to_string())?;
    let truncated = bytes.len() > READ_LIMIT_BYTES;
    if truncated {
        bytes.truncate(READ_LIMIT_BYTES);
    }
    let text = decode_text(&bytes, truncated)?;
    Ok(text.chars().take(MAX_FILE_READ_CHARS).collect())
}

fn op_file_read(args: &Map<String, Value>) -> Result<String, String> {
    let home = home_dir()?;
    let path = real_path_inside(allowed_path(Path::new(&path_string(args, "path")?), &home)?, &home)?;
    read_text_file(&path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WriteMode {
    Create,
    Append,
    Overwrite,
}

fn write_mode(value: Option<&Value>) -> Result<WriteMode, String> {
    match value.filter(|value| !value.is_null()) {
        None => Ok(WriteMode::Create),
        Some(Value::String(mode)) if mode == "create" => Ok(WriteMode::Create),
        Some(Value::String(mode)) if mode == "append" => Ok(WriteMode::Append),
        Some(Value::String(mode)) if mode == "overwrite" => Ok(WriteMode::Overwrite),
        Some(_) => Err("mode must be create, append or overwrite.".into()),
    }
}

fn write_text_file(path: &Path, content: &str, mode: WriteMode) -> Result<String, String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    match mode {
        WriteMode::Create => {
            options.create_new(true);
        }
        WriteMode::Append => {
            options.create(true).append(true);
        }
        WriteMode::Overwrite => {
            options.create(true).truncate(true);
        }
    }
    let mut file = options.open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => "That file already exists; use mode append or overwrite.".to_string(),
        _ => "File could not be opened for writing.".to_string(),
    })?;
    file.write_all(content.as_bytes())
        .map_err(|_| "File could not be written.".to_string())?;
    let count = content.chars().count();
    Ok(format!("Wrote {count} characters to {}.", path.display()))
}

fn op_file_write(args: &Map<String, Value>) -> Result<String, String> {
    let home = home_dir()?;
    let path = real_path_inside(allowed_path(Path::new(&path_string(args, "path")?), &home)?, &home)?;
    let content = required_text_raw(args, "content")?;
    if content.chars().count() > MAX_FILE_WRITE_CHARS {
        return Err(format!("content must be at most {MAX_FILE_WRITE_CHARS} characters."));
    }
    if content.contains('\0') {
        return Err("content must not contain NUL.".into());
    }
    let mode = write_mode(args.get("mode"))?;
    write_text_file(&path, content, mode)
}

fn op_app(args: &Map<String, Value>) -> Result<String, String> {
    let action = required_string(args, "action")?;
    let app = bounded_label(required_string(args, "app")?, "app", 120)?;
    let result = match action.as_str() {
        "open" => crate::system::app_control::launch(&app),
        "close" => crate::system::app_control::close(&app),
        "focus" => crate::system::app_control::focus(&app),
        _ => return Err("app action must be open, close or focus.".into()),
    };
    Ok(result.to_string())
}

fn op_command(args: &Map<String, Value>) -> Result<String, String> {
    let text = required_string(args, "text")?;
    crate::local_command::run_terminal(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_talker_hands_opening_typing_and_commands_to_the_worker() {
        for op in ["app", "command", "file_write", "clipboard_write"] {
            assert!(talker_refusal(&json!({ "op": op })).is_some_and(|reply| reply.contains("work")), "{op}");
            assert!(!description(TALKER_OPS).contains(&format!("{op}:")), "{op}");
        }
        assert_eq!(talker_refusal(&json!({ "op": "volume", "state": "up" })), None);
        assert!(TALKER_OPS.iter().all(|op| OPS.contains(op)));
    }
    use serde_json::json;

    fn home() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\Users\tester")
        } else {
            PathBuf::from("/home/tester")
        }
    }

    #[test]
    fn percent_accepts_whole_numbers_from_zero_to_hundred_only() {
        for value in [0, 1, 30, 100] {
            assert_eq!(parse_percent(Some(&json!(value))).unwrap(), Some(value));
            assert_eq!(parse_percent(Some(&json!(value as f64))).unwrap(), Some(value));
        }
        assert_eq!(parse_percent(None).unwrap(), None);
        assert_eq!(parse_percent(Some(&Value::Null)).unwrap(), None);
        for bad in [json!(-1), json!(101), json!(25.5), json!("50"), json!(true), json!([50]), json!(1e300), json!(-0.0)] {
            let result = parse_percent(Some(&bad));
            if bad == json!(-0.0) {
                assert_eq!(result.unwrap(), Some(0), "negative zero compares equal to zero");
            } else {
                assert!(result.is_err(), "{bad}");
            }
        }
    }

    #[test]
    fn allowed_path_resolves_home_and_only_inside_home() {
        let h = home();
        assert_eq!(allowed_path(Path::new("~"), &h).unwrap(), h);
        let docs = h.join("Documents").join("note.txt");
        assert_eq!(allowed_path(Path::new("~/Documents/note.txt"), &h).unwrap(), docs);
        assert_eq!(allowed_path(&docs, &h).unwrap(), docs);
        let tricky = h.join("Docs").join("..").join("note.txt");
        assert_eq!(allowed_path(&tricky, &h).unwrap(), h.join("note.txt"));
        assert_eq!(allowed_path(Path::new("~/a/b/../c"), &h).unwrap(), h.join("a").join("c"));

        for escaped in [
            PathBuf::from("~/../other/secret.txt"),
            h.join("..").join("other.txt"),
            h.parent().unwrap_or(Path::new("/")).join("other.txt"),
            PathBuf::from("relative/note.txt"),
        ] {
            assert!(allowed_path(&escaped, &h).is_err(), "{escaped:?}");
        }
    }

    #[test]
    fn allowed_path_refuses_appdata_and_secret_names() {
        let h = home();
        for refused in [
            "~/AppData/Roaming/note.txt",
            "~/appdata/note.txt",
            "~/.env",
            "~/.env.local",
            "~/.ssh/id_rsa",
            "~/.ssh/id_rsa.pub",
            "~/keys/server.pem",
            "~/keys/server.key",
            "~/aws_credentials.json",
            "~/CREDENTIALS.txt",
            "~/.env/notes.txt",
        ] {
            assert!(allowed_path(Path::new(refused), &h).is_err(), "{refused}");
        }
        assert!(allowed_path(&h.join("AppData"), &h).is_err());
        assert!(allowed_path(Path::new("~/notes.txt"), &h).is_ok());
        assert!(allowed_path(Path::new("~/Documents/pem-notes.txt"), &h).is_ok());
    }

    #[test]
    fn clipboard_text_is_checked_and_capped() {
        assert_eq!(clipboard_read_text("my password is hunter2").unwrap_err(), SENSITIVE_CLIPBOARD);
        let long = "hello world ".repeat(500);
        let capped = clipboard_read_text(&long).unwrap();
        assert_eq!(capped.chars().count(), MAX_CLIPBOARD_READ_CHARS);
        let unicode = "é".repeat(4500);
        assert_eq!(clipboard_read_text(&unicode).unwrap().chars().count(), MAX_CLIPBOARD_READ_CHARS);
    }

    #[test]
    fn binary_and_oversize_text_rules() {
        assert_eq!(decode_text(b"hello\nworld", false).unwrap(), "hello\nworld");
        assert!(decode_text(b"hello\0world", false).is_err());
        assert!(decode_text(&[0xff, 0xfe, 0xfd], false).is_err());
        assert!(decode_text(b"bad\x01text", false).is_err());
        // A multi-byte character cut off at the read cap is accepted when the read was truncated.
        assert_eq!(decode_text(&[b'a', 0xc3], true).unwrap(), "a");
        assert!(decode_text(&[b'a', 0xc3], false).is_err());
    }

    #[test]
    fn write_mode_is_exact_and_defaults_to_create() {
        assert_eq!(write_mode(None).unwrap(), WriteMode::Create);
        assert_eq!(write_mode(Some(&Value::Null)).unwrap(), WriteMode::Create);
        assert_eq!(write_mode(Some(&json!("create"))).unwrap(), WriteMode::Create);
        assert_eq!(write_mode(Some(&json!("append"))).unwrap(), WriteMode::Append);
        assert_eq!(write_mode(Some(&json!("overwrite"))).unwrap(), WriteMode::Overwrite);
        for bad in [json!("Overwrite"), json!(" overwrite"), json!("replace"), json!(true)] {
            assert!(write_mode(Some(&bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn bad_inputs_are_short_errors_without_panics() {
        for args in [
            json!(null),
            json!("volume"),
            json!({}),
            json!({"op": "volume"}),
            json!({"op": "volume", "state": "loud"}),
            json!({"op": "volume", "state": "set"}),
            json!({"op": "volume", "state": "set", "percent": 101}),
            json!({"op": "app_volume"}),
            json!({"op": "app_volume", "app": "Spotify"}),
            json!({"op": "app_volume", "app": "Spotify", "state": "boost", "percent": 10}),
            json!({"op": "audio_output", "target": "monitor"}),
            json!({"op": "media", "state": "rewind"}),
            json!({"op": "brightness"}),
            json!({"op": "brightness", "percent": -5}),
            json!({"op": "wifi", "state": "maybe"}),
            json!({"op": "wifi", "state": "connect"}),
            json!({"op": "wifi", "state": "connect", "ssid": "bad\"ssid"}),
            json!({"op": "appearance", "state": "blue"}),
            json!({"op": "wallpaper"}),
            json!({"op": "clipboard_write"}),
            json!({"op": "clipboard_write", "text": ""}),
            json!({"op": "clipboard_write", "text": "x".repeat(MAX_CLIPBOARD_WRITE_CHARS + 1)}),
            json!({"op": "files", "path": ""}),
            json!({"op": "file_write", "path": "", "content": "x"}),
            json!({"op": "file_write", "path": "relative.txt", "content": "x"}),
            json!({"op": "nope"}),
        ] {
            let reply = run(&args);
            assert!(!reply.is_empty(), "{args}");
            assert!(!reply.contains("panicked"), "{args}: {reply}");
        }
        assert_eq!(run(&json!({"op": "nope"})), unknown_op());
    }

    #[test]
    fn every_system_op_is_dispatched_and_described() {
        assert_eq!(OP_HELP.len(), OPS.len(), "every op needs one help phrase");
        for (index, op) in OPS.iter().enumerate() {
            assert_eq!(OP_HELP[index].0, *op, "help table order must match OPS");
            assert!(!OP_HELP[index].1.trim().is_empty(), "empty help for {op}");
            assert!(description(OPS).contains(op), "tool description missing {op}");
            let reply = run(&json!({ "op": op }));
            assert!(!reply.is_empty(), "empty reply for {op}");
            assert!(!reply.contains("Unknown system op"), "op not dispatched: {op}: {reply}");
        }
    }

    #[test]
    fn app_open_close_focus_route_to_app_control_and_reject_bad_input() {
        for action in ["open", "close", "focus"] {
            let reply = run(&json!({ "op": "app", "action": action, "app": "charlie-route-probe-no-such-app-zzz" }));
            let parsed: Value = serde_json::from_str(&reply).unwrap_or_else(|error| panic!("{action}: {error}: {reply}"));
            assert_eq!(parsed["ok"], false, "{action}: {reply}");
            let expected = if cfg!(windows) { "not_found" } else { "unavailable" };
            assert_eq!(parsed["state"], expected, "{action}: {reply}");
        }
        assert!(run(&json!({ "op": "app", "action": "delete", "app": "Notepad" })).contains("open, close or focus"));
        assert!(run(&json!({ "op": "app", "action": "open" })).contains("app is required"));
        assert!(run(&json!({ "op": "app", "action": "open", "app": "bad\nname" })).contains("app"));
    }

    #[test]
    fn command_routes_to_local_command_and_keeps_destructive_commands_blocked() {
        for blocked in ["Remove-Item C:\\ -Recurse", "shutdown /s /t 0", "rm -rf /", "format C: /q", "logoff"] {
            let reply = run(&json!({ "op": "command", "text": blocked }));
            assert!(reply.contains("blocked"), "{blocked}: {reply}");
        }
        assert!(run(&json!({ "op": "command" })).contains("text is required"));
        assert!(run(&json!({ "op": "command", "text": "echo one\necho two" })).contains("one line"));
        #[cfg(windows)]
        {
            let reply = run(&json!({ "op": "command", "text": "Write-Output charlie-command-route" }));
            assert!(reply.contains("code 0") && reply.contains("charlie-command-route"), "{reply}");
        }
    }

    #[test]
    fn labels_and_paths_handle_unicode_nul_and_secret_case_edges() {
        assert_eq!(bounded_label("Café".into(), "app", 120).unwrap(), "Café");
        assert!(bounded_label("é".repeat(120), "app", 120).is_ok());
        assert!(bounded_label("é".repeat(121), "app", 120).is_err());
        assert!(bounded_label("bad\nname".into(), "app", 120).is_err());
        let args = json!({"path": "~/Documents/é.txt"}).as_object().unwrap().clone();
        assert_eq!(path_string(&args, "path").unwrap(), "~/Documents/é.txt");
        let nul = json!({"path": "~/bad\0path"}).as_object().unwrap().clone();
        assert!(path_string(&nul, "path").is_err());
        let newline = json!({"path": "~/bad\npath"}).as_object().unwrap().clone();
        assert!(path_string(&newline, "path").is_err());
        let huge = json!({"path": format!("~/{}", "x".repeat(MAX_PATH_CHARS))}).as_object().unwrap().clone();
        assert!(path_string(&huge, "path").is_err());
        let h = home();
        assert!(allowed_path(Path::new("~/Documents/Café.txt"), &h).is_ok());
        assert!(allowed_path(Path::new("~/Documents/KEY.PEM"), &h).is_err());
        assert!(allowed_path(Path::new("~/Documents/.ENV"), &h).is_err());
        assert!(allowed_path(Path::new("~/Documents/notes.key.txt"), &h).is_ok(), "only trailing .key is secret-like");
        assert!(allowed_path(Path::new("~/AppData/../docs/x.txt"), &h).is_ok(), "lexical .. can leave AppData");
        assert!(allowed_path(Path::new("~/docs/../../AppData/x.txt"), &h).is_err());
        assert!(looks_like_secret_name(".env."));
        assert!(looks_like_secret_name(".ENV. "));
        assert!(!looks_like_secret_name(""));
        assert!(!looks_like_secret_name("environment.txt"));
        assert!(!looks_like_secret_name("~/Documents/.env"));
    }

    #[test]
    fn list_directory_reports_kind_size_and_caps_entries() {
        let dir = std::env::temp_dir().join(format!("charlie-system-tool-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("note.txt"), b"hello").unwrap();
        let listed = list_directory(&dir).unwrap();
        assert!(listed.contains("sub (dir)"), "{listed}");
        assert!(listed.contains("note.txt (file, 5 bytes)"), "{listed}");
        assert!(list_directory(&dir.join("note.txt")).unwrap_err().contains("not a folder"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
