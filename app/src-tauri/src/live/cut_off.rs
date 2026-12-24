//! Where the user cut Charlie off: which words of its reply were heard, so that it can go on from the next one.

/// Sound that the last piece of the voice's text stands for, in samples: its pieces come about a second apart.
const PIECE: u64 = super::playback::RATE as u64 * 7 / 10;
/// How much of what was heard is quoted: enough to find the place.
const HEARD_CHARS: usize = 200;
const UNHEARD_CHARS: usize = 800;

/// The reply being spoken: its text, and how much sound had come when each piece of the text came.
#[derive(Default)]
pub(super) struct Speech {
    text: String,
    pieces: Vec<(usize, u64)>,
}

impl Speech {
    pub(super) fn said(&mut self, piece: &str, pushed: u64) {
        self.pieces.push((self.text.len(), pushed));
        self.text.push_str(piece);
    }

    /// The reply was heard to its end.
    pub(super) fn ended(&mut self) {
        *self = Self::default();
    }

    /// The voice was cut after `played` samples: what to tell Gemini, or nothing when no words were left or none were heard.
    pub(super) fn cut(&mut self, played: u64) -> Option<String> {
        let speech = std::mem::take(self);
        let (heard, unheard) = speech.text.split_at(speech.heard(played));
        let (heard, unheard) = (heard.trim(), unheard.trim());
        if heard.is_empty() || unheard.is_empty() {
            return None;
        }
        let skipped = heard.chars().count().saturating_sub(HEARD_CHARS);
        let heard: String = heard.chars().skip(skipped).collect();
        let unheard: String = unheard.chars().take(UNHEARD_CHARS).collect();
        let next = unheard.split_whitespace().next().unwrap_or_default();
        Some(format!(
            "The user cut you off while you were speaking. The last words they heard: \"{heard}\". They have not heard the rest, which began: \"{unheard}\". \
             If they ask you to continue or go on, say the rest: your first word is \"{next}\", with no greeting, no repeat of what they heard and no new start. \
             Otherwise answer what they say."
        ))
    }

    /// How much of the text was heard, up to the end of the last whole word.
    fn heard(&self, played: u64) -> usize {
        let Some(index) = self.pieces.iter().rposition(|(_, at)| *at <= played) else { return 0 };
        let (from, at) = self.pieces[index];
        let (to, until) = self.pieces.get(index + 1).copied().unwrap_or((self.text.len(), at + PIECE));
        let part = ((played - at) as f64 / until.saturating_sub(at).max(1) as f64).min(1.0);
        let end = from + ((to - from) as f64 * part) as usize;
        if end == self.text.len() {
            return end;
        }
        // A word that is only partly out is said again.
        self.text.char_indices().take_while(|(index, _)| *index <= end).filter(|(_, letter)| letter.is_whitespace()).last().map_or(0, |(index, _)| index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech() -> Speech {
        let mut speech = Speech::default();
        speech.said("The heart is a pump", 0);
        speech.said(" with four rooms.", 24_000);
        speech
    }

    #[test]
    fn the_place_is_the_last_whole_word_that_was_heard() {
        let speech = speech();
        let heard = |played| speech.text[..speech.heard(played)].trim_end();
        assert_eq!(heard(0), "");
        assert_eq!(heard(12_000), "The heart");
        assert_eq!(heard(24_000), "The heart is a pump");
        assert_eq!(heard(24_000 + PIECE / 2), "The heart is a pump with");
        assert_eq!(heard(10_000_000), "The heart is a pump with four rooms.");
    }

    #[test]
    fn the_note_names_the_word_to_go_on_from() {
        let note = speech().cut(12_000).unwrap();
        assert!(note.contains("they heard: \"The heart\""), "{note}");
        assert!(note.contains("began: \"is a pump with four rooms.\""), "{note}");
        assert!(note.contains("your first word is \"is\""), "{note}");
    }

    #[test]
    fn there_is_no_note_when_nothing_is_left_or_nothing_was_heard() {
        assert_eq!(speech().cut(10_000_000), None);
        assert_eq!(speech().cut(0), None);
        let mut speech = speech();
        speech.ended();
        assert_eq!(speech.cut(12_000), None);
    }

    #[test]
    fn text_outside_ascii_is_split_between_letters() {
        let mut speech = Speech::default();
        speech.said("हृदय चार कमरों वाला पंप है", 0);
        for played in (0..PIECE).step_by(500) {
            speech.heard(played);
        }
        assert!(speech.cut(PIECE / 2).is_some());
    }
}
