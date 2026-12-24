//! Early acting lane: parses the running speech transcript into clear local steps and
//! dispatches each completed clause once while the user keeps talking.

use super::continuous::{describes_typing, refers_back};
use super::speech::{self, NameMatch, StreamItem};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Splits a spoken request into clear local commands for immediate execution while the user is still talking.
#[cfg(test)]
pub(super) fn fast_spoken_steps(text: &str, settled: bool) -> Vec<Value> {
    fast_spoken_steps_for(text, settled, false, &[])
}

#[cfg(test)]
pub(super) fn fast_spoken_steps_for(
    text: &str,
    settled: bool,
    is_browser: bool,
    items: &[StreamItem],
) -> Vec<Value> {
    fast_spoken_clauses(text, settled, is_browser, items)
        .into_iter()
        .map(|(_, step)| step)
        .collect()
}

/// Completed clauses parsed into local steps, each with a stable key so one clause runs once.
pub(super) fn fast_spoken_clauses(
    text: &str,
    settled: bool,
    is_browser: bool,
    items: &[StreamItem],
) -> Vec<(String, Value)> {
    let mut steps = Vec::new();
    for (raw, complete) in split_clauses(text, settled) {
        if !complete {
            continue;
        }
        let clause = strip_filler(raw.trim());
        if clause.is_empty() {
            continue;
        }
        let key = clause.to_ascii_lowercase();
        if let Some(search) = page_search_steps(clause, items) {
            steps.extend(search.into_iter().enumerate().map(|(index, step)| (format!("{key}#{index}"), step)));
            continue;
        }
        let Some(value) = spoken_step_for(clause, settled, is_browser, items) else {
            continue;
        };
        if !stream_step_allowed(&value) {
            continue;
        }
        steps.push((key, value));
    }
    steps
}

/// Verbs an unquoted comma may introduce, so "open YouTube, play the video" splits but
/// "type hello, world" stays one clause.
const IMPERATIVE_WORDS: [&str; 34] = [
    "back", "check", "click", "close", "copy", "find", "focus", "go", "launch", "maximize", "minimize",
    "mute", "next", "open", "paste", "pause", "play", "press", "refresh", "reload", "save",
    "scroll", "search", "select", "snap", "start", "stop", "switch", "tap", "turn", "type", "unmute",
    "volume", "write",
];

fn starts_imperative(text: &str) -> bool {
    let first = text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    IMPERATIVE_WORDS.contains(&first.as_str())
}

/// One clause as a local step, or None when it is partial, ambiguous or not a clear command.
fn spoken_step_for(
    clause: &str,
    settled: bool,
    is_browser: bool,
    items: &[StreamItem],
) -> Option<Value> {
    let lower = clause.to_ascii_lowercase();
    if let Some(rest) = verb_rest(clause, &lower, "open")
        .or_else(|| verb_rest(clause, &lower, "launch"))
        .or_else(|| verb_rest(clause, &lower, "start"))
    {
        let app = clean_label(rest);
        if app.is_empty() || app.chars().count() > 60 {
            return None;
        }
        // A visible control with that name is clicked; otherwise the app still opens as before.
        if !items.is_empty() {
            if let Some(step) = click_named(items, &app, None) {
                return Some(step);
            }
        }
        return Some(json!({ "action": "open", "app": app }));
    }
    if let Some(rest) = verb_rest(clause, &lower, "type") {
        if let Some((value, field)) = split_type_into(rest) {
            if !settled {
                return None;
            }
            let value = value
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .trim_end_matches(['.', '!', '?'])
                .trim();
            let field = clean_label(field);
            if value.is_empty() || field.is_empty() {
                return None;
            }
            return match speech::resolve_item(items, &field, Some(&["edit", "combobox"])) {
                NameMatch::Unique(id) => {
                    let name = speech::item_name(items, id)?;
                    Some(json!({ "action": "type", "id": id, "name": name, "text": value }))
                }
                _ => None,
            };
        }
        if !settled {
            return None;
        }
        let value = rest.trim().trim_end_matches(['.', '!', '?']).trim();
        // "type it" or "type the answer" points back at the conversation: only Gemini knows what to type.
        return (!value.is_empty() && !refers_back(value) && !describes_typing(value))
            .then(|| json!({ "action": "type", "text": value }));
    }
    if let Some(rest) = verb_rest(clause, &lower, "double click") {
        let name = clean_label(rest);
        return (!name.is_empty() && name.chars().count() <= 100)
            .then(|| json!({ "action": "double_click", "name": name }));
    }
    if let Some(rest) = verb_rest(clause, &lower, "right click") {
        let name = clean_label(rest);
        return (!name.is_empty() && name.chars().count() <= 100)
            .then(|| json!({ "action": "right_click", "name": name }));
    }
    let select_all = matches!(lower.as_str(), "select all" | "select everything");
    if !select_all {
        // "check the weather" or "select a font" also read as plain speech, so those two verbs
        // need a unique on-screen match; click and tap keep the plain-name fallback.
        let loose_verb = verb_rest(clause, &lower, "select").or_else(|| verb_rest(clause, &lower, "check"));
        if loose_verb.is_some() && items.is_empty() {
            return None;
        }
        if let Some(rest) = verb_rest(clause, &lower, "click")
            .or_else(|| verb_rest(clause, &lower, "tap"))
            .or(loose_verb)
        {
            let name = clean_label(rest);
            let generic = matches!(
                name.to_ascii_lowercase().as_str(),
                "it" | "that"
                    | "this"
                    | "button"
                    | "link"
                    | "tab"
                    | "field"
                    | "icon"
                    | "item"
                    | "option"
                    | "there"
                    | "here"
            );
            if name.is_empty() || name.chars().count() > 100 || generic {
                return None;
            }
            return click_named(items, &name, None);
        }
    }
    if let Some(rest) =
        verb_rest(clause, &lower, "switch to").or_else(|| verb_rest(clause, &lower, "switch"))
    {
        let name = clean_label(rest);
        if name.is_empty() || name.chars().count() > 100 {
            return None;
        }
        if let NameMatch::Unique(id) = speech::resolve_item(items, &name, Some(&["tab"])) {
            if let Some(tab) = speech::item_name(items, id) {
                return Some(json!({ "action": "click", "id": id, "name": tab }));
            }
        }
        return Some(json!({ "action": "focus", "window": name }));
    }
    if let Some(rest) = verb_rest(clause, &lower, "focus") {
        let window = clean_label(rest);
        return (!window.is_empty() && window.chars().count() <= 100)
            .then(|| json!({ "action": "focus", "window": window }));
    }
    if let Some(rest) = verb_rest(clause, &lower, "scroll") {
        let direction = match rest
            .split_whitespace()
            .next()
            .unwrap_or("down")
            .to_ascii_lowercase()
            .as_str()
        {
            "up" => "up",
            "down" => "down",
            "left" => "left",
            "right" => "right",
            _ => return None,
        };
        return Some(json!({ "action": "scroll", "direction": direction, "amount": 5 }));
    }
    if let Some(rest) = verb_rest(clause, &lower, "press") {
        if let Some(step) = key_step(rest) {
            return Some(step);
        }
        let name = clean_label(rest);
        if name.is_empty() || name.chars().count() > 100 {
            return None;
        }
        return click_named(items, &name, None);
    }
    if !settled {
        return None;
    }
    let shortcut = match lower.as_str() {
        "save" | "save it" => Some(vec!["ctrl", "s"]),
        "copy" | "copy that" => Some(vec!["ctrl", "c"]),
        "paste" | "paste it" => Some(vec!["ctrl", "v"]),
        "cut" | "cut that" => Some(vec!["ctrl", "x"]),
        "undo" | "undo that" => Some(vec!["ctrl", "z"]),
        "redo" => Some(vec!["ctrl", "y"]),
        "select all" | "select everything" => Some(vec!["ctrl", "a"]),
        "volume up" | "turn it up" | "louder" => Some(vec!["volumeup"]),
        "volume down" | "turn it down" | "quieter" => Some(vec!["volumedown"]),
        "mute" | "unmute" => Some(vec!["volumemute"]),
        "next tab" => is_browser.then_some(vec!["ctrl", "tab"]),
        "previous tab" | "prev tab" => is_browser.then_some(vec!["ctrl", "shift", "tab"]),
        "new tab" | "open a new tab" => is_browser.then_some(vec!["ctrl", "t"]),
        "close tab" | "close this tab" => is_browser.then_some(vec!["ctrl", "w"]),
        "reload" | "refresh" | "reload page" | "reload this page" | "reload the page"
        | "refresh page" | "refresh this page" | "refresh the page" => {
            is_browser.then_some(vec!["ctrl", "r"])
        }
        "go back" | "back" => is_browser.then_some(vec!["alt", "left"]),
        "go forward" => is_browser.then_some(vec!["alt", "right"]),
        "find" | "find on page" | "find on this page" => is_browser.then_some(vec!["ctrl", "f"]),
        "zoom in" => is_browser.then_some(vec!["ctrl", "="]),
        "zoom out" => is_browser.then_some(vec!["ctrl", "-"]),
        _ => None,
    };
    if let Some(keys) = shortcut {
        return Some(json!({ "action": "key", "keys": keys }));
    }
    match lower.as_str() {
        "snap left" | "snap to the left" | "snap to left" => {
            Some(json!({ "action": "snap", "state": "left" }))
        }
        "snap right" | "snap to the right" | "snap to right" => {
            Some(json!({ "action": "snap", "state": "right" }))
        }
        "maximize" | "maximize window" | "maximize this window" => {
            Some(json!({ "action": "snap", "state": "maximize" }))
        }
        "minimize" | "minimize window" | "minimize this window" => {
            Some(json!({ "action": "snap", "state": "minimize" }))
        }
        "restore" | "restore window" => Some(json!({ "action": "snap", "state": "restore" })),
        _ => None,
    }
}

/// A click on a named item: with a screen list a unique interactive match becomes id + name;
/// without one the plain name step is kept. Ambiguous or missing names wait for Gemini.
fn click_named(items: &[StreamItem], name: &str, roles: Option<&[&str]>) -> Option<Value> {
    if items.is_empty() {
        return Some(json!({ "action": "click", "name": name }));
    }
    match speech::resolve_item(items, name, roles) {
        NameMatch::Unique(id) => {
            let listed = speech::item_name(items, id)?;
            Some(json!({ "action": "click", "id": id, "name": listed }))
        }
        _ => None,
    }
}

/// "type <text> into <field>" split at the first " into ".
fn split_type_into(rest: &str) -> Option<(&str, &str)> {
    let lower = rest.to_ascii_lowercase();
    let at = lower.find(" into ")?;
    Some((&rest[..at], &rest[at + 6..]))
}

fn key_step(rest: &str) -> Option<Value> {
    let mut keys = Vec::new();
    for token in rest.split(|c: char| c.is_whitespace() || c == '+' || c == ',') {
        let lower = token.to_ascii_lowercase();
        let key = match lower.as_str() {
            "" => continue,
            "control" | "ctrl" => "ctrl",
            "shift" => "shift",
            "alt" | "option" => "alt",
            "win" | "windows" | "super" => "win",
            "enter" | "return" => "enter",
            "tab" => "tab",
            "escape" | "esc" => "escape",
            "backspace" => "backspace",
            "delete" | "del" => "delete",
            "space" => "space",
            "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" => token,
            "volumeup" => "volumeup",
            "volumedown" => "volumedown",
            "volumemute" => "volumemute",
            other if other.len() == 1 && other.chars().all(|c| c.is_ascii_alphanumeric()) => other,
            other
                if other.starts_with('f')
                    && other[1..].chars().all(|c| c.is_ascii_digit())
                    && other.len() <= 3 =>
            {
                other
            }
            _ => return None,
        };
        keys.push(key.to_string());
    }
    (!keys.is_empty()).then(|| json!({ "action": "key", "keys": keys }))
}

/// The same gates as act, checked before a clause runs while the user is still talking: a blocked
/// key chord, a blocked click target or text that needs the owner never leaves the early lane.
fn stream_step_allowed(step: &Value) -> bool {
    let Ok(step) = serde_json::from_value::<crate::act::Step>(step.clone()) else {
        return false;
    };
    if crate::confirm::blocked(
        &step.action,
        step.name.as_deref(),
        step.text.as_deref(),
        &step.keys,
        "",
        "",
    )
    .is_some()
    {
        return false;
    }
    if crate::confirm::asks(step.asks.as_deref(), &step.action, step.name.as_deref(), &step.keys).is_some() {
        return false;
    }
    if step
        .text
        .as_deref()
        .is_some_and(crate::act::stops::text_needs_owner)
    {
        return false;
    }
    if step
        .name
        .as_deref()
        .is_some_and(crate::act::stops::text_needs_owner)
    {
        return false;
    }
    true
}

/// Drops `open` clauses for unknown installed apps and `focus` clauses with no matching window or tab,
/// caching each verdict per clause key for the current utterance.
pub(super) fn filter_known_targets(
    clauses: Vec<(String, Value)>,
    items: &[StreamItem],
    cache: &mut HashMap<String, bool>,
    mut app_known: impl FnMut(&str) -> bool,
    mut window_known: impl FnMut(&str) -> bool,
) -> Vec<(String, Value)> {
    clauses
        .into_iter()
        .filter(|(key, step)| {
            if let Some(&allowed) = cache.get(key) {
                return allowed;
            }
            let allowed = match step["action"].as_str() {
                Some("open") => step["app"].as_str().is_some_and(&mut app_known),
                Some("focus") => step["window"].as_str().is_some_and(|query| {
                    let tab_hit = crate::act::unique_folded_match(
                        items.iter().filter(|item| item.role == "tab").map(|item| item.name.as_str()),
                        query,
                    )
                    .is_some();
                    tab_hit || window_known(query)
                }),
                _ => true,
            };
            cache.insert(key.clone(), allowed);
            allowed
        })
        .collect()
}

/// Steps already sent from the running transcript: one clause runs once, and a repeated clause
/// later in the same request runs once more per occurrence.
#[derive(Default)]
pub(super) struct StreamDispatch {
    seen: HashMap<String, u32>,
}

impl StreamDispatch {
    /// Takes the new steps: one clause dispatches once, and each later repetition dispatches again.
    pub(super) fn fresh(&mut self, clauses: &[(String, Value)]) -> Vec<Value> {
        let mut fresh = Vec::new();
        let mut in_call: HashMap<String, u32> = HashMap::new();
        for (key, step) in clauses {
            let occurrence = in_call.entry(key.clone()).or_insert(0);
            *occurrence += 1;
            let seen = self.seen.entry(key.clone()).or_insert(0);
            if *occurrence > *seen {
                *seen = *occurrence;
                fresh.push(step.clone());
            }
        }
        fresh
    }
}

/// True when every non-empty clause of the settled utterance produced at least one early-lane step.
pub(super) fn covers_all(text: &str, clauses: &[(String, Value)]) -> bool {
    let raw_clauses: Vec<String> = split_clauses(text, true)
        .into_iter()
        .map(|(clause, _)| strip_filler(clause.trim()).to_ascii_lowercase())
        .filter(|clause| !clause.is_empty())
        .collect();
    if raw_clauses.is_empty() {
        return false;
    }
    raw_clauses.iter().all(|raw| {
        clauses.iter().any(|(key, _)| {
            key == raw || key.strip_prefix(raw.as_str()).is_some_and(|rest| rest.starts_with('#'))
        })
    })
}

/// Log reason for an early-lane dispatch: timing and count only, never the spoken text.
pub(super) fn stream_dispatch_reason(from_speech_ms: u64, steps: usize) -> String {
    format!("ms={from_speech_ms} steps={steps}")
}

/// Splits on and/then/semicolons/sentence ends, plus a comma only before an imperative, keeping
/// quoted text whole. A clause is complete when more speech follows it or the utterance settled.
fn split_clauses(text: &str, settled: bool) -> Vec<(String, bool)> {
    let mut clauses = Vec::new();
    let mut start = 0usize;
    let mut in_quote = false;
    let mut at = 0usize;
    while at < text.len() {
        let ch = text[at..].chars().next().unwrap();
        let len = ch.len_utf8();
        if matches!(ch, '"' | '“' | '”') {
            in_quote = !in_quote;
        } else if !in_quote {
            if let Some(sep_len) = clause_separator_len(&text[at..]) {
                let clause = text[start..at].trim();
                if !clause.is_empty() {
                    clauses.push((clause.to_string(), true));
                }
                start = at + sep_len;
                at = start;
                continue;
            }
        }
        at += len;
    }
    let rest = text[start..].trim();
    if !rest.is_empty() {
        let complete = settled || rest.ends_with(['.', '!', '?']);
        clauses.push((
            rest.trim_end_matches(['.', '!', '?', ','])
                .trim()
                .to_string(),
            complete,
        ));
    }
    clauses
}

fn clause_separator_len(rest: &str) -> Option<usize> {
    let lower = rest.to_ascii_lowercase();
    for needle in [" and then ", " then ", " and ", ", then ", "; "] {
        if lower.starts_with(needle) {
            return Some(needle.len());
        }
    }
    for needle in [". ", "? ", "! ", ".\n", "?\n", "!\n"] {
        if lower.starts_with(needle) {
            return Some(needle.len());
        }
    }
    if lower.starts_with(", ") && starts_imperative(&rest[2..]) {
        return Some(2);
    }
    None
}

/// "search for X" while the page shows exactly one search box: type X there and press Enter, without waiting for Live.
/// The browser's own address bar is never used, so the site's own search runs.
fn page_search_steps(clause: &str, items: &[StreamItem]) -> Option<Vec<Value>> {
    let lower = clause.to_ascii_lowercase();
    let rest = verb_rest(clause, &lower, "search")?;
    let query = rest.strip_prefix("for ").unwrap_or(rest).trim().trim_matches(|c| c == '"' || c == '\'').trim_end_matches(['.', '!', '?']).trim();
    if query.is_empty() || query.chars().count() > 120 || refers_back(query) {
        return None;
    }
    let mut boxes = items.iter().filter(|item| {
        let name = item.name.to_ascii_lowercase();
        matches!(item.role.as_str(), "edit" | "combobox") && name.contains("search") && !name.contains("address")
    });
    let field = boxes.next()?;
    if boxes.next().is_some() {
        return None;
    }
    Some(vec![
        json!({ "action": "type", "id": field.id, "name": field.name, "text": query }),
        json!({ "action": "key", "keys": ["enter"] }),
    ])
}

fn verb_rest<'a>(clause: &'a str, lower: &str, verb: &str) -> Option<&'a str> {
    if !lower.starts_with(verb) {
        return None;
    }
    let after = clause.get(verb.len()..)?;
    after
        .chars()
        .next()
        .is_some_and(char::is_whitespace)
        .then(|| after.trim())
}

pub(super) fn strip_filler(mut text: &str) -> &str {
    loop {
        let lower = text.to_ascii_lowercase();
        let before = text;
        for prefix in [
            "hey charlie",
            "hi charlie",
            "charlie",
            "please",
            "can you",
            "could you",
            "would you",
            "will you",
            "go ahead and",
            "now",
        ] {
            if lower.starts_with(prefix) {
                let rest = &text[prefix.len()..];
                if rest
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_whitespace() || matches!(c, ',' | ';'))
                {
                    text = rest
                        .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';'));
                    break;
                }
            }
        }
        if text == before {
            return text;
        }
    }
}

fn clean_label(raw: &str) -> String {
    let mut text = raw
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .trim_end_matches(['.', '!', '?', ','])
        .trim()
        .to_string();
    loop {
        let before = text.clone();
        let lower = text.to_ascii_lowercase();
        for suffix in [" for me", " please", " now"] {
            if lower.ends_with(suffix) && text.len() > suffix.len() {
                text = text[..text.len() - suffix.len()].trim().to_string();
                break;
            }
        }
        for prefix in [
            "on the ",
            "at the ",
            "to the ",
            "in the ",
            "inside the ",
            "inside ",
            "on ",
            "at ",
            "to ",
            "in ",
            "the ",
            "a ",
            "an ",
        ] {
            if text.to_ascii_lowercase().starts_with(prefix) && text.len() > prefix.len() {
                text = text[prefix.len()..].trim().to_string();
                break;
            }
        }
        for suffix in [
            " button",
            " link",
            " tab",
            " field",
            " app",
            " application",
            " window",
        ] {
            if text.to_ascii_lowercase().ends_with(suffix) && text.len() > suffix.len() {
                text = text[..text.len() - suffix.len()].trim().to_string();
                break;
            }
        }
        if text == before {
            return text;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream_items() -> Vec<StreamItem> {
        speech::parse_items_note(
            "Screen items (id role name):\n\
         3 button \"Save\"\n\
         7 link \"Settings\"\n\
         9 edit \"Search\"\n\
         12 tab \"Inbox\"\n\
         14 tab \"Inbox settings\"\n\
         21 button \"Close\"\n\
         22 link \"Close\"\n\
         25 button \"Sign out\"",
        )
    }

    #[test]
    fn clauses_split_on_and_then_comma_and_period_without_breaking_quotes() {
        let clauses = split_clauses(
            "open YouTube, then play the video. click Save and type \"hello, world\"",
            false,
        );
        let texts: Vec<(&str, bool)> = clauses
            .iter()
            .map(|(text, done)| (text.as_str(), *done))
            .collect();
        assert_eq!(
        texts,
        vec![("open YouTube", true), ("play the video", true), ("click Save", true), ("type \"hello, world\"", false),],
        "a clause before more speech is complete; the running one waits for 280 ms or a sentence end"
    );
        assert!(
            split_clauses("click Save.", false)
                .iter()
                .all(|(_, done)| *done),
            "a finished sentence is complete"
        );
        assert_eq!(
            split_clauses("type hello, world", false).len(),
            1,
            "a comma before a non-command does not split"
        );
        assert_eq!(
            split_clauses("open YouTube, play the video", false).len(),
            2,
            "a comma before a command splits"
        );
    }

    #[test]
    fn visible_names_resolve_and_ambiguous_or_missing_names_wait() {
        let items = stream_items();
        assert_eq!(
            fast_spoken_steps_for("click Save", true, false, &items),
            vec![json!({ "action": "click", "id": 3, "name": "Save" })]
        );
        assert!(
            fast_spoken_steps_for("click Close", true, false, &items).is_empty(),
            "two Close items are ambiguous"
        );
        assert!(
            fast_spoken_steps_for("click Print", true, false, &items).is_empty(),
            "not visible waits for Gemini"
        );
        assert_eq!(
            fast_spoken_steps_for("switch to inbox settings", true, false, &items),
            vec![json!({ "action": "click", "id": 14, "name": "Inbox settings" })]
        );
        assert_eq!(
            fast_spoken_steps_for("type hello into search", true, false, &items),
            vec![json!({ "action": "type", "id": 9, "name": "Search", "text": "hello" })]
        );
        assert!(
            fast_spoken_steps_for("type hello into nowhere", true, false, &items).is_empty(),
            "an unknown field is left alone"
        );
        assert_eq!(
            fast_spoken_steps_for("press Save", true, false, &items),
            vec![json!({ "action": "click", "id": 3, "name": "Save" })]
        );
        assert_eq!(
            fast_spoken_steps_for("press ctrl+s", true, false, &items),
            vec![json!({ "action": "key", "keys": ["ctrl", "s"] })]
        );
        assert_eq!(
            fast_spoken_steps_for("open Notepad", true, false, &items),
            vec![json!({ "action": "open", "app": "Notepad" })],
            "an app that is not on screen still opens"
        );
        assert_eq!(
            fast_spoken_steps_for("select Save", true, false, &items),
            vec![json!({ "action": "click", "id": 3, "name": "Save" })]
        );
        assert_eq!(
            fast_spoken_steps_for("check Save", true, false, &items),
            vec![json!({ "action": "click", "id": 3, "name": "Save" })]
        );
        assert!(
            fast_spoken_steps_for("check the weather", true, false, &[]).is_empty(),
            "check or select with no screen list is plain speech, not a click"
        );
        assert!(fast_spoken_steps_for("check the weather", true, false, &items).is_empty());
    }

    #[test]
    fn blocked_and_hard_stop_clauses_never_dispatch() {
        let items = stream_items();
        assert!(
            fast_spoken_steps_for("press alt+f4", true, false, &items).is_empty(),
            "closing by keyboard is blocked"
        );
        assert!(
            fast_spoken_steps_for("press ctrl+alt+delete", true, false, &items).is_empty(),
            "system keys are blocked"
        );
        assert!(
            fast_spoken_steps_for("click Sign out", true, false, &items).is_empty(),
            "signing out is blocked"
        );
        assert!(
            fast_spoken_steps_for("type my password into search", true, false, &items).is_empty(),
            "a password is a hard stop"
        );
    }

    #[test]
    fn a_clause_dispatches_once_per_occurrence() {
        let mut dispatch = StreamDispatch::default();
        let step = |name: &str| json!({ "action": "click", "name": name });
        let save = ("click save".to_string(), step("Save"));
        let cancel = ("click cancel".to_string(), step("Cancel"));
        assert_eq!(dispatch.fresh(&[save.clone()]), vec![step("Save")]);
        assert_eq!(
            dispatch.fresh(&[save.clone()]),
            Vec::<Value>::new(),
            "the same clause never reruns"
        );
        assert_eq!(
            dispatch.fresh(&[save.clone(), cancel]),
            vec![step("Cancel")]
        );
        assert_eq!(
            dispatch.fresh(&[save.clone(), save]),
            vec![step("Save")],
            "a real repetition runs again"
        );
    }

    #[test]
    fn covers_all_requires_every_clause_to_produce_a_step() {
        let one = fast_spoken_clauses("open Notepad", true, false, &[]);
        assert!(covers_all("open Notepad", &one));
        assert!(!covers_all("", &one));
        assert!(!covers_all("open Notepad", &[]));

        let only_first = vec![("open chrome".to_string(), json!({ "action": "open", "app": "Chrome" }))];
        assert!(
            !covers_all("open Chrome and search for cats", &only_first),
            "only one of two clauses produced a step"
        );

        let both = vec![
            ("open chrome".to_string(), json!({ "action": "open", "app": "Chrome" })),
            ("search for cats#0".to_string(), json!({ "action": "type", "id": 1, "name": "Search", "text": "cats" })),
            ("search for cats#1".to_string(), json!({ "action": "key", "keys": ["enter"] })),
        ];
        assert!(covers_all("open Chrome and search for cats", &both));
    }

    #[test]
    fn a_spoken_search_uses_the_page_search_box_never_the_address_bar() {
        let item = |id: usize, role: &str, name: &str| StreamItem { id, role: role.into(), name: name.into() };
        let page = vec![item(12, "edit", "Address and search bar"), item(28, "combobox", "Search")];
        let steps = fast_spoken_clauses("search for Seedhe Maut and play the second video", false, true, &page);
        assert_eq!(steps.len(), 2, "the search runs while the user is still talking: {steps:?}");
        assert_eq!(steps[0].1, json!({ "action": "type", "id": 28, "name": "Search", "text": "Seedhe Maut" }));
        assert_eq!(steps[1].1, json!({ "action": "key", "keys": ["enter"] }));
        let only_address_bar = vec![item(12, "edit", "Address and search bar")];
        assert!(page_search_steps("search for Seedhe Maut", &only_address_bar).is_none(), "no page box: Live decides");
        let two_boxes = vec![item(1, "edit", "Search mail"), item(2, "edit", "Search contacts")];
        assert!(page_search_steps("search for Ravi", &two_boxes).is_none(), "ambiguous boxes: Live decides");
    }

    #[test]
    fn filter_known_targets_drops_unknown_apps_and_windows_and_caches() {
        let items = stream_items();
        let mut cache = HashMap::new();
        let mut app_checks = 0usize;
        let clauses = vec![
            ("open mystery".to_string(), json!({ "action": "open", "app": "Mystery" })),
            ("open notepad".to_string(), json!({ "action": "open", "app": "Notepad" })),
            ("focus inbox".to_string(), json!({ "action": "focus", "window": "Inbox settings" })),
            ("focus missing".to_string(), json!({ "action": "focus", "window": "NoSuchWindow" })),
            ("scroll down".to_string(), json!({ "action": "scroll", "direction": "down", "amount": 5 })),
        ];
        let kept = filter_known_targets(
            clauses.clone(),
            &items,
            &mut cache,
            |app| {
                app_checks += 1;
                app.eq_ignore_ascii_case("Notepad")
            },
            |_win| false,
        );
        let keys: Vec<&str> = kept.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, vec!["open notepad", "focus inbox", "scroll down"]);
        assert_eq!(app_checks, 2);

        let _ = filter_known_targets(clauses, &items, &mut cache, |_| panic!("must use cache"), |_| panic!("must use cache"));
    }

    #[test]
    fn stream_dispatch_log_keeps_only_timing_and_count() {
        assert_eq!(stream_dispatch_reason(842, 2), "ms=842 steps=2");
    }
}
