//! Pure text preparation shared by the local voices: captions, normalization and spoken sentence units.

use unicode_normalization::UnicodeNormalization;

use crate::tts::{is_valid_lang, EXPERIMENTAL_TAGS, MAX_UNIT_CHARS};

/// Fold documented experimental tags into natural caption text. The model may
/// ignore them; captions never expose raw tags.
pub fn caption_text(text: &str) -> String {
    let mut cleaned = text.to_string();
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
/// time. Long units are split on commas then spaces; no text is dropped.
pub fn speech_units(text: &str, lang: &str) -> Vec<String> {
    let max_len = if lang == "ko" || lang == "ja" {
        120
    } else {
        MAX_UNIT_CHARS
    };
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
