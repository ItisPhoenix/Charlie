//! Spoken or typed explicit commands resolved locally by the fast lane before any model call.

use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LocalCommand {
    Open(String),
    Click(String),
}

impl LocalCommand {
    /// A canonical phrase the guarded fast lane can execute (used by the Realtime early-action lane).
    pub(crate) fn phrase(&self) -> String {
        match self {
            LocalCommand::Open(name) => format!("open {name}"),
            LocalCommand::Click(target) => format!("click {target}"),
        }
    }
}

fn strip_suffix(text: &str) -> &str {
    text.trim().trim_end_matches(['.', '!', '?'])
}

fn command_rest<'a>(text: &'a str, verb: &str) -> Option<&'a str> {
    if text.len() <= verb.len() || !text[..verb.len()].eq_ignore_ascii_case(verb) {
        return None;
    }
    let rest = &text[verb.len()..];
    rest.chars().next().filter(|c| c.is_whitespace()).map(|_| rest.trim())
}

fn strip_lead<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let trimmed = text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';'));
    if trimmed.len() > prefix.len() && trimmed[..prefix.len()].eq_ignore_ascii_case(prefix) {
        let rest = &trimmed[prefix.len()..];
        if rest.chars().next().is_some_and(|c| c.is_whitespace() || matches!(c, ',' | ';')) {
            return Some(rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';')));
        }
    }
    None
}

/// Removes polite lead-ins such as "Charlie, please ..." without touching the target's case.
fn strip_politeness(mut text: &str) -> &str {
    const PREFIXES: [&str; 9] = ["hey charlie", "hi charlie", "charlie", "please", "can you", "could you", "would you", "will you", "go ahead and"];
    loop {
        let mut changed = false;
        for prefix in PREFIXES {
            if let Some(rest) = strip_lead(text, prefix) {
                text = rest;
                changed = true;
                break;
            }
        }
        if !changed {
            return text;
        }
    }
}

fn strip_prefix_once<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if text.len() > prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return Some(&text[prefix.len()..]);
    }
    None
}

/// Turns "the Save button, please" into "Save" so exact UIA names and the semantic reranker see the target itself.
fn clean_target(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    loop {
        let before = text.clone();
        text = text.trim().trim_matches(|c| c == '"' || c == '\'').trim_end_matches(['.', '!', '?', ',']).trim().to_string();
        for suffix in [" for me", " please", " now"] {
            let lower = text.to_ascii_lowercase();
            if lower.ends_with(suffix) {
                text.truncate(text.len() - suffix.len());
                text = text.trim().to_string();
            }
        }
        let lower = text.to_ascii_lowercase();
        for prefix in ["the ", "a ", "an ", "on ", "the button ", "the link ", "the tab ", "button ", "link ", "tab "] {
            if let Some(rest) = strip_prefix_once(&lower, prefix) {
                text = text[text.len() - rest.len()..].trim().to_string();
                break;
            }
        }
        let lower = text.to_ascii_lowercase();
        for suffix in [" button", " link", " tab", " menu item", " option", " icon", " control", " field", " folder", " app"] {
            if lower.ends_with(suffix) && text.len() > suffix.len() {
                text.truncate(text.len() - suffix.len());
                text = text.trim().to_string();
                break;
            }
        }
        if text == before {
            return text;
        }
    }
}

fn usable_target(target: &str) -> bool {
    !matches!(target.to_ascii_lowercase().as_str(), "" | "the" | "a" | "an" | "on" | "this" | "that" | "it" | "button" | "link" | "tab")
}

/// Parses one explicit, single-step local command. Anything else returns None and goes to the Brain/Live.
pub(crate) fn parse_command(text: &str) -> Option<LocalCommand> {
    let request = strip_suffix(strip_politeness(text.trim()));
    if request.is_empty() {
        return None;
    }
    if let Some(rest) = command_rest(request, "open") {
        let target = clean_target(rest);
        if !usable_target(&target) || target.chars().count() > 80 {
            return None;
        }
        return Some(LocalCommand::Open(target));
    }
    for verb in ["click", "tap", "press"] {
        if let Some(rest) = command_rest(request, verb) {
            let target = clean_target(rest);
            if usable_target(&target) && target.chars().count() <= 120 {
                return Some(LocalCommand::Click(target));
            }
        }
    }
    None
}

fn open_known_folder(name: &str) -> Option<String> {
    let (folder, label) = match name.trim().to_ascii_lowercase().as_str() {
        "downloads" | "download" => ("Downloads", "Downloads"),
        "documents" | "document" => ("Documents", "Documents"),
        "desktop" => ("Desktop", "Desktop"),
        "pictures" | "photos" => ("Pictures", "Pictures"),
        "music" => ("Music", "Music"),
        "videos" | "video" => ("Videos", "Videos"),
        _ => return None,
    };
    let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from)?;
    let path = home.join(folder);
    if !path.is_dir() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("explorer.exe").arg(&path).creation_flags(CREATE_NO_WINDOW).spawn().ok()?;
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        return None;
    }
    Some(format!("Opened {label}."))
}

/// Pure: local quick commands only act in Drive mode and never for targets that need a confirmation.
pub(crate) fn may_run_locally(mode: crate::behavior::ControlMode, target: Option<&str>) -> bool {
    mode == crate::behavior::ControlMode::Drive && target.is_none_or(|name| crate::confirm::classify("click", Some(name), None, &[], "", "").is_none())
}

fn run_command(command: LocalCommand, mode: crate::behavior::ControlMode, started: Instant) -> Option<String> {
    match command {
        LocalCommand::Open(target) => {
            if !may_run_locally(mode, None) {
                return None;
            }
            let opened = open_known_folder(&target).or_else(|| crate::act::open_app(&target).ok());
            eprintln!("charlie local: open {:?} {} in {} ms", target, if opened.is_some() { "done" } else { "escalated" }, started.elapsed().as_millis());
            opened
        }
        LocalCommand::Click(target) => {
            if crate::act::is_acting() {
                eprintln!("charlie local: click {target:?} escalated (another action is running) in {} ms", started.elapsed().as_millis());
                return None;
            }
            let result = crate::fast_lane::execute_checked("auto", &target, |name| {
                may_run_locally(mode, Some(name)) && crate::act::local_click_allowed(name)
            })
            .ok()?;
            let elapsed = started.elapsed().as_millis();
            if !result.clicked {
                eprintln!("charlie local: click {target:?} escalated ({}) in {elapsed} ms", result.reason);
                return None;
            }
            let label = result.candidate.clone().unwrap_or_else(|| target.clone());
            eprintln!(
                "charlie local: click {label:?} ({:.2}, {}, {}, {}) in {elapsed} ms",
                result.confidence,
                result.scorer,
                result.reason,
                if result.verified { "verified" } else { "unverified" }
            );
            Some(format!("Clicked {label}."))
        }
    }
}

/// Runs one explicit local command without a model, or returns None so the Brain or Live handles it.
pub(crate) fn try_run(text: &str) -> Option<String> {
    let started = Instant::now();
    let command = parse_command(text)?;
    run_command(command, crate::behavior::load().mode, started)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::behavior::ControlMode;

    #[test]
    fn local_commands_only_run_in_drive_and_skip_actions_needing_confirmation() {
        assert!(may_run_locally(ControlMode::Drive, None));
        assert!(may_run_locally(ControlMode::Drive, Some("Save")));
        assert!(!may_run_locally(ControlMode::Drive, Some("Pay now")));
        assert!(!may_run_locally(ControlMode::Drive, Some("Delete")));
        assert!(!may_run_locally(ControlMode::Background, None));
        assert!(!may_run_locally(ControlMode::DryRun, None));
        assert!(!may_run_locally(ControlMode::Guide, None));
    }

    #[test]
    fn explicit_click_and_open_phrases_parse_without_grabbing_questions() {
        assert_eq!(parse_command("click Save"), Some(LocalCommand::Click("Save".into())));
        assert_eq!(parse_command("Please click the Save button."), Some(LocalCommand::Click("Save".into())));
        assert_eq!(parse_command("Charlie, can you tap on the Cancel link now?"), Some(LocalCommand::Click("Cancel".into())));
        assert_eq!(parse_command("press the Download button, please"), Some(LocalCommand::Click("Download".into())));
        assert_eq!(parse_command("Hey Charlie, open the Downloads folder!"), Some(LocalCommand::Open("Downloads".into())));
        assert_eq!(parse_command("open Notepad"), Some(LocalCommand::Open("Notepad".into())));
        for question in ["what is on my screen?", "how do I click Save?", "save this file", "click", "click the"] {
            assert_eq!(parse_command(question), None, "{question:?}");
        }
    }

    #[test]
    fn cleaned_targets_drop_role_words_but_keep_exact_names() {
        assert_eq!(clean_target("the \"Save as\" button"), "Save as");
        assert_eq!(clean_target("button Save"), "Save");
        assert_eq!(clean_target("the Settings link"), "Settings");
    }
}
