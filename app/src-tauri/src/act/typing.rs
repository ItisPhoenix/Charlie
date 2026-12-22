//! Shared typing rules for every act path: typing replaces existing text by default, `state: "append"` keeps it,
//! password fields are refused before any key, and read-back proves the field matches the typed text.

use std::time::{Duration, Instant};

use super::stops::{self, Stop};
use super::Step;

/// Fields longer than this (bytes) are not read back: a long document would make every typing call slow.
pub(crate) const READ_BACK_LIMIT: usize = 200_000;
const READ_BACK_POLL: Duration = Duration::from_millis(10);
const READ_BACK_WAIT: Duration = Duration::from_millis(140);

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

/// Line-ending-insensitive text so browser textareas and Notepad read back like the typed string.
fn normalized(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Pure: the typed text shows up once more than before, so text already in the field cannot pass for it.
pub(crate) fn typed_appeared(before: &str, after: &str, typed: &str) -> bool {
    let (before, after, typed) = (normalized(before), normalized(after), normalized(typed));
    !typed.is_empty() && after.matches(&typed).count() > before.matches(&typed).count()
}

/// Pure: caret positions the last pass added. A line break is one keystroke however the field stores it (\r\n, \n or a lone \r).
pub(crate) fn inserted_keystrokes(before: &str, after: &str) -> usize {
    let count = |s: &str| normalized(s).chars().count();
    count(after).saturating_sub(count(before))
}

/// Pure: read-back proves the step's mode. Replace needs the field to equal the typed text; append needs the typed text to appear on top of what was there.
pub(crate) fn readback_matches(before: &str, after: &str, typed: &str, mode: TypeMode) -> bool {
    match mode {
        TypeMode::Replace => normalized(after) == normalized(typed),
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

/// Shared clear step: a password field refuses before any key, append keeps the text, replace selects all and deletes,
/// falling back to end/Shift+Home selection when select-all left text behind.
pub(crate) fn clear_before_typing(
    mode: TypeMode,
    password_focused: bool,
    stop: &dyn Fn() -> bool,
    send_keys: &mut dyn FnMut(&[&str]) -> Result<(), String>,
    read: &mut dyn FnMut() -> Option<String>,
) -> Result<(), String> {
    if password_focused {
        return Err(stops::refusal(Stop::Password));
    }
    if !mode.is_replace() {
        return Ok(());
    }
    if stop() {
        return Err("stopped".into());
    }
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

/// Polls read-back in short slices and returns as soon as the field matches, instead of waiting out a fixed sleep.
pub(crate) fn read_after_typing(
    before: &str,
    typed: &str,
    mode: TypeMode,
    stop: &dyn Fn() -> bool,
    read: &mut dyn FnMut() -> Option<String>,
) -> Option<String> {
    let started = Instant::now();
    let mut last = None;
    loop {
        if let Some(current) = read() {
            let matched = readback_matches(before, &current, typed, mode);
            last = Some(current);
            if matched {
                return last;
            }
        }
        if stop() || started.elapsed() >= READ_BACK_WAIT {
            return last;
        }
        std::thread::sleep(READ_BACK_POLL);
    }
}

fn append_note(mode: TypeMode, before: &str) -> &'static str {
    if mode == TypeMode::Append && !before.trim().is_empty() {
        " The field already held text; the new text was appended, so check the whole field."
    } else {
        ""
    }
}

/// Shared Drive typing seam: clear for replace (or keep for append), type, poll read-back, verify the mode's exactness,
/// and retry slowly once only when every keystroke landed but the text came out wrong.
pub(crate) fn type_verified(
    text: &str,
    mode: TypeMode,
    password_focused: bool,
    allow_slow_retype: bool,
    stop: &dyn Fn() -> bool,
    send_keys: &mut dyn FnMut(&[&str]) -> Result<(), String>,
    read: &mut dyn FnMut() -> Option<String>,
    send_text: &mut dyn FnMut(&str, bool) -> Result<usize, usize>,
) -> Result<String, String> {
    let count = text.chars().filter(|c| *c != '\r').count();
    clear_before_typing(mode, password_focused, stop, send_keys, read)?;
    let before = read().filter(|value| value.len() <= READ_BACK_LIMIT);
    match send_text(text, false) {
        Ok(_) => {}
        Err(0) => return Err("typing could not start".into()),
        Err(_) => return Ok(format!("Typing stopped partway through {count} characters; check the field before typing again.")),
    }
    let mut after = read_after_typing(before.as_deref().unwrap_or(""), text, mode, stop, read);
    // An address bar completes what was typed to an old address and keeps the added part selected: Enter would go there.
    if mode.is_replace() && after.as_deref().is_some_and(|now| normalized(now).strip_prefix(&normalized(text)).is_some_and(|added| !added.is_empty())) && !stop() {
        send_keys(&["delete"])?;
        after = read_after_typing(before.as_deref().unwrap_or(""), text, mode, stop, read);
    }
    let (Some(before), Some(after)) = (before, after) else {
        return Ok(format!("Typed {count} characters (the field could not be read back, or is too long to check)."));
    };
    let note = append_note(mode, &before);
    if readback_matches(&before, &after, text, mode) {
        return Ok(format!("Typed {count} characters; read back and correct.{note}"));
    }
    if !allow_slow_retype {
        return Ok(format!("Typed {count} characters, but the field did not read back with the exact text (the editor may have changed it); check it before typing again."));
    }
    if inserted_keystrokes(&before, &after) != count {
        return Ok(format!("Typed {count} characters, but the field changed in other ways (perhaps edited by hand), so nothing was retyped; check it before typing again."));
    }
    if count > 40 {
        return Ok(format!("Typed {count} characters; read back and check before typing again."));
    }
    for _ in 0..count {
        send_keys(&["shift", "arrowleft"])?;
    }
    if send_text(text, true).is_err() {
        return Ok("The retype stopped partway; check the field before typing again.".into());
    }
    let retyped = read_after_typing(&before, text, mode, stop, read);
    let note = append_note(mode, &before);
    Ok(if retyped.as_deref().is_some_and(|now| readback_matches(&before, now, text, mode)) {
        format!("Typed {count} characters; the first pass came out wrong, so it was retyped slowly and now reads back correct.{note}")
    } else {
        format!("Typed {count} characters and retyped once slowly, but the field still differs; check it.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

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
                ["shift", "arrowleft"] => {
                    let mut chars: Vec<char> = self.value.chars().collect();
                    if !chars.is_empty() {
                        chars.pop();
                        self.value = chars.into_iter().collect();
                    }
                }
                _ => {}
            }
            Ok(())
        }

        fn read(&self) -> Option<String> {
            Some(self.value.clone())
        }

        fn type_text(&mut self, text: &str, _slow: bool) -> Result<usize, usize> {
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
        let mode = TypeMode::from_state(state);
        let mut send_keys = |keys: &[&str]| field.borrow_mut().key(keys);
        let mut read = || field.borrow().read();
        let mut send_text = |typed: &str, slow: bool| field.borrow_mut().type_text(typed, slow);
        type_verified(text, mode, password, true, &|| false, &mut send_keys, &mut read, &mut send_text)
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
        let mut send = |typed: &str, _slow: bool| {
            *field.borrow_mut() = (format!("{typed}/results?old+search"), true);
            Ok(typed.len())
        };
        let line = type_verified("https://site.test", TypeMode::Replace, false, true, &|| false, &mut keys, &mut read, &mut send).unwrap();
        assert_eq!(field.borrow().0, "https://site.test");
        assert!(line.contains("read back and correct"), "{line}");
    }

    #[test]
    fn append_keeps_existing_text() {
        let field = RefCell::new(FakeField::new("old answer"));
        let line = run(&field, Some("append"), " and more", false).expect("typed");
        assert_eq!(field.borrow().value, "old answer and more");
        assert!(field.borrow().keys.is_empty(), "append never clears: {:?}", field.borrow().keys);
        assert!(line.contains("appended"), "{line}");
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
        let seen = read_after_typing("", "new", TypeMode::Replace, &|| false, &mut read);
        assert_eq!(seen.as_deref(), Some("new"));
        let elapsed = started.elapsed();
        eprintln!("read_after_typing matched in {} ms (fixed sleep was 100 ms)", elapsed.as_millis());
        assert!(elapsed < Duration::from_millis(60), "matched read-back should not wait out a fixed sleep: {elapsed:?}");
    }

    #[test]
    fn type_retries_once_slowly_when_every_keystroke_landed_but_text_was_wrong() {
        let field = RefCell::new(FakeField::new("old"));
        let calls = Cell::new(0);
        let mut send_keys = |keys: &[&str]| field.borrow_mut().key(keys);
        let mut read = || field.borrow().read();
        let mut send_text = |typed: &str, slow: bool| {
            let call = calls.get() + 1;
            calls.set(call);
            if call == 1 {
                field.borrow_mut().type_text("nwe", slow)
            } else {
                field.borrow_mut().type_text(typed, slow)
            }
        };
        let line = type_verified("new", TypeMode::Replace, false, true, &|| false, &mut send_keys, &mut read, &mut send_text).expect("typed");
        assert!(line.contains("retyped slowly and now reads back correct"), "{line}");
    }
}
