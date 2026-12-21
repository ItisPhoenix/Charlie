//! Local assistant for Gemini Live and Classic: clock, timers, alarms, reminders, stopwatches and note lists.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod memory_tools;

const FILE: &str = "assist.json";
const MAX_SCHEDULED: usize = 50;
const MAX_STOPWATCHES: usize = 50;
const MAX_LISTS: usize = 50;
const MAX_LIST_ITEMS: usize = 200;
const MAX_TEXT_CHARS: usize = 300;
const SENSITIVE_REFUSAL: &str = "Charlie does not store passwords or keys.";
static STATE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
struct AssistState {
    #[serde(default)]
    timers: Vec<Timer>,
    #[serde(default)]
    alarms: Vec<Alarm>,
    #[serde(default)]
    reminders: Vec<Alarm>,
    #[serde(default)]
    stopwatches: Vec<Stopwatch>,
    #[serde(default)]
    lists: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
struct Timer {
    #[serde(default)]
    id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    ends_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
struct Alarm {
    #[serde(default)]
    id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
struct Stopwatch {
    #[serde(default)]
    label: String,
    #[serde(default)]
    started_at_ms: u64,
    #[serde(default)]
    elapsed_ms_paused: u64,
    #[serde(default)]
    running: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FiredKind {
    Timer,
    Alarm,
    Reminder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Fired {
    kind: FiredKind,
    id: String,
    label: String,
    text: String,
}

impl Fired {
    fn note(&self) -> String {
        let kind = match self.kind {
            FiredKind::Timer => "Timer",
            FiredKind::Alarm => "Alarm",
            FiredKind::Reminder => "Reminder",
        };
        let text = self.text.trim();
        if text.is_empty() {
            format!("{kind} \"{}\" finished. Tell the user now in one short sentence.", self.label)
        } else {
            let separator = if text.ends_with(['.', '!', '?']) { "" } else { "." };
            format!("{kind} \"{}\" finished: {text}{separator} Tell the user now in one short sentence.", self.label)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocalNow {
    pub(crate) year: i32,
    pub(crate) month: u32,
    pub(crate) day: u32,
    pub(crate) hour: u32,
    pub(crate) minute: u32,
    pub(crate) second: u32,
    pub(crate) millisecond: u32,
    pub(crate) offset_minutes: i32,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn state_path() -> std::path::PathBuf {
    crate::memory::app_data().join(FILE)
}

fn load_state() -> AssistState {
    std::fs::read(state_path()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save_state(state: &AssistState) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(state).map_err(|_| "Could not save assistant data.".to_string())?;
    crate::platform::keystore::atomic_write(&state_path(), &bytes).map_err(|_| "Could not save assistant data.".to_string())
}

/// Pure: every timer, alarm and reminder due at or before `now_ms`, oldest first.
fn due(state: &AssistState, now_ms: u64) -> Vec<Fired> {
    let mut rows: Vec<(u64, Fired)> = Vec::new();
    for timer in &state.timers {
        if timer.ends_at_ms <= now_ms {
            rows.push((timer.ends_at_ms, Fired { kind: FiredKind::Timer, id: timer.id.clone(), label: timer.label.clone(), text: String::new() }));
        }
    }
    for alarm in &state.alarms {
        if alarm.at_ms <= now_ms {
            rows.push((alarm.at_ms, Fired { kind: FiredKind::Alarm, id: alarm.id.clone(), label: alarm.label.clone(), text: alarm.text.clone() }));
        }
    }
    for reminder in &state.reminders {
        if reminder.at_ms <= now_ms {
            rows.push((reminder.at_ms, Fired { kind: FiredKind::Reminder, id: reminder.id.clone(), label: reminder.label.clone(), text: reminder.text.clone() }));
        }
    }
    rows.sort_by_key(|(at_ms, _)| *at_ms);
    rows.into_iter().map(|(_, fired)| fired).collect()
}

fn remove_fired(state: &mut AssistState, fired: &[Fired]) {
    for item in fired {
        match item.kind {
            FiredKind::Timer => state.timers.retain(|timer| timer.id != item.id),
            FiredKind::Alarm => state.alarms.retain(|alarm| alarm.id != item.id),
            FiredKind::Reminder => state.reminders.retain(|reminder| reminder.id != item.id),
        }
    }
}

pub(crate) fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    (year as i32, month as u32, day as u32)
}

pub(crate) fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year);
    let month = i64::from(month);
    let day = i64::from(day);
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn weekday_name(year: i32, month: u32, day: u32) -> &'static str {
    const NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    let index = (days_from_civil(year, month, day) + 4).rem_euclid(7) as usize;
    NAMES[index]
}

pub(crate) fn local_from_epoch_ms(ms: u64, offset_minutes: i32) -> LocalNow {
    let total = (ms.min(i64::MAX as u64) as i64).saturating_add(i64::from(offset_minutes) * 60_000);
    let days = total.div_euclid(86_400_000);
    let day_ms = total.rem_euclid(86_400_000) as u64;
    let (year, month, day) = civil_from_days(days);
    let hour = (day_ms / 3_600_000) as u32;
    let minute = ((day_ms % 3_600_000) / 60_000) as u32;
    let second = ((day_ms % 60_000) / 1000) as u32;
    let millisecond = (day_ms % 1000) as u32;
    LocalNow { year, month, day, hour, minute, second, millisecond, offset_minutes }
}

impl LocalNow {
    pub(crate) fn epoch_ms(self) -> u64 {
        let days = days_from_civil(self.year, self.month, self.day);
        let local_ms = days
            .saturating_mul(86_400_000)
            .saturating_add(i64::from(self.hour) * 3_600_000)
            .saturating_add(i64::from(self.minute) * 60_000)
            .saturating_add(i64::from(self.second) * 1000)
            .saturating_add(i64::from(self.millisecond));
        local_ms.saturating_sub(i64::from(self.offset_minutes) * 60_000).max(0) as u64
    }
}

#[cfg(windows)]
pub(crate) fn local_now() -> LocalNow {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let time = unsafe { GetLocalTime() };
    if time.wYear == 0 {
        return local_from_epoch_ms(now_ms(), 0);
    }
    let mut zone = TIME_ZONE_INFORMATION::default();
    let zone_id = unsafe { GetTimeZoneInformation(&mut zone) };
    if zone_id == 0xFFFF_FFFF {
        return local_from_epoch_ms(now_ms(), 0);
    }
    let bias = if zone_id == 2 {
        zone.Bias.saturating_add(zone.DaylightBias)
    } else {
        zone.Bias.saturating_add(zone.StandardBias)
    };
    let offset_minutes = -bias;
    LocalNow {
        year: i32::from(time.wYear),
        month: u32::from(time.wMonth),
        day: u32::from(time.wDay),
        hour: u32::from(time.wHour),
        minute: u32::from(time.wMinute),
        second: u32::from(time.wSecond),
        millisecond: u32::from(time.wMilliseconds),
        offset_minutes,
    }
}

#[cfg(not(windows))]
pub(crate) fn local_now() -> LocalNow {
    local_from_epoch_ms(now_ms(), 0)
}

fn format_offset(minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let minutes = minutes.unsigned_abs();
    format!("UTC{sign}{:02}:{:02}", minutes / 60, minutes % 60)
}

fn format_now(local: LocalNow) -> String {
    format!(
        "{:04}-{:02}-{:02} {} {:02}:{:02} {}",
        local.year,
        local.month,
        local.day,
        weekday_name(local.year, local.month, local.day),
        local.hour,
        local.minute,
        format_offset(local.offset_minutes)
    )
}

fn next_alarm_ms(now: LocalNow, hour: u32, minute: u32) -> u64 {
    let later_today = (hour, minute, 0u32, 0u32) > (now.hour, now.minute, now.second, now.millisecond);
    let mut day = days_from_civil(now.year, now.month, now.day);
    if !later_today {
        day += 1;
    }
    let (year, month, date) = civil_from_days(day);
    LocalNow { year, month, day: date, hour, minute, second: 0, millisecond: 0, offset_minutes: now.offset_minutes }.epoch_ms()
}

fn when_label(at_ms: u64, local: LocalNow) -> &'static str {
    let at = local_from_epoch_ms(at_ms, local.offset_minutes);
    if (at.year, at.month, at.day) == (local.year, local.month, local.day) {
        "today"
    } else {
        "tomorrow"
    }
}

fn format_elapsed(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{:02}:{:02}:{:02}", seconds / 3600, (seconds % 3600) / 60, seconds % 60)
}

fn format_remaining(ms: u64) -> String {
    let seconds = ms / 1000 + u64::from(!ms.is_multiple_of(1000));
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let rest = seconds % 60;
    if hours > 0 {
        format!("{hours}h {minutes}m {rest}s")
    } else if minutes > 0 {
        format!("{minutes}m {rest}s")
    } else {
        format!("{rest}s")
    }
}

fn stopwatch_elapsed(stopwatch: &Stopwatch, now_ms: u64) -> u64 {
    if stopwatch.running {
        stopwatch.elapsed_ms_paused.saturating_add(now_ms.saturating_sub(stopwatch.started_at_ms))
    } else {
        stopwatch.elapsed_ms_paused
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn same_id(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn next_id(prefix: &str, state: &AssistState) -> String {
    let mut highest = 0u64;
    for id in state
        .timers
        .iter()
        .map(|item| item.id.as_str())
        .chain(state.alarms.iter().map(|item| item.id.as_str()))
        .chain(state.reminders.iter().map(|item| item.id.as_str()))
    {
        if let Some(number) = id.strip_prefix(prefix).and_then(|rest| rest.parse::<u64>().ok()) {
            highest = highest.max(number);
        }
    }
    format!("{prefix}{}", highest.saturating_add(1))
}

/// Every action accepted by the `assist` tool; also feeds the Live function schema, capability card and error text.
pub(crate) const ACTIONS: &[&str] = &[
    "now",
    "timer",
    "alarm",
    "remind",
    "stopwatch",
    "list",
    "cancel",
    "note",
    "search",
    "recall",
    "remember",
    "learn",
    "forget",
    "edit_memory",
    "undo_memory",
    "reflect",
    "list_documents",
    "skills",
    "forget_skill",
    "timeline",
    "fetch",
    "explore",
];

fn action_arg(args: &Value) -> Result<String, String> {
    let Some(raw) = args.get("action").and_then(Value::as_str) else {
        return Err("action is required.".into());
    };
    let action = raw.trim().to_ascii_lowercase();
    if action.is_empty() {
        return Err("action is required.".into());
    }
    if !ACTIONS.contains(&action.as_str()) {
        return Err(format!("Unknown action. Use {}.", ACTIONS.join(", ")));
    }
    Ok(action)
}

fn bounded_text(text: &str, what: &str) -> Result<(), String> {
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(format!("{what} must be at most {MAX_TEXT_CHARS} characters."));
    }
    if crate::memory::looks_sensitive(text) {
        return Err(SENSITIVE_REFUSAL.into());
    }
    Ok(())
}

fn optional_text_arg(args: &Value, key: &str, default: &str, what: &str) -> Result<String, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default.to_string()),
        Some(Value::String(raw)) => {
            let text = raw.trim();
            if text.is_empty() {
                return Ok(default.to_string());
            }
            bounded_text(text, what)?;
            Ok(text.to_string())
        }
        Some(_) => Err(format!("{what} must be text.")),
    }
}

fn required_text_arg(args: &Value, what: &str) -> Result<String, String> {
    let Some(Value::String(raw)) = args.get("text") else {
        return Err(format!("{what} needs text."));
    };
    let text = raw.trim();
    if text.is_empty() {
        return Err(format!("{what} needs text."));
    }
    bounded_text(text, what)?;
    Ok(text.to_string())
}

fn id_arg(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let value = raw.trim();
            if value.is_empty() {
                return Ok(None);
            }
            if value.chars().count() > 120 {
                return Err(format!("{key} must be at most 120 characters."));
            }
            Ok(Some(value.to_string()))
        }
        Some(Value::Number(number)) => Ok(Some(number.to_string())),
        Some(_) => Err(format!("{key} must be text or a number.")),
    }
}

fn match_arg(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let value = raw.trim();
            if value.is_empty() {
                return Ok(None);
            }
            if value.chars().count() > MAX_TEXT_CHARS {
                return Err(format!("{key} must be at most {MAX_TEXT_CHARS} characters."));
            }
            Ok(Some(value.to_string()))
        }
        Some(_) => Err(format!("{key} must be text.")),
    }
}

fn seconds_arg(args: &Value) -> Result<u64, String> {
    let Some(seconds) = args.get("seconds").and_then(Value::as_f64) else {
        return Err("seconds must be a whole number from 1 to 86400.".into());
    };
    if !seconds.is_finite() || seconds.fract() != 0.0 || !(1.0..=86400.0).contains(&seconds) {
        return Err("seconds must be a whole number from 1 to 86400.".into());
    }
    Ok(seconds as u64)
}

fn clock_arg(args: &Value) -> Result<(u32, u32), String> {
    let Some(raw) = args.get("at").and_then(Value::as_str) else {
        return Err("at must be HH:MM in 24-hour time.".into());
    };
    let raw = raw.trim();
    let Some((hour_text, minute_text)) = raw.split_once(':') else {
        return Err("at must be HH:MM in 24-hour time.".into());
    };
    if hour_text.len() != 2
        || minute_text.len() != 2
        || !hour_text.bytes().all(|byte| byte.is_ascii_digit())
        || !minute_text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err("at must be HH:MM in 24-hour time.".into());
    }
    let hour: u32 = hour_text.parse().map_err(|_| "at must be HH:MM in 24-hour time.".to_string())?;
    let minute: u32 = minute_text.parse().map_err(|_| "at must be HH:MM in 24-hour time.".to_string())?;
    if hour > 23 || minute > 59 {
        return Err("at must be a local time from 00:00 to 23:59.".into());
    }
    Ok((hour, minute))
}

fn ensure_scheduled_room(state: &AssistState) -> Result<(), String> {
    if state.timers.len() + state.alarms.len() + state.reminders.len() >= MAX_SCHEDULED {
        return Err(format!("Too many timers, alarms and reminders (limit {MAX_SCHEDULED})."));
    }
    Ok(())
}

fn cmd_timer(state: &mut AssistState, args: &Value, now_ms: u64, local: LocalNow) -> Result<String, String> {
    let seconds = seconds_arg(args)?;
    let label = optional_text_arg(args, "label", "timer", "label")?;
    ensure_scheduled_room(state)?;
    let id = next_id("t", state);
    let ends_at_ms = now_ms.saturating_add(seconds.saturating_mul(1000));
    state.timers.push(Timer { id: id.clone(), label: label.clone(), ends_at_ms });
    let end = local_from_epoch_ms(ends_at_ms, local.offset_minutes);
    Ok(format!("Timer \"{label}\" ({id}) set; ends at {:02}:{:02}.", end.hour, end.minute))
}

fn cmd_alarm(state: &mut AssistState, args: &Value, local: LocalNow) -> Result<String, String> {
    let (hour, minute) = clock_arg(args)?;
    let label = optional_text_arg(args, "label", "alarm", "label")?;
    ensure_scheduled_room(state)?;
    let at_ms = next_alarm_ms(local, hour, minute);
    let id = next_id("a", state);
    state.alarms.push(Alarm { id: id.clone(), label: label.clone(), text: String::new(), at_ms });
    let when = when_label(at_ms, local);
    Ok(format!("Alarm \"{label}\" ({id}) set for {hour:02}:{minute:02} {when}."))
}

fn cmd_remind(state: &mut AssistState, args: &Value, now_ms: u64, local: LocalNow) -> Result<String, String> {
    let text = required_text_arg(args, "Reminder")?;
    let label = optional_text_arg(args, "label", "reminder", "label")?;
    let has_seconds = args.get("seconds").is_some_and(|value| !value.is_null());
    let has_at = args.get("at").is_some_and(|value| !value.is_null());
    if has_seconds && has_at {
        return Err("Give remind either seconds or at, not both.".into());
    }
    if !has_seconds && !has_at {
        return Err("Reminder needs seconds or at.".into());
    }
    let at_ms = if has_seconds {
        now_ms.saturating_add(seconds_arg(args)?.saturating_mul(1000))
    } else {
        let (hour, minute) = clock_arg(args)?;
        next_alarm_ms(local, hour, minute)
    };
    ensure_scheduled_room(state)?;
    let id = next_id("r", state);
    state.reminders.push(Alarm { id: id.clone(), label: label.clone(), text: text.clone(), at_ms });
    let at = local_from_epoch_ms(at_ms, local.offset_minutes);
    let when = when_label(at_ms, local);
    Ok(format!("Reminder \"{label}\" ({id}) set for {:02}:{:02} {when}: {text}", at.hour, at.minute))
}

fn cmd_stopwatch(state: &mut AssistState, args: &Value, now_ms: u64) -> Result<String, String> {
    let Some(Value::String(raw)) = args.get("state") else {
        return Err("stopwatch needs state start, stop, reset or read.".into());
    };
    let action = raw.trim().to_ascii_lowercase();
    if !matches!(action.as_str(), "start" | "stop" | "reset" | "read") {
        return Err("stopwatch needs state start, stop, reset or read.".into());
    }
    let label = optional_text_arg(args, "label", "stopwatch", "label")?;
    let existing = state.stopwatches.iter().position(|stopwatch| same_name(&stopwatch.label, &label));
    match action.as_str() {
        "start" => {
            if let Some(index) = existing {
                let stopwatch = &mut state.stopwatches[index];
                if stopwatch.running {
                    let elapsed = stopwatch_elapsed(stopwatch, now_ms);
                    return Ok(format!("Stopwatch \"{}\" is already running at {}.", stopwatch.label, format_elapsed(elapsed)));
                }
                stopwatch.started_at_ms = now_ms;
                stopwatch.running = true;
                return Ok(format!("Stopwatch \"{}\" started.", stopwatch.label));
            }
            if state.stopwatches.len() >= MAX_STOPWATCHES {
                return Err(format!("Too many stopwatches (limit {MAX_STOPWATCHES})."));
            }
            state.stopwatches.push(Stopwatch { label: label.clone(), started_at_ms: now_ms, elapsed_ms_paused: 0, running: true });
            Ok(format!("Stopwatch \"{label}\" started."))
        }
        "stop" => {
            let Some(index) = existing else {
                return Err(format!("No stopwatch named \"{label}\"."));
            };
            let stopwatch = &mut state.stopwatches[index];
            if stopwatch.running {
                let elapsed = stopwatch_elapsed(stopwatch, now_ms);
                stopwatch.elapsed_ms_paused = elapsed;
                stopwatch.started_at_ms = 0;
                stopwatch.running = false;
                Ok(format!("Stopwatch \"{}\" stopped at {}.", stopwatch.label, format_elapsed(elapsed)))
            } else {
                Ok(format!("Stopwatch \"{}\" is already stopped at {}.", stopwatch.label, format_elapsed(stopwatch.elapsed_ms_paused)))
            }
        }
        "reset" => {
            let Some(index) = existing else {
                return Err(format!("No stopwatch named \"{label}\"."));
            };
            let stopwatch = &mut state.stopwatches[index];
            stopwatch.started_at_ms = 0;
            stopwatch.elapsed_ms_paused = 0;
            stopwatch.running = false;
            Ok(format!("Stopwatch \"{}\" reset to 00:00:00.", stopwatch.label))
        }
        _ => {
            let Some(index) = existing else {
                return Err(format!("No stopwatch named \"{label}\"."));
            };
            let stopwatch = &state.stopwatches[index];
            let status = if stopwatch.running { "running" } else { "stopped" };
            Ok(format!("Stopwatch \"{}\" {status}: {}.", stopwatch.label, format_elapsed(stopwatch_elapsed(stopwatch, now_ms))))
        }
    }
}

fn list_text(state: &AssistState, now_ms: u64, local: LocalNow) -> String {
    let mut lines = Vec::new();
    for timer in &state.timers {
        let end = local_from_epoch_ms(timer.ends_at_ms, local.offset_minutes);
        lines.push(format!(
            "Timer {} \"{}\": {} left, ends at {:02}:{:02}.",
            timer.id,
            timer.label,
            format_remaining(timer.ends_at_ms.saturating_sub(now_ms)),
            end.hour,
            end.minute
        ));
    }
    for alarm in &state.alarms {
        let at = local_from_epoch_ms(alarm.at_ms, local.offset_minutes);
        lines.push(format!(
            "Alarm {} \"{}\": {} left, at {:02}:{:02}.",
            alarm.id,
            alarm.label,
            format_remaining(alarm.at_ms.saturating_sub(now_ms)),
            at.hour,
            at.minute
        ));
    }
    for reminder in &state.reminders {
        let at = local_from_epoch_ms(reminder.at_ms, local.offset_minutes);
        let text = if reminder.text.is_empty() { String::new() } else { format!(" - {}", reminder.text) };
        lines.push(format!(
            "Reminder {} \"{}\": {} left, at {:02}:{:02}{text}.",
            reminder.id,
            reminder.label,
            format_remaining(reminder.at_ms.saturating_sub(now_ms)),
            at.hour,
            at.minute
        ));
    }
    for stopwatch in &state.stopwatches {
        let status = if stopwatch.running { "running" } else { "stopped" };
        lines.push(format!(
            "Stopwatch \"{}\": {status}, {}.",
            stopwatch.label,
            format_elapsed(stopwatch_elapsed(stopwatch, now_ms))
        ));
    }
    if lines.is_empty() {
        "No active timers, alarms, reminders or stopwatches.".to_string()
    } else {
        lines.join("\n")
    }
}

fn remove_by_id(state: &mut AssistState, id: &str) -> Option<String> {
    if let Some(index) = state.timers.iter().position(|timer| same_id(&timer.id, id)) {
        let item = state.timers.remove(index);
        return Some(format!("Cancelled timer \"{}\" ({}).", item.label, item.id));
    }
    if let Some(index) = state.alarms.iter().position(|alarm| same_id(&alarm.id, id)) {
        let item = state.alarms.remove(index);
        return Some(format!("Cancelled alarm \"{}\" ({}).", item.label, item.id));
    }
    if let Some(index) = state.reminders.iter().position(|reminder| same_id(&reminder.id, id)) {
        let item = state.reminders.remove(index);
        return Some(format!("Cancelled reminder \"{}\" ({}).", item.label, item.id));
    }
    None
}

enum CancelTarget {
    Timer(usize),
    Alarm(usize),
    Reminder(usize),
    Stopwatch(usize),
}

fn cancel_by_label(state: &mut AssistState, label: &str) -> Result<String, String> {
    let mut matches = Vec::new();
    for (index, timer) in state.timers.iter().enumerate() {
        if same_name(&timer.label, label) {
            matches.push(CancelTarget::Timer(index));
        }
    }
    for (index, alarm) in state.alarms.iter().enumerate() {
        if same_name(&alarm.label, label) {
            matches.push(CancelTarget::Alarm(index));
        }
    }
    for (index, reminder) in state.reminders.iter().enumerate() {
        if same_name(&reminder.label, label) {
            matches.push(CancelTarget::Reminder(index));
        }
    }
    for (index, stopwatch) in state.stopwatches.iter().enumerate() {
        if same_name(&stopwatch.label, label) {
            matches.push(CancelTarget::Stopwatch(index));
        }
    }
    if matches.len() > 1 {
        return Err(format!("Multiple items match \"{label}\"; cancel by id."));
    }
    let Some(target) = matches.pop() else {
        return Err(format!("No timer, alarm, reminder or stopwatch matches \"{label}\"."));
    };
    match target {
        CancelTarget::Timer(index) => {
            let item = state.timers.remove(index);
            Ok(format!("Cancelled timer \"{}\" ({}).", item.label, item.id))
        }
        CancelTarget::Alarm(index) => {
            let item = state.alarms.remove(index);
            Ok(format!("Cancelled alarm \"{}\" ({}).", item.label, item.id))
        }
        CancelTarget::Reminder(index) => {
            let item = state.reminders.remove(index);
            Ok(format!("Cancelled reminder \"{}\" ({}).", item.label, item.id))
        }
        CancelTarget::Stopwatch(index) => {
            let item = state.stopwatches.remove(index);
            Ok(format!("Cancelled stopwatch \"{}\".", item.label))
        }
    }
}

fn cmd_cancel(state: &mut AssistState, args: &Value) -> Result<String, String> {
    let id = match_arg(args, "id")?;
    let label = match_arg(args, "label")?;
    if id.is_none() && label.is_none() {
        return Err("cancel needs id or label.".into());
    }
    if let Some(id) = &id {
        if let Some(reply) = remove_by_id(state, id) {
            return Ok(reply);
        }
        if label.is_none() {
            return Err(format!("No timer, alarm or reminder has id \"{id}\"."));
        }
    }
    cancel_by_label(state, label.as_deref().unwrap_or_default())
}

fn cmd_note(state: &mut AssistState, args: &Value) -> Result<String, String> {
    let Some(Value::String(raw_state)) = args.get("state") else {
        return Err("note needs state add, remove, read or clear.".into());
    };
    let action = raw_state.trim().to_ascii_lowercase();
    if !matches!(action.as_str(), "add" | "remove" | "read" | "clear") {
        return Err("note needs state add, remove, read or clear.".into());
    }
    let name = optional_text_arg(args, "list", "notes", "list")?;
    match action.as_str() {
        "add" => {
            let text = required_text_arg(args, "Note")?;
            if !state.lists.contains_key(&name) && state.lists.len() >= MAX_LISTS {
                return Err(format!("Too many note lists (limit {MAX_LISTS})."));
            }
            if state.lists.get(&name).is_some_and(|items| items.len() >= MAX_LIST_ITEMS) {
                return Err(format!("That note list is full (limit {MAX_LIST_ITEMS} items)."));
            }
            let items = state.lists.entry(name.clone()).or_default();
            items.push(text);
            Ok(format!("Added note to \"{name}\" ({} items).", items.len()))
        }
        "remove" => {
            let text = required_text_arg(args, "Note")?;
            let Some(items) = state.lists.get_mut(&name) else {
                return Err(format!("That note is not in \"{name}\"."));
            };
            let Some(index) = items.iter().position(|item| item == &text) else {
                return Err(format!("That note is not in \"{name}\"."));
            };
            items.remove(index);
            let remaining = items.len();
            if remaining == 0 {
                state.lists.remove(&name);
            }
            Ok(format!("Removed note from \"{name}\" ({remaining} left)."))
        }
        "clear" => {
            if state.lists.remove(&name).is_some() {
                Ok(format!("Cleared note list \"{name}\"."))
            } else {
                Ok(format!("Note list \"{name}\" is already empty."))
            }
        }
        _ => {
            let Some(items) = state.lists.get(&name).filter(|items| !items.is_empty()) else {
                return Ok(format!("Note list \"{name}\" is empty."));
            };
            let mut out = format!("Note list \"{name}\" ({}):", items.len());
            for (index, item) in items.iter().enumerate() {
                out.push_str(&format!("\n{}. {item}", index + 1));
            }
            Ok(out)
        }
    }
}

fn execute(state: &mut AssistState, args: &Value, now_ms: u64, local: LocalNow) -> Result<String, String> {
    let action = action_arg(args)?;
    match action.as_str() {
        "now" => Ok(format_now(local)),
        "timer" => cmd_timer(state, args, now_ms, local),
        "alarm" => cmd_alarm(state, args, local),
        "remind" => cmd_remind(state, args, now_ms, local),
        "stopwatch" => cmd_stopwatch(state, args, now_ms),
        "list" => Ok(list_text(state, now_ms, local)),
        "cancel" => cmd_cancel(state, args),
        "note" => cmd_note(state, args),
        _ => Err("Unknown action.".into()),
    }
}

async fn search(args: &Value) -> String {
    let query = match required_text_arg(args, "Search") {
        Ok(query) => query,
        Err(error) => return error,
    };
    match crate::web_search::search(&query).await {
        Ok(reply) => reply,
        Err(error) => error,
    }
}

async fn fetch(args: &Value) -> String {
    let url = match required_text_arg(args, "Fetch") {
        Ok(url) => url,
        Err(error) => return error,
    };
    match crate::web_search::fetch_one(&url).await {
        Ok(reply) => reply,
        Err(error) => error,
    }
}

async fn explore(args: &Value) -> String {
    let goal = match required_text_arg(args, "Explore") {
        Ok(goal) => goal,
        Err(error) => return error,
    };
    let scope = crate::learning::current_scope();
    crate::explore::run(&scope, &goal).await
}

fn skills() -> String {
    crate::learning::assist_skills()
}

fn forget_skill(args: &Value) -> String {
    match id_arg(args, "id") {
        Ok(Some(id)) => crate::learning::assist_forget_skill(&id),
        Ok(None) => "forget_skill needs a skill id.".into(),
        Err(error) => error,
    }
}

fn timeline(args: &Value) -> String {
    let query = match match_arg(args, "text") {
        Ok(query) => query,
        Err(error) => return error,
    };
    let query = match query {
        Some(query) => Some(query),
        None => match match_arg(args, "query") {
            Ok(query) => query,
            Err(error) => return error,
        },
    };
    crate::timeline::summarize_now(query.as_deref())
}

fn run_local(args: &Value) -> String {
    let _guard = crate::lock_recovering(&STATE_LOCK);
    let mut state = load_state();
    let before = state.clone();
    let reply = match execute(&mut state, args, now_ms(), local_now()) {
        Ok(reply) => reply,
        Err(error) => return error,
    };
    if state != before {
        if let Err(error) = save_state(&state) {
            return error;
        }
    }
    reply
}

/// Runs one assist action: memory recall and web search await inside, clock/notes stay local.
pub(crate) async fn run(args: &Value) -> String {
    let action = match action_arg(args) {
        Ok(action) => action,
        Err(error) => return error,
    };
    match action.as_str() {
        "recall" => memory_tools::recall(args).await,
        "remember" => memory_tools::remember(args),
        "learn" => memory_tools::learn(args),
        "forget" => memory_tools::forget(args).await,
        "edit_memory" => memory_tools::edit_memory(args).await,
        "undo_memory" => memory_tools::undo_memory().await,
        "reflect" => memory_tools::reflect(args).await,
        "list_documents" => memory_tools::list_documents(args).await,
        "skills" => skills(),
        "forget_skill" => forget_skill(args),
        "timeline" => timeline(args),
        "fetch" => fetch(args).await,
        "explore" => explore(args).await,
        "search" => search(args).await,
        _ => run_local(args),
    }
}

/// Blocking bridge for the synchronous act step runner (called on its blocking worker).
pub(crate) fn run_blocking(args: &Value) -> String {
    tauri::async_runtime::block_on(run(args))
}

fn tick(now_ms: u64) {
    let fired = {
        let _guard = crate::lock_recovering(&STATE_LOCK);
        let mut state = load_state();
        let fired = due(&state, now_ms);
        if fired.is_empty() {
            return;
        }
        remove_fired(&mut state, &fired);
        if let Err(error) = save_state(&state) {
            eprintln!("charlie assist: {error}");
            return;
        }
        fired
    };
    chime();
    for item in fired {
        crate::live::note_continuous(&item.note());
    }
}

#[cfg(windows)]
fn chime() {
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;
    let _ = unsafe { MessageBeep(MB_ICONASTERISK) };
}

#[cfg(not(windows))]
fn chime() {}

/// Spawns the one background thread that fires due timers, alarms and reminders every 500 ms.
pub(crate) fn start(_app: tauri::AppHandle) {
    if let Err(error) = std::thread::Builder::new().name("charlie-assist".into()).spawn(|| loop {
        std::thread::sleep(Duration::from_millis(500));
        tick(now_ms());
    }) {
        eprintln!("charlie assist thread: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixed_local() -> LocalNow {
        LocalNow { year: 2026, month: 12, day: 19, hour: 10, minute: 15, second: 30, millisecond: 0, offset_minutes: 330 }
    }

    fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> u64 {
        LocalNow { year, month, day, hour, minute, second, millisecond: 0, offset_minutes: 330 }.epoch_ms()
    }

    #[test]
    fn due_fires_only_items_at_or_before_now() {
        let state = AssistState {
            timers: vec![
                Timer { id: "t1".into(), label: "past timer".into(), ends_at_ms: 900 },
                Timer { id: "t2".into(), label: "future timer".into(), ends_at_ms: 1100 },
            ],
            alarms: vec![Alarm { id: "a1".into(), label: "now alarm".into(), text: String::new(), at_ms: 1000 }],
            reminders: vec![Alarm { id: "r1".into(), label: "future reminder".into(), text: "later".into(), at_ms: 1200 }],
            stopwatches: vec![Stopwatch { label: "watch".into(), started_at_ms: 0, elapsed_ms_paused: 0, running: true }],
            ..AssistState::default()
        };
        let fired = due(&state, 1000);
        assert_eq!(fired.len(), 2, "{fired:?}");
        assert_eq!((fired[0].kind, fired[0].label.as_str()), (FiredKind::Timer, "past timer"));
        assert_eq!((fired[1].kind, fired[1].label.as_str()), (FiredKind::Alarm, "now alarm"));
        assert_eq!(due(&state, 899).len(), 0);
        assert_eq!(due(&state, 1100).len(), 3);
        assert_eq!(due(&state, 1200).len(), 4);
    }

    #[test]
    fn alarm_resolves_today_if_later_else_tomorrow() {
        let local = fixed_local();
        let now = local_ms(2026, 12, 19, 10, 15, 30);
        let today = next_alarm_ms(local, 12, 0);
        assert_eq!(today, local_ms(2026, 12, 19, 12, 0, 0));
        assert_eq!(when_label(today, local), "today");
        assert_eq!(next_alarm_ms(local, 9, 0), local_ms(2026, 12, 20, 9, 0, 0));
        assert_eq!(next_alarm_ms(local, 10, 15), local_ms(2026, 12, 20, 10, 15, 0), "same minute already passed");

        let mut state = AssistState::default();
        let reply = execute(&mut state, &json!({ "action": "alarm", "at": "12:00", "label": "lunch" }), now, local).unwrap();
        assert!(reply.contains("today"), "{reply}");
        assert_eq!(state.alarms[0].at_ms, today);
        assert_eq!((state.alarms[0].label.as_str(), state.alarms[0].text.as_str()), ("lunch", ""));
        let reply = execute(&mut state, &json!({ "action": "alarm", "at": "10:15" }), now, local).unwrap();
        assert!(reply.contains("tomorrow"), "{reply}");
        assert!(execute(&mut state, &json!({ "action": "alarm", "at": "9:05" }), now, local).is_err());
    }

    #[test]
    fn stopwatch_start_stop_resume_and_read_arithmetic() {
        let local = fixed_local();
        let mut state = AssistState::default();
        execute(&mut state, &json!({ "action": "stopwatch", "state": "start" }), 1000, local).unwrap();
        assert_eq!(state.stopwatches[0], Stopwatch { label: "stopwatch".into(), started_at_ms: 1000, elapsed_ms_paused: 0, running: true });
        let stopped = execute(&mut state, &json!({ "action": "stopwatch", "state": "stop" }), 6000, local).unwrap();
        assert!(stopped.contains("00:00:05"), "{stopped}");
        assert_eq!((state.stopwatches[0].running, state.stopwatches[0].elapsed_ms_paused), (false, 5000));
        let read = execute(&mut state, &json!({ "action": "stopwatch", "state": "read" }), 9000, local).unwrap();
        assert!(read.contains("00:00:05"), "{read}");
        execute(&mut state, &json!({ "action": "stopwatch", "state": "start" }), 10000, local).unwrap();
        let read = execute(&mut state, &json!({ "action": "stopwatch", "state": "read" }), 17000, local).unwrap();
        assert!(read.contains("00:00:12"), "{read}");
        execute(&mut state, &json!({ "action": "stopwatch", "state": "reset" }), 17000, local).unwrap();
        let read = execute(&mut state, &json!({ "action": "stopwatch", "state": "read" }), 18000, local).unwrap();
        assert!(read.contains("00:00:00"), "{read}");
    }

    #[test]
    fn search_needs_a_bounded_query() {
        let error = tauri::async_runtime::block_on(search(&json!({ "action": "search", "text": "   " })));
        assert_eq!(error, "Search needs text.");
        let error = tauri::async_runtime::block_on(search(&json!({ "action": "search", "text": "x".repeat(MAX_TEXT_CHARS + 1) })));
        assert!(error.contains("300"), "{error}");
        assert_eq!(action_arg(&json!({ "action": "search" })).unwrap(), "search");
    }

    #[test]
    fn memory_actions_validate_before_touching_memory() {
        assert_eq!(action_arg(&json!({ "action": "RECALL" })).unwrap(), "recall");
        assert_eq!(action_arg(&json!({ "action": "remember" })).unwrap(), "remember");
        for (action, label) in [("recall", "Recall"), ("remember", "Remember")] {
            let empty = tauri::async_runtime::block_on(run(&json!({ "action": action, "text": "   " })));
            assert_eq!(empty, format!("{label} needs text."));
            let long = tauri::async_runtime::block_on(run(&json!({ "action": action, "text": "x".repeat(MAX_TEXT_CHARS + 1) })));
            assert!(long.contains("300"), "{long}");
            let refused = tauri::async_runtime::block_on(run(&json!({ "action": action, "text": "my password is hunter2" })));
            assert_eq!(refused, SENSITIVE_REFUSAL);
        }
        assert!(action_arg(&json!({ "action": "remember" })).unwrap().eq("remember"));
    }

    #[test]
    fn note_refuses_sensitive_text() {
        let local = fixed_local();
        let mut state = AssistState::default();
        let refused = execute(&mut state, &json!({ "action": "note", "state": "add", "text": "my password is hunter2" }), 1000, local).unwrap_err();
        assert_eq!(refused, SENSITIVE_REFUSAL);
        assert!(state.lists.is_empty());
        let refused = execute(&mut state, &json!({ "action": "remind", "seconds": 60, "text": "api key is sk-abcdef1234567890" }), 1000, local).unwrap_err();
        assert_eq!(refused, SENSITIVE_REFUSAL);
        assert!(state.reminders.is_empty());
    }

    #[test]
    fn limits_are_enforced() {
        let local = fixed_local();
        let mut state = AssistState::default();
        for _ in 0..MAX_SCHEDULED {
            execute(&mut state, &json!({ "action": "timer", "seconds": 60 }), 1000, local).unwrap();
        }
        let error = execute(&mut state, &json!({ "action": "timer", "seconds": 60 }), 1000, local).unwrap_err();
        assert!(error.contains("limit 50"), "{error}");
        assert!(execute(&mut state, &json!({ "action": "alarm", "at": "12:00" }), 1000, local).is_err());

        let mut notes = AssistState::default();
        let long = "x".repeat(MAX_TEXT_CHARS + 1);
        let error = execute(&mut notes, &json!({ "action": "note", "state": "add", "text": long }), 1000, local).unwrap_err();
        assert!(error.contains("300"), "{error}");
        let ok = "x".repeat(MAX_TEXT_CHARS);
        assert!(execute(&mut notes, &json!({ "action": "note", "state": "add", "text": ok }), 1000, local).is_ok());
        notes.lists.insert("full".into(), (0..MAX_LIST_ITEMS).map(|index| format!("note {index}")).collect());
        let error = execute(&mut notes, &json!({ "action": "note", "state": "add", "list": "full", "text": "one more" }), 1000, local).unwrap_err();
        assert!(error.contains("200"), "{error}");
        let mut many = AssistState::default();
        for index in 0..MAX_LISTS {
            many.lists.insert(format!("list {index}"), Vec::new());
        }
        let error = execute(&mut many, &json!({ "action": "note", "state": "add", "list": "one more", "text": "hello" }), 1000, local).unwrap_err();
        assert!(error.contains("50"), "{error}");
        execute(&mut many, &json!({ "action": "note", "state": "clear", "list": "list 0" }), 1000, local).unwrap();
        assert!(execute(&mut many, &json!({ "action": "note", "state": "add", "list": "one more", "text": "hello" }), 1000, local).is_ok());
    }

    #[test]
    fn now_formats_weekday_time_and_offset_and_reads_local_clock() {
        assert_eq!(format_now(fixed_local()), "2026-12-19 Saturday 10:15 UTC+05:30");
        assert_eq!(format_offset(-240), "UTC-04:00");
        let live = local_now();
        assert!((1..=12).contains(&live.month) && (1..=31).contains(&live.day), "{live:?}");
        assert!(live.hour < 24 && live.minute < 60 && live.second < 60, "{live:?}");
        assert!(live.offset_minutes.abs() <= 16 * 60, "{live:?}");
        if !cfg!(windows) {
            assert_eq!(live.offset_minutes, 0);
        }
    }

    #[test]
    fn assist_args_handle_bounds_types_unicode_and_control_characters() {
        assert_eq!(action_arg(&json!({})).unwrap_err(), "action is required.");
        assert_eq!(action_arg(&json!({"action": "  "})).unwrap_err(), "action is required.");
        assert_eq!(action_arg(&json!({"action": 5})).unwrap_err(), "action is required.");
        assert_eq!(action_arg(&json!({"action": " NOW "})).unwrap(), "now");
        assert!(action_arg(&json!({"action": "sleep"})).unwrap_err().contains("Unknown action"));
        assert!(seconds_arg(&json!({"seconds": 1})).is_ok());
        assert!(seconds_arg(&json!({"seconds": 86400})).is_ok());
        for bad in [json!({"seconds": 0}), json!({"seconds": 86401}), json!({"seconds": 1.5}), json!({"seconds": "60"}), json!({"seconds": -1}), json!({})] {
            assert_eq!(seconds_arg(&bad).unwrap_err(), "seconds must be a whole number from 1 to 86400.", "{bad}");
        }
        for good in ["00:00", "09:05", " 23:59 "] {
            assert!(clock_arg(&json!({"at": good})).is_ok(), "{good}");
        }
        for bad in ["24:00", "12:60", "9:05", "12:5", "12-05", "ab:cd", "12:05:00", "１２:００"] {
            assert!(clock_arg(&json!({"at": bad})).is_err(), "{bad}");
        }
        assert!(clock_arg(&json!({"at": "24:00"})).unwrap_err().contains("00:00 to 23:59"));
        assert!(clock_arg(&json!({"at": "12-05"})).unwrap_err().contains("HH:MM"));
        assert_eq!(optional_text_arg(&json!({"label": "  "}), "label", "default", "Label").unwrap(), "default");
        assert_eq!(optional_text_arg(&json!({"label": "  é  "}), "label", "default", "Label").unwrap(), "é");
        assert!(optional_text_arg(&json!({"label": 5}), "label", "default", "Label").is_err());
        assert!(required_text_arg(&json!({"text": "   "}), "Note").unwrap_err().contains("needs text"));
        assert!(required_text_arg(&json!({"text": "é".repeat(300)}), "Note").is_ok());
        assert!(required_text_arg(&json!({"text": "é".repeat(301)}), "Note").unwrap_err().contains("300"));
        assert_eq!(bounded_text(&"é".repeat(300), "label").is_ok(), true);
        assert!(match_arg(&json!({"list": 5}), "list").is_err());
        assert_eq!(match_arg(&json!({"list": "  "}), "list").unwrap(), None);
        assert!(match_arg(&json!({"list": "x".repeat(301)}), "list").is_err());
        let local = fixed_local();
        let mut state = AssistState::default();
        assert!(execute(&mut state, &json!({"action": "now"}), 1, local).unwrap().contains("2026-12-19"));
        assert!(execute(&mut state, &json!({"action": "timer", "seconds": 0}), 1, local).is_err());
        assert!(execute(&mut state, &json!({"action": "remind", "seconds": 1, "text": "é".repeat(301)}), 1, local).is_err());
        assert!(execute(&mut state, &json!({"action": "note", "state": "add", "list": "é".repeat(301), "text": "x"}), 1, local).is_err());
        assert!(execute(&mut state, &json!({"action": "note", "state": "add", "list": "é".repeat(300), "text": "x"}), 1, local).is_ok());
    }

    #[test]
    fn timer_reminder_list_cancel_and_notes_round_trip() {
        let local = fixed_local();
        let now = local_ms(2026, 12, 19, 10, 15, 30);
        let mut state = AssistState::default();
        execute(&mut state, &json!({ "action": "timer", "seconds": 90, "label": "tea" }), now, local).unwrap();
        execute(&mut state, &json!({ "action": "remind", "seconds": 120, "label": "stretch", "text": "stand up" }), now, local).unwrap();
        let listed = execute(&mut state, &json!({ "action": "list" }), now, local).unwrap();
        assert!(listed.contains("tea") && listed.contains("1m 30s"), "{listed}");
        assert!(listed.contains("stand up") && listed.contains("2m 0s"), "{listed}");
        let cancelled = execute(&mut state, &json!({ "action": "cancel", "label": "tea" }), now, local).unwrap();
        assert!(cancelled.contains("Cancelled timer"), "{cancelled}");
        assert!(state.timers.is_empty());
        execute(&mut state, &json!({ "action": "note", "state": "add", "text": "buy milk" }), now, local).unwrap();
        let read = execute(&mut state, &json!({ "action": "note", "state": "read" }), now, local).unwrap();
        assert!(read.contains("buy milk"), "{read}");
        execute(&mut state, &json!({ "action": "note", "state": "remove", "text": "buy milk" }), now, local).unwrap();
        assert!(!state.lists.contains_key("notes"));
        let read = execute(&mut state, &json!({ "action": "note", "state": "read" }), now, local).unwrap();
        assert!(read.contains("empty"), "{read}");
    }
}
