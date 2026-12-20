//! Local 7-day activity timeline: query parsing, short summaries for assist, and backend list/clear commands.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::assist::{civil_from_days, days_from_civil, local_from_epoch_ms, local_now, LocalNow};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimelineDay {
    Today,
    Yesterday,
    Unspecified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TimeQuery {
    day: TimelineDay,
    hour: u32,
    minute: u32,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn parse_time_tokens(lower: &str) -> Option<(u32, u32)> {
    let chars: Vec<char> = lower.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index].is_ascii_digit() {
            let start = index;
            while index < chars.len() && chars[index].is_ascii_digit() {
                index += 1;
            }
            let first: u32 = chars[start..index].iter().collect::<String>().parse().ok()?;
            let mut minute = 0u32;
            let mut has_minute = false;
            if index < chars.len() && chars[index] == ':' {
                let minute_start = index + 1;
                let mut end = minute_start;
                while end < chars.len() && chars[end].is_ascii_digit() {
                    end += 1;
                }
                if end == minute_start {
                    continue;
                }
                minute = chars[minute_start..end].iter().collect::<String>().parse().ok()?;
                has_minute = true;
                index = end;
            }
            let rest: String = chars[index..].iter().collect();
            let rest = rest.trim_start();
            let suffix = rest.strip_prefix("am").map(|_| 0u32).or_else(|| rest.strip_prefix("pm").map(|_| 1u32));
            if let Some(meridiem) = suffix {
                if first == 0 || first > 12 || minute > 59 {
                    return None;
                }
                let hour = if meridiem == 1 { if first == 12 { 12 } else { first + 12 } } else if first == 12 { 0 } else { first };
                return Some((hour, minute));
            }
            if has_minute && first <= 23 && minute <= 59 {
                return Some((first, minute));
            }
        } else {
            index += 1;
        }
    }
    None
}

fn parse_time_query(query: &str) -> Option<TimeQuery> {
    let lower = query.to_ascii_lowercase();
    let day = if lower.contains("yesterday") {
        TimelineDay::Yesterday
    } else if lower.contains("today") {
        TimelineDay::Today
    } else {
        TimelineDay::Unspecified
    };
    let (hour, minute) = parse_time_tokens(&lower)?;
    Some(TimeQuery { day, hour, minute })
}

fn local_day_start_ms(year: i32, month: u32, day: u32, offset_minutes: i32) -> u64 {
    LocalNow { year, month, day, hour: 0, minute: 0, second: 0, millisecond: 0, offset_minutes }.epoch_ms()
}

fn previous_day(year: i32, month: u32, day: u32) -> (i32, u32, u32) {
    civil_from_days(days_from_civil(year, month, day) - 1)
}

fn format_clock(ms: u64, offset_minutes: i32) -> String {
    let local = local_from_epoch_ms(ms, offset_minutes);
    format!("{:02}:{:02}", local.hour, local.minute)
}

fn summarize_timeline(entries: &[crate::memory::agent::TimelineEntry], query: Option<&str>, now_ms: u64, local: LocalNow) -> String {
    let query_text = query.map(str::trim).filter(|query| !query.is_empty()).unwrap_or("");
    let lower = query_text.to_ascii_lowercase();
    let today_start = local_day_start_ms(local.year, local.month, local.day, local.offset_minutes);
    let (y_year, y_month, y_day) = previous_day(local.year, local.month, local.day);
    let yesterday_start = local_day_start_ms(y_year, y_month, y_day, local.offset_minutes);
    let today_end = today_start.saturating_add(86_400_000);
    let yesterday_end = today_start;

    let (label, start, end, time_query) = if query_text.is_empty() {
        ("last 24 hours".to_string(), now_ms.saturating_sub(86_400_000), now_ms.saturating_add(1), None)
    } else if lower == "today" || lower == "today's activity" {
        ("today".to_string(), today_start, today_end, None)
    } else if lower == "yesterday" || lower == "yesterday's activity" {
        ("yesterday".to_string(), yesterday_start, yesterday_end, None)
    } else if let Some(parsed) = parse_time_query(query_text) {
        let target_day = match parsed.day {
            TimelineDay::Today => (local.year, local.month, local.day),
            TimelineDay::Yesterday => (y_year, y_month, y_day),
            TimelineDay::Unspecified => {
                let today_target = today_start.saturating_add(u64::from(parsed.hour) * 3_600_000 + u64::from(parsed.minute) * 60_000);
                if today_target > now_ms {
                    (y_year, y_month, y_day)
                } else {
                    (local.year, local.month, local.day)
                }
            }
        };
        let start = local_day_start_ms(target_day.0, target_day.1, target_day.2, local.offset_minutes)
            .saturating_add(u64::from(parsed.hour) * 3_600_000 + u64::from(parsed.minute) * 60_000);
        let label = format!("around {:02}:{:02}", parsed.hour, parsed.minute);
        (label, start, start.saturating_add(3_600_000), Some(parsed))
    } else {
        ("last 24 hours".to_string(), now_ms.saturating_sub(86_400_000), now_ms.saturating_add(1), None)
    };
    let mut selected: Vec<&crate::memory::agent::TimelineEntry> = entries.iter().filter(|entry| entry.at_ms >= start && entry.at_ms < end).collect();
    if let Some(parsed) = time_query {
        if selected.is_empty() {
            if let Some(previous) = entries.iter().filter(|entry| entry.at_ms <= start).max_by_key(|entry| entry.at_ms) {
                return format!(
                    "At {:02}:{:02} you were in {}: {} (since {}).",
                    parsed.hour,
                    parsed.minute,
                    previous.app,
                    previous.title,
                    format_clock(previous.at_ms, local.offset_minutes)
                );
            }
            return format!("Nothing recorded around {:02}:{:02}.", parsed.hour, parsed.minute);
        }
    }
    if selected.is_empty() {
        return format!("Nothing recorded for {label}.");
    }
    selected.sort_by_key(|entry| std::cmp::Reverse(entry.at_ms));
    let total = selected.len();
    let mut lines = vec![format!("Timeline ({label}):")];
    for entry in selected.into_iter().take(8) {
        lines.push(format!(
            "{} {} - {}",
            format_clock(entry.at_ms, local.offset_minutes),
            entry.app,
            entry.title.chars().take(80).collect::<String>()
        ));
    }
    if total > 8 {
        lines.push(format!("... and {} more.", total - 8));
    }
    lines.join("\n")
}

pub(crate) fn summarize_now(query: Option<&str>) -> String {
    let now_ms = now_ms();
    match crate::memory::agent::timeline_entries(now_ms) {
        Ok(entries) => summarize_timeline(&entries, query, now_ms, local_now()),
        Err(error) => error,
    }
}

#[tauri::command]
pub fn timeline_list(range: Option<String>) -> Result<Vec<crate::memory::agent::TimelineEntry>, String> {
    let now_ms = now_ms();
    let local = local_now();
    let lower = range.unwrap_or_default().trim().to_ascii_lowercase();
    let (start, end) = if lower.is_empty() || lower == "7d" || lower == "7 days" {
        (now_ms.saturating_sub(7 * 86_400_000), now_ms.saturating_add(1))
    } else if lower == "all" {
        (0, u64::MAX)
    } else if lower == "today" {
        let start = local_day_start_ms(local.year, local.month, local.day, local.offset_minutes);
        (start, start.saturating_add(86_400_000))
    } else if lower == "yesterday" {
        let (y, m, d) = previous_day(local.year, local.month, local.day);
        let start = local_day_start_ms(y, m, d, local.offset_minutes);
        (start, start.saturating_add(86_400_000))
    } else if lower == "24h" || lower == "1d" {
        (now_ms.saturating_sub(86_400_000), now_ms.saturating_add(1))
    } else if let Some(rest) = lower.strip_suffix('h').and_then(|n| n.parse::<u64>().ok()) {
        (now_ms.saturating_sub(rest.saturating_mul(3_600_000)), now_ms.saturating_add(1))
    } else if let Some(rest) = lower.strip_suffix('d').and_then(|n| n.parse::<u64>().ok()) {
        (now_ms.saturating_sub(rest.saturating_mul(86_400_000)), now_ms.saturating_add(1))
    } else if let Some(rest) = lower.strip_suffix('m').and_then(|n| n.parse::<u64>().ok()) {
        (now_ms.saturating_sub(rest.saturating_mul(60_000)), now_ms.saturating_add(1))
    } else {
        return Err("Timeline range must be 7d, today, yesterday, 24h, <n>h, <n>d, <n>m or all.".into());
    };
    let entries = crate::memory::agent::timeline_entries(now_ms)?;
    Ok(entries.into_iter().filter(|entry| entry.at_ms >= start && entry.at_ms < end).collect())
}

#[tauri::command]
pub fn timeline_clear() -> Result<(), String> {
    crate::memory::agent::timeline_clear()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_local() -> LocalNow {
        LocalNow { year: 2026, month: 12, day: 19, hour: 10, minute: 15, second: 30, millisecond: 0, offset_minutes: 330 }
    }

    fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> u64 {
        LocalNow { year, month, day, hour, minute, second, millisecond: 0, offset_minutes: 330 }.epoch_ms()
    }

    #[test]
    fn timeline_queries_parse_times_and_summarize_focus_changes() {
        let local = fixed_local();
        let now = local_ms(2026, 12, 19, 10, 15, 30);
        let entry = |at: u64, app: &str, title: &str| crate::memory::agent::TimelineEntry { at_ms: at, app: app.into(), title: title.into(), kind: "focus".into() };
        let entries = vec![
            entry(local_ms(2026, 12, 19, 9, 30, 0), "editor", "notes.txt"),
            entry(local_ms(2026, 12, 19, 10, 5, 0), "browser", "docs page"),
            entry(local_ms(2026, 12, 18, 14, 0, 0), "editor", "yesterday draft"),
        ];
        let today = summarize_timeline(&entries, Some("today"), now, local);
        assert!(today.contains("Timeline (today):"), "{today}");
        assert!(today.contains("09:30 editor - notes.txt") && today.contains("10:05 browser - docs page"), "{today}");
        assert!(!today.contains("yesterday draft"), "{today}");
        let yesterday = summarize_timeline(&entries, Some("yesterday"), now, local);
        assert!(yesterday.contains("14:00 editor - yesterday draft"), "{yesterday}");
        let at_3 = summarize_timeline(&entries, Some("what was I doing at 3pm"), now, local);
        assert!(at_3.contains("At 15:00 you were in editor: yesterday draft"), "{at_3}");
        let none = summarize_timeline(&[], Some("today"), now, local);
        assert_eq!(none, "Nothing recorded for today.");
        assert_eq!(parse_time_tokens("at 3pm"), Some((15, 0)));
        assert_eq!(parse_time_tokens("15:30"), Some((15, 30)));
        assert_eq!(parse_time_tokens("12 am"), Some((0, 0)));
        assert_eq!(parse_time_tokens("12:15 pm"), Some((12, 15)));
        assert_eq!(parse_time_tokens("25:00"), None);
        assert_eq!(parse_time_query("today at 9:30").map(|q| (q.day, q.hour, q.minute)), Some((TimelineDay::Today, 9, 30)));
    }
}
