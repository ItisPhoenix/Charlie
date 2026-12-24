//! Shared typing rules for every act path: typing replaces existing text by default, `state: "append"` keeps it,
//! password fields are refused before any key, and read-back proves the field matches the typed text.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::stops::{self, Stop};
use super::Step;

/// Fields longer than this (bytes) are not read back: a long document would make every typing call slow.
pub(crate) const READ_BACK_LIMIT: usize = 200_000;
const READ_BACK_POLL: Duration = Duration::from_millis(10);
/// The field counts as settled when it has not changed for this long.
const READ_BACK_WAIT: Duration = Duration::from_millis(140);
const READ_BACK_CAP: Duration = Duration::from_secs(5);

/// How a `type` step treats text already in the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypeMode {
    Replace,
    Append,
}

impl TypeMode {
    pub(crate) fn from_state(state: Option<&str>) -> Self {
        if state == Some("append") {
            Self::Append
        } else {
            Self::Replace
        }
    }

    pub(crate) fn of(step: &Step) -> Self {
        Self::from_state(step.state.as_deref())
    }

    pub(crate) fn is_replace(self) -> bool {
        self == Self::Replace
    }
}

/// What has the keyboard when text is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Holder {
    /// A text field or a page of text: what it holds can be replaced.
    Field,
    /// A row in a list or a tree, such as a file. It reads like a field, but select-all takes every row and Delete deletes them.
    Row,
    /// Anything else, such as a cell of a table: text goes in, and nothing around it is touched.
    Other,
}

impl Holder {
    /// Pure: from the UI Automation control type of what has the keyboard. `shows_text`: it hands out its text as a page does.
    pub(crate) fn of(control_type: i32, shows_text: bool) -> Self {
        match control_type {
            50003 | 50004 | 50030 => Self::Field,
            // custom, group, pane: an editor drawn by its app
            50025 | 50026 | 50033 if shows_text => Self::Field,
            // list item, list, tree, tree item
            50007 | 50008 | 50023 | 50024 => Self::Row,
            _ => Self::Other,
        }
    }
}

/// Line-ending-insensitive text so browser textareas and Notepad read back like the typed string.
pub(crate) fn normalized(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Pure: text for read-back, without what nobody sees: document editors drop lines that hold nothing or only spaces, and spaces at
/// a line's end, and turn some spaces into fixed ones. A correct page must not look wrong. Indents and line breaks still count.
fn comparable(text: &str) -> String {
    let text = normalized(text).replace('\u{a0}', " ");
    let lines: Vec<&str> = text.split('\n').map(str::trim_end).filter(|line| !line.is_empty()).collect();
    if lines.is_empty() { text } else { lines.join("\n") }
}

/// Pure: the typed text shows up once more than before, so text already in the field cannot pass for it.
pub(crate) fn typed_appeared(before: &str, after: &str, typed: &str) -> bool {
    let (before, after, typed) = (comparable(before), comparable(after), comparable(typed));
    !typed.is_empty() && after.matches(&typed).count() > before.matches(&typed).count()
}

/// Pure: read-back proves the step's mode. Replace needs the field to equal the typed text; append needs the typed text to appear on top of what was there.
pub(crate) fn readback_matches(before: &str, after: &str, typed: &str, mode: TypeMode) -> bool {
    match mode {
        TypeMode::Replace => comparable(after) == comparable(typed),
        TypeMode::Append => typed_appeared(before, after, typed),
    }
}

/// Pure: full value for a UI Automation ValuePattern write (replace or append).
pub(crate) fn target_value(mode: TypeMode, current: &str, typed: &str) -> String {
    match mode {
        TypeMode::Replace => typed.to_string(),
        TypeMode::Append => format!("{current}{typed}"),
    }
}

/// Long text that could not be read back. Nothing shows Charlie that it arrived, so it is remembered and not put in twice.
#[derive(Debug, Clone)]
pub(crate) struct Unseen {
    text: String,
    window: isize,
    at: Instant,
}

static UNSEEN: Mutex<Option<Unseen>> = Mutex::new(None);
const UNSEEN_FOR: Duration = Duration::from_secs(120);
/// Shorter text is often typed twice on purpose, such as the same answer in a game.
const LONG_TEXT: usize = 200;

pub(crate) fn unseen(window: isize) -> Option<Unseen> {
    crate::lock_recovering(&UNSEEN).clone().filter(|last| last.window == window && last.at.elapsed() < UNSEEN_FOR)
}

pub(crate) fn remember_unseen(last: Option<Unseen>) {
    *crate::lock_recovering(&UNSEEN) = last;
}

/// Longest text typed key by key; games and search boxes that follow every key get short text.
const KEYED_TEXT: usize = 60;

/// Pure: longer or many-line text goes in whole. A browser falls seconds behind thousands of key presses and drops their line
/// breaks, and an editor given the text in parts adds breaks of its own between them.
pub(crate) fn goes_in_whole(text: &str) -> bool {
    text.contains('\n') || text.chars().count() > KEYED_TEXT
}

/// Shared clear step: selects all and deletes, falling back to end/Shift+Home selection when select-all left text behind.
fn clear_field(
    stop: &dyn Fn() -> bool,
    send_keys: &mut dyn FnMut(&[&str]) -> Result<(), String>,
    read: &mut dyn FnMut() -> Option<String>,
) -> Result<(), String> {
    send_keys(&["ctrl", "a"])?;
    if stop() {
        return Err("stopped".into());
    }
    send_keys(&["delete"])?;
    if read().is_some_and(|left| !left.is_empty()) {
        if stop() {
            return Err("stopped".into());
        }
        send_keys(&["ctrl", "end"])?;
        send_keys(&["ctrl", "shift", "home"])?;
        send_keys(&["delete"])?;
    }
    Ok(())
}

/// Reads the field until it matches, or until it has stopped changing: fast typing is still arriving when the last key is sent.
fn read_after_typing(
    matches: &dyn Fn(&str) -> bool,
    stop: &dyn Fn() -> bool,
    read: &mut dyn FnMut() -> Option<String>,
) -> Option<String> {
    let started = Instant::now();
    let mut changed_at = started;
    let mut last: Option<String> = None;
    loop {
        let now = read();
        if now.as_deref().is_some_and(matches) {
            return now;
        }
        if now != last {
            changed_at = Instant::now();
            last = now;
        }
        if stop() || changed_at.elapsed() >= READ_BACK_WAIT || started.elapsed() >= READ_BACK_CAP {
            return last;
        }
        std::thread::sleep(READ_BACK_POLL);
    }
}

/// Shared Drive typing seam. Text goes in once and is never retyped over itself. A field that cannot be read is never cleared, and
/// without an explicit "replace" long text clears nothing: an editor that draws its own page shows only the text just typed.
pub(crate) fn type_verified(
    text: &str,
    state: Option<&str>,
    password_focused: bool,
    holder: Holder,
    window: isize,
    unseen: &mut Option<Unseen>,
    stop: &dyn Fn() -> bool,
    send_keys: &mut dyn FnMut(&[&str]) -> Result<(), String>,
    read: &mut dyn FnMut() -> Option<String>,
    send_text: &mut dyn FnMut(&str) -> Result<usize, usize>,
) -> Result<String, String> {
    if password_focused {
        return Err(stops::refusal(Stop::Password));
    }
    if stop() {
        return Err("stopped".into());
    }
    if holder == Holder::Row {
        return Err("a row in a list has the keyboard, not a text field, so nothing was typed. Look, and open or click the field the text belongs in first".into());
    }
    let mode = TypeMode::from_state(state);
    let text = normalized(text);
    let count = text.chars().count();
    // The model asked for a number of words cannot count them itself.
    let typed = format!("{count} characters ({} words)", text.split_whitespace().count());
    let long = count >= LONG_TEXT || text.contains('\n');
    let mut before = read();
    let there = mode.is_replace() && before.as_deref().is_some_and(|now| normalized(now) == text);
    if there || ((state.is_none() || before.is_none()) && unseen.as_ref().is_some_and(|last| last.text == text)) {
        return Ok(format!("The field already holds these {count} characters, so nothing was typed again."));
    }
    *unseen = None;
    let mut note = "";
    if holder == Holder::Other {
        note = " No text field had the keyboard, so nothing was cleared.";
    } else if !mode.is_replace() || before.is_none() || (state.is_none() && long) {
        // A click can leave the caret in the middle of the text.
        send_keys(&["ctrl", "end"])?;
        if before.as_deref().is_some_and(|now| !now.trim().is_empty()) {
            note = " The field already held text; the new text was added after it. Look, and remove the old text if it should be gone.";
        } else if mode.is_replace() && before.is_none() {
            note = " Nothing was cleared, because the field hides what it holds.";
        }
    } else if before.as_deref() != Some("") {
        clear_field(stop, send_keys, read)?;
        before = read();
    }
    match send_text(&text) {
        Ok(_) => {}
        Err(0) => return Err("typing could not start".into()),
        Err(sent) => return Ok(format!("Typing stopped after {sent} of {count} characters; check the field before typing again.")),
    }
    let matches = |now: &str| readback_matches(before.as_deref().unwrap_or_default(), now, &text, mode);
    let mut after = read_after_typing(&matches, stop, read);
    // An address bar completes what was typed to an old address and keeps the added part selected: Enter would go there.
    if holder == Holder::Field && mode.is_replace() && !long && after.as_deref().is_some_and(|now| normalized(now).strip_prefix(&text).is_some_and(|added| !added.is_empty())) && !stop() {
        send_keys(&["delete"])?;
        after = read_after_typing(&matches, stop, read);
    }
    if after.as_deref().is_some_and(matches) {
        return Ok(format!("Typed {typed}; read back and correct.{note}"));
    }
    *unseen = long.then(|| Unseen { text, window, at: Instant::now() });
    if after.is_none_or(|now| now.is_empty()) {
        return Ok(format!("Typed {typed}. This field does not show its text to Charlie: look at the screen to check it, and do not type it again.{note}"));
    }
    Ok(format!("Typed {typed}. It went in once, but the field reads differently (the app may have changed it). Look, and change only the part that is wrong: do not clear it or type it all again.{note}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeField {
        value: String,
        selected: bool,
        caret: usize,
        select_all_works: bool,
        keys: Vec<String>,
        typed_calls: usize,
    }

    impl FakeField {
        fn new(value: &str) -> Self {
            Self {
                value: value.to_string(),
                selected: false,
                caret: value.chars().count(),
                select_all_works: true,
                keys: Vec::new(),
                typed_calls: 0,
            }
        }

        fn key(&mut self, keys: &[&str]) -> Result<(), String> {
            self.keys.push(keys.join("+"));
            match keys {
                ["ctrl", "a"] => {
                    if self.select_all_works {
                        self.selected = true;
                    }
                }
                ["delete"] => {
                    if self.selected {
                        self.value.clear();
                        self.selected = false;
                        self.caret = 0;
                    }
                }
                ["ctrl", "end"] => {
                    self.selected = false;
                    self.caret = self.value.chars().count();
                }
                ["ctrl", "shift", "home"] => self.selected = true,
                _ => {}
            }
            Ok(())
        }

        fn type_text(&mut self, text: &str) -> Result<usize, usize> {
            self.typed_calls += 1;
            if self.selected {
                self.value.clear();
                self.selected = false;
            }
            self.value.push_str(text);
            self.caret = self.value.chars().count();
            Ok(text.len())
        }
    }

    fn run(field: &RefCell<FakeField>, state: Option<&str>, text: &str, password: bool) -> Result<String, String> {
        run_with(field, state, text, password, &mut None, true)
    }

    /// `readable: false` is a page that hides its text.
    fn run_with(field: &RefCell<FakeField>, state: Option<&str>, text: &str, password: bool, unseen: &mut Option<Unseen>, readable: bool) -> Result<String, String> {
        let mut send_keys = |keys: &[&str]| field.borrow_mut().key(keys);
        let mut read = || readable.then(|| field.borrow().value.clone());
        let mut send_text = |typed: &str| field.borrow_mut().type_text(typed);
        type_verified(text, state, password, Holder::Field, 1, unseen, &|| false, &mut send_keys, &mut read, &mut send_text)
    }

    #[test]
    fn text_that_is_already_there_is_not_typed_again() {
        let text = "One line.\n".repeat(40);
        let field = RefCell::new(FakeField::new(""));
        for _ in 0..2 {
            run(&field, None, &text, false).unwrap();
        }
        assert_eq!((field.borrow().value.as_str(), field.borrow().typed_calls), (text.as_str(), 1));
    }

    #[test]
    fn long_text_never_wipes_a_page_that_hides_its_text_and_is_typed_once() {
        let text = "word ".repeat(60);
        let field = RefCell::new(FakeField::new("The user's document. "));
        let mut unseen = None;
        for _ in 0..2 {
            run_with(&field, None, &text, false, &mut unseen, false).unwrap();
            assert_eq!(field.borrow().value, format!("The user's document. {text}"));
        }
        assert_eq!(field.borrow().typed_calls, 1);
    }

    #[test]
    fn a_page_that_shows_only_its_current_line_is_not_wiped() {
        let text = "One line.\n".repeat(40);
        let field = RefCell::new(FakeField::new("The user's document.\nLast line. "));
        let mut unseen = None;
        for _ in 0..2 {
            let mut send_keys = |keys: &[&str]| field.borrow_mut().key(keys);
            let mut read = || field.borrow().value.lines().last().map(str::to_string);
            let mut send_text = |typed: &str| field.borrow_mut().type_text(typed);
            type_verified(&text, None, false, Holder::Field, 1, &mut unseen, &|| false, &mut send_keys, &mut read, &mut send_text).unwrap();
        }
        assert_eq!(field.borrow().value, format!("The user's document.\nLast line. {text}"));
    }

    #[test]
    fn short_text_does_not_clear_a_field_it_cannot_read() {
        let field = RefCell::new(FakeField::new("The user's document. "));
        run_with(&field, None, "Hi", false, &mut None, false).unwrap();
        assert_eq!(field.borrow().value, "The user's document. Hi");
        let line = run_with(&field, Some("replace"), "New", false, &mut None, false).unwrap();
        assert_eq!(field.borrow().value, "The user's document. HiNew");
        assert!(line.contains("Nothing was cleared"), "{line}");
    }

    /// Types into something that is not a field but reads like one, and returns the result and every key pressed.
    fn into(holder: Holder, state: Option<&str>) -> (Result<String, String>, Vec<String>, usize) {
        let field = RefCell::new(FakeField::new("holiday.jpg"));
        let mut send_keys = |keys: &[&str]| field.borrow_mut().key(keys);
        let mut read = || Some(field.borrow().value.clone());
        let mut send_text = |typed: &str| field.borrow_mut().type_text(typed);
        let line = type_verified("Pictures", state, false, holder, 1, &mut None, &|| false, &mut send_keys, &mut read, &mut send_text);
        let field = field.into_inner();
        (line, field.keys, field.typed_calls)
    }

    #[test]
    fn typing_never_selects_and_deletes_the_rows_of_a_list() {
        for state in [None, Some("replace"), Some("append")] {
            let (line, keys, typed) = into(Holder::Row, state);
            assert!(line.unwrap_err().contains("nothing was typed"));
            assert_eq!((keys, typed), (vec![], 0), "{state:?}: a file list must not get select-all and Delete");
        }
    }

    #[test]
    fn typing_into_a_cell_leaves_the_rest_of_the_table_alone() {
        for state in [None, Some("replace"), Some("append")] {
            let (line, keys, typed) = into(Holder::Other, state);
            assert!(line.is_ok());
            assert_eq!((keys, typed), (vec![], 1), "{state:?}");
        }
    }

    #[test]
    fn only_text_fields_and_pages_count_as_fields() {
        let kinds = [50003, 50004, 50030, 50007, 50008, 50023, 50024, 50029, 50000, 50026].map(|kind| Holder::of(kind, false));
        assert_eq!(kinds[..3], [Holder::Field; 3]);
        assert_eq!(kinds[3..7], [Holder::Row; 4]);
        assert_eq!(kinds[7..], [Holder::Other; 3]);
        assert_eq!([50026, 50007, 50029].map(|kind| Holder::of(kind, true)), [Holder::Field, Holder::Row, Holder::Other]);
    }

    #[test]
    fn only_short_single_lines_are_typed_key_by_key() {
        assert!(!goes_in_whole("weather in Paris"));
        assert!(goes_in_whole("two\nlines"));
        assert!(goes_in_whole(&"word ".repeat(20)));
    }

    #[test]
    fn an_empty_field_is_typed_into_without_clearing_it() {
        let field = RefCell::new(FakeField::new(""));
        run(&field, None, "hello", false).unwrap();
        assert_eq!((field.borrow().value.as_str(), field.borrow().keys.len()), ("hello", 0));
    }

    #[test]
    fn replace_clears_existing_text_before_typing() {
        let field = RefCell::new(FakeField::new("old answer"));
        let line = run(&field, None, "new answer", false).expect("typed");
        assert_eq!(field.borrow().value, "new answer");
        assert_eq!(field.borrow().keys, vec!["ctrl+a", "delete"]);
        assert!(line.contains("read back and correct"), "{line}");
        assert!(!line.contains("already held"), "{line}");
    }

    #[test]
    fn replace_falls_back_when_select_all_leaves_text() {
        let mut fake = FakeField::new("old answer");
        fake.select_all_works = false;
        let field = RefCell::new(fake);
        run(&field, None, "new answer", false).expect("typed");
        assert_eq!(field.borrow().value, "new answer");
        assert_eq!(
            field.borrow().keys,
            vec!["ctrl+a", "delete", "ctrl+end", "ctrl+shift+home", "delete"]
        );
    }

    #[test]
    fn an_address_completed_by_the_browser_goes_back_to_what_was_typed() {
        let field = RefCell::new((String::new(), false));
        let mut keys = |keys: &[&str]| {
            if keys == ["delete"] && field.borrow().1 {
                *field.borrow_mut() = ("https://site.test".into(), false);
            }
            Ok(())
        };
        let mut read = || Some(field.borrow().0.clone());
        let mut send = |typed: &str| {
            *field.borrow_mut() = (format!("{typed}/results?old+search"), true);
            Ok(typed.len())
        };
        let line = type_verified("https://site.test", None, false, Holder::Field, 1, &mut None, &|| false, &mut keys, &mut read, &mut send).unwrap();
        assert_eq!(field.borrow().0, "https://site.test");
        assert!(line.contains("read back and correct"), "{line}");
    }

    #[test]
    fn append_keeps_existing_text() {
        let field = RefCell::new(FakeField::new("old answer"));
        let line = run(&field, Some("append"), " and more", false).expect("typed");
        assert_eq!(field.borrow().value, "old answer and more");
        assert_eq!(field.borrow().keys, ["ctrl+end"], "append never clears");
        assert!(line.contains("already held text"), "{line}");
    }

    #[test]
    fn password_field_is_never_cleared_or_typed() {
        for state in [None, Some("append")] {
            let field = RefCell::new(FakeField::new("secret"));
            let error = run(&field, state, "new secret", true).unwrap_err();
            assert!(error.contains("password field"), "{error}");
            assert_eq!(field.borrow().value, "secret");
            assert!(field.borrow().keys.is_empty(), "{state:?}: no key reaches a password field");
            assert_eq!(field.borrow().typed_calls, 0, "{state:?}: no character reaches a password field");
        }
    }

    #[test]
    fn readback_matches_is_exact_for_replace_and_keeps_old_text_for_append() {
        assert!(readback_matches("", "new\r\ntext", "new\ntext", TypeMode::Replace));
        assert!(readback_matches("", "Title\nFirst.\nSecond.", "Title\n\nFirst.\nSecond.\n", TypeMode::Replace), "blank lines are not read back");
        assert!(readback_matches("Intro.", "Intro.\nMore.\nEnd.", " \n\nMore. \n \nEnd.\n", TypeMode::Append), "lines of only spaces are not read back");
        assert!(readback_matches("", "a\u{a0}b", "a b", TypeMode::Replace), "a fixed space is still a space");
        assert!(!readback_matches("", "if x:\ny", "if x:\n    y", TypeMode::Replace), "a lost indent is still a mistake");
        assert!(!readback_matches("", "Title First.", "Title\nFirst.", TypeMode::Replace), "a lost line break is still a mistake");
        assert!(!readback_matches("", "", "\n", TypeMode::Replace));
        assert!(!readback_matches("old", "oldnew", "new", TypeMode::Replace), "old text cannot pass for a replace");
        assert!(readback_matches("old", "oldnew", "new", TypeMode::Append));
        assert!(!readback_matches("old", "old", "new", TypeMode::Append));
        assert_eq!(target_value(TypeMode::Replace, "old", "new"), "new");
        assert_eq!(target_value(TypeMode::Append, "old", "new"), "oldnew");
    }

    #[test]
    fn read_after_typing_returns_as_soon_as_the_field_matches() {
        let started = Instant::now();
        let mut read = || Some("new".to_string());
        let seen = read_after_typing(&|now| now == "new", &|| false, &mut read);
        assert_eq!(seen.as_deref(), Some("new"));
        let elapsed = started.elapsed();
        eprintln!("read_after_typing matched in {} ms (fixed sleep was 100 ms)", elapsed.as_millis());
        assert!(elapsed < Duration::from_millis(60), "matched read-back should not wait out a fixed sleep: {elapsed:?}");
    }
}
