//! English text to IPA using the OpenPhonemizer pronunciation dictionary, with number expansion and a small rule fallback for names.

use std::collections::HashMap;
use std::path::Path;

pub(crate) struct Phonemizer {
    dict: HashMap<String, String>,
}

impl Phonemizer {
    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|error| format!("cannot read pronunciation dictionary: {error}"))?;
        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| format!("invalid pronunciation dictionary: {error}"))?;
        let map = value.get("en_us").and_then(|v| v.as_object()).ok_or("pronunciation dictionary has no en_us words")?;
        let mut dict = HashMap::with_capacity(map.len());
        for (word, ipa) in map {
            if let Some(ipa) = ipa.as_str() {
                dict.insert(word.to_ascii_lowercase(), ipa.to_string());
            }
        }
        if dict.is_empty() {
            return Err("pronunciation dictionary is empty".into());
        }
        Ok(Self { dict })
    }

    #[allow(dead_code)]
    pub(crate) fn word(&self, raw: &str) -> String {
        let word = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'').to_ascii_lowercase();
        if word.is_empty() {
            return String::new();
        }
        word_ipa(&word, &self.dict)
    }

    /// IPA for one unit: words separated by single spaces, punctuation kept with its word.
    pub(crate) fn phonemize(&self, text: &str) -> String {
        let mut out = String::new();
        let mut word = String::new();
        let flush = |word: &mut String, out: &mut String| {
            if word.is_empty() {
                return;
            }
            let raw = std::mem::take(word);
            let lower = raw.to_ascii_lowercase();
            let ipa = if lower.chars().all(|c| c.is_ascii_digit()) {
                number_words(&lower)
                    .split_whitespace()
                    .map(|part| word_ipa(part, &self.dict))
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                word_ipa(&lower, &self.dict)
            };
            if !ipa.is_empty() {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push_str(&ipa);
            }
        };
        for ch in text.chars() {
            if ch.is_alphanumeric() || ch == '\'' {
                word.push(ch.to_ascii_lowercase());
            } else if ch.is_ascii_digit() {
                word.push(ch);
            } else {
                if matches!(ch, '.' | ',' | '!' | '?' | ';' | ':') {
                    if word.is_empty() {
                        if !out.is_empty() && !out.ends_with(' ') {
                            out.push(' ');
                        }
                        out.push(ch);
                    } else {
                        flush(&mut word, &mut out);
                        out.push(ch);
                    }
                } else {
                    flush(&mut word, &mut out);
                }
                word.clear();
            }
        }
        if !word.is_empty() {
            flush(&mut word, &mut out);
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

}

fn word_ipa(word: &str, dict: &HashMap<String, String>) -> String {
    if let Some(ipa) = dict.get(word) {
        return ipa.clone();
    }
    let special = [
        ("won't", "woʊnt"), ("can't", "kænt"), ("shan't", "ʃænt"), ("let's", "lɛts"), ("y'all", "jɔl"), ("ain't", "eɪnt"),
        ("don't", "doʊnt"), ("isn't", "ɪzənt"), ("aren't", "ɑːɹnt"), ("wasn't", "wʌzənt"), ("weren't", "wɜːɹnt"),
        ("haven't", "hævənt"), ("hasn't", "hæzənt"), ("hadn't", "hædənt"), ("didn't", "dɪdənt"), ("doesn't", "dʌzənt"),
        ("couldn't", "kʊdənt"), ("shouldn't", "ʃʊdənt"), ("wouldn't", "wʊdənt"), ("mustn't", "mʌsənt"),
        ("i'm", "aɪm"), ("i'll", "aɪl"), ("i've", "aɪv"), ("i'd", "aɪd"), ("im", "aɪm"), ("ive", "aɪv"), ("i", "aɪ"),
    ];
    if let Some((_, ipa)) = special.iter().find(|(key, _)| *key == word) {
        return (*ipa).to_string();
    }
    let suffixes: [(&str, &str); 7] = [("n't", "nt"), ("'s", "z"), ("'ll", "l"), ("'re", "ɹ"), ("'ve", "v"), ("'d", "d"), ("'m", "m")];
    for (suffix, tail) in suffixes {
        if let Some(base) = word.strip_suffix(suffix).filter(|base| !base.is_empty()) {
            let head = word_ipa(base, dict);
            if !head.is_empty() {
                return format!("{head}{tail}");
            }
        }
    }
    if let Some(base) = word.strip_suffix("s'").filter(|base| !base.is_empty()) {
        return format!("{}z", word_ipa(base, dict));
    }
    fallback_ipa(word)
}

fn fallback_ipa(word: &str) -> String {
    let letters: HashMap<char, &'static str> = [
        ('a', "æ"), ('b', "b"), ('c', "k"), ('d', "d"), ('e', "ɛ"), ('f', "f"), ('g', "ɡ"), ('h', "h"), ('i', "ɪ"), ('j', "dʒ"),
        ('k', "k"), ('l', "l"), ('m', "m"), ('n', "n"), ('o', "ɒ"), ('p', "p"), ('q', "k"), ('r', "ɹ"), ('s', "s"), ('t', "t"),
        ('u', "ʌ"), ('v', "v"), ('w', "w"), ('x', "ks"), ('y', "j"), ('z', "z"), ('\'', ""),
    ]
    .into_iter()
    .collect();
    let chars: Vec<char> = word.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let rest: String = chars[i..].iter().collect();
        let pair = if i + 1 < chars.len() { format!("{}{}", chars[i], chars[i + 1]) } else { String::new() };
        let triple = if i + 2 < chars.len() { format!("{}{}{}", chars[i], chars[i + 1], chars[i + 2]) } else { String::new() };
        if rest.starts_with("tion") {
            out.push_str("ʃən");
            i += 4;
        } else if rest.starts_with("ough") {
            out.push_str("oʊ");
            i += 4;
        } else if triple == "ing" {
            out.push_str("ɪŋ");
            i += 3;
        } else if triple == "igh" {
            out.push_str("aɪ");
            i += 3;
        } else if rest.starts_with("sh") {
            out.push_str("ʃ");
            i += 2;
        } else if rest.starts_with("ch") {
            out.push_str("tʃ");
            i += 2;
        } else if rest.starts_with("th") {
            out.push_str("θ");
            i += 2;
        } else if rest.starts_with("ph") {
            out.push('f');
            i += 2;
        } else if rest.starts_with("wh") {
            out.push_str("w");
            i += 2;
        } else if rest.starts_with("ck") {
            out.push('k');
            i += 2;
        } else if rest.starts_with("ng") {
            out.push('ŋ');
            i += 2;
        } else if rest.starts_with("qu") {
            out.push_str("kw");
            i += 2;
        } else if rest.starts_with("oo") {
            out.push_str("uː");
            i += 2;
        } else if rest.starts_with("ee") || rest.starts_with("ea") {
            out.push_str("iː");
            i += 2;
        } else if rest.starts_with("ai") || rest.starts_with("ay") {
            out.push_str("eɪ");
            i += 2;
        } else if rest.starts_with("oa") || rest.starts_with("ow") {
            out.push_str("oʊ");
            i += 2;
        } else if rest.starts_with("ou") || rest.starts_with("ow") {
            out.push_str("aʊ");
            i += 2;
        } else if rest.starts_with("ar") {
            out.push_str("ɑːɹ");
            i += 2;
        } else if rest.starts_with("er") || rest.starts_with("ir") || rest.starts_with("ur") {
            out.push_str("ɚ");
            i += 2;
        } else if rest.starts_with("or") {
            out.push_str("ɔːɹ");
            i += 2;
        } else if pair.len() == 2 && pair.chars().next() == Some(chars[i]) && i + 1 < chars.len() && chars[i] == chars[i + 1] && !"aeiou".contains(chars[i]) {
            out.push_str(letters.get(&chars[i]).copied().unwrap_or(""));
            i += 1;
        } else {
            out.push_str(letters.get(&chars[i]).copied().unwrap_or(""));
            i += 1;
        }
    }
    out
}

pub(crate) fn number_words(digits: &str) -> String {
    let value: u64 = match digits.parse() {
        Ok(n) if digits.len() <= 9 => n,
        _ => return digits.chars().filter_map(|c| letter_word(c)).collect::<Vec<_>>().join(" "),
    };
    fn below_thousand(n: u64) -> String {
        let ones = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
        let tens = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
        if n < 20 {
            return ones[n as usize].to_string();
        }
        if n < 100 {
            let rest = n % 10;
            return if rest == 0 { tens[(n / 10) as usize].to_string() } else { format!("{} {}", tens[(n / 10) as usize], ones[rest as usize]) };
        }
        let rest = n % 100;
        let head = format!("{} hundred", ones[(n / 100) as usize]);
        if rest == 0 { head } else { format!("{head} {}", below_thousand(rest)) }
    }
    if value == 0 {
        return "zero".into();
    }
    let mut parts = Vec::new();
    let scales = [(1_000_000, "million"), (1_000, "thousand")];
    let mut left = value;
    for (size, name) in scales {
        if left >= size {
            parts.push(format!("{} {name}", below_thousand(left / size)));
            left %= size;
        }
    }
    if left > 0 {
        parts.push(below_thousand(left));
    }
    parts.join(" ")
}

fn letter_word(c: char) -> Option<&'static str> {
    Some(match c {
        '0' => "zero", '1' => "one", '2' => "two", '3' => "three", '4' => "four", '5' => "five",
        '6' => "six", '7' => "seven", '8' => "eight", '9' => "nine", _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_expansion_reads_digits_naturally() {
        assert_eq!(number_words("0"), "zero");
        assert_eq!(number_words("42"), "forty two");
        assert_eq!(number_words("2026"), "two thousand twenty six");
    }

    #[test]
    fn fallback_keeps_unknown_names_pronounceable() {
        let ipa = fallback_ipa("zarvox");
        assert!(!ipa.is_empty() && ipa.chars().all(|c| c != ' '));
    }

    #[test]
    fn phonemizer_handles_contractions_and_punctuation() {
        let root = crate::downloads::app_data_dir().join("models").join("kokoro-82m").join("phoneme_dict.json");
        if !root.is_file() {
            return;
        }
        let p = Phonemizer::load(&root).expect("dictionary");
        let ipa = p.phonemize("Hello world? I'm ready, it's fine.");
        assert!(ipa.contains("həlˈoʊ"), "got {ipa}");
        assert!(ipa.contains("wˈɜːld?"), "got {ipa}");
        assert!(ipa.contains("aɪm"), "got {ipa}");
    }
}
