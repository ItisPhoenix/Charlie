//! Per-turn stage timing log. One JSON line per turn; timings and enum names only, never screen data or text.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::brain::BrainKind;
use crate::listen::ListenStyle;

pub(crate) fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

static STOP_STARTED: Mutex<Option<Instant>> = Mutex::new(None);
static LAST_STOP_MS: Mutex<Option<u64>> = Mutex::new(None);

/// Marks the moment a stop was requested so the next halt/release reports stop_ms.
pub(crate) fn note_stop_requested() {
    let mut started = crate::lock_recovering(&STOP_STARTED);
    if started.is_none() {
        *started = Some(Instant::now());
    }
}

/// Marks that acting halted and held input was released; records the elapsed stop latency.
pub(crate) fn note_stop_halted() {
    let started = crate::lock_recovering(&STOP_STARTED).take();
    if let Some(started) = started {
        let ms = elapsed_ms(started);
        // A stop request with no active action must not be paired with a much later turn.
        if ms <= 2000 {
            *crate::lock_recovering(&LAST_STOP_MS) = Some(ms);
        }
    }
}

pub(crate) fn take_stop_ms() -> Option<u64> {
    crate::lock_recovering(&LAST_STOP_MS).take()
}

pub(crate) fn clear_stop_ms() {
    let _ = crate::lock_recovering(&STOP_STARTED).take();
    let _ = crate::lock_recovering(&LAST_STOP_MS).take();
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct TurnTiming {
    pub brain: BrainKind,
    pub listen: ListenStyle,
    #[serde(default)]
    pub fast_lane: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_action_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_ms: Option<u64>,
}

pub(crate) fn path() -> PathBuf {
    crate::downloads::app_data_dir().join("turns.jsonl")
}

pub(crate) fn log_turn_to(file: &Path, entry: &TurnTiming) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut line = serde_json::to_string(entry).map_err(|error| error.to_string())?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .map_err(|error| error.to_string())?;
    file.write_all(line.as_bytes()).map_err(|error| error.to_string())
}

pub(crate) fn log_turn(entry: &TurnTiming) {
    let _ = log_turn_to(&path(), entry);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn sample() -> TurnTiming {
        TurnTiming {
            brain: BrainKind::Local,
            listen: ListenStyle::Wake,
            fast_lane: true,
            first_action_ms: Some(212),
            snapshot_ms: Some(90),
            brain_ms: Some(120),
            judge_ms: Some(9),
            act_ms: Some(35),
            verify_ms: Some(41),
            stop_ms: Some(18),
        }
    }

    #[test]
    fn turns_log_has_stage_timings() {
        let path = std::env::temp_dir().join(format!("charlie-turns-{}.jsonl", uuid::Uuid::new_v4()));
        log_turn_to(&path, &sample()).unwrap();
        let mut without_stop = sample();
        without_stop.stop_ms = None;
        log_turn_to(&path, &without_stop).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let lines: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        for key in ["brain", "listen", "fast_lane", "first_action_ms", "snapshot_ms", "brain_ms", "judge_ms", "act_ms", "verify_ms", "stop_ms"] {
            assert!(lines[0].get(key).is_some(), "{key}");
        }
        assert_eq!(lines[0]["brain"], "local");
        assert_eq!(lines[0]["listen"], "wake");
        assert_eq!(lines[0]["fast_lane"], true);
        assert_eq!(lines[0]["first_action_ms"], 212);
        assert_eq!(lines[0]["snapshot_ms"], 90);
        assert_eq!(lines[0]["brain_ms"], 120);
        assert_eq!(lines[0]["judge_ms"], 9);
        assert_eq!(lines[0]["act_ms"], 35);
        assert_eq!(lines[0]["verify_ms"], 41);
        assert_eq!(lines[0]["stop_ms"], 18);
        assert!(lines[1].get("stop_ms").is_none());
    }

    /// Tests that touch the process-wide stop timers take this lock so they never race.
    static STOP_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn stop_latency_is_captured_after_requested() {
        let _guard = crate::lock_recovering(&STOP_LOCK);
        clear_stop_ms();
        note_stop_requested();
        let started = std::time::Instant::now();
        while started.elapsed() < std::time::Duration::from_millis(2) {
            std::thread::yield_now();
        }
        note_stop_halted();
        let ms = take_stop_ms().expect("stop latency recorded");
        assert!(ms < 1000, "recorded stop latency {ms} ms");
        assert!(take_stop_ms().is_none(), "stop latency is consumed once");
        clear_stop_ms();
    }

    #[test]
    fn a_stale_stop_request_is_not_paired_with_a_much_later_halt() {
        let _guard = crate::lock_recovering(&STOP_LOCK);
        clear_stop_ms();
        let stale = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(106))
            .expect("instant arithmetic");
        *crate::lock_recovering(&STOP_STARTED) = Some(stale);
        note_stop_halted();
        assert!(take_stop_ms().is_none(), "a 106 s old stop request must not be logged as stop latency");
        clear_stop_ms();
    }

    #[test]
    fn scorecard_reports_not_measured_without_data() {
        let temp_dir = std::env::temp_dir().join(format!("charlie-bench-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let results = temp_dir.join("results.csv");
        let turns_path = temp_dir.join("turns.jsonl");
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/run.ps1");
        let targets = [
            "fast-lane action within 300 ms",
            "local brain first action within 2.5 s",
            "any stop halts",
            "at least 18 of 20",
            "at most 1 wrong click",
            "0 wrong clicks on risky",
            "grounded element ids only",
            "done only after verify returns changed",
            "below the gate",
            "at most 2 sentences and 25 words",
            "one spoken answer per request",
            "no line repeated within 20 s",
            "silent tick on success",
            "banned words",
            "focus ring",
        ];
        #[cfg(windows)]
        {
            use std::process::Command;
            let output = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(&script)
                .arg("-Summary")
                .arg("-ResultsPath")
                .arg(&results)
                .arg("-TurnsPath")
                .arg(&turns_path)
                .env_remove("CI")
                .output();
            match output {
                Ok(output) => {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    assert!(output.status.success(), "summary failed: {stdout}\n{stderr}");
                    let mut not_measured = 0usize;
                    for line in stdout.lines() {
                        let trimmed = line.trim_start();
                        assert!(!trimmed.starts_with("PASS"), "a target with no data must not PASS: {line}");
                        if trimmed.starts_with("NOT MEASURED") {
                            not_measured += 1;
                        }
                    }
                    assert!(not_measured >= targets.len(), "{not_measured} NOT MEASURED lines\n{stdout}");
                    for target in targets {
                        assert!(
                            stdout.lines().any(|line| line.trim_start().starts_with("NOT MEASURED") && line.contains(target)),
                            "missing NOT MEASURED for {target}\n{stdout}"
                        );
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let text = std::fs::read_to_string(&script).unwrap();
                    assert!(text.contains("NOT MEASURED") && text.contains("Write-QualityTargets"));
                    for target in targets {
                        assert!(text.contains(target), "missing target {target}");
                    }
                }
                Err(error) => panic!("could not run PowerShell: {error}"),
            }
        }
        #[cfg(not(windows))]
        {
            let text = std::fs::read_to_string(&script).unwrap();
            assert!(text.contains("NOT MEASURED") && text.contains("Write-QualityTargets"));
            for target in targets {
                assert!(text.contains(target), "missing target {target}");
            }
            let _ = (&results, &turns_path);
        }
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn turns_log_has_no_text_or_images() {
        let entry = sample();
        let value = serde_json::to_value(&entry).unwrap();
        let object = value.as_object().unwrap();
        let allowed = [
            "brain", "listen", "fast_lane", "first_action_ms", "snapshot_ms", "brain_ms", "judge_ms", "act_ms",
            "verify_ms", "stop_ms",
        ];
        assert!(object.keys().all(|key| allowed.contains(&key.as_str())), "{object:?}");
        for forbidden in ["text", "typed", "say", "spoken", "transcript", "image", "screenshot", "prompt", "audio", "goal"] {
            assert!(object.get(forbidden).is_none(), "{forbidden}");
        }
        assert!(object.values().all(|field| field.is_boolean() || field.is_number() || field.is_string()));
        let line = serde_json::to_string(&entry).unwrap();
        assert!(!line.contains("data:image") && line.len() < 512, "{line}");
    }
}
