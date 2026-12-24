//! Pure: tells whether an act does the same thing as an earlier one.

use serde_json::Value;

/// What an act does, without where its named targets are: ids and points change whenever the screen list is read again.
pub(super) fn act_key(steps: &Value) -> Option<String> {
    let mut steps = steps.as_array()?.clone();
    for step in steps.iter_mut().filter_map(Value::as_object_mut) {
        if step.get("name").and_then(Value::as_str).is_some_and(|name| !name.trim().is_empty()) {
            step.retain(|field, _| !matches!(field.as_str(), "id" | "x" | "y"));
        }
        step.remove("asks");
    }
    crate::act::normalized_steps(&Value::Array(steps))
}

fn typed(steps: &Value) -> impl Iterator<Item = &str> {
    steps.as_array().into_iter().flatten().filter(|step| step["action"] == "type").filter_map(|step| step["text"].as_str()).map(str::trim).filter(|text| !text.is_empty())
}

/// Whether `next` does what `last` did, or types the same words again, which leaves them there twice.
pub(super) fn does_again(last: &Value, next: &Value) -> bool {
    act_key(last).is_some_and(|key| act_key(next).as_ref() == Some(&key)) || typed(next).any(|text| typed(last).any(|before| before == text))
}

/// Whether an act only reads the screen or waits, so running it twice changes nothing.
pub(super) fn only_looks(steps: &Value) -> bool {
    steps.as_array().into_iter().flatten().all(|step| matches!(step["action"].as_str(), Some("look" | "photo" | "wait")))
}

/// What an act visibly did, as far as the check after it could tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    Changed,
    Nothing,
    Unknown,
}

/// An act that changed nothing this often is not run again until something else changed the screen.
const MAX_TRIES: u32 = 3;

#[derive(Debug, Clone)]
struct DeadEnd {
    key: String,
    label: String,
    tries: u32,
}

/// What was tried in one part of a job without any visible change, and the spots where a control was looked for by eye.
#[derive(Debug, Clone, Default)]
pub(super) struct DeadEnds {
    ends: Vec<DeadEnd>,
    guesses: Vec<Guess>,
}

/// A click on a bare spot that should hold a described control.
#[derive(Debug, Clone)]
struct Guess {
    words: Vec<String>,
    spot: (f64, f64),
}

/// Words that say a description means one control, not a place such as a tile or a part of a picture.
const CONTROL_WORDS: &[&str] = &["button", "icon", "link", "toggle", "menu", "tab", "checkbox", "switch"];
/// Spots closer than this, on the 0 to 1000 scale, are the same guess.
const SAME_SPOT: f64 = 15.0;

fn guesses(steps: &Value) -> impl Iterator<Item = Guess> + '_ {
    steps.as_array().into_iter().flatten().filter_map(|step| {
        let is_click = matches!(step["action"].as_str(), Some("click" | "double_click" | "right_click"));
        let place = if step["at"].is_object() { &step["at"] } else { step };
        let spot = (place["x"].as_f64()?, place["y"].as_f64()?);
        if !is_click || !step["name"].is_null() || !step["id"].is_null() {
            return None;
        }
        let (kind, words): (Vec<String>, Vec<String>) = crate::tts_text::normalized_words(step["target"].as_str()?).into_iter().partition(|word| CONTROL_WORDS.contains(&word.as_str()));
        (!kind.is_empty() && !words.is_empty()).then_some(Guess { words, spot })
    })
}

impl Guess {
    fn same_control(&self, other: &Self) -> bool {
        let within = |a: &[String], b: &[String]| a.iter().all(|word| b.contains(word));
        within(&self.words, &other.words) || within(&other.words, &self.words)
    }

    fn same_spot(&self, other: &Self) -> bool {
        (self.spot.0 - other.spot.0).abs().max((self.spot.1 - other.spot.1).abs()) < SAME_SPOT
    }
}

impl DeadEnds {
    /// Whether a control was already looked for in enough places: it is not there, or not needed any more.
    pub(super) fn guessed_enough(&self, steps: &Value) -> bool {
        guesses(steps).any(|next| {
            let mut spots: Vec<&Guess> = Vec::new();
            for guess in self.guesses.iter().filter(|guess| guess.same_control(&next)) {
                if !spots.iter().any(|spot| spot.same_spot(guess)) {
                    spots.push(guess);
                }
            }
            spots.len() >= MAX_TRIES as usize && !spots.iter().any(|spot| spot.same_spot(&next))
        })
    }

    pub(super) fn record(&mut self, steps: &Value, effect: Effect) {
        self.guesses.extend(guesses(steps));
        let Some(key) = act_key(steps) else { return };
        match effect {
            Effect::Unknown => {}
            Effect::Changed => {
                self.ends.retain(|end| end.key != key);
                // The screen is different now, so what failed before gets one more try.
                self.ends.iter_mut().for_each(|end| end.tries = end.tries.min(MAX_TRIES - 1));
            }
            Effect::Nothing => match self.ends.iter_mut().find(|end| end.key == key) {
                Some(end) => end.tries += 1,
                None => self.ends.push(DeadEnd { key, label: label(steps), tries: 1 }),
            },
        }
    }

    pub(super) fn refuses(&self, steps: &Value) -> Option<&str> {
        let key = act_key(steps)?;
        self.ends.iter().find(|end| end.key == key && end.tries >= MAX_TRIES).map(|end| end.label.as_str())
    }

    /// What was tried more than once, for the next session and for telling the user.
    pub(super) fn list(&self) -> Option<String> {
        let labels: Vec<&str> = self.ends.iter().filter(|end| end.tries > 1).map(|end| end.label.as_str()).collect();
        (!labels.is_empty()).then(|| labels.join("; "))
    }

    pub(super) fn clear(&mut self) {
        self.ends.clear();
        self.guesses.clear();
    }
}

fn label(steps: &Value) -> String {
    let label = steps.as_array().into_iter().flatten().filter_map(crate::act::describe_step_value).collect::<Vec<_>>().join(", then ");
    if label.is_empty() || crate::memory::looks_sensitive(&label) { "the same steps".into() } else { label }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_same_act_is_known_by_what_it_does_not_by_its_item_number() {
        let click = |id: u32, name: &str| json!([{ "action": "click", "id": id, "name": name }]);
        assert!(does_again(&click(4, "Save"), &click(31, " save ")));
        assert!(!does_again(&click(4, "Save"), &click(4, "Close")));
        let point = |x: u32| json!([{ "action": "click", "x": x, "y": 10 }]);
        assert!(!does_again(&point(10), &point(500)), "without a name the place is the target");
        assert!(!does_again(&json!([]), &json!([])));
    }

    #[test]
    fn looking_for_one_button_all_over_the_screen_ends() {
        let guess = |target: &str, x: u32| json!([{ "action": "click", "target": target, "x": x, "y": 890 }]);
        let mut ends = DeadEnds::default();
        for (target, x) in [("Post button", 950), ("the post button at the bottom", 735), ("post button", 492)] {
            assert!(!ends.guessed_enough(&guess(target, x)));
            ends.record(&guess(target, x), Effect::Changed);
        }
        assert!(ends.guessed_enough(&guess("Post button", 610)));
        assert!(!ends.guessed_enough(&guess("Post button", 495)), "the same spot again is no new guess");
        assert!(!ends.guessed_enough(&guess("Menu button", 610)), "another control");
        assert!(!ends.guessed_enough(&json!([{ "action": "click", "name": "Post", "x": 610, "y": 890 }])), "a named one is checked first");
        for x in [100, 200, 300, 400] {
            ends.record(&guess("tile", x), Effect::Changed);
        }
        assert!(!ends.guessed_enough(&guess("tile", 500)), "tiles of a board are many things, not one");
        ends.clear();
        assert!(!ends.guessed_enough(&guess("Post button", 610)));
    }

    #[test]
    fn typing_the_same_words_again_counts_even_when_the_other_steps_differ() {
        let last = json!([{ "action": "click", "name": "Name" }, { "action": "type", "text": "Hello there" }]);
        assert!(does_again(&last, &json!([{ "action": "type", "text": "Hello there " }])));
        assert!(!does_again(&last, &json!([{ "action": "type", "text": "Goodbye" }])));
    }

    #[test]
    fn looking_and_waiting_change_nothing() {
        assert!(only_looks(&json!([{ "action": "look" }, { "action": "wait", "amount": 200 }])));
        assert!(!only_looks(&json!([{ "action": "look" }, { "action": "key", "keys": ["enter"] }])));
    }
}
