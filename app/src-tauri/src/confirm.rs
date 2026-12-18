//! Irreversible-action confirmations: a 30-second countdown pill with Cancel and Now, never an approval card.

use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub(crate) const CONFIRM_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConfirmKind {
    Send,
    Delete,
    Pay,
    Shell,
    Credential,
    CloseQuit,
}

impl ConfirmKind {
    pub(crate) fn prompt(self) -> &'static str {
        match self {
            Self::Send => "Send this?",
            Self::Delete => "Delete this?",
            Self::Pay => "Pay or order this?",
            Self::Shell => "Run this command?",
            Self::Credential => "Change something credential-related?",
            Self::CloseQuit => "Close or quit this?",
        }
    }

    pub(crate) fn relaxable(self) -> bool {
        matches!(self, Self::Send | Self::Delete | Self::Pay | Self::Shell)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConfirmRequest {
    pub id: u64,
    pub kind: ConfirmKind,
    pub prompt: String,
    pub label: String,
    pub seconds: u32,
}

fn contains_any(haystack: &str, words: &[&str]) -> bool {
    haystack.split(|c: char| !c.is_alphanumeric()).any(|word| words.contains(&word))
}

fn looks_like(text: &str, phrases: &[&str]) -> bool {
    let lower = text.trim().to_lowercase();
    phrases.iter().any(|phrase| lower.contains(phrase))
}

/// Pure: the confirmation an action needs, judged from the step and the front window.
pub(crate) fn classify(action: &str, target: Option<&str>, text: Option<&str>, keys: &[String], window_title: &str, process: &str) -> Option<ConfirmKind> {
    let target = target.unwrap_or_default().to_lowercase();
    let title = window_title.to_lowercase();
    let process = process.to_lowercase();
    let keys_lower: Vec<String> = keys.iter().map(|key| key.trim().to_lowercase()).collect();
    let click = action.contains("click");
    if click && (looks_like(&target, &["close", "quit", "exit", "sign out", "log out", "shut down", "restart", "uninstall"]) || contains_any(&title, &["shutdown", "restart"])) {
        return Some(ConfirmKind::CloseQuit);
    }
    if action == "key" && keys_lower.iter().any(|key| key == "alt+f4" || (keys_lower.contains(&"alt".into()) && keys_lower.contains(&"f4".into()))) {
        return Some(ConfirmKind::CloseQuit);
    }
    let credential_words = ["password", "passcode", "passkey", "2fa", "twofactor", "recovery", "apitoken", "credential", "credentials", "secret"];
    let credential_text = format!("{target} {title}");
    if looks_like(&credential_text, &["password", "passcode", "passkey", "2fa", "two-factor", "two factor", "recovery code", "recovery key", "api key", "api token", "security key", "sign in", "log in", "credentials"]) || contains_any(&credential_text, &credential_words) {
        if click || action == "type" || action == "key" {
            return Some(ConfirmKind::Credential);
        }
    }
    if click && looks_like(&target, &["pay", "pay now", "buy", "buy now", "place order", "checkout", "purchase", "subscribe", "donate", "confirm payment", "complete purchase"]) {
        return Some(ConfirmKind::Pay);
    }
    if (click || action == "key") && (looks_like(&target, &["delete", "delete forever", "remove", "trash", "discard", "erase", "destroy", "clear all", "reset all"]) || keys_lower.iter().any(|key| key == "delete" || key == "shift+delete")) {
        return Some(ConfirmKind::Delete);
    }
    let command_window = ["powershell", "pwsh", "cmd.exe", "cmd", "windowsterminal", "terminal", "conhost", "openconsole", "bash", "wsl"]
        .iter()
        .any(|name| process == *name || title.contains(name));
    let risky_command = text.is_some_and(|value| looks_like(value, &["rm -rf", "del /", "format c:", "format d:", "shutdown /", "reg delete", "remove-item", "stop-computer", "curl | sh", "wget | sh", "powershell -enc", "cmd /c", "rmdir /s", "sudo rm"]));
    if risky_command || (command_window && (action == "type" || action == "key")) {
        return Some(ConfirmKind::Shell);
    }
    if click && looks_like(&target, &["send", "send now", "send message", "post", "post now", "reply", "reply all", "publish", "tweet", "share", "comment", "submit", "submit payment"]) {
        return Some(ConfirmKind::Send);
    }
    let chat_window = ["outlook", "gmail", "mail", "slack", "teams", "discord", "whatsapp", "telegram", "messages", "chat"]
        .iter()
        .any(|name| title.contains(name) || process.contains(name));
    if chat_window && action == "key" && keys_lower.iter().any(|key| key == "enter" || key == "ctrl+enter") {
        return Some(ConfirmKind::Send);
    }
    None
}

fn clip_label(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        format!("{}…", flat.chars().take(max).collect::<String>())
    }
}

/// Pure: the pill label names the grounded element, the window/app it is in, and for a send the exact text and recipient.
pub(crate) fn confirm_label(
    kind: ConfirmKind,
    element_desc: &str,
    window_title: &str,
    process: &str,
    text: Option<&str>,
    recipient: Option<&str>,
) -> String {
    let window_title = clip_label(window_title, 80);
    let process = process.trim();
    let place = match (window_title.is_empty(), process.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!(" in \"{window_title}\""),
        (true, false) => format!(" in {process}"),
        (false, false) => format!(" in \"{window_title}\" ({process})"),
    };
    let element = element_desc.trim();
    let element = if element.is_empty() { "that control" } else { element };
    match kind {
        ConfirmKind::Send => {
            let mut label = String::from("Send");
            if let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) {
                label.push_str(&format!(" \"{}\"", clip_label(text, 80)));
            }
            if let Some(recipient) = recipient.map(str::trim).filter(|recipient| !recipient.is_empty()) {
                label.push_str(&format!(" to {}", clip_label(recipient, 40)));
            }
            label.push_str(&place);
            label.push_str(&format!(" via {element}"));
            label
        }
        ConfirmKind::Shell => format!("Run {element}{place}"),
        ConfirmKind::Delete | ConfirmKind::Pay | ConfirmKind::Credential | ConfirmKind::CloseQuit => {
            format!("Click {element}{place}")
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SendDetails {
    pub(crate) text: Option<String>,
    pub(crate) recipient: Option<String>,
}

fn sensitive_field(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    ["password", "passcode", "passkey", "secret", "api key", "token", "card number", "cvv", "cvc", "security code"]
        .iter()
        .any(|word| name.contains(word))
}

fn recipient_field(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    name == "to"
        || name.starts_with("to:")
        || name.starts_with("to ")
        || name == "recipient"
        || name.contains("recipient")
        || name.starts_with("send to")
}

fn message_field(name: &str) -> bool {
    if recipient_field(name) {
        return false;
    }
    let name = name.trim().to_lowercase();
    ["message", "reply", "compose", "chat", "body"]
        .iter()
        .any(|word| name.contains(word))
}

fn non_input_role(role: &str) -> bool {
    matches!(role, "button" | "link" | "menuitem" | "checkbox" | "radio" | "tab")
}

/// Pure: derive the message text and recipient shown on screen, from on-screen field values and typed steps in the same batch.
pub(crate) fn send_details(
    step_text: Option<&str>,
    typed: &[(Option<String>, String)],
    controls: &[(String, String, String)],
) -> SendDetails {
    let mut recipient: Option<String> = None;
    let mut text: Option<String> = None;
    let mut fallback_text: Option<String> = None;
    for (role, name, value) in controls {
        let value = value.trim();
        if value.is_empty() || sensitive_field(name) {
            continue;
        }
        if recipient_field(name) && !non_input_role(role) {
            if recipient.is_none() {
                recipient = Some(value.to_string());
            }
        } else if message_field(name) {
            if text.is_none() {
                text = Some(value.to_string());
            }
        } else if fallback_text.is_none() && matches!(role.as_str(), "edit" | "document" | "combobox") {
            fallback_text = Some(value.to_string());
        }
    }
    if text.is_none() {
        text = fallback_text;
    }
    let mut typed_message: Option<String> = None;
    let mut typed_recipient: Option<String> = None;
    for (field, typed_text) in typed {
        let value = typed_text.trim();
        if value.is_empty() {
            continue;
        }
        match field.as_deref() {
            Some(name) if sensitive_field(name) => continue,
            Some(name) if recipient_field(name) => typed_recipient = Some(value.to_string()),
            _ => typed_message = Some(value.to_string()),
        }
    }
    if let Some(typed_recipient) = typed_recipient {
        recipient = Some(typed_recipient);
    }
    if let Some(typed_message) = typed_message {
        text = Some(typed_message);
    }
    if let Some(step_text) = step_text.map(str::trim).filter(|value| !value.is_empty()) {
        text = Some(step_text.to_string());
    }
    SendDetails {
        text: text.map(|value| clip_label(&value, 120)),
        recipient: recipient.map(|value| clip_label(&value, 60)),
    }
}

/// Whether this kind asks under the current behaviour settings; close/quit and credential-adjacent actions always ask.
pub(crate) fn needs_confirm(kind: ConfirmKind, behavior: &crate::behavior::Behavior) -> bool {
    if !kind.relaxable() {
        return true;
    }
    match kind {
        ConfirmKind::Send => behavior.confirm_send,
        ConfirmKind::Delete => behavior.confirm_delete,
        ConfirmKind::Pay => behavior.confirm_pay,
        ConfirmKind::Shell => behavior.confirm_shell,
        ConfirmKind::Credential | ConfirmKind::CloseQuit => true,
    }
}

struct Pending {
    id: u64,
    decision: Arc<(Mutex<Option<bool>>, Condvar)>,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn answer(id: u64, accept: bool) -> Result<(), String> {
    let pending = crate::lock_recovering(&PENDING).take().filter(|pending| pending.id == id).ok_or("That confirmation is no longer open.")?;
    let (lock, ready) = &*pending.decision;
    *crate::lock_recovering(lock) = Some(accept);
    ready.notify_all();
    Ok(())
}

/// Resolves the open confirmation; called from the notch's Cancel and Now buttons.
#[tauri::command]
pub fn confirm_answer(window: tauri::WebviewWindow, id: u64, accept: bool) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    answer(id, accept)
}

/// Shows the confirmation pill and waits for Now, Cancel, timeout or the user stopping Charlie. Returns whether to proceed.
pub(crate) fn ask(kind: ConfirmKind, label: &str, timeout: Duration, stop: &dyn Fn() -> bool, status: &dyn Fn(crate::act::Status)) -> bool {
    let id = NEXT_ID.fetch_add(1, Ordering::AcqRel);
    let decision = Arc::new((Mutex::new(None), Condvar::new()));
    *crate::lock_recovering(&PENDING) = Some(Pending { id, decision: decision.clone() });
    let seconds = timeout.as_secs().max(1).min(u32::MAX as u64) as u32;
    status(crate::act::Status::Confirm(ConfirmRequest { id, kind, prompt: kind.prompt().to_string(), label: label.to_string(), seconds }));
    let started = Instant::now();
    let accepted = loop {
        let (lock, ready) = &*decision;
        let guard = crate::lock_recovering(lock);
        if let Some(choice) = *guard {
            break choice;
        }
        if stop() || started.elapsed() >= timeout {
            break false;
        }
        let wait = (timeout.saturating_sub(started.elapsed())).min(Duration::from_millis(40));
        let (guard, _) = ready.wait_timeout(guard, wait).unwrap_or_else(|poison| poison.into_inner());
        if let Some(choice) = *guard {
            break choice;
        }
    };
    let mut slot = crate::lock_recovering(&PENDING);
    if slot.as_ref().is_some_and(|pending| pending.id == id) {
        slot.take();
    }
    accepted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::behavior::Behavior;

    static ASK_LOCK: Mutex<()> = Mutex::new(());

    fn ask_times_out(kind: ConfirmKind) -> bool {
        let _guard = crate::lock_recovering(&ASK_LOCK);
        let status = |_state: crate::act::Status| {};
        let accepted = ask(kind, "Test label", Duration::from_millis(30), &|| false, &status);
        assert!(crate::lock_recovering(&PENDING).is_none(), "no pending decision is left after timeout");
        accepted
    }

    #[test]
    fn irreversible_actions_are_classified_and_close_quit_cannot_be_relaxed() {
        assert_eq!(classify("click", Some("Send"), None, &[], "New message", "slack.exe"), Some(ConfirmKind::Send));
        assert_eq!(classify("click", Some("Delete"), None, &[], "Explorer", "explorer.exe"), Some(ConfirmKind::Delete));
        assert_eq!(classify("click", Some("Pay now"), None, &[], "Checkout", "chrome.exe"), Some(ConfirmKind::Pay));
        assert_eq!(classify("click", Some("Close"), None, &[], "Notes", "notepad.exe"), Some(ConfirmKind::CloseQuit));
        assert_eq!(classify("click", Some("Sign in"), None, &[], "Login", "chrome.exe"), Some(ConfirmKind::Credential));
        assert_eq!(classify("type", None, Some("rm -rf /"), &[], "Windows PowerShell", "powershell.exe"), Some(ConfirmKind::Shell));
        assert_eq!(classify("type", None, Some("shutdown /s /t 0"), &[], "Run", "explorer.exe"), Some(ConfirmKind::Shell));
        assert_eq!(classify("type", None, Some("format the report"), &[], "Notes", "notepad.exe"), None);
        assert_eq!(classify("click", Some("Save"), None, &[], "Notes", "notepad.exe"), None);
        assert_eq!(classify("type", None, Some("hello"), &[], "Notes", "notepad.exe"), None);
    }

    #[test]
    fn settings_relax_only_send_delete_pay_and_shell() {
        let relaxed = Behavior { mode: crate::behavior::ControlMode::Drive, confirm_send: false, confirm_delete: false, confirm_pay: false, confirm_shell: false, ..Behavior::default() };
        assert!(!needs_confirm(ConfirmKind::Send, &relaxed));
        assert!(!needs_confirm(ConfirmKind::Delete, &relaxed));
        assert!(!needs_confirm(ConfirmKind::Pay, &relaxed));
        assert!(!needs_confirm(ConfirmKind::Shell, &relaxed));
        assert!(needs_confirm(ConfirmKind::CloseQuit, &relaxed));
        assert!(needs_confirm(ConfirmKind::Credential, &relaxed));
    }

    #[test]
    fn asking_shows_the_pill_and_resolves_on_now_cancel_or_timeout() {
        let _guard = crate::lock_recovering(&ASK_LOCK);
        let seen = Arc::new(Mutex::new(None::<u64>));
        let seen_status = seen.clone();
        let status = move |state: crate::act::Status| {
            if let crate::act::Status::Confirm(request) = state {
                *crate::lock_recovering(&seen_status) = Some(request.id);
                let _ = answer(request.id, true);
            }
        };
        assert!(ask(ConfirmKind::Delete, "Click Delete", Duration::from_secs(2), &|| false, &status));
        let status = |_state: crate::act::Status| {};
        assert!(!ask(ConfirmKind::Delete, "Click Delete", Duration::from_millis(40), &|| false, &status));
        assert!(crate::lock_recovering(&PENDING).is_none());
    }

    #[test]
    fn confirm_timeout_cancels_send() {
        assert!(!ask_times_out(ConfirmKind::Send));
    }

    #[test]
    fn confirm_timeout_cancels_delete() {
        assert!(!ask_times_out(ConfirmKind::Delete));
    }

    #[test]
    fn confirm_timeout_cancels_pay() {
        assert!(!ask_times_out(ConfirmKind::Pay));
    }

    #[test]
    fn confirm_timeout_cancels_shell() {
        assert!(!ask_times_out(ConfirmKind::Shell));
    }

    #[test]
    fn pill_label_names_element_window_and_text() {
        let controls = vec![
            ("edit".to_string(), "To".to_string(), "Alex".to_string()),
            ("edit".to_string(), "Message".to_string(), "hello".to_string()),
            ("edit".to_string(), "Password".to_string(), "hunter2".to_string()),
        ];
        let typed = vec![(None::<String>, "hello".to_string())];
        let details = send_details(None, &typed, &controls);
        assert_eq!(details.text.as_deref(), Some("hello"));
        assert_eq!(details.recipient.as_deref(), Some("Alex"));
        let send = confirm_label(
            ConfirmKind::Send,
            "button \"Send\"",
            "New message - Slack",
            "slack.exe",
            details.text.as_deref(),
            details.recipient.as_deref(),
        );
        assert_eq!(send, "Send \"hello\" to Alex in \"New message - Slack\" (slack.exe) via button \"Send\"");
        assert!(!send.contains("hunter2"), "{send}");
        let delete = confirm_label(ConfirmKind::Delete, "button \"Delete\"", "Explorer", "explorer.exe", None, None);
        assert_eq!(delete, "Click button \"Delete\" in \"Explorer\" (explorer.exe)");
        assert!(delete.contains("button \"Delete\"") && delete.contains("Explorer") && delete.contains("explorer.exe"));
    }

    #[test]
    fn send_details_uses_typed_recipient_and_message_fields() {
        let typed = vec![
            (Some("To".to_string()), "Alex".to_string()),
            (Some("Message".to_string()), "hello".to_string()),
        ];
        let details = send_details(None, &typed, &[]);
        assert_eq!(details.recipient.as_deref(), Some("Alex"));
        assert_eq!(details.text.as_deref(), Some("hello"));
        let controls = vec![
            ("edit".to_string(), "Recipient".to_string(), "Sam".to_string()),
            ("edit".to_string(), "Message".to_string(), "from screen".to_string()),
        ];
        let details = send_details(Some("step text"), &[], &controls);
        assert_eq!(details.recipient.as_deref(), Some("Sam"));
        assert_eq!(details.text.as_deref(), Some("step text"));
    }
}
