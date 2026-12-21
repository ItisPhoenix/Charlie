//! Pure safety rails for acting: repeated failed plans, auto-undo decisions and the switch-strategy nudge.

use crate::act::VerifyOutcome;
use crate::behavior::ControlMode;

pub(crate) const SWITCH_STRATEGY_NOTE: &str =
    "Same plan failed twice in a row: switch strategy - use assist explore, a learned skill, or a keyboard route instead of repeating it.";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct RepeatGuard {
    last_failed: Option<String>,
    failures: u32,
}

impl RepeatGuard {
    /// Records the outcome of one finished plan; true when the same failed plan repeated in a row for the second time.
    pub(crate) fn record(&mut self, signature: Option<&str>, failed: bool) -> bool {
        if !failed {
            self.last_failed = None;
            self.failures = 0;
            return false;
        }
        let Some(signature) = signature.filter(|signature| !signature.is_empty()) else {
            return false;
        };
        if self.last_failed.as_deref() == Some(signature) {
            self.failures = self.failures.saturating_add(1);
            if self.failures == 2 {
                return true;
            }
        } else {
            self.last_failed = Some(signature.to_string());
            self.failures = 1;
        }
        false
    }
}

/// Pure: press Ctrl+Z once after a step verified as changed_elsewhere in a Drive app with undo support.
/// Ctrl+Z reverses typed text only: after a click, scroll or drag that changed something else (a live page
/// moving on its own), pressing it would undo the user's own edits or do nothing useful.
pub(crate) fn should_auto_undo(mode: ControlMode, outcome: VerifyOutcome, action: &str, undo_supported: bool) -> bool {
    mode == ControlMode::Drive && outcome == VerifyOutcome::ChangedElsewhere && action == "type" && undo_supported
}

pub(crate) const UNASKED_DISCARD_NOTE: &str =
    "Not run: reloading the page or closing a tab or window throws away the user's place, and the user did not ask for that. Undo your own mistake (Ctrl+Z or Back) and carry on from the page as it is.";

/// Pure: a key press that reloads the page or closes a tab or window when the user's words never asked to.
pub(crate) fn unasked_discard(keys: &[String], goal: &str) -> bool {
    let keys: Vec<String> = keys.iter().map(|key| key.trim().to_ascii_lowercase()).collect();
    let has = |key: &str| keys.iter().any(|k| k == key);
    let ctrl = has("ctrl") || has("control");
    let discards = has("f5") || (ctrl && (has("r") || has("w") || has("f4") || has("f5")));
    if !discards {
        return false;
    }
    let goal = goal.to_ascii_lowercase();
    !["reload", "refresh", "restart", "close", "start over", "start again", "remove", "get rid", "shut"].iter().any(|word| goal.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_failed_plans_trigger_switch_only_on_the_second_in_a_row() {
        let mut guard = RepeatGuard::default();
        assert!(!guard.record(Some("plan-a"), true));
        assert!(guard.record(Some("plan-a"), true), "second identical failure nudges");
        assert!(!guard.record(Some("plan-a"), true), "only the second in a row nudges once");
        assert!(!guard.record(Some("plan-b"), true), "a different plan starts a new streak");
        assert!(!guard.record(Some("plan-b"), false), "success resets");
        assert!(!guard.record(Some("plan-b"), true));
        assert!(guard.record(Some("plan-b"), true));
        assert!(!guard.record(None, true), "malformed or absent plans are not tracked");
        assert!(SWITCH_STRATEGY_NOTE.contains("assist explore") && SWITCH_STRATEGY_NOTE.contains("learned skill") && SWITCH_STRATEGY_NOTE.contains("keyboard route"));
    }

    #[test]
    fn auto_undo_only_in_drive_on_changed_elsewhere_with_undo_support() {
        assert!(should_auto_undo(ControlMode::Drive, VerifyOutcome::ChangedElsewhere, "type", true));
        assert!(!should_auto_undo(ControlMode::Drive, VerifyOutcome::ChangedElsewhere, "type", false));
        assert!(!should_auto_undo(ControlMode::Drive, VerifyOutcome::Changed, "type", true));
        assert!(!should_auto_undo(ControlMode::Drive, VerifyOutcome::NoChange, "type", true));
        assert!(!should_auto_undo(ControlMode::Background, VerifyOutcome::ChangedElsewhere, "type", true));
        for action in ["click", "scroll", "drag", "key"] {
            assert!(!should_auto_undo(ControlMode::Drive, VerifyOutcome::ChangedElsewhere, action, true), "{action}");
        }
    }

    #[test]
    fn reload_and_close_keys_need_the_user_to_ask() {
        let keys = |list: &[&str]| list.iter().map(|k| k.to_string()).collect::<Vec<_>>();
        assert!(unasked_discard(&keys(&["ctrl", "r"]), "play the next round"));
        assert!(unasked_discard(&keys(&["Ctrl", "W"]), "find Elon Musk by clicking links"));
        assert!(unasked_discard(&keys(&["f5"]), ""));
        assert!(!unasked_discard(&keys(&["ctrl", "r"]), "reload the page"));
        assert!(!unasked_discard(&keys(&["ctrl", "w"]), "close this tab"));
        assert!(!unasked_discard(&keys(&["ctrl", "w"]), "remove the duplicate tabs"), "asking to remove tabs is asking to close them");
        assert!(!unasked_discard(&keys(&["ctrl", "w"]), "get rid of these tabs"));
        assert!(!unasked_discard(&keys(&["ctrl", "z"]), "play the next round"));
        assert!(!unasked_discard(&keys(&["r"]), "type r"));
    }
}
