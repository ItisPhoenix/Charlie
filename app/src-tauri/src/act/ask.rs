//! The one question Charlie asks before it acts: paying, deleting for good, or sending and deleting what the user did not ask for.
//! The answer comes by voice, or from the buttons on the notch pill. No answer counts as no.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long Charlie waits for an answer.
pub(crate) const WAIT: Duration = Duration::from_secs(30);

/// A spoken yes counts once nothing more is said for this long: "yes, but not to him" is not a yes.
const SETTLED: Duration = Duration::from_millis(700);
/// Speech after a longer pause than this is a new sentence.
const NEW_SENTENCE: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Question {
    heard: String,
    heard_at: Option<Instant>,
    answer: Option<bool>,
}

static QUESTION: Mutex<Option<Question>> = Mutex::new(None);

/// Pure: whether the words are a plain yes or start with a no.
fn spoken_answer(text: &str) -> Option<bool> {
    const NO: [&str; 9] = ["no", "nope", "nah", "not", "don", "dont", "never", "cancel", "wait"];
    const YES: [&str; 11] = ["yes", "yeah", "yep", "yup", "sure", "ok", "okay", "go", "do", "send", "confirm"];
    const FILLER: [&str; 8] = ["ahead", "it", "that", "please", "charlie", "now", "pay", "delete"];
    let words = crate::tts_text::normalized_words(text);
    let is = |list: &[&str], word: &String| list.contains(&word.as_str());
    if is(&NO, words.first()?) {
        return Some(false);
    }
    (words.iter().all(|word| is(&YES, word) || is(&FILLER, word)) && words.iter().any(|word| is(&YES, word))).then_some(true)
}

/// Opens the question and waits for the answer. `None` when the run was stopped meanwhile.
pub(crate) fn wait(limit: Duration, stop: &dyn Fn() -> bool) -> Option<bool> {
    *crate::lock_recovering(&QUESTION) = Some(Question::default());
    let deadline = Instant::now() + limit;
    let answer = loop {
        if stop() {
            break None;
        }
        if let Some(question) = crate::lock_recovering(&QUESTION).as_ref() {
            let settled = question.heard_at.is_some_and(|at| at.elapsed() >= SETTLED);
            let spoken = spoken_answer(&question.heard).filter(|yes| !yes || settled);
            if let Some(yes) = question.answer.or(spoken) {
                break Some(yes);
            }
        }
        if Instant::now() >= deadline {
            break Some(false);
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    crate::lock_recovering(&QUESTION).take();
    answer
}

/// What the user says while a question is open. Returns whether it answers that question.
pub(crate) fn hear(chunk: &str) -> bool {
    let mut open = crate::lock_recovering(&QUESTION);
    let Some(question) = open.as_mut() else { return false };
    if question.heard_at.is_some_and(|at| at.elapsed() > NEW_SENTENCE) {
        question.heard.clear();
    }
    question.heard.push_str(chunk);
    question.heard_at = Some(Instant::now());
    spoken_answer(&question.heard).is_some()
}

/// The buttons on the pill. Returns whether a question was open.
pub(crate) fn answer(yes: bool) -> bool {
    crate::lock_recovering(&QUESTION).as_mut().map(|question| question.answer = Some(yes)).is_some()
}

/// The voice model passes on an answer in other words or another language. It counts only if the user spoke since the question.
pub(crate) fn answer_spoken(yes: bool) -> bool {
    let mut open = crate::lock_recovering(&QUESTION);
    open.as_mut().filter(|question| question.heard_at.is_some()).map(|question| question.answer = Some(yes)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// Asks on another thread, as an act does, and runs `meanwhile` once the question is open.
    fn asked(limit_ms: u64, meanwhile: impl FnOnce()) -> (Option<bool>, u64) {
        let started = Instant::now();
        let asking = std::thread::spawn(move || wait(Duration::from_millis(limit_ms), &|| false));
        std::thread::sleep(Duration::from_millis(80));
        meanwhile();
        (asking.join().unwrap(), started.elapsed().as_millis() as u64)
    }

    #[test]
    fn a_question_takes_a_click_a_spoken_answer_or_the_time_limit() {
        let _guard = crate::lock_recovering(&ONE_AT_A_TIME);
        assert!(!answer(true) && !hear("yes"), "nothing is asked, so nothing is answered");
        assert_eq!(asked(2_000, || assert!(answer(true))).0, Some(true));
        assert_eq!(asked(2_000, || assert!(answer(false))).0, Some(false));
        assert_eq!(asked(300, || {}).0, Some(false), "no answer is a no");
        assert_eq!(asked(5_000, || assert!(hear("Yes"))).0, Some(true));
        let (no, took) = asked(5_000, || assert!(hear("no, not yet")));
        assert!(no == Some(false) && took < 600, "a no counts at once: {took}");
        assert_eq!(asked(1_500, || { hear("Yes"); std::thread::sleep(Duration::from_millis(200)); hear(" but not to him"); }).0, Some(false), "a yes that goes on is not a yes");
        assert_eq!(asked(300, || { hear("what is that?"); }).0, Some(false));
        assert_eq!(wait(Duration::from_secs(5), &|| true), None, "a stop ends the question without an answer");
    }

    #[test]
    fn the_voice_model_can_only_pass_on_an_answer_the_user_spoke() {
        let _guard = crate::lock_recovering(&ONE_AT_A_TIME);
        assert_eq!(asked(300, || assert!(!answer_spoken(true))).0, Some(false));
        assert_eq!(asked(2_000, || { hear("haan bhej do"); assert!(answer_spoken(true)); }).0, Some(true));
    }
}
