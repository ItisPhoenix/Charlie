//! Local acting primitives: repeat-until, generalized wait conditions, motion tracking and beat-pressed keys.

use std::time::{Duration, Instant};

use crate::act::conditions::{
    parse_hex_color, point_watch_rect, region_pixels, region_matches_color, CheckStats, Until, DEFAULT_COLOR_TOLERANCE,
};
use crate::act::input::VirtualScreen;
use crate::act::track::{fit_motion, moving_centroid, predict_line_crossing, Line};
use crate::platform::audio_loopback::{BeatDetector, LoopbackStream};
use crate::platform::screen_capture::{capture_region_bgra, square_changed};

const REPEAT_DEFAULT_MS: u32 = 120_000;
const TRACK_DEFAULT_MS: u32 = 2_000;
const TRACK_REPORT_LEAD_MS: f64 = 100.0;
const TRACK_MIN_FIT_SAMPLES: usize = 4;
const TRACK_MIN_SPEED_PX_PER_MS: f64 = 0.02;
const TRACK_FOLLOW_MIN_MOVE_PX: f64 = 1.5;
const PRESS_BEAT_DEFAULT_MS: u32 = 30_000;
const PRESS_BEAT_MIN_GAP_MS: f64 = 100.0;

fn stopped(stop: &dyn Fn() -> bool) -> bool {
    stop() || crate::act::take_back::check().is_err()
}

/// Runs one `wait` step: text appear/disappear, region change, colour match, sound onset, or a plain sleep.
pub(super) fn perform_wait(step: &super::Step, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let pixels = matches!(step.state.as_deref(), Some("change" | "color")) || (step.state.is_none() && step.color.is_some());
    let _watch = pixels.then(crate::companion::ScreenWatch::begin);
    match step.state.as_deref() {
        Some("change") => {
            let rect = step_watch_rect(step)?;
            let timeout = u64::from(step.amount.unwrap_or(10_000).min(30_000));
            wait_for_change(rect, timeout, stop)
        }
        Some("color") => {
            let (target, tolerance, rect) = color_spec(
                step.color.as_deref(),
                step.tolerance,
                step.x,
                step.y,
                step.w,
                step.h,
            )?;
            let timeout = u64::from(step.amount.unwrap_or(5_000).min(30_000));
            wait_for_color(target, tolerance, rect, timeout, stop)
        }
        Some("sound") => {
            let timeout = u64::from(step.amount.unwrap_or(10_000).min(30_000));
            wait_for_sound(timeout, stop)
        }
        Some("appear" | "disappear") => {
            let text = step
                .text
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .ok_or("wait needs text: the words to watch for")?;
            let timeout = u64::from(step.amount.unwrap_or(5_000).min(15_000));
            let absent = step.state.as_deref() == Some("disappear");
            super::wait_for_text(text, absent, timeout, stop)
        }
        None => {
            if step.color.is_some() || step.tolerance.is_some() {
                let (target, tolerance, rect) = color_spec(
                    step.color.as_deref(),
                    step.tolerance,
                    step.x,
                    step.y,
                    step.w,
                    step.h,
                )?;
                let timeout = u64::from(step.amount.unwrap_or(5_000).min(30_000));
                return wait_for_color(target, tolerance, rect, timeout, stop);
            }
            if let Some(text) = step.text.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
                let timeout = u64::from(step.amount.unwrap_or(5_000).min(15_000));
                return super::wait_for_text(text, false, timeout, stop);
            }
            settled_wait(u64::from(step.amount.unwrap_or(1_000).min(5_000)), stop, super::screen_activity())
        }
        Some(_) => Err("wait state must be appear, disappear, change, color or sound".into()),
    }
}

/// A shorter wait is timing, such as the beat of a game, and is kept to the millisecond.
const SETTLED_WAIT_MIN_MS: u64 = 1_000;
/// How long the screen has to stay still after a change before the rest of a wait is dropped.
const SETTLED_QUIET: Duration = Duration::from_millis(300);

/// Waits for the screen: ends early once something changed and it went quiet again. A screen that has not reacted yet gets
/// the whole time. `activity` waits up to the given time and says whether anything moved.
fn settled_wait(millis: u64, stop: &dyn Fn() -> bool, mut activity: impl FnMut(Duration) -> bool) -> Result<String, String> {
    if millis < SETTLED_WAIT_MIN_MS {
        return sleep_wait(millis, stop);
    }
    let deadline = Instant::now() + Duration::from_millis(millis);
    let mut last_change: Option<Instant> = None;
    loop {
        if stopped(stop) {
            return Err("stopped".into());
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok("Waited.".into());
        }
        if last_change.is_some_and(|at| now - at >= SETTLED_QUIET) {
            return Ok("Waited until the screen settled.".into());
        }
        if activity((deadline - now).min(Duration::from_millis(15))) {
            last_change = Some(Instant::now());
        }
    }
}

fn sleep_wait(millis: u64, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let deadline = Instant::now() + Duration::from_millis(millis);
    loop {
        if stopped(stop) {
            return Err("stopped".into());
        }
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let slice = deadline.saturating_duration_since(now).min(Duration::from_millis(15));
        std::thread::sleep(slice);
    }
    Ok("Waited.".into())
}

fn screen_metrics() -> Result<VirtualScreen, String> {
    crate::act::input::virtual_screen().ok_or_else(|| "screen metrics unavailable".to_string())
}

fn step_watch_rect(step: &super::Step) -> Result<(i32, i32, i32, i32), String> {
    let vs = screen_metrics()?;
    let (Some(x), Some(y)) = (step.x, step.y) else {
        return Err("wait needs x and y: the spot or region to watch".into());
    };
    match (step.w, step.h) {
        (Some(w), Some(h)) => Ok(region_pixels(vs, x, y, w, h)),
        _ => {
            let center = crate::act::input::screen_fraction_to_pixel(x / 1000.0, y / 1000.0, vs);
            Ok(point_watch_rect(vs, center))
        }
    }
}

fn color_spec(
    color: Option<&str>,
    tolerance: Option<u32>,
    x: Option<f64>,
    y: Option<f64>,
    w: Option<f64>,
    h: Option<f64>,
) -> Result<([u8; 3], u32, (i32, i32, i32, i32)), String> {
    let target = color.and_then(parse_hex_color).ok_or_else(|| "color must be #rrggbb".to_string())?;
    let tolerance = tolerance.unwrap_or(DEFAULT_COLOR_TOLERANCE).min(255);
    let vs = screen_metrics()?;
    let (Some(x), Some(y)) = (x, y) else {
        return Err("color condition needs x and y: the spot or region to match".into());
    };
    let rect = match (w, h) {
        (Some(w), Some(h)) => region_pixels(vs, x, y, w, h),
        _ => {
            let center = crate::act::input::screen_fraction_to_pixel(x / 1000.0, y / 1000.0, vs);
            point_watch_rect(vs, center)
        }
    };
    Ok((target, tolerance, rect))
}

fn hex_color(target: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", target[0], target[1], target[2])
}

fn wait_for_change(rect: (i32, i32, i32, i32), timeout_ms: u64, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let started = Instant::now();
    let deadline = started + Duration::from_millis(timeout_ms);
    let (base_width, base_height, baseline) =
        capture_region_bgra(rect).map_err(|_| "the screen could not be read at that spot".to_string())?;
    let mut stats = CheckStats::default();
    loop {
        if stopped(stop) {
            return Err("stopped".into());
        }
        let check_started = Instant::now();
        let sample = capture_region_bgra(rect);
        let check_elapsed = check_started.elapsed();
        stats.record(check_elapsed);
        if let Ok((width, height, pixels)) = sample {
            if width != base_width || height != base_height || square_changed(&baseline, &pixels) {
                return Ok(format!("Changed {}.", stats.note(started.elapsed().as_millis())));
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "wait timed out: nothing changed at that spot {}",
                stats.note(started.elapsed().as_millis())
            ));
        }
        if check_elapsed < Duration::from_millis(1) {
            std::thread::yield_now();
        }
    }
}

fn wait_for_color(
    target: [u8; 3],
    tolerance: u32,
    rect: (i32, i32, i32, i32),
    timeout_ms: u64,
    stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    let started = Instant::now();
    let deadline = started + Duration::from_millis(timeout_ms);
    let mut stats = CheckStats::default();
    let hex = hex_color(target);
    loop {
        if stopped(stop) {
            return Err("stopped".into());
        }
        let check_started = Instant::now();
        let sample = capture_region_bgra(rect);
        let check_elapsed = check_started.elapsed();
        stats.record(check_elapsed);
        if let Ok((width, height, pixels)) = sample {
            if region_matches_color(&pixels, width, height, target, tolerance) {
                return Ok(format!("Color {hex} matched {}.", stats.note(started.elapsed().as_millis())));
            }
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "wait timed out: color {hex} did not match {}",
                stats.note(started.elapsed().as_millis())
            ));
        }
        if check_elapsed < Duration::from_millis(1) {
            std::thread::yield_now();
        }
    }
}

struct SoundInput {
    stream: LoopbackStream,
    detector: BeatDetector,
    mono: Vec<f32>,
    silence: Vec<f32>,
    last_feed_wall: Instant,
}

impl SoundInput {
    fn open() -> Result<Self, String> {
        let stream = LoopbackStream::open()?;
        let sample_rate = stream.sample_rate();
        let detector = BeatDetector::new(sample_rate);
        let silence = vec![0.0f32; ((sample_rate as usize) / 100).max(1)];
        Ok(Self {
            stream,
            detector,
            mono: Vec::new(),
            silence,
            last_feed_wall: Instant::now(),
        })
    }

    fn poll(&mut self) -> Result<(Vec<f64>, bool), String> {
        let frames = self.stream.read_mono(&mut self.mono, 4096)?;
        if frames > 0 {
            self.last_feed_wall = Instant::now();
            Ok((self.detector.push(&self.mono), true))
        } else if self.last_feed_wall.elapsed() >= Duration::from_millis(10) {
            self.last_feed_wall = Instant::now();
            Ok((self.detector.push(&self.silence), false))
        } else {
            Ok((Vec::new(), false))
        }
    }

    fn elapsed_ms(&self) -> f64 {
        self.detector.elapsed_ms()
    }
}

fn wait_for_sound(timeout_ms: u64, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let mut input = SoundInput::open()?;
    let started = Instant::now();
    let deadline = started + Duration::from_millis(timeout_ms);
    let mut stats = CheckStats::default();
    loop {
        if stopped(stop) {
            return Err("stopped".into());
        }
        let check_started = Instant::now();
        let (onsets, had_frames) = input.poll()?;
        let check_elapsed = check_started.elapsed();
        stats.record(check_elapsed);
        if !onsets.is_empty() {
            return Ok(format!("Heard sound onset {}.", stats.note(started.elapsed().as_millis())));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "wait timed out: no sound onset within {timeout_ms} ms {}",
                stats.note(started.elapsed().as_millis())
            ));
        }
        if !had_frames && check_elapsed < Duration::from_millis(1) {
            std::thread::sleep(Duration::from_millis(1));
        } else if check_elapsed < Duration::from_millis(1) {
            std::thread::yield_now();
        }
    }
}

fn press_keys_now(presses: &[&[String]], stop: &dyn Fn() -> bool) -> Result<(), String> {
    super::refuse_command_line()?;
    for keys in presses {
        if stopped(stop) {
            return Err("stopped".into());
        }
        crate::act::input::send_global_hotkey(keys)?;
    }
    Ok(())
}

/// `press` with `on: "beat"`: presses the keys on each detected (or tempo-predicted) beat.
pub(super) fn perform_press_beat(step: &super::Step, stop: &dyn Fn() -> bool) -> Result<String, String> {
    super::refuse_command_line()?;
    let target = u64::from(step.amount.unwrap_or(1));
    let timeout_ms = u64::from(step.duration.unwrap_or(PRESS_BEAT_DEFAULT_MS).min(120_000));
    let chord = crate::act::input::has_modifier(&step.keys);
    let presses: Vec<&[String]> = if chord {
        vec![step.keys.as_slice()]
    } else {
        step.keys.chunks(1).collect()
    };
    let mut input = SoundInput::open()?;
    let started = Instant::now();
    let deadline = started + Duration::from_millis(timeout_ms);
    let mut pressed = 0u64;
    let mut detected = 0u64;
    let mut predicted = 0u64;
    let mut last_press_ms: Option<f64> = None;
    let mut next_due_ms: Option<f64> = None;
    let mut last_onset_handled: Option<f64> = None;
    while pressed < target {
        if stopped(stop) {
            return Err("stopped".into());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "press beat timed out: pressed {pressed} of {target} beat(s) (no sound beat detected)"
            ));
        }
        let poll_started = Instant::now();
        let (onsets, had_frames) = input.poll()?;
        let now_ms = input.elapsed_ms();
        for onset in onsets {
            if pressed >= target {
                break;
            }
            if last_onset_handled.is_some_and(|last| onset <= last + 1.0) {
                continue;
            }
            last_onset_handled = Some(onset);
            let period = input.detector.period_ms().unwrap_or(0.0);
            if let Some(pressed_at) = last_press_ms {
                if period > 0.0 && onset - pressed_at >= 0.0 && onset - pressed_at < period * 0.35 {
                    next_due_ms = Some(onset + period);
                    continue;
                }
                if onset - pressed_at < PRESS_BEAT_MIN_GAP_MS {
                    continue;
                }
            }
            press_keys_now(&presses, stop)?;
            pressed += 1;
            detected += 1;
            last_press_ms = Some(onset);
            let period = input.detector.period_ms();
            next_due_ms = period.map(|period| onset + period);
        }
        if pressed < target {
            if let (Some(due), Some(period), Some(last_onset)) =
                (next_due_ms, input.detector.period_ms(), input.detector.last_onset_ms())
            {
                let active = now_ms - last_onset <= period * 2.5;
                if !active {
                    next_due_ms = None;
                } else if now_ms >= due {
                    if last_press_ms.is_some_and(|last| due - last < PRESS_BEAT_MIN_GAP_MS) {
                        next_due_ms = Some(due + period);
                    } else {
                        press_keys_now(&presses, stop)?;
                        pressed += 1;
                        predicted += 1;
                        last_press_ms = Some(due);
                        next_due_ms = Some(due + period);
                    }
                }
            }
        }
        if pressed < target && poll_started.elapsed() < Duration::from_millis(1) {
            if had_frames {
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
    let tempo = input
        .detector
        .tempo_bpm()
        .map(|bpm| format!("~{bpm:.0} BPM"))
        .unwrap_or_else(|| "no tempo estimate".into());
    Ok(format!(
        "Pressed {} on {pressed} beat(s) ({detected} detected, {predicted} predicted; {tempo}).",
        step.keys.join(if chord { "+" } else { ", " })
    ))
}

/// `repeat`: runs 1..=8 inner steps until the local condition holds, or a round/time limit stops it.
pub(super) fn perform_repeat(
    step: &super::Step,
    stop: &dyn Fn() -> bool,
    gate: &mut dyn FnMut(&super::Step) -> Result<(), String>,
) -> Result<String, String> {
    let until = step.until.as_ref().ok_or("repeat needs until: a local condition")?;
    let _watch = (until.change.is_some() || until.color.is_some()).then(crate::companion::ScreenWatch::begin);
    let prepared = PreparedUntil::prepare(until)?;
    let max_rounds = step.amount.unwrap_or(super::REPEAT_MAX_ROUNDS).clamp(1, super::REPEAT_MAX_ROUNDS);
    let max_ms = step.duration.unwrap_or(REPEAT_DEFAULT_MS).min(super::REPEAT_MAX_MS);
    let started = Instant::now();
    let deadline = started + Duration::from_millis(u64::from(max_ms));
    let mut rounds = 0u32;
    loop {
        if stopped(stop) {
            return Err("stopped".into());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "stopped after {rounds} round(s) at the {max_ms} ms time limit; condition not met ({})",
                prepared.describe()
            ));
        }
        for (inner_index, inner) in step.steps.iter().enumerate() {
            if stopped(stop) {
                return Err("stopped".into());
            }
            super::cache_resolved_target(None);
            gate(inner).map_err(|error| {
                format!("round {} step {} ({}) failed: {error}", rounds + 1, inner_index + 1, inner.action)
            })?;
            super::perform(inner, stop).map_err(|error| {
                format!("round {} step {} ({}) failed: {error}", rounds + 1, inner_index + 1, inner.action)
            })?;
            if stop() {
                return Err("stopped".into());
            }
        }
        rounds += 1;
        if stopped(stop) {
            return Err("stopped".into());
        }
        if prepared.met()? {
            return Ok(format!(
                "Repeated {rounds} round(s) until {}; stopped after {} ms.",
                prepared.describe(),
                started.elapsed().as_millis()
            ));
        }
        if rounds >= max_rounds {
            return Err(format!(
                "stopped after {rounds} round(s) at the {max_rounds} round limit; condition not met ({})",
                prepared.describe()
            ));
        }
    }
}

enum PreparedUntil {
    Text { text: String, absent: bool },
    Change { rect: (i32, i32, i32, i32), baseline: (u32, u32, Vec<u8>) },
    Color { target: [u8; 3], tolerance: u32, rect: (i32, i32, i32, i32) },
}

impl PreparedUntil {
    fn prepare(until: &Until) -> Result<Self, String> {
        let kinds = u8::from(until.text.is_some())
            + u8::from(until.gone.is_some())
            + u8::from(until.change.is_some())
            + u8::from(until.color.is_some());
        if kinds != 1 {
            return Err("repeat until needs exactly one condition: text, gone, change or color".into());
        }
        if let Some(text) = until.text.as_deref() {
            return Ok(Self::Text { text: text.trim().to_string(), absent: false });
        }
        if let Some(gone) = until.gone.as_deref() {
            return Ok(Self::Text { text: gone.trim().to_string(), absent: true });
        }
        if let Some(region) = until.change {
            let vs = screen_metrics()?;
            let rect = region_pixels(vs, region.x, region.y, region.w, region.h);
            let (width, height, bgra) = capture_region_bgra(rect)
                .map_err(|error| format!("repeat condition could not read the screen region: {error}"))?;
            return Ok(Self::Change { rect, baseline: (width, height, bgra) });
        }
        if until.color.is_some() {
            let (target, tolerance, rect) =
                color_spec(until.color.as_deref(), until.tolerance, until.x, until.y, until.w, until.h)?;
            return Ok(Self::Color { target, tolerance, rect });
        }
        Err("repeat until needs exactly one condition: text, gone, change or color".into())
    }

    fn met(&self) -> Result<bool, String> {
        match self {
            Self::Text { text, absent } => {
                if super::snapshot_needs_refresh(super::WAIT_REFRESH_EVERY) {
                    super::refresh_snapshot_for_wait();
                }
                Ok(super::screen_has_text(text) != *absent)
            }
            Self::Change { rect, baseline } => {
                let (width, height, pixels) = capture_region_bgra(*rect)
                    .map_err(|error| format!("repeat condition could not read the screen region: {error}"))?;
                Ok(width != baseline.0 || height != baseline.1 || square_changed(&baseline.2, &pixels))
            }
            Self::Color { target, tolerance, rect } => {
                let (width, height, pixels) = capture_region_bgra(*rect)
                    .map_err(|error| format!("repeat condition could not read the screen region: {error}"))?;
                Ok(region_matches_color(&pixels, width, height, *target, *tolerance))
            }
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Text { text, absent } => {
                if *absent {
                    format!("text \"{text}\" disappeared")
                } else {
                    format!("text \"{text}\" appeared")
                }
            }
            Self::Change { .. } => "region changed".into(),
            Self::Color { target, .. } => format!("color {} matched", hex_color(*target)),
        }
    }
}

fn normalized_point(vs: VirtualScreen, px: f64, py: f64) -> (f64, f64) {
    (
        (px - f64::from(vs.x)) / f64::from(vs.width.max(1)) * 1000.0,
        (py - f64::from(vs.y)) / f64::from(vs.height.max(1)) * 1000.0,
    )
}

fn point_in_virtual_screen(vs: VirtualScreen, (x, y): (i32, i32)) -> bool {
    x >= vs.x && y >= vs.y && x < vs.x + vs.width as i32 && y < vs.y + vs.height as i32
}

fn ensure_click_point_allowed(point: (i32, i32)) -> Result<(), String> {
    let front = crate::act::stops::front_under_point(point, super::root_window_under_point, |hwnd| {
        super::window_front_for(hwnd, "click", None)
    });
    if let Some(hard) = crate::act::stops::classify(&front, "click", None) {
        return Err(crate::act::stops::refusal(hard));
    }
    if let Some(reason) = crate::confirm::blocked("click", None, None, &[], &front.title, &front.process) {
        return Err(format!("click was not done: {reason}."));
    }
    Ok(())
}

fn wait_for_crossing(eta_ms: f64, stop: &dyn Fn() -> bool) -> Result<(), String> {
    let started = Instant::now();
    let wait = Duration::from_secs_f64(eta_ms.max(0.0) / 1000.0);
    while started.elapsed() < wait {
        if stopped(stop) {
            return Err("stopped".into());
        }
        let left = wait.saturating_sub(started.elapsed());
        if left > Duration::from_millis(1) {
            std::thread::sleep((left - Duration::from_millis(1)).min(Duration::from_millis(2)));
        } else {
            std::thread::yield_now();
        }
    }
    if stopped(stop) {
        return Err("stopped".into());
    }
    Ok(())
}

fn track_follow(
    rect: (i32, i32, i32, i32),
    duration_ms: f64,
    vs: VirtualScreen,
    stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    let started = Instant::now();
    let mut previous: Option<(u32, u32, Vec<u8>)> = None;
    let mut samples: Vec<(f64, f64, f64)> = Vec::new();
    let mut moves = 0usize;
    let mut last_moved: Option<(f64, f64)> = None;
    loop {
        if stopped(stop) {
            return Err("stopped".into());
        }
        if started.elapsed().as_secs_f64() * 1000.0 > duration_ms {
            let last = samples.last().map(|&(_, x, y)| normalized_point(vs, x, y));
            let velocity = fit_motion(&samples)
                .map(|motion| format!("; velocity {:.0},{:.0} px/s", motion.vx * 1000.0, motion.vy * 1000.0))
                .unwrap_or_default();
            let where_text = last
                .map(|(x, y)| format!("; last point ({:.0}, {:.0}) on the 0 to 1000 scale", x.max(0.0), y.max(0.0)))
                .unwrap_or_else(|| "; no moving object detected".into());
            return Ok(format!(
                "Tracked for {} ms; followed {moves} move(s){where_text}{velocity}.",
                started.elapsed().as_millis()
            ));
        }
        let check_started = Instant::now();
        let sample = capture_region_bgra(rect);
        let check_elapsed = check_started.elapsed();
        if let Ok((width, height, pixels)) = sample {
            if let Some((previous_width, previous_height, previous_pixels)) = previous.as_ref() {
                if *previous_width == width && *previous_height == height {
                    if let Some((cx, cy)) = moving_centroid(previous_pixels, &pixels, width, height) {
                        let (gx, gy) = (f64::from(rect.0) + cx, f64::from(rect.1) + cy);
                        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
                        samples.push((elapsed_ms, gx, gy));
                        if last_moved.is_none_or(|(lx, ly)| (lx - gx).hypot(ly - gy) >= TRACK_FOLLOW_MIN_MOVE_PX) {
                            let (fx, fy) = super::fraction((gx.round() as i32, gy.round() as i32))?;
                            if stopped(stop) {
                                return Err("stopped".into());
                            }
                            crate::act::input::mouse_move_screen(fx, fy)?;
                            last_moved = Some((gx, gy));
                            moves += 1;
                        }
                    }
                }
            }
            previous = Some((width, height, pixels));
        }
        if check_elapsed < Duration::from_millis(1) {
            std::thread::yield_now();
        }
    }
}

enum PredictMode {
    Report,
    Click { line: Line, label: String },
}

fn track_predict(
    rect: (i32, i32, i32, i32),
    duration_ms: f64,
    vs: VirtualScreen,
    stop: &dyn Fn() -> bool,
    mode: PredictMode,
) -> Result<String, String> {
    let started = Instant::now();
    let mut previous: Option<(u32, u32, Vec<u8>)> = None;
    let mut samples: Vec<(f64, f64, f64)> = Vec::new();
    loop {
        if stopped(stop) {
            return Err("stopped".into());
        }
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        if elapsed_ms > duration_ms {
            return Err(match &mode {
                PredictMode::Report => format!("track timed out: no moving object found within {} ms", duration_ms as u64),
                PredictMode::Click { .. } => format!("track timed out: no predicted crossing of the line within {} ms", duration_ms as u64),
            });
        }
        let check_started = Instant::now();
        let sample = capture_region_bgra(rect);
        let check_elapsed = check_started.elapsed();
        if let Ok((width, height, pixels)) = sample {
            if let Some((previous_width, previous_height, previous_pixels)) = previous.as_ref() {
                if *previous_width == width && *previous_height == height {
                    if let Some((cx, cy)) = moving_centroid(previous_pixels, &pixels, width, height) {
                        let (gx, gy) = (f64::from(rect.0) + cx, f64::from(rect.1) + cy);
                        let sample_ms = started.elapsed().as_secs_f64() * 1000.0;
                        samples.push((sample_ms, gx, gy));
                        if samples.len() >= TRACK_MIN_FIT_SAMPLES {
                            if let Some(motion) = fit_motion(&samples) {
                                if motion.speed() >= TRACK_MIN_SPEED_PX_PER_MS {
                                    match &mode {
                                        PredictMode::Report => {
                                            let lead = motion.at_ms + TRACK_REPORT_LEAD_MS;
                                            let (px, py) = motion.position_at(lead);
                                            let (nx, ny) = normalized_point(vs, px, py);
                                            return Ok(format!(
                                                "Predicted point ({:.0}, {:.0}) on the 0 to 1000 scale in {:.0} ms (velocity {:.0},{:.0} px/s, acceleration {:.0},{:.0} px/s^2, {} samples).",
                                                nx, ny, TRACK_REPORT_LEAD_MS,
                                                motion.vx * 1000.0, motion.vy * 1000.0,
                                                motion.ax * 1_000_000.0, motion.ay * 1_000_000.0,
                                                motion.samples
                                            ));
                                        }
                                        PredictMode::Click { line, label } => {
                                            if let Some(crossing) = predict_line_crossing(&motion, *line) {
                                                let crossing_elapsed = motion.at_ms + crossing.eta_ms;
                                                let click_point = (crossing.point.0.round() as i32, crossing.point.1.round() as i32);
                                                if crossing_elapsed <= duration_ms && point_in_virtual_screen(vs, click_point) {
                                                    let now_ms = started.elapsed().as_secs_f64() * 1000.0;
                                                    wait_for_crossing(crossing_elapsed - now_ms, stop)?;
                                                    ensure_click_point_allowed(click_point)?;
                                                    if stopped(stop) {
                                                        return Err("stopped".into());
                                                    }
                                                    crate::act::input::mouse_click_pixels_button(
                                                        click_point.0,
                                                        click_point.1,
                                                        crate::act::input::MouseButton::Left,
                                                        false,
                                                    )?;
                                                    let (nx, ny) = normalized_point(vs, crossing.point.0, crossing.point.1);
                                                    return Ok(format!(
                                                        "Tracked {} samples; clicked predicted crossing at ({:.0}, {:.0}) on the 0 to 1000 scale on the {label} line (eta {:.0} ms, velocity {:.0},{:.0} px/s, acceleration {:.0},{:.0} px/s^2).",
                                                        motion.samples, nx, ny, crossing.eta_ms,
                                                        motion.vx * 1000.0, motion.vy * 1000.0,
                                                        motion.ax * 1_000_000.0, motion.ay * 1_000_000.0
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            previous = Some((width, height, pixels));
        }
        if check_elapsed < Duration::from_millis(1) {
            std::thread::yield_now();
        }
    }
}

/// `track`: samples a region at high rate and predicts, follows or reports the moving blob's path.
pub(super) fn perform_track(step: &super::Step, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let (Some(x), Some(y), Some(w), Some(h)) = (step.x, step.y, step.w, step.h) else {
        return Err("track needs x, y, w and h: the 0 to 1000 desktop region to watch".into());
    };
    let vs = screen_metrics()?;
    let rect = region_pixels(vs, x, y, w, h);
    let duration_ms = f64::from(step.duration.unwrap_or(TRACK_DEFAULT_MS).min(30_000));
    let _watch = crate::companion::ScreenWatch::begin();
    match step.then.as_deref() {
        Some("follow") => track_follow(rect, duration_ms, vs, stop),
        Some("report") => track_predict(rect, duration_ms, vs, stop, PredictMode::Report),
        Some("click_at_predicted") => {
            let Some(at) = step.at else {
                return Err("track click_at_predicted needs at: {x: line} or {y: line}".into());
            };
            let (line, label) = if let Some(line_x) = at.x {
                let (px, _) = crate::act::input::screen_fraction_to_pixel((line_x / 1000.0).clamp(0.0, 1.0), 0.0, vs);
                (Line::Vertical(f64::from(px)), format!("x {line_x:.0}"))
            } else if let Some(line_y) = at.y {
                let (_, py) = crate::act::input::screen_fraction_to_pixel(0.0, (line_y / 1000.0).clamp(0.0, 1.0), vs);
                (Line::Horizontal(f64::from(py)), format!("y {line_y:.0}"))
            } else {
                return Err("track at needs exactly one of x or y: the line to cross".into());
            };
            track_predict(rect, duration_ms, vs, stop, PredictMode::Click { line, label })
        }
        Some(_) => Err("track then must be click_at_predicted, follow or report".into()),
        None => Err("track needs then: click_at_predicted, follow or report".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(value: serde_json::Value) -> crate::act::desktop::Step {
        serde_json::from_value(value).expect("step")
    }

    #[test]
    fn wait_and_repeat_reject_bad_conditions_and_stop_without_sleeping() {
        let bad = step(json!({"action": "wait", "state": "bogus"}));
        assert_eq!(perform_wait(&bad, &|| false).unwrap_err(), "wait state must be appear, disappear, change, color or sound");
        let appear = step(json!({"action": "wait", "state": "appear"}));
        assert!(perform_wait(&appear, &|| false).unwrap_err().contains("needs text"));
        let waiting = step(json!({"action": "wait", "amount": 5000}));
        let started = Instant::now();
        assert_eq!(perform_wait(&waiting, &|| true).unwrap_err(), "stopped");
        assert!(started.elapsed() < Duration::from_millis(100), "stop wins before any sleep");

        let mut repeat = step(json!({"action": "repeat", "steps": [{"action": "wait", "amount": 1}]}));
        assert!(perform_repeat(&repeat, &|| false, &mut |_| Ok(())).unwrap_err().contains("repeat needs until"));
        repeat.until = Some(serde_json::from_value(json!({"text": "Done"})).unwrap());
        let started = Instant::now();
        assert_eq!(perform_repeat(&repeat, &|| true, &mut |_| Ok(())).unwrap_err(), "stopped");
        assert!(started.elapsed() < Duration::from_millis(100), "stopped repeat does not run a round");
    }

    #[test]
    fn prepared_until_describes_each_condition_and_rejects_ambiguous_ones() {
        let empty: Until = serde_json::from_value(json!({})).unwrap();
        assert!(PreparedUntil::prepare(&empty).err().expect("ambiguous error").contains("exactly one"));
        let both: Until = serde_json::from_value(json!({"text": "A", "gone": "B"})).unwrap();
        assert!(PreparedUntil::prepare(&both).err().expect("ambiguous error").contains("exactly one"));
        let text = PreparedUntil::Text { text: "Done".into(), absent: false };
        assert_eq!(text.describe(), "text \"Done\" appeared");
        let gone = PreparedUntil::Text { text: "Busy".into(), absent: true };
        assert_eq!(gone.describe(), "text \"Busy\" disappeared");
        let color = PreparedUntil::Color { target: [0, 255, 128], tolerance: 24, rect: (0, 0, 10, 10) };
        assert_eq!(color.describe(), "color #00ff80 matched");
    }

    #[test]
    fn a_long_wait_ends_once_the_screen_changed_and_went_quiet() {
        let timed = |millis: u64, changes_until: u64| {
            let started = Instant::now();
            let report = settled_wait(millis, &|| false, |slice| {
                std::thread::sleep(slice);
                started.elapsed() < Duration::from_millis(changes_until)
            });
            (report.unwrap(), started.elapsed().as_millis() as u64)
        };
        let (report, took) = timed(1_500, 100);
        assert!(report.contains("settled") && took < 1_000, "{report} {took}");
        let (report, took) = timed(1_000, 0);
        assert!(report == "Waited." && took >= 1_000, "a screen that has not reacted yet gets the whole wait: {took}");
        assert!(timed(1_000, 5_000).1 >= 1_000, "a screen that keeps moving gets the whole wait");
        assert!(timed(600, 50).1 >= 600, "a short wait is timing, not waiting for a page");
        assert_eq!(settled_wait(1_500, &|| true, |_| false).unwrap_err(), "stopped");
    }

    #[test]
    fn pure_helpers_map_points_and_colors_without_panics() {
        let vs = VirtualScreen { x: -1920, y: 0, width: 3840, height: 1080 };
        assert_eq!(normalized_point(vs, -1920.0, 0.0), (0.0, 0.0));
        assert_eq!(normalized_point(vs, 0.0, 540.0), (500.0, 500.0));
        assert_eq!(normalized_point(vs, 1920.0, 1080.0), (1000.0, 1000.0));
        let empty = VirtualScreen { x: 10, y: 20, width: 0, height: 0 };
        let point = normalized_point(empty, 10.0, 20.0);
        assert!(point.0.is_finite() && point.1.is_finite());
        assert!(point_in_virtual_screen(vs, (-1920, 0)));
        assert!(point_in_virtual_screen(vs, (-1, 1079)));
        assert!(!point_in_virtual_screen(vs, (-1921, 0)));
        assert!(!point_in_virtual_screen(vs, (0, 1080)));
        assert_eq!(hex_color([0, 255, 128]), "#00ff80");
        assert_eq!(hex_color([0, 0, 0]), "#000000");
        let started = Instant::now();
        assert_eq!(sleep_wait(0, &|| false).unwrap(), "Waited.");
        assert!(started.elapsed() < Duration::from_millis(100));
        assert_eq!(sleep_wait(50, &|| true).unwrap_err(), "stopped");
    }

    #[test]
    #[ignore = "reads the live desktop through DXGI"]
    fn probe_region_check_latency() {
        let monitor = crate::platform::monitors::active_monitor_rect().expect("monitor");
        let rect = (
            monitor.0 + (monitor.2 as i32) / 2 - 50,
            monitor.1 + (monitor.3 as i32) / 2 - 50,
            100,
            100,
        );
        // Warm the DXGI session once, as a running Live screen loop already has; session setup is not a check.
        super::capture_region_bgra(rect).expect("DXGI region warmup");
        let runs = 30u32;
        let mut total_ms = 0.0f64;
        let mut max_ms = 0.0f64;
        for _ in 0..runs {
            let started = std::time::Instant::now();
            let (width, height, pixels) = super::capture_region_bgra(rect).expect("DXGI region capture");
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            assert_eq!((width, height), (100, 100));
            assert_eq!(pixels.len(), 100 * 100 * 4);
            total_ms += elapsed;
            max_ms = max_ms.max(elapsed);
        }
        let average = total_ms / f64::from(runs);
        println!(
            "region check latency: avg {:.2} ms, max {:.2} ms over {runs} checks of 100x100 (monitor {:?})",
            average, max_ms, monitor
        );
        assert!(average < 10.0, "small region check average {:.2} ms exceeds 10 ms", average);
    }
}
