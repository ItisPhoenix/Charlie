//! Name resolution against the screen items Live already received, for the early acting lane.

/// One numbered control from the "Screen items (id role name):" note sent to Live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StreamItem {
    pub(super) id: usize,
    pub(super) role: String,
    pub(super) name: String,
}

/// Result of matching a spoken name to the current items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NameMatch {
    Unique(usize),
    Ambiguous,
    Missing,
}

/// Roles that can be clicked or typed into; plain text and containers are never targets.
pub(super) fn is_interactive_role(role: &str) -> bool {
    matches!(
        role,
        "button"
            | "checkbox"
            | "combobox"
            | "edit"
            | "link"
            | "listitem"
            | "menuitem"
            | "radio"
            | "slider"
            | "tab"
            | "treeitem"
            | "item"
            | "splitbutton"
            | "icon"
    )
}

/// Parses the item note Live receives; malformed or unquoted lines are ignored.
pub(super) fn parse_items_note(text: &str) -> Vec<StreamItem> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let mut parts = line.splitn(3, ' ');
            let id = parts.next()?.parse().ok()?;
            let role = parts.next()?.to_string();
            let name = parts.next()?.trim();
            let name = name.strip_prefix('"')?.strip_suffix('"')?;
            Some(StreamItem {
                id,
                role,
                name: name.to_string(),
            })
        })
        .collect()
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Higher is a closer match: exact name, then a prefix, then every spoken word appearing in the item.
fn match_score(item: &str, query: &str) -> Option<u8> {
    let item = normalize(item);
    let query = normalize(query);
    if item.is_empty() || query.is_empty() {
        return None;
    }
    if item == query {
        return Some(3);
    }
    if item.starts_with(&query) || query.starts_with(&item) {
        return Some(2);
    }
    let item_words: Vec<&str> = item.split_whitespace().collect();
    let query_words: Vec<&str> = query.split_whitespace().collect();
    query_words
        .iter()
        .all(|word| {
            item_words.iter().any(|candidate| {
                candidate == word || candidate.starts_with(word) || word.starts_with(candidate)
            })
        })
        .then_some(1)
}

/// Resolves a spoken name against the interactive items Live received. Only one best match wins;
/// a tie is ambiguous and no match is missing, so both are left for Gemini.
pub(super) fn resolve_item(items: &[StreamItem], query: &str, roles: Option<&[&str]>) -> NameMatch {
    let mut best: Option<u8> = None;
    let mut matches: Vec<usize> = Vec::new();
    for item in items
        .iter()
        .filter(|item| is_interactive_role(&item.role))
        .filter(|item| roles.is_none_or(|roles| roles.contains(&item.role.as_str())))
    {
        let Some(score) = match_score(&item.name, query) else {
            continue;
        };
        match best {
            Some(current) if score < current => {}
            Some(current) if score == current => matches.push(item.id),
            _ => {
                best = Some(score);
                matches = vec![item.id];
            }
        }
    }
    match matches.as_slice() {
        [id] => NameMatch::Unique(*id),
        [] => NameMatch::Missing,
        _ => NameMatch::Ambiguous,
    }
}

/// The listed name for a resolved id.
pub(super) fn item_name(items: &[StreamItem], id: usize) -> Option<&str> {
    items
        .iter()
        .find(|item| item.id == id)
        .map(|item| item.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<StreamItem> {
        parse_items_note(
            "Screen items (id role name):\n\
             3 button \"Save\"\n\
             7 link \"Open settings\"\n\
             9 edit \"Search\"\n\
             12 tab \"Inbox\"\n\
             14 tab \"Inbox settings\"\n\
             20 text \"Save your work\"",
        )
    }

    #[test]
    fn items_note_parses_id_role_name_and_ignores_other_lines() {
        let parsed = items();
        assert_eq!(parsed.len(), 6);
        assert_eq!(
            parsed[0],
            StreamItem {
                id: 3,
                role: "button".into(),
                name: "Save".into()
            }
        );
        assert_eq!(parse_items_note("Screen items (id role name):"), Vec::new());
        assert_eq!(parse_items_note(""), Vec::new());
        assert_eq!(parse_items_note("3 button unquoted"), Vec::new());
    }

    #[test]
    fn a_unique_tolerant_name_wins_and_ties_are_ambiguous() {
        let parsed = items();
        assert_eq!(resolve_item(&parsed, "save", None), NameMatch::Unique(3));
        assert_eq!(
            resolve_item(&parsed, "Save button", None),
            NameMatch::Unique(3)
        );
        assert_eq!(
            resolve_item(&parsed, "open settings", None),
            NameMatch::Unique(7)
        );
        assert_eq!(
            resolve_item(&parsed, "inbox", None),
            NameMatch::Unique(12),
            "the exact tab name wins over the prefix"
        );
        assert_eq!(
            resolve_item(&parsed, "settings", None),
            NameMatch::Ambiguous,
            "the link and the tab both match"
        );
        assert_eq!(
            resolve_item(&parsed, "inbox settings", None),
            NameMatch::Unique(14),
            "the more exact name wins"
        );
        assert_eq!(resolve_item(&parsed, "search", None), NameMatch::Unique(9));
        assert_eq!(
            resolve_item(&parsed, "nonsense nowhere", None),
            NameMatch::Missing
        );
        assert_eq!(
            resolve_item(&parsed, "your work", None),
            NameMatch::Missing,
            "plain text is not interactive"
        );
        assert_eq!(
            resolve_item(&parsed, "inbox", Some(&["tab"])),
            NameMatch::Unique(12)
        );
        assert_eq!(
            resolve_item(&parsed, "settings", Some(&["tab"])),
            NameMatch::Unique(14)
        );
        assert_eq!(
            resolve_item(&parsed, "save", Some(&["edit"])),
            NameMatch::Missing
        );
        assert_eq!(item_name(&parsed, 7), Some("Open settings"));
        assert_eq!(item_name(&parsed, 99), None);
    }

    #[test]
    fn short_partial_names_do_not_win_over_the_full_name() {
        let parsed = items();
        // "sa" prefixes Save, while "save" is exact: the exact one scores higher.
        assert_eq!(resolve_item(&parsed, "sa", None), NameMatch::Unique(3));
        assert_eq!(resolve_item(&parsed, "", None), NameMatch::Missing);
    }
}
