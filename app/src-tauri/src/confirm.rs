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

/// Pure: model-issued reload or close-tab of a document that recently received input is refused to protect unsaved work.
pub(crate) fn work_preservation(action: &str, keys: &[String], recent_document_activity: bool) -> Option<&'static str> {
    if !recent_document_activity || !matches!(action, "key" | "press" | "hotkey") {
        return None;
    }
    let chords = key_chords(keys);
    let reload = chord_is(&chords, &["ctrl", "r"]) || chord_is(&chords, &["ctrl", "shift", "r"]) || chord_is(&chords, &["f5"]);
    let close_tab = chord_is(&chords, &["ctrl", "w"]);
    (reload || close_tab).then_some("reloading would lose the user's work - undo or try another way")
}

/// Pure: actions Charlie never takes, whatever it is asked: closing or quitting by keyboard, locking or signing out
/// of Windows, shutting down, and destructive shell commands. Returns why, for the report the model reads.
pub(crate) fn blocked(action: &str, target: Option<&str>, text: Option<&str>, keys: &[String], window_title: &str, process: &str) -> Option<&'static str> {
    // Steps may hold one chord per entry ("alt+f4") or one chord split across entries (["alt", "f4"]).
    let chords = key_chords(keys);
    let is = |want: &[&str]| chord_is(&chords, want);
    let browser = ["chrome", "msedge", "brave", "firefox", "opera", "vivaldi", "arc"].iter().any(|name| process.to_lowercase().contains(name));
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
    let process = process.to_lowercase();
    let command_window = title == "run"
        || ["powershell", "pwsh", "cmd", "windowsterminal", "conhost", "openconsole", "bash", "wsl"].iter().any(|name| process.trim_end_matches(".exe") == *name);
    let risky = ["rm -rf", "rm -r", "del /", "del *", "format ", "shutdown", "logoff", "reg delete", "reg add", "remove-item", "stop-computer", "restart-computer", "| sh", "| bash", "iex", "invoke-expression", "-encodedcommand", "-enc ", "rmdir /s", "rd /s", "diskpart", "bcdedit", "cipher /w", "takeown", "icacls", "set-executionpolicy", "vssadmin", "wmic"];
    if command_window && action == "type" && text.is_some_and(|value| looks_like(value, &risky)) {
        return Some("destructive shell commands are blocked");
    }
    None
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn reload_and_close_tab_are_refused_when_the_document_recently_received_input() {
        let keys = |list: &[&str]| list.iter().map(|key| (*key).to_string()).collect::<Vec<_>>();
        let check = |action: &str, list: &[&str], recent: bool| super::work_preservation(action, &keys(list), recent);
        assert_eq!(check("key", &["ctrl", "r"], true), Some("reloading would lose the user's work - undo or try another way"));
        assert_eq!(check("key", &["F5"], true), Some("reloading would lose the user's work - undo or try another way"));
        assert_eq!(check("key", &["control", "shift", "r"], true), Some("reloading would lose the user's work - undo or try another way"));
        assert_eq!(check("press", &["ctrl", "w"], true), Some("reloading would lose the user's work - undo or try another way"));
        assert_eq!(check("key", &["ctrl", "r"], false), None);
        assert_eq!(check("key", &["ctrl", "s"], true), None);
        assert_eq!(check("click", &["ctrl", "r"], true), None);
    }

}
