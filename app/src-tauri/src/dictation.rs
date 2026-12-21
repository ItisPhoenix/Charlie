//! Hold-to-dictate: local speech-to-text, field-aware cleanup, dictionary and correction learning, UIA insertion with clipboard fallback.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SETTINGS_FILE: &str = "dictation.json";
const LEARNED_FILE: &str = "dictation-learned.json";
const MAX_PAIRS: usize = 200;
const REVISION_WINDOW: Duration = Duration::from_secs(120);

const DEFAULT_PRODUCT_NAMES: [&str; 11] = [
    "Claude",
    "Claude Code",
    "Codex",
    "ChatGPT",
    "Gemini",
    "Antigravity",
    "Charlie",
    "Grok",
    "OpenCode",
    "LM Studio",
    "Ollama",
];

/// Default heard -> meant fixes seeded for common product names; explicit user dictionary entries take priority.
const DEFAULT_HEARD_FIXES: &[(&str, &str)] = &[
    ("krillian code", "Claude Code"),
    ("krillian", "Claude"),
    ("clod code", "Claude Code"),
    ("clod", "Claude"),
    ("charly", "Charlie"),
    ("charley", "Charlie"),
    ("chat gpt", "ChatGPT"),
    ("open code", "OpenCode"),
    ("lm studio", "LM Studio"),
    ("anti gravity", "Antigravity"),
];

fn phonetic_key(word: &str) -> String {
    let mut out = String::new();
    let lower: Vec<char> = word.chars().filter(|c| c.is_ascii_alphabetic()).map(|c| c.to_ascii_lowercase()).collect();
    if lower.is_empty() {
        return out;
    }
    let map = |c: char| match c {
        'c' | 'k' | 'q' => 'k',
        'p' | 'b' => 'b',
        't' | 'd' => 't',
        'f' | 'v' => 'f',
        'g' | 'j' => 'j',
        's' | 'z' => 's',
        'm' | 'n' => 'm',
        other => other,
    };
    let mut prev = '\0';
    for (i, ch) in lower.iter().copied().enumerate() {
        let is_vowel = matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u' | 'y');
        if i > 0 && is_vowel {
            continue;
        }
        let mapped = map(ch);
        if mapped != prev {
            out.push(mapped);
            prev = mapped;
        }
    }
    out
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, ac) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, bc) in b.iter().enumerate() {
            let cost = usize::from(ac != bc);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

/// Normal English words that share a short phonetic skeleton with a product name and must never be rewritten.
fn protected_common_word(lower: &str) -> bool {
    matches!(
        lower,
        "clean" | "cloud" | "called" | "clock" | "close" | "closed" | "code" | "cold" | "cool"
            | "grow" | "group" | "great" | "green" | "chair" | "chart" | "chat" | "open" | "hello"
            | "chrome" | "notepad" | "search" | "click" | "scroll"
    )
}

fn fuzzy_product_match(word: &str) -> Option<&'static str> {
    let lower = word.to_ascii_lowercase();
    if lower.len() < 4 || protected_common_word(&lower) {
        return None;
    }
    let key = phonetic_key(&lower);
    let mut best: Option<(&'static str, usize)> = None;
    for target in DEFAULT_PRODUCT_NAMES {
        if target.contains(' ') {
            continue;
        }
        let target_lower = target.to_ascii_lowercase();
        if lower == target_lower {
            return Some(target);
        }
        let dist = edit_distance(&lower, &target_lower);
        let max_dist = if target_lower.len() >= 8 { 2 } else { 1 };
        let exact_phonetic = !key.is_empty() && key.len() >= 3 && key == phonetic_key(&target_lower) && dist <= max_dist + 1;
        if dist <= max_dist || exact_phonetic {
            if best.is_none_or(|(_, best_d)| dist < best_d) {
                best = Some((target, dist));
            }
        }
    }
    best.map(|(target, _)| target)
}

fn apply_fuzzy_products(text: &str) -> String {
    text.split_whitespace()
        .map(|token| {
            let start = token.find(|c: char| c.is_alphanumeric()).unwrap_or(token.len());
            let end = token.rfind(|c: char| c.is_alphanumeric()).map_or(start, |i| i + token[i..].chars().next().map_or(0, char::len_utf8));
            if start >= end {
                return token.to_string();
            }
            let core = &token[start..end];
            match fuzzy_product_match(core) {
                Some(replacement) => format!("{}{}{}", &token[..start], replacement, &token[end..]),
                None => token.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Applies explicit word fixes (user dictionary + learned + seeded defaults) and conservative fuzzy product-name matching.
pub(crate) fn apply_word_fixes_with(text: &str, dictionary: &[(String, String)], learned: &[(String, String)]) -> String {
    let overrides: std::collections::HashSet<String> = dictionary.iter().map(|(from, _)| from.trim().to_ascii_lowercase()).collect();
    let defaults: Vec<(String, String)> = DEFAULT_HEARD_FIXES
        .iter()
        .filter(|(from, _)| !overrides.contains(&from.to_ascii_lowercase()))
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let out = apply_pairs(text, dictionary);
    let out = apply_pairs(&out, learned);
    let out = apply_pairs(&out, &defaults);
    if overrides.is_empty() {
        apply_fuzzy_products(&out)
    } else {
        out.split_whitespace()
            .map(|token| {
                let start = token.find(|c: char| c.is_alphanumeric()).unwrap_or(token.len());
                let end = token.rfind(|c: char| c.is_alphanumeric()).map_or(start, |i| i + token[i..].chars().next().map_or(0, char::len_utf8));
                if start >= end {
                    return token.to_string();
                }
                let core = &token[start..end];
                if overrides.contains(&core.to_ascii_lowercase()) {
                    return token.to_string();
                }
                match fuzzy_product_match(core) {
                    Some(replacement) => format!("{}{}{}", &token[..start], replacement, &token[end..]),
                    None => token.to_string(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Routes any Classic, wake, or always-listening transcript through the dictation word-fix dictionary.
pub(crate) fn apply_word_fixes(text: &str) -> String {
    let settings = load_settings();
    let learned = load_learned();
    apply_word_fixes_with(text, &settings.dictionary, &learned)
}

fn default_language() -> String {
    "auto".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DictationSettings {
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub dictionary: Vec<(String, String)>,
}

impl Default for DictationSettings {
    fn default() -> Self {
        Self { language: default_language(), dictionary: Vec::new() }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DictationView {
    pub language: String,
    pub dictionary: Vec<(String, String)>,
    pub learned: Vec<(String, String)>,
    pub stt_installed: bool,
    pub tts_installed: bool,
}

fn data_path(name: &str) -> PathBuf {
    crate::downloads::app_data_dir().join(name)
}

fn load_json<T: for<'de> Deserialize<'de> + Default>(name: &str) -> T {
    std::fs::read(data_path(name)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save_json<T: Serialize>(name: &str, value: &T) -> Result<(), String> {
    let path = data_path(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, &path).map_err(|error| error.to_string())
}

fn sanitize_pairs(pairs: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (from, to) in pairs {
        let from = from.trim().to_string();
        let to = to.trim().to_string();
        if from.is_empty() || from.chars().count() > 80 || to.chars().count() > 120 {
            continue;
        }
        if let Some(existing) = out.iter_mut().find(|(key, _)| key.eq_ignore_ascii_case(&from)) {
            existing.1 = to;
        } else if out.len() < MAX_PAIRS {
            out.push((from, to));
        }
    }
    out
}

fn add_learned(learned: &mut Vec<(String, String)>, (from, to): (String, String)) {
    if from.is_empty() || to.is_empty() || from.chars().count() > 60 || to.chars().count() > 60 {
        return;
    }
    if let Some(existing) = learned.iter_mut().find(|(key, _)| key.eq_ignore_ascii_case(&from)) {
        existing.1 = to;
        return;
    }
    if learned.len() >= MAX_PAIRS {
        learned.remove(0);
    }
    learned.push((from, to));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKind {
    Plain,
    Search,
    Email,
    Url,
    Code,
    Multiline,
}

pub(crate) struct CleanupContext<'a> {
    pub kind: FieldKind,
    pub dictionary: &'a [(String, String)],
    pub learned: &'a [(String, String)],
}

fn normalize_spaces(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn remove_fillers(text: &str) -> String {
    let out: Vec<&str> = text
        .split_whitespace()
        .filter(|word| !matches!(word.trim_matches(|c: char| !c.is_alphabetic()).to_ascii_lowercase().as_str(), "um" | "uh" | "erm" | "uhh" | "umm"))
        .collect();
    out.join(" ")
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn lower_eq(a: &[char], b: &[char]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_lowercase().eq(y.to_lowercase()))
}

fn replace_phrase(text: &str, from: &str, to: &str) -> String {
    let needle: Vec<char> = from.trim().chars().collect();
    if needle.is_empty() {
        return text.to_string();
    }
    let hay: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < hay.len() {
        if i + needle.len() <= hay.len() && lower_eq(&hay[i..i + needle.len()], &needle) {
            let left_ok = !is_word_char(needle[0]) || i == 0 || !is_word_char(hay[i - 1]);
            let end = i + needle.len();
            let right_ok = !is_word_char(needle[needle.len() - 1]) || end == hay.len() || !is_word_char(hay[end]);
            if left_ok && right_ok {
                out.push_str(to);
                i = end;
                continue;
            }
        }
        out.push(hay[i]);
        i += 1;
    }
    out
}

fn apply_pairs(text: &str, pairs: &[(String, String)]) -> String {
    let mut ordered: Vec<&(String, String)> = pairs.iter().filter(|(from, _)| !from.trim().is_empty()).collect();
    ordered.sort_by_key(|(from, _)| std::cmp::Reverse(from.chars().count()));
    let mut out = text.to_string();
    for (from, to) in ordered {
        out = replace_phrase(&out, from, to);
    }
    out
}

fn spoken_punctuation(text: &str) -> String {
    let mut out = text.to_string();
    for (from, to) in [
        (" at ", "@"),
        (" dot ", "."),
        (" underscore ", "_"),
        (" dash ", "-"),
        (" hyphen ", "-"),
        (" slash ", "/"),
        (" colon ", ":"),
        (" plus ", "+"),
    ] {
        out = replace_phrase(&out, from.trim(), to);
        out = replace_phrase(&out, &format!(" {} ", from.trim()), &format!(" {to} "));
    }
    out
}

fn email_clean(text: &str) -> String {
    let out = spoken_punctuation(&text.to_lowercase());
    out.chars().filter(|c| !c.is_whitespace()).collect::<String>().trim_end_matches(['.', ',', ';', ':', '!', '?']).to_string()
}

fn url_clean(text: &str) -> String {
    let out = spoken_punctuation(&text.to_lowercase());
    out.chars().filter(|c| !c.is_whitespace()).collect::<String>().trim_end_matches(['.', ',', ';', '!', '?']).to_string()
}

fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_alphabetic() => first.to_uppercase().chain(chars).collect(),
        Some(first) => first.to_string() + chars.as_str(),
        None => String::new(),
    }
}

fn plain_clean(text: &str) -> String {
    let mut out = capitalize_first(&normalize_spaces(text));
    if !out.is_empty() && !out.ends_with(['.', '!', '?', ',', ';', ':']) {
        out.push('.');
    }
    out
}

pub(crate) fn cleanup(raw: &str, ctx: &CleanupContext) -> String {
    let normalized = if ctx.kind == FieldKind::Multiline {
        raw.replace("\r\n", "\n").replace('\r', "\n").lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string()
    } else {
        normalize_spaces(raw)
    };
    let cleaned = if matches!(ctx.kind, FieldKind::Plain | FieldKind::Search) { remove_fillers(&normalized) } else { normalized };
    let cleaned = apply_pairs(&cleaned, ctx.dictionary);
    let cleaned = apply_pairs(&cleaned, ctx.learned);
    match ctx.kind {
        FieldKind::Email => email_clean(&cleaned),
        FieldKind::Url => url_clean(&cleaned),
        FieldKind::Code => cleaned.trim().to_string(),
        FieldKind::Multiline => cleaned.trim().to_string(),
        FieldKind::Search => normalize_spaces(&cleaned).trim_matches(|c: char| c.is_ascii_punctuation() && c != '_' && c != '-').to_string(),
        FieldKind::Plain => plain_clean(&cleaned),
    }
}

pub(crate) fn classify_field(name: &str, automation_id: &str, class_name: &str, window_title: &str) -> FieldKind {
    let field = format!("{} {} {}", name, automation_id, class_name).to_lowercase();
    let window = window_title.to_lowercase();
    if field.contains("email") || field.contains("e-mail") || field.contains("mail address") {
        return FieldKind::Email;
    }
    if field.contains("url") || field.contains("website") || field.contains("web address") || field.contains("link address") {
        return FieldKind::Url;
    }
    if field.contains("search") || field.contains("find") || field.contains("query") || field.contains("filter") {
        return FieldKind::Search;
    }
    if field.contains("message") || field.contains("notes") || field.contains("description") || field.contains("comment") || field.contains("body") {
        return FieldKind::Multiline;
    }
    if window.contains("terminal") || window.contains("powershell") || window.contains("command prompt") || window.contains("visual studio code") || class_name.eq_ignore_ascii_case("Scintilla") {
        return FieldKind::Code;
    }
    FieldKind::Plain
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Revision {
    Delete,
    Replace(String),
}

pub(crate) fn parse_revision(raw: &str) -> Option<Revision> {
    let trimmed = raw.trim();
    let lower = normalize_spaces(trimmed).to_lowercase();
    for phrase in ["scratch that", "delete that", "undo that", "forget that"] {
        if lower == phrase || lower == format!("{phrase}.") {
            return Some(Revision::Delete);
        }
    }
    for prefix in ["change that to ", "change it to ", "replace that with ", "make that ", "make it ", "actually, ", "actually "] {
        if lower.starts_with(prefix) {
            let rest: String = trimmed.chars().skip(prefix.chars().count()).collect();
            let rest = rest.trim();
            if !rest.is_empty() {
                return Some(Revision::Replace(rest.to_string()));
            }
        }
    }
    None
}

fn trim_word(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '\'' && c != '-')
}

pub(crate) fn learn_from_edit(before: &str, after: &str) -> Option<(String, String)> {
    let a: Vec<&str> = before.split_whitespace().collect();
    let b: Vec<&str> = after.split_whitespace().collect();
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let diffs: Vec<(&str, &str)> = a.iter().zip(&b).filter(|(x, y)| x != y).map(|(x, y)| (*x, *y)).collect();
    if diffs.len() != 1 {
        return None;
    }
    let old = trim_word(diffs[0].0);
    let new = trim_word(diffs[0].1);
    if old.chars().count() < 2 || new.is_empty() || old.eq_ignore_ascii_case(new) {
        return None;
    }
    if matches!(old.to_ascii_lowercase().as_str(), "the" | "and" | "that" | "this" | "with" | "from" | "to" | "of" | "in" | "is" | "it" | "a" | "an") {
        return None;
    }
    Some((old.to_string(), new.to_string()))
}

struct LastInsert {
    window: isize,
    after: String,
    inserted: String,
    at: Instant,
}

static LAST_INSERT: Mutex<Option<LastInsert>> = Mutex::new(None);

fn load_settings() -> DictationSettings {
    load_json(SETTINGS_FILE)
}

pub(crate) fn configured_language() -> String {
    load_settings().language
}

fn load_learned() -> Vec<(String, String)> {
    sanitize_pairs(load_json(LEARNED_FILE))
}

#[tauri::command]
pub fn dictation_view() -> DictationView {
    let settings = load_settings();
    DictationView {
        language: settings.language,
        dictionary: settings.dictionary,
        learned: load_learned(),
        stt_installed: crate::voice_models::stt_installed(),
        tts_installed: crate::voice_models::tts_installed(),
    }
}

#[tauri::command]
pub fn dictation_save(language: String, dictionary: Vec<(String, String)>) -> Result<DictationView, String> {
    let language = language.trim().to_ascii_lowercase();
    let language = if language.is_empty() { default_language() } else { language };
    let settings = DictationSettings { language, dictionary: sanitize_pairs(dictionary) };
    save_json(SETTINGS_FILE, &settings)?;
    Ok(dictation_view())
}

#[tauri::command]
pub fn dictation_clear_learned() -> Result<DictationView, String> {
    save_json(LEARNED_FILE, &Vec::<(String, String)>::new())?;
    Ok(dictation_view())
}

pub(crate) fn dictate_installed() -> bool {
    crate::voice_models::stt_installed()
}

#[derive(Debug, Clone)]
struct FocusedField {
    window: isize,
    kind: FieldKind,
    existing: Option<String>,
    can_set_value: bool,
}

#[cfg(windows)]
fn window_title(hwnd: isize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let mut buffer = [0u16; 256];
    let length = unsafe { GetWindowTextW(hwnd as _, buffer.as_mut_ptr(), buffer.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..length])
}

#[cfg(windows)]
fn read_focused_field() -> Result<FocusedField, String> {
    crate::platform::com::on_com_thread(read_focused_field_on_com)
}

#[cfg(windows)]
fn read_focused_field_on_com() -> Result<FocusedField, String> {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::*;
    unsafe {
        let automation = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|error| format!("UI Automation unavailable: {error}"))?;
        let element = automation.GetFocusedElement().map_err(|error| format!("No focused field: {error}"))?;
        if element.CurrentIsPassword().ok().is_some_and(|flag| flag.as_bool()) {
            return Err("That's a password field, so it's your turn.".into());
        }
        let name = element.CurrentName().map(|value| value.to_string()).unwrap_or_default();
        let automation_id = element.CurrentAutomationId().map(|value| value.to_string()).unwrap_or_default();
        let class_name = element.CurrentClassName().map(|value| value.to_string()).unwrap_or_default();
        let window = crate::act::current_foreground_window();
        let pattern = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok();
        let can_set_value = pattern.as_ref().is_some_and(|value| value.CurrentIsReadOnly().map(|flag| !flag.as_bool()).unwrap_or(false));
        let existing = pattern.as_ref().and_then(|value| value.CurrentValue().ok()).map(|value| value.to_string());
        let mut kind = classify_field(&name, &automation_id, &class_name, &window_title(window));
        if kind == FieldKind::Plain && existing.as_deref().is_some_and(|value| value.contains('\n')) {
            kind = FieldKind::Multiline;
        }
        Ok(FocusedField { window, kind, existing, can_set_value })
    }
}

#[cfg(not(windows))]
fn read_focused_field() -> Result<FocusedField, String> {
    Err("Dictation input is available on Windows only.".into())
}

#[cfg(windows)]
fn set_focused_value(value: &str) -> Result<(), String> {
    crate::platform::com::on_com_thread(move || set_focused_value_on_com(value))
}

#[cfg(windows)]
fn set_focused_value_on_com(value: &str) -> Result<(), String> {
    use windows::core::BSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::*;
    unsafe {
        let automation = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|error| format!("UI Automation unavailable: {error}"))?;
        let element = automation.GetFocusedElement().map_err(|error| format!("No focused field: {error}"))?;
        let pattern = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).map_err(|error| format!("The field does not accept UIA text: {error}"))?;
        pattern.SetValue(&BSTR::from(value)).map_err(|error| format!("The field refused the text: {error}"))
    }
}

#[cfg(not(windows))]
fn set_focused_value(_value: &str) -> Result<(), String> {
    Err("Dictation input is available on Windows only.".into())
}

fn paste_clipboard(text: &str) -> Result<(), String> {
    use crate::system::clipboard::{ClipboardBackend, Win32Clipboard};
    let backend = Win32Clipboard;
    let original = backend.read_text().ok();
    backend.write_text(text)?;
    let sent = crate::act::input::send_global_hotkey(&["ctrl".to_string(), "v".to_string()]);
    std::thread::sleep(Duration::from_millis(220));
    if let Some(original) = original {
        let _ = backend.write_text(&original);
    }
    sent
}

fn undo_and_paste(replacement: &str) -> Result<(), String> {
    crate::act::input::send_global_hotkey(&["ctrl".to_string(), "z".to_string()])?;
    std::thread::sleep(Duration::from_millis(180));
    if replacement.is_empty() {
        Ok(())
    } else {
        paste_clipboard(replacement)
    }
}

/// Transcribes one recorded WAV and inserts the cleaned text into the focused field.
pub(crate) fn dictate_wav(wav: &[u8]) -> Result<(), String> {
    if !dictate_installed() {
        return Err("Download local speech-to-text in Settings → Downloads to dictate.".into());
    }
    let field = read_focused_field()?;
    let samples = crate::voice::wav_to_mono_16k(wav)?;
    let raw = crate::voice::transcribe_samples(&samples)?;
    if raw.trim().is_empty() {
        return Err("I heard you but couldn't make out words.".into());
    }
    let settings = load_settings();
    let mut learned = load_learned();
    let learned_before = learned.len();
    let now = Instant::now();
    let previous = crate::lock_recovering(&LAST_INSERT).take();
    let same_field = previous.as_ref().is_some_and(|last| last.window == field.window && now.duration_since(last.at) < REVISION_WINDOW);
    if same_field {
        if let (Some(last), Some(current)) = (previous.as_ref(), field.existing.as_deref()) {
            if let Some(pair) = learn_from_edit(&last.after, current) {
                add_learned(&mut learned, pair);
            }
        }
    }
    let ctx = CleanupContext { kind: field.kind, dictionary: &settings.dictionary, learned: &learned };
    if let Some(revision) = parse_revision(&raw) {
        if let Some(last) = previous.as_ref().filter(|last| same_field && !last.inserted.is_empty()) {
            if let Some(existing) = field.existing.as_deref().filter(|value| value.contains(&last.inserted)) {
                let replacement = match &revision {
                    Revision::Delete => String::new(),
                    Revision::Replace(text) => cleanup(text, &ctx),
                };
                let next = existing.replacen(&last.inserted, &replacement, 1);
                let done = if field.can_set_value && set_focused_value(&next).is_ok() {
                    Ok(())
                } else {
                    undo_and_paste(&replacement)
                };
                if done.is_ok() {
                    if learned.len() != learned_before {
                        let _ = save_json(LEARNED_FILE, &learned);
                    }
                    *crate::lock_recovering(&LAST_INSERT) = Some(LastInsert { window: field.window, after: next, inserted: replacement, at: now });
                    return Ok(());
                }
            }
        }
    }
    let text = cleanup(&raw, &ctx);
    if text.is_empty() {
        return Ok(());
    }
    let inserted = if field.can_set_value {
        let existing = field.existing.clone().unwrap_or_default();
        let separator = if existing.is_empty() || existing.ends_with(char::is_whitespace) || existing.ends_with('\n') { "" } else { " " };
        let next = format!("{existing}{separator}{text}");
        if set_focused_value(&next).is_ok() {
            Some(next)
        } else {
            None
        }
    } else {
        None
    };
    if let Some(next) = inserted {
        *crate::lock_recovering(&LAST_INSERT) = Some(LastInsert { window: field.window, after: next, inserted: text, at: now });
    } else {
        paste_clipboard(&text)?;
        *crate::lock_recovering(&LAST_INSERT) = Some(LastInsert { window: field.window, after: String::new(), inserted: text, at: now });
    }
    if learned.len() != learned_before {
        save_json(LEARNED_FILE, &learned)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>(kind: FieldKind, dictionary: &'a [(String, String)], learned: &'a [(String, String)]) -> CleanupContext<'a> {
        CleanupContext { kind, dictionary, learned }
    }

    #[test]
    fn plain_cleanup_drops_fillers_capitalizes_and_punctuates() {
        let out = cleanup("  um  open the   downloads folder  ", &ctx(FieldKind::Plain, &[], &[]));
        assert_eq!(out, "Open the downloads folder.");
        assert_eq!(cleanup("already done!", &ctx(FieldKind::Plain, &[], &[])), "Already done!");
        assert!(cleanup("   ", &ctx(FieldKind::Plain, &[], &[])).is_empty());
    }

    #[test]
    fn field_context_cleanup_handles_email_url_search_code_and_multiline() {
        let email = cleanup("John Dot Doe At Example Dot Com", &ctx(FieldKind::Email, &[], &[]));
        assert_eq!(email, "john.doe@example.com");
        let url = cleanup("Example Dot Com Slash Docs", &ctx(FieldKind::Url, &[], &[]));
        assert_eq!(url, "example.com/docs");
        let search = cleanup("  the   save dialog. ", &ctx(FieldKind::Search, &[], &[]));
        assert_eq!(search, "the save dialog");
        let code = cleanup("  let x = 1;\n", &ctx(FieldKind::Code, &[], &[]));
        assert_eq!(code, "let x = 1;");
        let multi = cleanup("line one  \r\n\r\n  line two  ", &ctx(FieldKind::Multiline, &[], &[]));
        assert_eq!(multi, "line one\n\n  line two");
    }

    #[test]
    fn dictionary_and_learned_corrections_rewrite_whole_words_only() {
        let dictionary = vec![("charlie".to_string(), "Charlie".to_string()), ("cloud code".to_string(), "Claude Code".to_string())];
        let learned = vec![("githb".to_string(), "GitHub".to_string())];
        let out = cleanup("open cloud code and githb with charlie in my charlies", &ctx(FieldKind::Plain, &dictionary, &learned));
        assert!(out.contains("Claude Code") && out.contains("GitHub") && out.contains("Charlie"), "{out}");
        assert!(out.contains("charlies"), "whole words only: {out}");
    }

    #[test]
    fn field_kind_comes_from_the_focused_field_and_window() {
        assert_eq!(classify_field("Email address", "", "Edit", "Chrome"), FieldKind::Email);
        assert_eq!(classify_field("Website URL", "addressBar", "Edit", "Chrome"), FieldKind::Url);
        assert_eq!(classify_field("Search", "", "Edit", "Explorer"), FieldKind::Search);
        assert_eq!(classify_field("Message", "", "Edit", "Teams"), FieldKind::Multiline);
        assert_eq!(classify_field("", "", "ConsoleWindowClass", "Windows PowerShell"), FieldKind::Code);
        assert_eq!(classify_field("Name", "", "Edit", "Notepad"), FieldKind::Plain);
    }

    #[test]
    fn revisions_are_recognized_only_with_a_following_replacement() {
        assert_eq!(parse_revision("Scratch that."), Some(Revision::Delete));
        assert_eq!(parse_revision("change that to hello world"), Some(Revision::Replace("hello world".into())));
        assert_eq!(parse_revision("Actually, make it tomorrow"), Some(Revision::Replace("make it tomorrow".into())));
        assert_eq!(parse_revision("actually"), None);
        assert_eq!(parse_revision("open the folder"), None);
    }

    #[test]
    fn one_edited_word_is_learned_and_multi_word_edits_are_ignored() {
        assert_eq!(learn_from_edit("open githb now", "open github now"), Some(("githb".into(), "github".into())));
        assert_eq!(learn_from_edit("open the file", "open the folder"), Some(("file".into(), "folder".into())));
        assert_eq!(learn_from_edit("open the file", "open folder"), None);
        assert_eq!(learn_from_edit("same text", "same text"), None);
        assert_eq!(learn_from_edit("open the big file", "close the small file"), None);
        assert_eq!(learn_from_edit("the cat", "a cat"), None);
    }

    #[test]
    fn learned_pairs_are_deduplicated_and_bounded() {
        let mut learned = Vec::new();
        add_learned(&mut learned, ("githb".into(), "github".into()));
        add_learned(&mut learned, ("GitHb".into(), "GitHub".into()));
        assert_eq!(learned, vec![("githb".to_string(), "GitHub".to_string())]);
        for i in 0..(MAX_PAIRS + 5) {
            add_learned(&mut learned, (format!("w{i}"), format!("t{i}")));
        }
        assert_eq!(learned.len(), MAX_PAIRS);
        let sanitized = sanitize_pairs(vec![(" ".into(), "x".into()), ("a".into(), "b".into()), ("A".into(), "c".into())]);
        assert_eq!(sanitized, vec![("a".to_string(), "c".to_string())]);
    }

    #[test]
    fn word_fixes_correct_product_names_without_over_correcting_normal_words() {
        assert_eq!(apply_word_fixes_with("open krillian code", &[], &[]), "open Claude Code");
        assert_eq!(apply_word_fixes_with("ask krillian about this", &[], &[]), "ask Claude about this");
        assert_eq!(apply_word_fixes_with("use antigravty and olama", &[], &[]), "use Antigravity and Ollama");
        assert_eq!(apply_word_fixes_with("open chat gpt please", &[], &[]), "open ChatGPT please");
        assert_eq!(apply_word_fixes_with("hey charly", &[], &[]), "hey Charlie");
        // Normal English words stay untouched.
        for normal in [
            "open the clean cloud folder",
            "she called at the clock to close the code",
            "great green group chair chart",
            "open notepad and chrome please",
        ] {
            assert_eq!(apply_word_fixes_with(normal, &[], &[]), normal, "must not rewrite: {normal}");
        }
        // User dictionary overrides defaults.
        let custom = vec![("krillian".to_string(), "Krillian".to_string())];
        assert_eq!(apply_word_fixes_with("ask krillian", &custom, &[]), "ask Krillian");
    }
}
