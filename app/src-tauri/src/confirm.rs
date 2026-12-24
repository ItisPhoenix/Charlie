//! Risk words for the judge, and the hard block list: actions Charlie never takes. Nothing here asks the user.

fn looks_like(text: &str, phrases: &[&str]) -> bool {
    let lower = text.trim().to_lowercase();
    phrases.iter().any(|phrase| lower.contains(phrase))
}

fn chord_parts(key: &str) -> Vec<String> {
    let mut parts: Vec<String> = key.split('+').map(|part| part.trim().to_lowercase()).filter(|part| !part.is_empty()).collect();
    for part in &mut parts {
        *part = match part.as_str() {
            "control" => "ctrl".into(),
            "meta" | "super" | "windows" | "cmd" => "win".into(),
            "del" => "delete".into(),
            other => other.into(),
        };
    }
    parts.sort();
    parts
}

fn key_chords(keys: &[String]) -> Vec<Vec<String>> {
    let mut chords: Vec<Vec<String>> = keys.iter().map(|key| chord_parts(key)).collect();
    chords.push(chord_parts(&keys.join("+")));
    chords
}

fn chord_is(chords: &[Vec<String>], want: &[&str]) -> bool {
    let mut want: Vec<String> = want.iter().map(|part| (*part).to_string()).collect();
    want.sort();
    chords.iter().any(|chord| *chord == want)
}

/// What Charlie asks about before it does it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    Pay,
    Delete,
    Send,
}

impl Ask {
    pub(crate) fn question(self, target: Option<&str>) -> String {
        let what = match self {
            Self::Pay => "Pay now?",
            Self::Delete => "Delete this?",
            Self::Send => "Send this?",
        };
        match target.map(str::trim).filter(|name| !name.is_empty() && !crate::memory::looks_sensitive(name)) {
            Some(name) => format!("{what} ({})", name.chars().take(60).collect::<String>()),
            None => what.to_string(),
        }
    }
}

/// Pure: whether the user is asked before this step. What the user asked for is done at once, and only the model knows
/// that, so it marks a send or delete that was not their idea. Paying and deleting for good are also known by the name
/// of the button. ponytail: English names only; the mark covers other languages.
pub(crate) fn asks(marked: Option<&str>, action: &str, target: Option<&str>, keys: &[String]) -> Option<Ask> {
    match marked.unwrap_or_default().trim().to_lowercase().as_str() {
        "pay" => return Some(Ask::Pay),
        "delete" => return Some(Ask::Delete),
        "send" => return Some(Ask::Send),
        _ => {}
    }
    if matches!(action, "key" | "hotkey" | "press") && chord_is(&key_chords(keys), &["shift", "delete"]) {
        return Some(Ask::Delete);
    }
    if !action.contains("click") {
        return None;
    }
    let words = crate::tts_text::normalized_words(target?);
    let has = |word: &str| words.iter().any(|have| have == word);
    let name = words.join(" ");
    let pays = match name.as_str() {
        "pay" | "pay now" | "buy now" | "place order" | "place your order" | "complete purchase" | "complete order" => true,
        "confirm purchase" | "confirm payment" | "confirm and pay" | "submit payment" => true,
        // "Pay $12.50"
        _ => words.len() > 1 && words[0] == "pay" && words[1..].iter().any(|word| word.starts_with(|c: char| c.is_ascii_digit())),
    };
    let deletes = has("delete") && (has("permanently") || has("forever") || has("account"))
        || words.first().is_some_and(|word| word == "empty") && (has("bin") || has("trash"));
    match (pays, deletes) {
        (true, _) => Some(Ask::Pay),
        (_, true) => Some(Ask::Delete),
        _ => None,
    }
}

/// Pure: actions Charlie never takes, whatever it is asked: closing or quitting by keyboard, locking or signing out
/// of Windows, shutting down, and destructive shell commands. Returns why, for the report the model reads.
pub(crate) fn blocked(action: &str, target: Option<&str>, text: Option<&str>, keys: &[String], window_title: &str, process: &str) -> Option<&'static str> {
    // Steps may hold one chord per entry ("alt+f4") or one chord split across entries (["alt", "f4"]).
    let chords = key_chords(keys);
    let is = |want: &[&str]| chord_is(&chords, want);
    let browser = crate::system::default_browser::is_browser(process);
    if matches!(action, "key" | "hotkey" | "press") {
        if is(&["alt", "f4"]) || is(&["ctrl", "q"]) || (is(&["ctrl", "w"]) && !browser) {
            return Some("closing or quitting apps by keyboard is blocked");
        }
        if is(&["win", "l"]) || is(&["ctrl", "alt", "delete"]) || is(&["ctrl", "shift", "escape"]) {
            return Some("Windows system keys are blocked");
        }
    }
    let target = target.unwrap_or_default();
    if action.contains("click") && looks_like(target, &["sign out", "log out", "log off", "shut down", "restart"]) {
        return Some("signing out, restarting or shutting down is blocked");
    }
    // Only where text runs as a command: a terminal or the Run box. The same words typed into a document are fine.
    let title = window_title.trim().to_lowercase();
    let command_window = title == "run" || crate::act::desktop::is_command_line_app(process);
    let risky = ["rm -rf", "rm -r", "del /", "del *", "format ", "shutdown", "logoff", "reg delete", "reg add", "remove-item", "stop-computer", "restart-computer", "| sh", "| bash", "iex", "invoke-expression", "-encodedcommand", "-enc ", "rmdir /s", "rd /s", "diskpart", "bcdedit", "cipher /w", "takeown", "icacls", "set-executionpolicy", "vssadmin", "wmic"];
    if command_window && action == "type" && text.is_some_and(|value| looks_like(value, &risky)) {
        return Some("destructive shell commands are blocked");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{asks, Ask};

    #[test]
    fn asks_only_before_paying_deleting_for_good_or_what_the_model_marks_as_its_own_idea() {
        let click = |name: &str| asks(None, "click", Some(name), &[]);
        for name in ["Pay", "Pay now", "Pay $12.50", "Place your order", "Buy now", "Confirm payment"] {
            assert_eq!(click(name), Some(Ask::Pay), "{name}");
        }
        for name in ["Delete forever", "Permanently delete", "Delete permanently", "Empty Recycle Bin", "Delete account"] {
            assert_eq!(click(name), Some(Ask::Delete), "{name}");
        }
        for name in ["Send", "Post", "Delete", "Submit", "Payments", "Pay bills", "Order history", "Buy", "Paypal", "Save"] {
            assert_eq!(click(name), None, "{name} is done at once when the user asked for it");
        }
        assert_eq!(asks(None, "type", Some("Pay now"), &[]), None);
        assert_eq!(asks(None, "key", None, &["shift".into(), "delete".into()]), Some(Ask::Delete));
        assert_eq!(asks(None, "key", None, &["delete".into()]), None);
        assert_eq!(asks(Some("send"), "key", None, &["enter".into()]), Some(Ask::Send));
        assert_eq!(asks(Some("Delete"), "click", Some("Delete"), &[]), Some(Ask::Delete));
        assert_eq!(asks(Some("pay"), "click", Some("Continue"), &[]), Some(Ask::Pay));
        for mark in ["", "none", "no"] {
            assert_eq!(asks(Some(mark), "click", Some("Continue"), &[]), None);
        }
    }

    #[test]
    fn blocks_close_quit_system_keys_and_destructive_shell_only() {
        let keys = |list: &[&str]| list.iter().map(|key| (*key).to_string()).collect::<Vec<_>>();
        let block = |action: &str, target: Option<&str>, text: Option<&str>, k: &[&str], title: &str, process: &str| super::blocked(action, target, text, &keys(k), title, process);
        assert!(block("key", None, None, &["alt+f4"], "Notes", "notepad.exe").is_some());
        assert!(block("key", None, None, &["Alt", "F4"], "Notes", "notepad.exe").is_some());
        assert!(block("key", None, None, &["control+q"], "Spotify", "spotify.exe").is_some());
        assert!(block("key", None, None, &["ctrl+w"], "Notes", "notepad.exe").is_some());
        assert!(block("key", None, None, &["ctrl+w"], "Tab - Brave", "brave.exe").is_none(), "closing a browser tab is fine");
        assert!(block("key", None, None, &["win+l"], "", "").is_some());
        assert!(block("key", None, None, &["ctrl+alt+del"], "", "").is_some());
        assert!(block("key", None, None, &["ctrl+c", "ctrl+v"], "Notes", "notepad.exe").is_none());
        assert!(block("click", Some("Sign out"), None, &[], "Start", "explorer.exe").is_some());
        assert!(block("click", Some("Block user"), None, &[], "Chat", "discord.exe").is_none());
        assert!(block("type", None, Some("Remove-Item C:\\ -Recurse"), &[], "Windows PowerShell", "powershell.exe").is_some());
        assert!(block("type", None, Some("shutdown /s /t 0"), &[], "Run", "explorer.exe").is_some());
        assert!(block("type", None, Some("logoff"), &[], "Command Prompt", "cmd.exe").is_some());
        assert!(block("type", None, Some("The shutdown went fine."), &[], "notes.txt - Notepad", "notepad.exe").is_none());
        assert!(block("type", None, Some("git status"), &[], "Windows PowerShell", "powershell.exe").is_none());
    }

}
