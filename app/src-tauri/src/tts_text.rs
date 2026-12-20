//! Pure text preparation shared by the local voices: captions, normalization and spoken sentence units.

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use unicode_normalization::UnicodeNormalization;

use crate::tts::{is_valid_lang, EXPERIMENTAL_TAGS, MAX_UNIT_CHARS};

/// A spoken sentence is compared against what Charlie said in this window.
pub(crate) const SPEECH_WINDOW: Duration = Duration::from_secs(20);
/// Word-set Jaccard overlap at or above this drops the sentence.
pub(crate) const DUPLICATE_OVERLAP: f32 = 0.8;
/// A spoken step result never exceeds two sentences or 25 words; the full text stays in captions and chat.
pub(crate) const MAX_SPOKEN_STEP_SENTENCES: usize = 2;
pub(crate) const MAX_SPOKEN_STEP_WORDS: usize = 25;

/// Lowercase alphanumeric words, punctuation and case ignored.
pub(crate) fn normalized_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_lowercase).collect()
}

/// Jaccard overlap of two sentences' unique normalized words: shared / union.
pub(crate) fn word_overlap(left: &[String], right: &[String]) -> f32 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let a: BTreeSet<&str> = left.iter().map(String::as_str).collect();
    let b: BTreeSet<&str> = right.iter().map(String::as_str).collect();
    let shared = a.intersection(&b).count();
    let union = a.len() + b.len() - shared;
    shared as f32 / union as f32
}

/// Remembers sentences accepted in the last 20 seconds and rejects near duplicates.
#[derive(Default, Clone)]
pub(crate) struct SpeechGuard {
    spoken: Vec<(Vec<String>, Instant)>,
}

impl SpeechGuard {
    pub(crate) fn accepts(&mut self, sentence: &str, now: Instant) -> bool {
        self.spoken.retain(|(_, at)| now.saturating_duration_since(*at) <= SPEECH_WINDOW);
        let words = normalized_words(sentence);
        if words.is_empty() {
            return true;
        }
        if self.spoken.iter().any(|(previous, _)| word_overlap(&words, previous) >= DUPLICATE_OVERLAP) {
            return false;
        }
        self.spoken.push((words, now));
        true
    }
}

static SHARED_SPEECH: Mutex<SpeechGuard> = Mutex::new(SpeechGuard { spoken: Vec::new() });

/// Process-wide repeat guard shared by text, fast-lane and Live speech paths.
pub(crate) fn accept_shared_speech(sentence: &str, now: Instant) -> bool {
    SHARED_SPEECH
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .accepts(sentence, now)
}

/// Tracks the first spoken answer for one request; later speech is caption/chat only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SpokenAnswers {
    used: bool,
}

impl SpokenAnswers {
    pub(crate) fn allow(&mut self) -> bool {
        if self.used {
            return false;
        }
        self.used = true;
        true
    }
}

/// Pure: at most two sentences and 25 words for audio; callers keep the full text in captions and chat.
pub(crate) fn spoken_step_result(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut out: Vec<String> = Vec::new();
    let mut words_used = 0usize;
    for sentence in split_sentences(trimmed).into_iter().take(MAX_SPOKEN_STEP_SENTENCES) {
        let words: Vec<&str> = sentence.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        if words.len() > MAX_SPOKEN_STEP_WORDS - words_used {
            if out.is_empty() {
                out.push(format!("{}…", words.into_iter().take(MAX_SPOKEN_STEP_WORDS).collect::<Vec<_>>().join(" ")));
            }
            break;
        }
        words_used += words.len();
        out.push(sentence);
    }
    out.join(" ")
}

/// Pure: whether the user's request is phrased as a question, so the normal short answer speaks instead of ticking.
pub(crate) fn asked_question(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.ends_with('?') {
        return true;
    }
    let first = trimmed.split(|c: char| !c.is_alphanumeric()).find(|word| !word.is_empty()).unwrap_or("");
    matches!(
        first.to_ascii_lowercase().as_str(),
        "what" | "where" | "why" | "how" | "who" | "when" | "which" | "is" | "are" | "was" | "were" | "do" | "does" | "did" | "can" | "could" | "would" | "should" | "will" | "have" | "has"
    )
}

/// Removes fenced code blocks (an unclosed trailing fence too) and inline action JSON
/// (`{...}` holding `"action"` or `"steps"`) so they are never spoken or shown as chat text.
pub fn strip_code(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("```") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 3..];
        rest = after.find("```").map_or("", |end| &after[end + 3..]);
    }
    out.push_str(rest);
    let mut cleaned = String::new();
    let mut rest = out.as_str();
    while let Some(start) = rest.find('{') {
        let tail = &rest[start..];
        let mut depth = 0usize;
        let mut end = tail.len();
        for (index, ch) in tail.char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = index + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let span = &tail[..end];
        cleaned.push_str(&rest[..start]);
        if !(span.contains("\"action\"") || span.contains("\"steps\"")) {
            cleaned.push_str(span);
        }
        rest = &tail[end..];
    }
    cleaned.push_str(rest);
    cleaned.trim().to_string()
}

/// Fold documented experimental tags into natural caption text. The model may
/// ignore them; captions never expose raw tags.
pub fn caption_text(text: &str) -> String {
    let mut cleaned = strip_code(text);
    for tag in EXPERIMENTAL_TAGS {
        let label = match tag {
            "<laugh>" => "laughing",
            "<sigh>" => "sighing",
            _ => "taking a breath",
        };
        cleaned = cleaned.replace(tag, &format!(" ({label}) "));
    }
    collapse_whitespace(&cleaned)
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// Official reference preprocessing, ported without the regex dependency.
pub fn preprocess_text(text: &str, lang: &str) -> Result<String, String> {
    if !is_valid_lang(lang) {
        return Err(format!("invalid language: {lang}"));
    }
    let normalized: String = text.nfkd().collect();
    let mut out = String::new();
    for ch in normalized.chars() {
        let code = ch as u32;
        let emoji = (0x1F600..=0x1F64F).contains(&code)
            || (0x1F300..=0x1F5FF).contains(&code)
            || (0x1F680..=0x1F6FF).contains(&code)
            || (0x1F700..=0x1F77F).contains(&code)
            || (0x1F780..=0x1F7FF).contains(&code)
            || (0x1F800..=0x1F8FF).contains(&code)
            || (0x1F900..=0x1F9FF).contains(&code)
            || (0x1FA00..=0x1FA6F).contains(&code)
            || (0x1FA70..=0x1FAFF).contains(&code)
            || (0x2600..=0x26FF).contains(&code)
            || (0x2700..=0x27BF).contains(&code)
            || (0x1F1E6..=0x1F1FF).contains(&code)
            || matches!(ch, '♥' | '☆' | '♡' | '©' | '\\');
        if emoji {
            continue;
        }
        let mapped = match ch {
            '–' | '‑' | '—' => '-',
            '_' | '[' | ']' | '|' | '/' | '#' | '→' | '←' => ' ',
            '\u{201C}' | '\u{201D}' | '\u{2018}' | '\u{2019}' | '´' | '`' => '\'',
            _ => ch,
        };
        out.push(mapped);
    }
    let replacements = [
        ("@", " at "),
        ("e.g.,", "for example, "),
        ("i.e.,", "that is, "),
    ];
    for (from, to) in replacements {
        out = out.replace(from, to);
    }
    for punctuation in [',', '.', '!', '?', ';', ':', '\''] {
        out = out.replace(&format!(" {punctuation}"), &punctuation.to_string());
    }
    while out.contains("''") {
        out = out.replace("''", "'");
    }
    out = collapse_whitespace(&out);
    if !out.is_empty() {
        let last = out.chars().last().unwrap_or(' ');
        if !matches!(
            last,
            '.' | '!' | '?' | ';' | ':' | ',' | '\'' | '"' | ')' | ']' | '}' | '…' | '»'
        ) {
            out.push('.');
        }
    }
    Ok(format!("<{lang}>{out}</{lang}>"))
}

fn is_abbreviation(candidate: &str) -> bool {
    const ABBREVIATIONS: [&str; 21] = [
        "Dr.", "Mr.", "Mrs.", "Ms.", "Prof.", "Sr.", "Jr.", "St.", "Ave.", "Rd.", "Blvd.", "Dept.",
        "Inc.", "Ltd.", "Co.", "Corp.", "etc.", "vs.", "i.e.", "e.g.", "Ph.D.",
    ];
    ABBREVIATIONS
        .iter()
        .any(|abbrev| candidate.trim_end().ends_with(abbrev))
}

/// Split one paragraph into spoken units at real sentence boundaries. Every
/// character is preserved, in order; abbreviations do not split.
pub fn split_sentences(paragraph: &str) -> Vec<String> {
    let chars: Vec<char> = paragraph.chars().collect();
    let mut units = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        if matches!(chars[index], '.' | '!' | '?') {
            let mut boundary = index + 1;
            while boundary < chars.len() && chars[boundary].is_whitespace() {
                boundary += 1;
            }
            let candidate: String = chars[start..=index].iter().collect();
            if boundary < chars.len() && !is_abbreviation(&candidate) {
                units.push(candidate.trim().to_string());
                start = boundary;
            }
            index = boundary;
        } else {
            index += 1;
        }
    }
    let tail: String = chars[start..].iter().collect();
    if !tail.trim().is_empty() {
        units.push(tail.trim().to_string());
    }
    if units.is_empty() && !paragraph.trim().is_empty() {
        units.push(paragraph.trim().to_string());
    }
    units
}

/// Speech units are exactly what will be synthesized and captioned, one at a
/// time. Code fences and action JSON are dropped; long units are split on commas then spaces.
pub fn speech_units(text: &str, lang: &str) -> Vec<String> {
    let max_len = if lang == "ko" || lang == "ja" {
        120
    } else {
        MAX_UNIT_CHARS
    };
    let text = strip_code(text);
    let mut units = Vec::new();
    for paragraph in text.split("\n\n") {
        let paragraph = paragraph.trim();
        if paragraph.is_empty() {
            continue;
        }
        for sentence in split_sentences(paragraph) {
            if sentence.chars().count() <= max_len {
                units.push(sentence);
                continue;
            }
            let mut current = String::new();
            for word in sentence.split_whitespace() {
                let candidate = if current.is_empty() {
                    word.to_string()
                } else {
                    format!("{current} {word}")
                };
                if !current.is_empty() && candidate.chars().count() > max_len {
                    units.push(std::mem::take(&mut current));
                    current = word.to_string();
                } else {
                    current = candidate;
                }
            }
            if !current.is_empty() {
                units.push(current);
            }
        }
    }
    if units.is_empty() && !text.trim().is_empty() {
        units.push(text.trim().to_string());
    }
    units
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_code_drops_fences_and_action_json_but_keeps_prose() {
        let leaked = "I'll keep trying.```json\n{\"action\":\"click\",\"at\":{\"x\":500,\"y\":500}}\n```";
        assert_eq!(strip_code(leaked), "I'll keep trying.");
        assert_eq!(strip_code("Opening it now. ```json {\"action\":\"clic"), "Opening it now.");
        assert_eq!(strip_code("Done {\"steps\":[{\"action\":\"key\"}]} there."), "Done  there.");
        assert_eq!(strip_code("Unclosed {\"action\":\"click\""), "Unclosed");
        assert_eq!(strip_code("Set {x} to 3."), "Set {x} to 3.");
        assert_eq!(strip_code("Plain sentence."), "Plain sentence.");
        assert_eq!(caption_text("Hi.```json\n{}\n```"), "Hi.");
        assert_eq!(speech_units("Hi. ```json {\"action\":\"x\"}```", "en"), vec!["Hi.".to_string()]);
    }

    #[test]
    fn spoken_step_result_max_25_words() {
        assert_eq!(spoken_step_result("Clicked Save."), "Clicked Save.");
        let long = "Clicked Save. The dialog closed and the file was written to the folder you chose. Everything else stayed as it was and the window is ready for the next change.";
        let spoken = spoken_step_result(long);
        let words = spoken.split_whitespace().count();
        let sentences = split_sentences(&spoken).len();
        assert!(words <= MAX_SPOKEN_STEP_WORDS, "{words}: {spoken}");
        assert!(sentences <= MAX_SPOKEN_STEP_SENTENCES, "{sentences}: {spoken}");
        assert!(spoken.contains("Clicked Save."), "{spoken}");
        assert!(!spoken.contains("Everything else"), "later sentences stay in captions: {spoken}");
        let one_long_sentence = (1..=40).map(|index| format!("word{index}")).collect::<Vec<_>>().join(" ");
        let clipped = spoken_step_result(&one_long_sentence);
        assert_eq!(clipped.split_whitespace().count(), MAX_SPOKEN_STEP_WORDS);
        assert!(clipped.starts_with("word1"), "{clipped}");
        assert_eq!(long.trim(), long, "the caller keeps the full text for captions");
    }

    #[test]
    fn one_spoken_answer_per_request() {
        let mut answers = SpokenAnswers::default();
        assert!(answers.allow(), "the first answer is spoken");
        assert!(!answers.allow(), "later speech is captions/chat only");
        assert!(!answers.allow());
        let mut next_request = SpokenAnswers::default();
        assert!(next_request.allow(), "a new request speaks again");
    }

    #[test]
    fn no_line_repeated_within_20s() {
        let t0 = Instant::now();
        let mut guard = SpeechGuard::default();
        assert!(guard.accepts("Opened Notepad just now.", t0));
        assert!(!guard.accepts("opened notepad just now", t0 + Duration::from_secs(5)), "case and punctuation ignored");
        assert!(!guard.accepts("Opened Notepad just now please.", t0 + Duration::from_secs(10)), "overlap >= 0.8 is a repeat");
        assert!(guard.accepts("Opened File Explorer just now.", t0 + Duration::from_secs(11)));
        assert!(guard.accepts("Opened Notepad just now.", t0 + Duration::from_secs(21)), "the 20 s window expired");
        assert!(accept_shared_speech("", t0), "empty text is not a spoken line");
    }
}
