//! Charlie's hands, ported from Charlie Buddy: reads the front window's UI Automation elements and acts on them with the real mouse and keyboard, in process. No model here; the brain or Gemini Live decides what to do.

use serde::Deserialize;
use serde_json::{json, Value};
use super::typing::{readback_matches, TypeMode};
use crate::act::conditions::{parse_hex_color, At, Until};
use crate::frame_gate::ChangedBox;
use crate::system::default_browser::is_browser;
use crate::platform::traits::{Snapshot as PlatformSnapshot, SnapshotRequest};
#[cfg(windows)]
use crate::platform::traits::SnapshotElement as PlatformSnapshotElement;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[path = "desktop_focus.rs"]
mod desktop_focus;
use desktop_focus::*;
#[path = "desktop_windows.rs"]
mod desktop_windows;
pub(crate) use desktop_windows::{desktop_map, unique_folded_match, window_matches, EDGES};
#[path = "primitives.rs"]
mod primitives;
use primitives::*;

#[derive(Debug, Clone, PartialEq, Default, Deserialize)] #[serde(deny_unknown_fields)] pub(crate) struct Step {
    pub action: String, // targets are element id + name, exact visible name, name + x/y, or a free 0..1000 point
    #[serde(default)]
    pub id: Option<usize>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    /// What an x,y click is aimed at, in a few words; the pointer model refines the point with it.
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub w: Option<f64>,
    #[serde(default)]
    pub h: Option<f64>,
    #[serde(default)]
    pub to_id: Option<usize>,
    #[serde(default)]
    pub to_name: Option<String>,
    #[serde(default)]
    pub to_x: Option<f64>,
    #[serde(default)]
    pub to_y: Option<f64>,
    /// For drag: relative end offset on the 0..1000 desktop scale.
    #[serde(default)]
    pub dx: Option<f64>,
    #[serde(default)]
    pub dy: Option<f64>,
    /// For drag: which part of a named/id start item to grab (edge/corner name or center).
    #[serde(default)]
    pub from: Option<String>,
    /// For resize: edge or corner to drag (`left`, `right`, `top`, `bottom`, `top_left`, `top_right`, `bottom_left`, `bottom_right`).
    #[serde(default)]
    pub edge: Option<String>,
    /// For resize: new size as a percentage of the current size (20 to 400).
    #[serde(default)]
    pub percent: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub amount: Option<u32>,
    /// For wait: "appear", "disappear", "change", "color" or "sound".
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub tolerance: Option<u32>,
    /// Milliseconds: max duration for track, repeat and press on beat.
    #[serde(default)]
    pub duration: Option<u32>,
    /// For repeat: the local condition that stops the rounds.
    #[serde(default)]
    pub until: Option<Until>,
    /// For repeat: 1 to 8 steps re-run each round.
    #[serde(default)]
    pub steps: Vec<Step>,
    /// For track: click_at_predicted, follow or report.
    #[serde(default)]
    pub then: Option<String>,
    /// For track click_at_predicted: the vertical (x) or horizontal (y) line to cross.
    #[serde(default)]
    pub at: Option<At>,
    /// For press: "beat" presses keys on detected/predicted beats.
    #[serde(default)]
    pub on: Option<String>,
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default)]
    pub window: Option<String>,
    /// Set by the model on a step the user is asked about first: "pay", "delete" or "send".
    #[serde(default)]
    pub asks: Option<String>,
    /// Arguments object for local tool steps (`assist`, `system`).
    #[serde(default)]
    pub args: Option<Value>,
}

pub(crate) const MAX_STEPS: usize = 10;
/// Serialized size limit for an `assist` or `system` step's args object.
pub(crate) const MAX_ARGS_BYTES: usize = 8 * 1024;
const REPEAT_MAX_INNER: usize = 8;
const REPEAT_MAX_ROUNDS: u32 = 200;
const REPEAT_MAX_MS: u32 = 120_000;
const TRACK_MAX_MS: u32 = 30_000;
const PRESS_BEAT_MAX_MS: u32 = 120_000;

const TYPE_LIMIT: usize = 20_000;
const NOTES_PER_APP: usize = 3;
const ROLES: [&str; 17] = [
    "button", "checkbox", "combobox", "edit", "link", "listitem", "menuitem", "radio", "slider", "tab",
    "treeitem", "item", "splitbutton", "text", "image", "document", "group",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemSource {
    Uia,
    Ocr,
    Icon,
    Ground,
}

impl ItemSource {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Uia => "uia",
            Self::Ocr => "ocr",
            Self::Icon => "icon",
            Self::Ground => "ground",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Element {
    /// 1-based id in the rendered list this element belongs to.
    id: usize,
    role: &'static str,
    name: String,
    value: String,
    rect: (i32, i32, i32, i32), // physical pixels: left, top, right, bottom
    /// Top-level window the item belongs to (0 when unknown).
    window: isize,
    window_title: String,
    source: ItemSource,
    runtime_id: Option<String>,
    password: bool,
    enabled: bool,
    offscreen: bool,
}

#[derive(Clone)]
struct Snapshot {
    /// Lesson key: the app's exe, plus the site for a browser.
    key: String,
    /// The window the list was read from; keyboard and id steps act only while it is in front.
    window: isize,
    elements: Vec<Element>,
    /// What was on the screen too but did not fit in the list. Only a name can reach it.
    unlisted: Vec<Element>,
    generation: u64,
    focused: String,
    foreground: isize,
    page: u32,
    read_at: Instant,
    frame_seq: u64,
}

/// Read-only view of a listed item for the frame gate.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ItemSnapshot {
    pub id: usize,
    pub source: &'static str,
    pub role: &'static str,
    pub name: String,
    pub value: String,
    pub rect: (i32, i32, i32, i32),
}

/// Read-only summary of the current screen list.
#[derive(Debug, Clone)]
pub(crate) struct ScreenSummary {
    pub generation: u64,
    pub items: Vec<ItemSnapshot>,
    pub focused: String,
    pub foreground: isize,
}

static LAST: Mutex<Option<Snapshot>> = Mutex::new(None);
/// Bumped when a question sets or clears the list, so a look still running from a cancelled act never replaces it.
static ITEMS_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Last usable non-Charlie foreground window, so push-to-talk focus on Charlie's own window does not pick a random window.
static LAST_USER_WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Monotonic snapshot generation, starting at 1.
static SNAPSHOT_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Rectangle of the last target Charlie resolved or acted on, kept strongest in ranking.
static LAST_TARGET: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

const LAST_TARGET_BOOST: i32 = 1000;
const TARGET_POINT_RADIUS: i32 = 8;
const ICON_REFERENCE_NAME_CHARS: usize = 24;
const SNAPSHOT_STALE_AFTER: Duration = Duration::from_millis(1500);
static FRAME_CHANGE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A captured frame's pixels changed, so an earlier snapshot's ids must be grounded again before acting.
pub(crate) fn note_frame_change() {
    FRAME_CHANGE_SEQ.fetch_add(1, Ordering::AcqRel);
}

fn frame_change_seq() -> u64 {
    FRAME_CHANGE_SEQ.load(Ordering::Acquire)
}

fn next_snapshot_generation() -> u64 {
    SNAPSHOT_GEN.fetch_add(1, Ordering::AcqRel)
}

fn snapshot_with(key: String, window: isize, page: u32, elements: Vec<Element>) -> Snapshot {
    let read_at = Instant::now();
    let frame_seq = frame_change_seq();
    Snapshot {
        key,
        window,
        elements,
        unlisted: Vec::new(),
        generation: next_snapshot_generation(),
        focused: focused_descriptor(),
        foreground: foreground(),
        page,
        read_at,
        frame_seq,
    }
}

fn snapshot_is_stale_at(snapshot: &Snapshot, now: Instant, change_seq: u64) -> bool {
    now.saturating_duration_since(snapshot.read_at) >= SNAPSHOT_STALE_AFTER || change_seq > snapshot.frame_seq
}

fn snapshot_is_stale(snapshot: &Snapshot) -> bool {
    snapshot_is_stale_at(snapshot, Instant::now(), frame_change_seq())
}

impl Snapshot {
    fn summary(&self) -> ScreenSummary {
        ScreenSummary {
            generation: self.generation,
            items: self
                .elements
                .iter()
                .map(|element| ItemSnapshot {
                    id: element.id,
                    source: element.source.as_str(),
                    role: element.role,
                    name: element.name.clone(),
                    value: element.value.clone(),
                    rect: element.rect,
                })
                .collect(),
            focused: self.focused.clone(),
            foreground: self.foreground,
        }
    }
}

fn last_target_rect() -> Option<(i32, i32, i32, i32)> {
    *crate::lock_recovering(&LAST_TARGET)
}

fn record_last_target(rect: (i32, i32, i32, i32)) {
    if has_area(rect) {
        *crate::lock_recovering(&LAST_TARGET) = Some(rect);
    }
}

fn rects_overlap(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> bool {
    a.0 < b.2 && a.2 > b.0 && a.1 < b.3 && a.3 > b.1
}

/// One-shot target resolved by the pre-step safety/grounding check so `perform` never re-reads UIA twice.
static CACHED_TARGET: Mutex<Option<ResolvedTarget>> = Mutex::new(None);

pub(crate) fn cache_resolved_target(target: Option<ResolvedTarget>) {
    *crate::lock_recovering(&CACHED_TARGET) = target;
}

fn take_cached_target() -> Option<ResolvedTarget> {
    crate::lock_recovering(&CACHED_TARGET).take()
}

/// Clickable roles eligible for plain-point snapping and tie-breaking among exact-name matches.
const CLICKABLE: &[&str] = &["link", "button", "menuitem", "tab", "checkbox", "radio", "listitem", "treeitem"];
/// Area ceiling (px^2) below which a plain x,y click snaps to a named clickable control under the point.
const PLAIN_SNAP_MAX_AREA: i64 = 200 * 80;
/// Maximum parent hops walked via the UIA control view TreeWalker when comparing runtime ids.
const AIM_MAX_PARENTS: usize = 5;

fn rect_area(rect: (i32, i32, i32, i32)) -> i64 {
    i64::from((rect.2 - rect.0).max(0)) * i64::from((rect.3 - rect.1).max(0))
}

/// Pure: whether `ElementFromPoint` matches the target. Accepts the point element being the target or a
/// descendant of it (within `AIM_MAX_PARENTS` hops), or the target being a descendant of the point element
/// when the point element's rect is within 2x the target's area.
fn point_element_matches(
    target_id: &str,
    target_rect: (i32, i32, i32, i32),
    point_ancestors: &[String],
    target_ancestors: &[String],
    point_rect: (i32, i32, i32, i32),
) -> bool {
    if target_id.trim().is_empty() {
        return false;
    }
    if point_ancestors.iter().take(AIM_MAX_PARENTS + 1).any(|id| id == target_id) {
        return true;
    }
    let Some(point_id) = point_ancestors.first().filter(|id| !id.trim().is_empty()) else {
        return false;
    };
    if !target_ancestors.iter().take(AIM_MAX_PARENTS + 1).any(|id| id == point_id) {
        return false;
    }
    let target_area = rect_area(target_rect);
    let point_area = rect_area(point_rect);
    target_area > 0 && point_area > 0 && point_area <= target_area.saturating_mul(2)
}

/// Pure: a text field drawn right over a piece of text, as a title that turns into a field when pressed. Pressing the text means the field.
fn field_over_text(text: (i32, i32, i32, i32), role: &str, field: (i32, i32, i32, i32)) -> bool {
    is_text_field_role(role) && rect_iou(text, field) >= 0.5
}

/// Pure: the control in a newer list, whatever number it has there.
fn listed_again(elements: &[Element], target: &super::background::ResolvedTarget) -> Option<Element> {
    elements.iter().find(|element| element.runtime_id.as_deref() == Some(target.runtime_id.as_str())).cloned()
}

/// The text field that has the keyboard.
#[derive(Debug, Clone, PartialEq)]
struct Cursor {
    id: String,
    role: String,
    name: String,
    rect: (i32, i32, i32, i32),
}

/// Pure: the keyboard is still in the field it was in before the click, and that is not the field that was clicked.
fn cursor_stayed(held: &Cursor, now: &Cursor, target: &super::background::ResolvedTarget) -> bool {
    now.id == held.id && now.id != target.runtime_id && now.name != target.name && !rects_overlap(now.rect, target.rect)
}

/// Before a click on a text field: the field that has the keyboard now, to tell afterwards whether the click moved it.
fn cursor_before(target: Option<&ResolvedTarget>) -> Option<Cursor> {
    target.and_then(|target| target.uia.as_ref()).filter(|uia| is_text_field_role(&uia.role)).and_then(|_| text_cursor())
}

/// A page that is still loading can keep or take back the keyboard, and the text would go into the wrong field.
fn move_cursor_into(target: Option<&ResolvedTarget>, held: Option<&Cursor>) -> Result<(), String> {
    let (Some(uia), Some(held)) = (target.and_then(|target| target.uia.as_ref()), held) else { return Ok(()) };
    let stayed = || text_cursor().filter(|now| cursor_stayed(held, now, uia));
    if stayed().is_none() {
        return Ok(());
    }
    focus_element(uia);
    let started = Instant::now();
    while let Some(now) = stayed() {
        if started.elapsed() >= CURSOR_WAIT {
            return Err(format!(
                "the click did not put the text cursor in {} \"{}\": it is still in {} \"{}\", so nothing was typed. Look again and try another way",
                uia.role, uia.name, now.role, now.name
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

const CURSOR_WAIT: Duration = Duration::from_millis(200);

const POINTER_CROP_SIZE_PX: u32 = 600;
const POINTER_TIMEOUT_MS: u64 = 1500;
/// Finding an unlisted target has no point to fall back on, so it may wait for a busy model.
const POINTER_FIND_TIMEOUT_MS: u64 = 8000;
/// How close the two looks must land. Measured: 2 to 3 px apart for things that were there, 24 px and more for things that were not.
const POINTER_AGREE_PX: i32 = 12;

thread_local! {
    static IN_REPEAT_BATCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct RepeatBatchGuard(bool);

impl RepeatBatchGuard {
    fn enter(active: bool) -> Self {
        let prev = IN_REPEAT_BATCH.with(|flag| {
            let old = flag.get();
            if active {
                flag.set(true);
            }
            old
        });
        Self(prev)
    }
}

impl Drop for RepeatBatchGuard {
    fn drop(&mut self) {
        IN_REPEAT_BATCH.with(|flag| flag.set(self.0));
    }
}

fn in_repeat_batch() -> bool {
    IN_REPEAT_BATCH.with(std::cell::Cell::get)
}

/// Pure: whether a plain x,y click qualifies for pointer-model crop refinement.
fn should_refine_plain_click(description: &str, repeated: bool) -> bool {
    if repeated {
        return false;
    }
    let trimmed = description.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower != "document" && !lower.starts_with("document \"")
}

/// Pure: whether a control is a small named clickable control eligible for UIA snapping.
fn is_small_snap_control(role: &str, name: &str, rect: (i32, i32, i32, i32)) -> bool {
    let area = rect_area(rect);
    !name.trim().is_empty()
        && CLICKABLE.iter().any(|candidate| role.eq_ignore_ascii_case(candidate))
        && area > 0
        && area < PLAIN_SNAP_MAX_AREA
}

/// Pure: computes a clamped crop box (left, top, right, bottom) centered near `(px, py)` inside a `frame_w x frame_h` frame.
fn pointer_crop_bounds(px: i32, py: i32, frame_w: u32, frame_h: u32, size: u32) -> Option<(i32, i32, i32, i32)> {
    if frame_w == 0 || frame_h == 0 || size == 0 {
        return None;
    }
    let crop_w = size.min(frame_w) as i32;
    let crop_h = size.min(frame_h) as i32;
    let max_left = (frame_w as i32).saturating_sub(crop_w);
    let max_top = (frame_h as i32).saturating_sub(crop_h);
    let left = (px - crop_w / 2).clamp(0, max_left);
    let top = (py - crop_h / 2).clamp(0, max_top);
    Some((left, top, left + crop_w, top + crop_h))
}

/// Pure: maps a 0..=1000 coordinate inside a crop `(left, top, right, bottom)` back to desktop physical pixels.
/// Returns `None` if the point is non-finite, out of `0..=1000`, or outside the crop bounds.
fn map_pointer_crop_point(
    crop: (i32, i32, i32, i32),
    norm_x: f64,
    norm_y: f64,
    origin_x: i32,
    origin_y: i32,
) -> Option<(i32, i32)> {
    if !norm_x.is_finite() || !norm_y.is_finite() || !(0.0..=1000.0).contains(&norm_x) || !(0.0..=1000.0).contains(&norm_y) {
        return None;
    }
    let width = crop.2.saturating_sub(crop.0);
    let height = crop.3.saturating_sub(crop.1);
    if width <= 0 || height <= 0 {
        return None;
    }
    let cx = f64::from(crop.0) + (norm_x / 1000.0) * f64::from(width);
    let cy = f64::from(crop.1) + (norm_y / 1000.0) * f64::from(height);
    if cx < f64::from(crop.0) || cx > f64::from(crop.2) || cy < f64::from(crop.1) || cy > f64::from(crop.3) {
        return None;
    }
    Some((origin_x + cx.round() as i32, origin_y + cy.round() as i32))
}

/// Pure: snaps a plain x,y click to a small named clickable control's aim point; leaves large panes and
/// non-clickable controls at the exact requested coordinates.
fn snap_plain_point(requested: (i32, i32), role: &str, name: &str, rect: (i32, i32, i32, i32)) -> (i32, i32) {
    if is_small_snap_control(role, name, rect) {
        aim_point(role, rect)
    } else {
        requested
    }
}

/// Pure: rejects a picture/ground/OCR/icon press when `ElementFromPoint` lands on a different named control.
fn check_ground_point_name(expected_name: &str, point_role: &str, point_name: &str) -> Result<(), String> {
    if !expected_name.trim().is_empty() && !point_name.trim().is_empty() && !id_matches_name(point_name, expected_name) {
        return Err(format!(
            "aim_missed: expected \"{expected_name}\" at that spot, but {point_role} \"{point_name}\" is there"
        ));
    }
    Ok(())
}

/// Pure: a click on a spot that was described must not press a control with quite another name.
fn check_described_point(description: &str, point_role: &str, point_name: &str) -> Result<(), String> {
    let words = |text: &str| -> Vec<String> { text.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() > 2).map(str::to_lowercase).collect() };
    let (described, found) = (words(description), words(point_name));
    let comparable = !described.is_empty() && point_name.is_ascii() == description.is_ascii() && !found.is_empty();
    let control = CLICKABLE.iter().any(|candidate| point_role.eq_ignore_ascii_case(candidate));
    if !control || !comparable || described.iter().any(|word| found.contains(word)) {
        return Ok(());
    }
    Err(format!(
        "aim_missed: expected \"{description}\" at that spot, but {point_role} \"{point_name}\" is there, so it was not pressed; click it by its name if it is the right one, otherwise look for another way"
    ))
}

/// Physical pixel snap radius for checked clicks carrying both `name` and `(x, y)`.
const AIM_SNAP_PX: i64 = 160;

/// Pure: check a model's aim point against a target name in the current snapshot.
/// Hits if the element under the point matches; snaps to the nearest match within `AIM_SNAP_PX`,
/// or to a unique exact match anywhere in the window; otherwise reports what is actually there.
fn check_aim_against_elements(
    elements: &[Element],
    name: &str,
    role: Option<&str>,
    point: (i32, i32),
) -> Result<Element, String> {
    let wanted = name.trim().to_lowercase();
    let role_ok = |element: &Element| role.is_none_or(|role| element.role.eq_ignore_ascii_case(role.trim()));
    let name_ok = |element: &Element| {
        let label = element.name.trim().to_lowercase();
        let short = label.split(',').next().unwrap_or(&label).trim();
        label == wanted || short == wanted
    };
    let matches: Vec<&Element> = {
        let exact: Vec<&Element> = elements
            .iter()
            .filter(|element| role_ok(element) && name_ok(element))
            .collect();
        if !exact.is_empty() {
            exact
        } else {
            let prefix: Vec<&Element> = elements
                .iter()
                .filter(|element| role_ok(element) && prefix_name_matches(&element.name, name))
                .collect();
            if prefix.len() == 1 { prefix } else { exact }
        }
    };
    if let Some(hit) = matches.iter().find(|element| has_area(element.rect) && point_inside_rect(point, element.rect)) {
        return Ok((*hit).clone());
    }
    let dist_sq = |element: &Element| {
        let (cx, cy) = centre(element.rect);
        let dx = i64::from(cx - point.0);
        let dy = i64::from(cy - point.1);
        dx * dx + dy * dy
    };
    if let Some(nearest) = matches
        .iter()
        .filter(|element| has_area(element.rect))
        .min_by_key(|element| dist_sq(element))
        .filter(|element| dist_sq(element) <= AIM_SNAP_PX * AIM_SNAP_PX)
    {
        return Ok((*nearest).clone());
    }
    if let [only] = matches.as_slice() {
        return Ok((*only).clone());
    }
    if let Some(under) = elements
        .iter()
        .find(|element| has_area(element.rect) && point_inside_rect(point, element.rect) && !element.name.trim().is_empty())
    {
        return Err(format!(
            "aim_missed: expected \"{name}\" at that spot, but {} \"{}\" is there; look again or pass its id",
            under.role, under.name
        ));
    }
    Err(format!("target_not_in_list: no element named \"{name}\" near that point; look again before acting"))
}

fn one_line_watch_text(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty() && trimmed.chars().count() <= 200 && !trimmed.contains(['\n', '\r'])
}

fn validate_region_values(x: f64, y: f64, w: f64, h: f64) -> Result<(), String> {
    let in_scale = |v: f64| v.is_finite() && (0.0..=1000.0).contains(&v);
    if !in_scale(x) || !in_scale(y) || !in_scale(w) || !in_scale(h) {
        return Err("region x, y, w and h are on the 0 to 1000 desktop scale, never pixels".into());
    }
    if w <= 0.0 || h <= 0.0 {
        return Err("region w and h must be greater than 0".into());
    }
    if x + w > 1000.0001 || y + h > 1000.0001 {
        return Err("region x + w and y + h must stay within 0 to 1000 across the desktop".into());
    }
    Ok(())
}

fn validate_color_condition(
    color: Option<&str>,
    tolerance: Option<u32>,
    x: Option<f64>,
    y: Option<f64>,
) -> Result<(), String> {
    let Some(color) = color else {
        return Err("color condition needs color: #rrggbb".into());
    };
    if parse_hex_color(color).is_none() {
        return Err("color must be #rrggbb".into());
    }
    if tolerance.is_some_and(|tolerance| tolerance > 255) {
        return Err("tolerance must be from 0 to 255".into());
    }
    if x.is_none() || y.is_none() {
        return Err("color condition needs x and y: the spot or region to match".into());
    }
    Ok(())
}

fn validate_repeat_until(until: &Until) -> Result<(), String> {
    let kinds = u8::from(until.text.is_some())
        + u8::from(until.gone.is_some())
        + u8::from(until.change.is_some())
        + u8::from(until.color.is_some());
    if kinds != 1 {
        return Err("repeat until needs exactly one condition: text, gone, change or color".into());
    }
    if let Some(text) = until.text.as_deref() {
        if !one_line_watch_text(text) {
            return Err("until text must be 1 to 200 characters on one line".into());
        }
    }
    if let Some(gone) = until.gone.as_deref() {
        if !one_line_watch_text(gone) {
            return Err("until gone must be 1 to 200 characters on one line".into());
        }
    }
    if let Some(region) = until.change {
        validate_region_values(region.x, region.y, region.w, region.h)?;
    }
    if until.w.is_some() != until.h.is_some() {
        return Err("w and h must be given together".into());
    }
    if until.color.is_some() {
        validate_color_condition(until.color.as_deref(), until.tolerance, until.x, until.y)?;
        if let (Some(x), Some(y), Some(w), Some(h)) = (until.x, until.y, until.w, until.h) {
            validate_region_values(x, y, w, h)?;
        }
    } else if until.tolerance.is_some() || until.x.is_some() || until.y.is_some() || until.w.is_some() || until.h.is_some() {
        return Err("until x, y, w, h and tolerance are only for a color condition".into());
    }
    Ok(())
}

/// Pure: a `move` that names a thing on the screen and no place for a window puts the pointer there without pressing,
/// so controls that only show under the pointer appear.
fn points_only(step: &Step) -> bool {
    step.action == "move"
        && step.window.is_none()
        && step.state.is_none()
        && step.to_x.is_none()
        && step.to_y.is_none()
        && (step.id.is_some() || step.name.is_some() || (step.x.is_some() && step.y.is_some()))
}

/// Pure: whether a step's action ignores x/y/w/h geometry completely.
fn action_ignores_geometry(step: &Step) -> bool {
    if points_only(step) {
        return false;
    }
    match step.action.as_str() {
        "look" | "photo" | "focus" | "snap" | "resize" | "move" | "open" | "key" | "press" | "repeat" | "assist" | "system" => true,
        "wait" => match step.state.as_deref() {
            Some("change" | "color") => false,
            None => step.color.is_none() && step.tolerance.is_none(),
            Some(_) => true,
        },
        _ => false,
    }
}

/// Pure: the name in a list line given whole, such as `tab "Notes"`.
fn name_after_role(given: &str) -> Option<&str> {
    let (role, rest) = given.trim().split_once(" \"")?;
    let name = rest.strip_suffix('"')?;
    (CLICKABLE.contains(&role) || matches!(role, "edit" | "text" | "document" | "group" | "image")).then_some(name)
}

/// Pure: normalizes step geometry before validation. Models often send `at: {x, y}` outside track,
/// or attach stray x/y/w/h to steps that do not use them.
pub(crate) fn lift_point(mut step: Step) -> Step {
    if matches!(step.action.as_str(), "keyboard_press" | "key_press" | "press_key" | "hotkey" | "shortcut") && !step.keys.is_empty() {
        step.action = "key".into();
    }
    if let Some(name) = step.name.as_deref().and_then(name_after_role) {
        step.name = Some(name.to_string());
    }
    if step.action != "track" && step.x.is_none() && step.y.is_none() {
        if let Some(At { x: Some(x), y: Some(y) }) = step.at {
            step.x = Some(x);
            step.y = Some(y);
            step.at = None;
        }
    }
    if action_ignores_geometry(&step) {
        step.x = None;
        step.y = None;
        step.w = None;
        step.h = None;
    } else if step.action == "wait" && step.w.is_some() != step.h.is_some() {
        // Drop a lone w/h on a wait condition so the batch still watches the (x, y) point.
        step.w = None;
        step.h = None;
    } else if step.action == "type" {
        step.w = None;
        step.h = None;
        if step.x.is_some() != step.y.is_some() {
            step.x = None;
            step.y = None;
        }
    }
    step
}

pub(crate) fn validate(step: &Step) -> Result<(), String> {
    let has_name = step.name.as_deref().is_some_and(|name| !name.trim().is_empty());
    let ignores_geom = action_ignores_geometry(step);
    let target = step.id.is_some() || has_name || (!ignores_geom && step.x.is_some() && step.y.is_some());
    let in_scale = |v: Option<f64>| v.is_none_or(|v| v.is_finite() && (0.0..=1000.0).contains(&v));
    if !in_scale(step.to_x) || !in_scale(step.to_y) {
        return Err("x and y are positions from 0 to 1000 across the desktop, never pixels".into());
    }
    if step.to_x.is_some() != step.to_y.is_some() {
        return Err("x and y must be given together".into());
    }
    if !ignores_geom {
        let is_type = step.action == "type";
        let is_wait = step.action == "wait";
        let check_xy = !(is_type && (step.id.is_some() || has_name || step.x.is_some() != step.y.is_some()));
        let check_wh = !is_type && !(is_wait && step.w.is_some() != step.h.is_some());
        if check_xy && (!in_scale(step.x) || !in_scale(step.y)) {
            return Err("x and y are positions from 0 to 1000 across the desktop, never pixels".into());
        }
        if check_wh && (!in_scale(step.w) || !in_scale(step.h)) {
            return Err("x and y are positions from 0 to 1000 across the desktop, never pixels".into());
        }
        if check_xy && step.x.is_some() != step.y.is_some() {
            return Err("x and y must be given together".into());
        }
        if check_wh && step.w.is_some() != step.h.is_some() {
            return Err("w and h must be given together".into());
        }
        if check_wh && (step.w.is_some() || step.h.is_some()) && (step.x.is_none() || step.y.is_none()) {
            return Err("w and h need x and y".into());
        }
        if check_xy && check_wh {
            if let (Some(x), Some(y), Some(w), Some(h)) = (step.x, step.y, step.w, step.h) {
                validate_region_values(x, y, w, h)?;
            }
        }
    }
    if (step.until.is_some() || !step.steps.is_empty()) && step.action != "repeat" {
        return Err("until and steps are only for repeat".into());
    }
    if (step.then.is_some() || step.at.is_some()) && step.action != "track" {
        return Err("then and at are only for track".into());
    }
    if step.on.is_some() && step.action != "press" {
        return Err("on is only for press".into());
    }
    if (step.color.is_some() || step.tolerance.is_some()) && step.action != "wait" {
        return Err("color and tolerance on a repeat go inside until; otherwise only wait takes them".into());
    }
    if !ignores_geom && step.action != "type" && (step.w.is_some() || step.h.is_some()) && !matches!(step.action.as_str(), "wait" | "track") {
        return Err("w and h are only for wait and track regions".into());
    }
    if step.duration.is_some() && !matches!(step.action.as_str(), "repeat" | "track" | "press") {
        return Err("duration is only for repeat, track or press on beat".into());
    }
    if let Some(name) = &step.name {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 120 || trimmed.contains(['\n', '\r']) {
            return Err("name must be one visible element label of 1 to 120 characters".into());
        }
    }
    if let Some(role) = &step.role {
        if !has_name {
            return Err("role needs name".into());
        }
        let role = role.trim().to_ascii_lowercase();
        if !ROLES.contains(&role.as_str()) {
            return Err(format!("role must be one of: {}", ROLES.join(", ")));
        }
    }
    match step.action.as_str() {
        "look" | "photo" => Ok(()),
        "focus" => match step.window.as_deref().map(str::trim) {
            Some(window) if !window.is_empty() && window.chars().count() <= 120 && !window.contains(['\n', '\r']) => Ok(()),
            _ => Err("focus needs window: a visible window title or app name from the desktop window list".into()),
        },
        "snap" => match step.state.as_deref() {
            Some("left" | "right" | "maximize" | "minimize" | "restore") => Ok(()),
            _ => Err("snap needs state: left, right, maximize, minimize or restore".into()),
        },
        "resize" => {
            if let Some(edge) = step.edge.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if !desktop_windows::is_edge(edge) {
                    return Err("resize edge must be left, right, top, bottom, top_left, top_right, bottom_left or bottom_right".into());
                }
            }
            match step.percent {
                Some(p) if p.is_finite() && (20.0..=400.0).contains(&p) => Ok(()),
                _ => Err("resize needs percent: a number from 20 to 400 (e.g. 120 = a little bigger)".into()),
            }
        }
        "move" => {
            let has_center = step.to_x.is_some() && step.to_y.is_some();
            let has_corner = step.state.as_deref().is_some_and(desktop_windows::is_corner);
            if has_center || has_corner || points_only(step) {
                Ok(())
            } else {
                Err("move needs to_x,to_y (0..1000 centre) or state (top_left, top_right, bottom_left, bottom_right) for a window, or only x,y or an item to put the pointer there".into())
            }
        }
        "open" => match step.app.as_deref().map(str::trim) {
            Some(app) if open_text_url(Some(app)).is_some() => Ok(()),
            // Which browser is the user's choice, so an address needs no app name.
            None | Some("") if open_text_url(step.text.as_deref()).is_some() => Ok(()),
            Some(app) if is_command_line_app(app) => Err("open cannot start a terminal or the Run box: run commands with system op command".into()),
            Some(app) if !app.is_empty() && app.chars().count() <= 120 && !app.contains(['\\', '/', ':']) => Ok(()),
            _ => Err("open needs app: the app's name as the owner said it, or text: a web address".into()),
        },
        // An id alone can point at a different item (often a browser tab) once the page changes; its name catches that.
        "click" | "double_click" | "right_click" | "type" if step.id.is_some() && step.name.as_deref().is_none_or(|name| name.trim().is_empty()) => {
            Err("an id needs its name too: send the item's name with its id".into())
        }
        "click" | "double_click" | "right_click" if super::input::drag_modifier_vks(&step.keys).is_none() => {
            Err("keys on a click are held while it is pressed: ctrl, shift or alt".into())
        }
        "click" | "double_click" | "right_click" if target => Ok(()),
        "click" | "double_click" | "right_click" => Err(format!("{} needs id, name, or x and y", step.action)),
        // "replace" is what typing does anyway, so it is accepted rather than costing the model a retry.
        "type" if step.state.as_deref().is_some_and(|state| !matches!(state, "append" | "replace")) => Err("type state can only be \"append\" or \"replace\"".into()),
        "type" => match step.text.as_deref() {
            Some(text) if !text.is_empty() && text.chars().count() <= TYPE_LIMIT => Ok(()),
            _ => Err(format!("type needs text of 1 to {TYPE_LIMIT} characters")),
        },
        "key" => super::input::global_hotkey_vks(&step.keys).map(|_| ()),
        "press" => {
            if step.keys.is_empty() || step.keys.len() > 8 {
                return Err("press needs keys: 1 to 8 single keys pressed one after another".into());
            }
            if step.amount.is_some_and(|rounds| rounds == 0 || rounds > PRESS_MAX_ROUNDS) {
                return Err(format!("press amount is how many times to repeat the keys, 1 to {PRESS_MAX_ROUNDS}"));
            }
            if let Some(on) = step.on.as_deref() {
                if on != "beat" {
                    return Err("press on can only be \"beat\"".into());
                }
                if step.amount.is_none() {
                    return Err("press on beat needs amount: how many beats to press on".into());
                }
                if step.duration.is_some_and(|ms| ms == 0 || ms > PRESS_BEAT_MAX_MS) {
                    return Err(format!("press beat duration is milliseconds, 1 to {PRESS_BEAT_MAX_MS}"));
                }
            } else if step.duration.is_some() {
                return Err("duration is only for repeat, track or press on beat".into());
            }
            // With a modifier the keys are one shortcut repeated (ctrl+tab five times); otherwise single keys in turn.
            if super::input::has_modifier(&step.keys) {
                return super::input::global_hotkey_vks(&step.keys).map(|_| ());
            }
            step.keys.iter().try_for_each(|key| super::input::global_hotkey_vks(std::slice::from_ref(key)).map(|_| ()))
        }
        "scroll" => match step.direction.as_deref() {
            Some("up" | "down" | "left" | "right") => Ok(()),
            _ => Err("scroll needs direction up, down, left or right".into()),
        },
        "drag" => {
            if !target {
                return Err("drag needs a start (id, name, or x,y) and an end (to_id, to_name, to_x,to_y, or dx,dy)".into());
            }
            if step.dx.is_some() != step.dy.is_some() {
                return Err("dx and dy must be given together".into());
            }
            if let (Some(dx), Some(dy)) = (step.dx, step.dy) {
                if !dx.is_finite() || !dy.is_finite() || !(-1000.0..=1000.0).contains(&dx) || !(-1000.0..=1000.0).contains(&dy) {
                    return Err("dx and dy must be finite numbers from -1000 to 1000".into());
                }
            }
            if let Some(from) = step.from.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if !matches!(from, "center" | "centre") && !desktop_windows::is_edge(from) {
                    return Err("drag from must be center or an edge/corner name (left, right, top, bottom, top_left, top_right, bottom_left, bottom_right)".into());
                }
            }
            let has_to_name = step.to_name.as_deref().is_some_and(|s| !s.trim().is_empty());
            let has_end = step.to_id.is_some() || has_to_name || (step.to_x.is_some() && step.to_y.is_some()) || (step.dx.is_some() && step.dy.is_some());
            if has_end {
                Ok(())
            } else {
                Err("drag needs a start (id, name, or x,y) and an end (to_id, to_name, to_x,to_y, or dx,dy)".into())
            }
        }
        "wait" => match step.state.as_deref() {
            None if step.color.is_some() || step.tolerance.is_some() => {
                validate_color_condition(step.color.as_deref(), step.tolerance, step.x, step.y)
            }
            None => Ok(()),
            Some("appear" | "disappear") => match step.text.as_deref() {
                Some(text) if one_line_watch_text(text) => Ok(()),
                _ => Err("wait appear/disappear needs text: the words to watch for".into()),
            },
            Some("change") if step.x.is_some() && step.y.is_some() => Ok(()),
            Some("change") => Err("wait change needs x and y: the spot to watch".into()),
            Some("color") => validate_color_condition(step.color.as_deref(), step.tolerance, step.x, step.y),
            Some("sound") => {
                if step.amount == Some(0) {
                    return Err("wait sound amount is the timeout in milliseconds".into());
                }
                Ok(())
            }
            Some(_) => Err("wait state must be appear, disappear, change, color or sound".into()),
        },
        "repeat" => {
            if step.steps.is_empty() || step.steps.len() > REPEAT_MAX_INNER {
                return Err(format!("repeat needs 1 to {REPEAT_MAX_INNER} inner steps"));
            }
            for inner in &step.steps {
                if inner.action == "repeat" {
                    return Err("repeat cannot contain another repeat".into());
                }
                if matches!(inner.action.as_str(), "look" | "photo") {
                    return Err("repeat inner steps cannot request a screen look; use a wait condition".into());
                }
                validate(inner)?;
            }
            if step.amount.is_some_and(|rounds| rounds == 0 || rounds > REPEAT_MAX_ROUNDS) {
                return Err(format!("repeat amount is max rounds, 1 to {REPEAT_MAX_ROUNDS}"));
            }
            if step.duration.is_some_and(|ms| ms == 0 || ms > REPEAT_MAX_MS) {
                return Err(format!("repeat duration is max milliseconds, 1 to {REPEAT_MAX_MS}"));
            }
            let Some(until) = step.until.as_ref() else {
                return Err("repeat needs until: a local condition (text, gone, change or color)".into());
            };
            validate_repeat_until(until)
        }
        "track" => {
            let (Some(x), Some(y), Some(w), Some(h)) = (step.x, step.y, step.w, step.h) else {
                return Err("track needs x, y, w and h: the 0 to 1000 desktop region to watch".into());
            };
            validate_region_values(x, y, w, h)?;
            if step.duration.is_some_and(|ms| ms == 0 || ms > TRACK_MAX_MS) {
                return Err(format!("track duration is milliseconds, 1 to {TRACK_MAX_MS}"));
            }
            match step.then.as_deref() {
                Some("click_at_predicted") => {
                    let Some(at) = step.at else {
                        return Err("track click_at_predicted needs at: {x: line} or {y: line}".into());
                    };
                    if at.x.is_some() == at.y.is_some() {
                        return Err("track at needs exactly one of x or y: the line to cross".into());
                    }
                    if !in_scale(at.x) || !in_scale(at.y) {
                        return Err("at line must be from 0 to 1000 across the desktop".into());
                    }
                    Ok(())
                }
                Some("follow" | "report") => {
                    if step.at.is_some() {
                        return Err("track at is only for click_at_predicted".into());
                    }
                    Ok(())
                }
                Some(_) => Err("track then must be click_at_predicted, follow or report".into()),
                None => Err("track needs then: click_at_predicted, follow or report".into()),
            }
        }
        "learn" => match step.text.as_deref() {
            Some(text) if !text.trim().is_empty() && text.chars().count() <= 400 => Ok(()),
            _ => Err("learn needs text: one short lesson, at most 400 characters".into()),
        },
        "assist" | "system" => match step.args.as_ref() {
            Some(args @ Value::Object(_)) => match serde_json::to_string(args) {
                Ok(serialized) if serialized.len() <= MAX_ARGS_BYTES => Ok(()),
                _ => Err(format!("{} args must be at most {MAX_ARGS_BYTES} bytes", step.action)),
            },
            _ => Err(format!("{} needs args: a JSON object", step.action)),
        },
        other => Err(format!("unknown action {other}")),
    }
}

#[cfg(windows)]
fn window_process_name(hwnd: isize) -> String {
    let mut pid = 0u32;
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd as _, &mut pid) };
    crate::system::app_control::process_exe_name(pid)
}

#[cfg(not(windows))]
fn window_process_name(_hwnd: isize) -> String {
    String::new()
}

/// Hard-stop window metadata (title/process/class/elevation/rect) without walking the UIA tree.
pub(crate) fn window_meta_front(hwnd: isize) -> super::stops::Front {
    if hwnd == 0 {
        return super::stops::Front::default();
    }
    super::stops::meta_front(hwnd, title_of_window(hwnd), window_process_name(hwnd))
}

/// Hard-stop view of one window: metadata first, full control walk only when captcha/card/password hints exist.
pub(crate) fn window_front_for(hwnd: isize, action: &str, target: Option<&str>) -> super::stops::Front {
    let meta = window_meta_front(hwnd);
    let cached_hint = current_summary().is_some_and(|summary| {
        summary.items.iter().any(|item| super::stops::control_hint(&item.role, &item.name))
    });
    if !cached_hint && !super::stops::needs_controls(&meta, action, target) {
        return meta;
    }
    let (_, title, process, controls) = window_front_elements(hwnd);
    if process.is_empty() {
        return meta;
    }
    super::stops::read_front((hwnd, title, process, controls))
}

/// Hard-stop view of the front window with the action/target hints that decide whether controls are walked.
pub(crate) fn front_window_for(action: &str, target: Option<&str>) -> super::stops::Front {
    let hwnd = front_window().map_or(0, |h| h as isize);
    window_front_for(hwnd, action, target)
}

/// The given top-level window as the hard-stop check reads it: handle, title, process and controls as (role, name, value, rect).
pub(crate) fn window_front_elements(hwnd: isize) -> (isize, String, String, Vec<(&'static str, String, String, super::stops::Rect)>) {
    if hwnd == 0 {
        return (0, String::new(), String::new(), Vec::new());
    }
    window_read_elements(hwnd).map_or((hwnd, String::new(), String::new(), Vec::new()), |(title, process, elements)| {
        (
            hwnd,
            title,
            process,
            elements.into_iter().map(|element| (element.role, element.name, element.value, element.rect)).collect(),
        )
    })
}

fn window_read_elements(hwnd: isize) -> Result<(String, String, Vec<Element>), String> {
    read_window_for_platform(hwnd)
}

/// Visible tabs and the focused window's address-bar host (runtime-derived; no app or site names).
pub(crate) fn window_survey(hwnd: isize) -> (Vec<String>, Option<String>) {
    let Ok((_, _, elements)) = read_window_for_platform(hwnd) else {
        return (Vec::new(), None);
    };
    let mut tabs: Vec<String> = Vec::new();
    for element in elements.iter().filter(|element| element.role == "tab") {
        let title = clip(&element.name, 60);
        if !title.trim().is_empty() && !tabs.contains(&title) {
            tabs.push(title);
        }
        if tabs.len() >= 12 {
            break;
        }
    }
    let address = elements
        .iter()
        .filter(|element| element.role == "edit" && !element.value.trim().is_empty())
        .find_map(|element| crate::learning::host_from_address(&element.value));
    (tabs, address)
}

/// Foreground window handle used by the local fast lane to detect app switches.
pub(crate) fn current_foreground_window() -> isize {
    foreground()
}

/// Front window controls as (role, name, value, rect) for the local fast lane.
pub(crate) fn front_elements_for_fast_lane() -> Vec<(String, String, String, (i32, i32, i32, i32))> {
    let Ok((_, _, elements)) = read_front_window() else { return Vec::new() };
    elements.into_iter().map(|element| (element.role.to_string(), element.name, element.value, element.rect)).collect()
}

/// Timings and final verification outcome collected while the desktop runner works.
#[derive(Debug, Clone, Default)]
pub(crate) struct RunTrace {
    pub first_action_at: Option<Instant>,
    pub judge_ms: u64,
    pub verify_ms: u64,
    pub outcome: Option<VerifyOutcome>,
    pub step_ms: Vec<super::stages::StageMs>,
}

fn note_first_action(trace: &mut RunTrace) {
    if trace.first_action_at.is_none() {
        trace.first_action_at = Some(Instant::now());
    }
}

fn with_step_ms(line: String, started: Instant, trace: &mut RunTrace) -> String {
    let ms = crate::turns::elapsed_ms(started);
    trace.step_ms.push(super::stages::end_step(ms));
    format!("{line} [{ms} ms]")
}

pub(crate) fn run_reporting_traced(
    steps: &[Step],
    stop: &dyn Fn() -> bool,
    before: &mut dyn FnMut(&Step, bool) -> Result<(), String>,
    on_point: &dyn Fn((i32, i32, i32, i32)),
    on_step: &mut dyn FnMut(&str),
) -> (Result<String, String>, RunTrace) {
    let steps = &with_reaction(steps);
    let mut trace = RunTrace::default();
    let mut report = Vec::new();
    for step in steps {
        if let Err(error) = validate(step) {
            return (Err(error), trace);
        }
    }
    let watch = UiaEventWatch::start();
    // Aiming and typing need a list; reading one now is faster than sending the model back to look.
    if crate::lock_recovering(&LAST).is_none() && steps.iter().any(|step| step.id.is_some() || step.name.is_some() || matches!(step.action.as_str(), "key" | "press" | "type")) {
        refresh_snapshot_for_wait();
    }
    // The reaction after a screen watch passes the safety gate before the watch starts, so it fires the moment
    // the screen changes; `watched` is when the last watch returned.
    let mut armed: Option<(usize, Result<(), String>)> = None;
    let mut watched: Option<Instant> = None;
    for (index, step) in steps.iter().enumerate() {
        let step_started = Instant::now();
        super::stages::begin_step();
        cache_resolved_target(None);
        if stop() {
            crate::act::input::release_held_inputs();
            crate::turns::note_stop_halted();
            return (Err("stopped".into()), trace);
        }
        if step.action == "repeat" {
            if let Err(reason) = before(step, false) {
                if reason.starts_with("target_lost") {
                    reread_after_loss();
                }
                crate::act::input::release_held_inputs();
                let line = with_step_ms(format!("Stopped before step {} (repeat): {reason}", index + 1), step_started, &mut trace);
                on_step(&line);
                report.push(line);
                break;
            }
            if step.steps.iter().any(|inner| !matches!(inner.action.as_str(), "wait" | "look" | "photo")) {
                note_first_action(&mut trace);
            }
            let _repeat_guard = RepeatBatchGuard::enter(step.amount.unwrap_or(0) > 1 || step.until.is_some());
            let outcome = perform_repeat(step, stop, &mut |inner| before(inner, true));
            match outcome {
                Ok(line) => {
                    let finished = with_step_ms(line, step_started, &mut trace);
                    on_step(&finished);
                    report.push(finished);
                    continue;
                }
                Err(error) => {
                    if stop() || error == "stopped" {
                        crate::act::input::release_held_inputs();
                        crate::turns::note_stop_halted();
                        return (Err("stopped".into()), trace);
                    }
                    crate::act::input::release_held_inputs();
                    let line = with_step_ms(
                        format!("Step {} (repeat) failed: {error}. Later steps were not run.", index + 1),
                        step_started,
                        &mut trace,
                    );
                    on_step(&line);
                    report.push(line);
                    break;
                }
            }
        }
        // Steps next to a screen watch skip the slow before/after verification so the starter and the reaction run at
        // once; both still pass the safety gate (hard stops, block list, target resolution).
        let after_watch = index > 0 && reacts_to_watch(&steps[index - 1]);
        let before_watch = steps.get(index + 1).is_some_and(reacts_to_watch) && !reacts_to_watch(step);
        if after_watch || before_watch {
            note_first_action(&mut trace);
            let gate = match armed.take() {
                Some((armed_index, gate)) if armed_index == index => gate,
                _ => before(step, false),
            };
            let outcome = if after_watch {
                super::stages::timed(super::stages::Stage::Act, || super::input::without_hover(|| gate.and_then(|()| perform(step, stop))))
            } else {
                super::stages::timed(super::stages::Stage::Act, || gate.and_then(|()| perform(step, stop)))
            };
            match outcome {
                Ok(line) => {
                    let line = match (after_watch, watched, super::input::last_press()) {
                        (true, Some(changed), Some(pressed)) if pressed >= changed => {
                            format!("{line} Pressed {} ms after the change.", pressed.duration_since(changed).as_millis())
                        }
                        _ => line,
                    };
                    let line = with_step_ms(line, step_started, &mut trace);
                    on_step(&line);
                    report.push(line);
                    continue;
                }
                Err(error) => {
                    if stop() || error == "stopped" {
                        crate::act::input::release_held_inputs();
                        crate::turns::note_stop_halted();
                        return (Err("stopped".into()), trace);
                    }
                    crate::act::input::release_held_inputs();
                    let line = with_step_ms(
                        format!("Step {} ({}) failed: {error}. Later steps were not run.", index + 1, step.action),
                        step_started,
                        &mut trace,
                    );
                    on_step(&line);
                    report.push(line);
                    break;
                }
            }
        }
        if let Err(reason) = before(step, false) {
            if reason.starts_with("target_lost") {
                reread_after_loss();
            }
            crate::act::input::release_held_inputs();
            let line = with_step_ms(format!("Stopped before step {} ({}): {reason}", index + 1, step.action), step_started, &mut trace);
            on_step(&line);
            report.push(line);
            break;
        }
        if reacts_to_watch(step) {
            if let Some(next) = steps.get(index + 1).filter(|next| is_point_click(next)) {
                armed = Some((index + 1, before(next, false)));
            }
        }
        let outcome = perform_verified(step, stop, &watch, on_point, &mut trace);
        if reacts_to_watch(step) {
            watched = Some(Instant::now());
        }
        match outcome {
            Ok(line) => {
                *crate::lock_recovering(&STEP_DONE) = Some(Instant::now());
                let line = with_step_ms(line, step_started, &mut trace);
                on_step(&line);
                report.push(line);
            }
            Err(error) => {
                if stop() || error == "stopped" {
                    crate::act::input::release_held_inputs();
                    crate::turns::note_stop_halted();
                    return (Err("stopped".into()), trace);
                }
                crate::act::input::release_held_inputs();
                if error.starts_with("target_lost") {
                    reread_after_loss();
                }
                let line = with_step_ms(
                    format!("Step {} ({}) failed: {error}. Later steps were not run.", index + 1, step.action),
                    step_started,
                    &mut trace,
                );
                on_step(&line);
                report.push(line);
                break;
            }
        }
    }
    let navigated = steps.iter().any(step_navigates);
    // A plan of only keys, scrolls, waits and local tools (a game, scrolling a page, a timer) changes no controls
    // to re-read; re-reading every control after it costs up to a second and adds nothing the model acts on.
    let only_keys = skips_closing_look(steps);
    let needs_look = !only_keys && (navigated || steps.iter().any(step_needs_read));
    let look_request = steps
        .iter()
        .rev()
        .find(|step| step.action == "look")
        .map_or(LookPage::First, |step| match step.amount {
            Some(amount) => LookPage::Page(amount.max(1)),
            None => LookPage::Next,
        });
    if stop() {
        crate::act::input::release_held_inputs();
        crate::turns::note_stop_halted();
        return (Err("stopped".into()), trace);
    }
    if needs_look {
        let shortcut = ends_with_a_shortcut(steps);
        if shortcut {
            // Its effect often needs a moment, and a list or picture from before it makes the model do it again.
            let started = Instant::now();
            while started.elapsed() < SETTLE_CAP && !stop() && !watch.wait(SETTLE_SLICE) {}
        }
        let settle = should_settle(navigated, trace.outcome) || shortcut;
        // The closing read is timed as one extra trailing entry in step_ms, after the steps' own entries.
        let look_started = Instant::now();
        super::stages::begin_step();
        let looked = super::stages::timed(super::stages::Stage::Read, || look_settled_with(settle, look_request, &watch, stop));
        trace.step_ms.push(super::stages::end_step(crate::turns::elapsed_ms(look_started)));
        match looked {
            Ok(elements) => {
                if stop() {
                    crate::act::input::release_held_inputs();
                    crate::turns::note_stop_halted();
                    return (Err("stopped".into()), trace);
                }
                report.push(elements);
            }
            Err(error) => {
                if stop() {
                    crate::act::input::release_held_inputs();
                    crate::turns::note_stop_halted();
                    return (Err("stopped".into()), trace);
                }
                // Steps already ran: report them, and force a photo next time instead of failing the whole call.
                *crate::lock_recovering(&LAST) = None;
                report.push(format!("The window's elements could not be read ({error}); add a photo step to see the result."));
            }
        }
    }
    (Ok(report.join("\n")), trace)
}

fn reread_after_loss() {
    let _ = read_front_window();
}

fn attach_frame_rect(before: &StepSignals, after: &mut StepSignals, probe: Option<&FrameProbe>) {
    let Some(probe) = probe else { return };
    let Some(rect) = after.target_rect.or(before.target_rect) else { return };
    after.target_frame_rect = frame_rect_for_target(rect, probe.monitor, probe.width, probe.height);
}

fn judge_done(goal: &str, step: &str, before: &str, after: &str, evidence: &str) -> bool {
    crate::brain::judge::done(goal, step, before, after, evidence).done
}

fn verify_performed_step(
    step: &Step,
    before: &StepSignals,
    after: &mut StepSignals,
    frame_before: Option<&FrameProbe>,
    frame_after: Option<&FrameProbe>,
    watch: &UiaEventWatch,
    trace: &mut RunTrace,
) -> VerifyOutcome {
    super::stages::timed(super::stages::Stage::Check, || {
        let started = Instant::now();
        attach_frame_rect(before, after, frame_after.or(frame_before));
        let changed_box = frame_changed_box(frame_before, frame_after);
        let target = before.target_name.as_deref().or(after.target_name.as_deref());
        let event_name = watch.last_name();
        let mut judge_ms = 0u64;
        let outcome = verify_step(step, target, before, after, event_name.as_deref(), changed_box, |goal, label, before, after, evidence| {
            let judge_started = Instant::now();
            let done = judge_done(goal, label, before, after, evidence);
            judge_ms = judge_ms.saturating_add(crate::turns::elapsed_ms(judge_started));
            done
        });
        trace.judge_ms = trace.judge_ms.saturating_add(judge_ms);
        trace.verify_ms = trace.verify_ms.saturating_add(crate::turns::elapsed_ms(started));
        trace.outcome = Some(outcome);
        outcome
    })
}

/// Runtime evidence that undo may work (the focused window exposes an editable/document control; no app names).
fn app_supports_undo() -> bool {
    if current_summary().is_some_and(|summary| summary.items.iter().any(|item| matches!(item.role, "edit" | "document"))) {
        return true;
    }
    front_elements_for_fast_lane().iter().any(|(role, ..)| matches!(role.as_str(), "edit" | "document"))
}

fn auto_undo_changed_elsewhere(step: &Step, outcome: VerifyOutcome) -> &'static str {
    let mode = crate::behavior::load().mode;
    if crate::platform::surroundings::focused_password() || !crate::act::safety::should_auto_undo(mode, outcome, &step.action, app_supports_undo()) {
        return "";
    }
    if super::input::send_global_hotkey(&["ctrl".into(), "z".into()]).is_ok() {
        " Pressed Ctrl+Z to undo the wrong change."
    } else {
        ""
    }
}

/// Follows a press that is only known to have changed something: what it did is for the picture to say.
const PRESSED_ELSEWHERE: &str = " It was pressed once and something else on the screen changed. See in the picture what it did, and do not press it again if that is what was wanted.";

fn halted(stop: &dyn Fn() -> bool) -> bool {
    stop() || super::take_back::check().is_err()
}

fn perform_real_verified(
    step: &Step,
    cached: Option<&ResolvedTarget>,
    stop: &dyn Fn() -> bool,
    watch: &UiaEventWatch,
    trace: &mut RunTrace,
) -> Result<(String, VerifyOutcome, String, Option<ResolvedTarget>, &'static str), String> {
    if let Some(target) = cached {
        cache_resolved_target(Some(target.clone()));
    }
    watch.clear();
    let before = super::stages::timed(super::stages::Stage::Check, || observe_signals_for(step, cached, false));
    let frame_before = capture_frame_probe();
    let held = if step.action == "click" { cursor_before(cached) } else { None };
    watch.clear();
    note_first_action(trace);
    let performed = super::stages::timed(super::stages::Stage::Act, || perform(step, stop));
    if stop() {
        return Err("stopped".into());
    }
    let line = performed?;
    let _ = super::stages::timed(super::stages::Stage::Settle, || {
        wait_until_settled(watch, step_navigates(step), stop, desktop_frame_arrived)
    });
    if stop() {
        return Err("stopped".into());
    }
    move_cursor_into(cached, held.as_ref())?;
    let mut after = super::stages::timed(super::stages::Stage::Check, || observe_signals_for(step, cached, true));
    let line = if is_already_selected_click(step, &before, &after) && !line.contains("already selected") {
        format!("{line} (already selected)")
    } else {
        line
    };
    let target_name = before.target_name.as_deref().or(after.target_name.as_deref());
    let event_name = watch.last_name();
    let frame_after = if uia_verified(step, &before, &after, target_name, event_name.as_deref()) { None } else { capture_frame_probe() };
    if stop() {
        return Err("stopped".into());
    }
    let outcome = verify_performed_step(step, &before, &mut after, frame_before.as_ref(), frame_after.as_ref(), watch, trace);
    let undo_note = if outcome == VerifyOutcome::ChangedElsewhere { auto_undo_changed_elsewhere(step, outcome) } else { "" };
    let label = before
        .target_name
        .clone()
        .or_else(|| after.target_name.clone())
        .or_else(|| step.name.clone())
        .or_else(|| step.id.map(|id| format!("#{id}")))
        .unwrap_or_else(|| step_label(step));
    Ok((line, outcome, label, cached.cloned(), undo_note))
}

fn perform_verified(
    step: &Step,
    stop: &dyn Fn() -> bool,
    watch: &UiaEventWatch,
    on_point: &dyn Fn((i32, i32, i32, i32)),
    trace: &mut RunTrace,
) -> Result<String, String> {
    if !verifiable_action(step) {
        if matches!(step.action.as_str(), "open" | "focus" | "assist" | "system" | "track") {
            note_first_action(trace);
        }
        return super::stages::timed(super::stages::Stage::Act, || perform(step, stop));
    }
    let cached = take_cached_target();
    let bg_target = cached.as_ref().and_then(|target| target.uia.as_ref());
    let uia = background_uia();
    if let Some(bg) = bg_target.filter(|bg| super::background::drive_click_eligible(step, bg, uia)) {
        if halted(stop) {
            return Err("stopped".into());
        }
        on_point(bg.rect);
        if halted(stop) {
            return Err("stopped".into());
        }
        let pattern_result = verify_background_action(step, Some(bg), || super::background::invoke_target(bg, uia), trace);
        if halted(stop) {
            return Err("stopped".into());
        }
        let label = if bg.name.trim().is_empty() { step_label(step) } else { bg.name.clone() };
        let pattern_outcome = match pattern_result {
            Ok((line, outcome)) if outcome.is_changed() => return Ok(line),
            Ok((_, outcome)) if answered_after_all(outcome, watch, stop, trace) => VerifyOutcome::ChangedElsewhere,
            Ok((_, outcome)) => outcome,
            Err(error) if error == "stopped" => return Err(error),
            Err(_) => VerifyOutcome::NoChange,
        };
        let decision = super::failure_policy(
            crate::behavior::ControlMode::Drive,
            &step.action,
            &label,
            pattern_outcome,
            1,
            true,
            true,
        );
        match decision {
            super::StepDecision::Continue => return Ok(format!("click \"{label}\".{PRESSED_ELSEWHERE}")),
            super::StepDecision::RetryViaRealInput => {
                if halted(stop) {
                    return Err("stopped".into());
                }
                let (retry_line, retry_outcome, _, _, retry_undo) = match perform_real_verified(step, cached.as_ref(), stop, watch, trace) {
                    Ok(ok) => ok,
                    Err(error) if super::is_step_failure(&error) => {
                        return match super::failure_policy(
                            crate::behavior::ControlMode::Drive,
                            &step.action,
                            &label,
                            VerifyOutcome::NoChange,
                            2,
                            true,
                            true,
                        ) {
                            super::StepDecision::StopAndAsk { prompt } => Err(format!("{error} ({prompt})")),
                            _ => Err(error),
                        };
                    }
                    Err(error) => return Err(error),
                };
                let listed_role = listed_target_for(step).map(|item| item.role);
                if verification_passed(step, retry_outcome, listed_role) {
                    return Ok(format!("{retry_line}{retry_undo}"));
                }
                return match super::failure_policy(
                    crate::behavior::ControlMode::Drive,
                    &step.action,
                    &label,
                    retry_outcome,
                    2,
                    true,
                    true,
                ) {
                    super::StepDecision::ReportTargetLost { message } => {
                        reread_after_loss();
                        Err(format!("{message}{retry_undo}"))
                    }
                    super::StepDecision::StopAndAsk { prompt } => Err(format!("{prompt}{retry_undo}")),
                    super::StepDecision::Continue => Ok(format!("{retry_line}{retry_undo}{PRESSED_ELSEWHERE}")),
                    _ => Err(format!(
                        "{} \"{label}\" did not work after two tries; stopping to ask.{retry_undo}",
                        step.action.replace('_', " ")
                    )),
                };
            }
            super::StepDecision::AskHandsOn { prompt } | super::StepDecision::StopAndAsk { prompt } => {
                return Err(prompt);
            }
            super::StepDecision::ReportTargetLost { message } => {
                reread_after_loss();
                return Err(message);
            }
            super::StepDecision::RetryViaPattern => {
                return Err(format!("{} \"{label}\" failed; stopping to ask.", step.action.replace('_', " ")));
            }
        }
    }
    let (line, outcome, label, _, undo_note) = match perform_real_verified(step, cached.as_ref(), stop, watch, trace) {
        Ok(ok) => ok,
        Err(error) if super::is_step_failure(&error) => {
            let label = cached
                .as_ref()
                .map(|target| target.name.clone())
                .filter(|name| !name.trim().is_empty())
                .or_else(|| step.name.clone())
                .or_else(|| step.id.map(|id| format!("#{id}")))
                .unwrap_or_else(|| step_label(step));
            let retry_bg = bg_target.filter(|bg| super::background::drive_click_eligible(step, bg, uia));
            return match super::failure_policy(
                crate::behavior::ControlMode::Drive,
                &step.action,
                &label,
                VerifyOutcome::NoChange,
                1,
                false,
                retry_bg.is_some(),
            ) {
                super::StepDecision::RetryViaPattern => {
                    let Some(bg) = retry_bg else {
                        return Err(error);
                    };
                    if halted(stop) {
                        return Err("stopped".into());
                    }
                    on_point(bg.rect);
                    if halted(stop) {
                        return Err("stopped".into());
                    }
                    let (retry_line, retry_outcome) =
                        verify_background_action(step, Some(bg), || super::background::invoke_target(bg, uia), trace)?;
                    if halted(stop) {
                        return Err("stopped".into());
                    }
                    if retry_outcome.is_changed() {
                        return Ok(retry_line);
                    }
                    match super::failure_policy(
                        crate::behavior::ControlMode::Drive,
                        &step.action,
                        &label,
                        retry_outcome,
                        2,
                        true,
                        true,
                    ) {
                        super::StepDecision::ReportTargetLost { message } => {
                            reread_after_loss();
                            Err(format!("{error} ({message})"))
                        }
                        super::StepDecision::StopAndAsk { prompt } => Err(format!("{error} ({prompt})")),
                        super::StepDecision::Continue => Ok(retry_line),
                        _ => Err(error),
                    }
                }
                super::StepDecision::StopAndAsk { prompt } | super::StepDecision::AskHandsOn { prompt } => {
                    Err(format!("{error} ({prompt})"))
                }
                _ => Err(error),
            };
        }
        Err(error) => return Err(error),
    };
    let listed_role = listed_target_for(step).map(|item| item.role);
    if verification_passed(step, outcome, listed_role) || (outcome != VerifyOutcome::TargetLost && plain_click_can_type(step, cached.as_ref())) {
        return Ok(format!("{line}{undo_note}"));
    }
    let pressed = matches!(step.action.as_str(), "click" | "double_click" | "right_click");
    let outcome = if pressed && answered_after_all(outcome, watch, stop, trace) { VerifyOutcome::ChangedElsewhere } else { outcome };
    let retry_bg = bg_target.filter(|bg| super::background::drive_click_eligible(step, bg, uia));
    let decision = super::failure_policy(
        crate::behavior::ControlMode::Drive,
        &step.action,
        &label,
        outcome,
        1,
        false,
        retry_bg.is_some(),
    );
    match decision {
        super::StepDecision::Continue => Ok(format!("{line}{undo_note}{PRESSED_ELSEWHERE}")),
        super::StepDecision::RetryViaPattern => {
            let Some(bg) = retry_bg else {
                return Err(format!(
                    "{} \"{label}\" was not verified ({}); stopping to ask.{undo_note}",
                    step.action.replace('_', " "),
                    describe_verify_outcome(outcome)
                ));
            };
            if halted(stop) {
                return Err("stopped".into());
            }
            on_point(bg.rect);
            if halted(stop) {
                return Err("stopped".into());
            }
            let (retry_line, retry_outcome) =
                verify_background_action(step, Some(bg), || super::background::invoke_target(bg, uia), trace)?;
            if halted(stop) {
                return Err("stopped".into());
            }
            if retry_outcome.is_changed() {
                return Ok(format!("{retry_line}{undo_note}"));
            }
            match super::failure_policy(
                crate::behavior::ControlMode::Drive,
                &step.action,
                &label,
                retry_outcome,
                2,
                true,
                true,
            ) {
                super::StepDecision::ReportTargetLost { message } => {
                    reread_after_loss();
                    Err(format!("{message}{undo_note}"))
                }
                super::StepDecision::StopAndAsk { prompt } => Err(format!("{prompt}{undo_note}")),
                super::StepDecision::Continue => Ok(format!("{retry_line}{undo_note}{PRESSED_ELSEWHERE}")),
                _ => Err(format!(
                    "{} \"{label}\" did not work after two tries; stopping to ask.{undo_note}",
                    step.action.replace('_', " ")
                )),
            }
        }
        super::StepDecision::AskHandsOn { prompt }
        | super::StepDecision::StopAndAsk { prompt } => Err(format!("{prompt}{undo_note}")),
        super::StepDecision::RetryViaRealInput => Err(format!(
            "{} \"{label}\" was not verified ({}); stopping to ask.{undo_note}",
            step.action.replace('_', " "),
            describe_verify_outcome(outcome)
        )),
        super::StepDecision::ReportTargetLost { message } => {
            reread_after_loss();
            Err(format!("{message}{undo_note}"))
        }
    }
}

/// Background-mode action verification: UIA Invoke/pattern action, then the same verify_step checks as Drive.
pub(crate) fn verify_background_action(
    step: &Step,
    target: Option<&super::background::ResolvedTarget>,
    action: impl FnOnce() -> Result<String, String>,
    trace: &mut RunTrace,
) -> Result<(String, VerifyOutcome), String> {
    if !verifiable_action(step) {
        return action().map(|line| (line, VerifyOutcome::Changed));
    }
    let watch = UiaEventWatch::start();
    watch.clear();
    let before = super::stages::timed(super::stages::Stage::Check, || observe_background_signals(step, target, false));
    let frame_before = capture_frame_probe();
    watch.clear();
    note_first_action(trace);
    let line = super::stages::timed(super::stages::Stage::Act, action)?;
    let _ = super::stages::timed(super::stages::Stage::Settle, || {
        wait_until_settled(&watch, step_navigates(step), &|| false, desktop_frame_arrived)
    });
    let mut after = super::stages::timed(super::stages::Stage::Check, || observe_background_signals(step, target, true));
    let line = if is_already_selected_click(step, &before, &after) && !line.contains("already selected") {
        format!("{line} (already selected)")
    } else {
        line
    };
    let target_name = before.target_name.as_deref().or(after.target_name.as_deref());
    let event_name = watch.last_name();
    let frame_after = if uia_verified(step, &before, &after, target_name, event_name.as_deref()) { None } else { capture_frame_probe() };
    let outcome = verify_performed_step(step, &before, &mut after, frame_before.as_ref(), frame_after.as_ref(), &watch, trace);
    Ok((line, outcome))
}

fn observe_background_signals(step: &Step, target: Option<&super::background::ResolvedTarget>, after_action: bool) -> StepSignals {
    let Some(target) = target else { return observe_signals_for(step, None, after_action) };
    let focused_value = if step.action == "type" { focused_text().unwrap_or_default() } else { String::new() };
    let mut signals = StepSignals {
        focused: focused_descriptor(),
        focused_value,
        ..Default::default()
    };
    match background_uia().state(target.root, &target.runtime_id) {
        Some(state) => {
            signals.target_present = true;
            signals.target_name = Some(if state.name.trim().is_empty() { target.name.clone() } else { state.name });
            signals.target_rect = Some(if has_area(state.rect) { state.rect } else { target.rect });
            signals.target_value = state.value;
            signals.target_selected = state.selected;
            signals.target_toggled = state.toggled;
            signals.scroll_percent = state.scroll_vertical;
            signals.scroll_horizontal_percent = state.scroll_horizontal;
            signals.target_focused = state.focused;
        }
        // Missing before the press is a lost target; missing after it means the press took effect (a page moved on, a dialog closed).
        None => signals.target_lost = !after_action,
    }
    signals
}

pub(crate) fn reread_after_target_lost() {
    reread_after_loss();
}

/// Runs a local `wait` step (shared by Hands on and Background).
pub(crate) fn perform_wait_step(step: &Step, stop: &dyn Fn() -> bool) -> Result<String, String> {
    perform_wait(step, stop)
}

/// Runs a local `assist` or `system` step: validates its args and returns the tool's report string.
pub(super) fn perform_local_tool(step: &Step) -> Result<String, String> {
    validate(step)?;
    let fallback = Value::Null;
    let args = step.args.as_ref().unwrap_or(&fallback);
    Ok(if step.action == "assist" { crate::assist::run_blocking(args) } else { crate::system_tool::run(args) })
}

fn perform(step: &Step, stop: &dyn Fn() -> bool) -> Result<String, String> {
    if matches!(step.action.as_str(), "assist" | "system") {
        return perform_local_tool(step);
    }
    perform_action(step, stop)
}

#[cfg(windows)]
fn element_ancestors_runtime_ids(
    automation: &windows::Win32::UI::Accessibility::IUIAutomation,
    element: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    max_parents: usize,
) -> Vec<String> {
    let mut ids = Vec::with_capacity(max_parents + 1);
    if let Some(id) = runtime_id_of(element) {
        ids.push(id);
    }
    let Ok(walker) = (unsafe { automation.ControlViewWalker() }) else {
        return ids;
    };
    let mut current = element.clone();
    for _ in 0..max_parents {
        let Ok(parent) = (unsafe { walker.GetParentElement(&current) }) else {
            break;
        };
        if let Some(id) = runtime_id_of(&parent) {
            ids.push(id);
        }
        current = parent;
    }
    ids
}

#[cfg(windows)]
fn uia_point_info(point: (i32, i32)) -> Option<(String, String, (i32, i32, i32, i32))> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Accessibility::IUIAutomationElement;
    unsafe {
        let automation = automation().ok()?;
        let element: IUIAutomationElement = automation.ElementFromPoint(POINT { x: point.0, y: point.1 }).ok()?;
        let name = element.CurrentName().ok().map(|b| b.to_string()).unwrap_or_default();
        let control_type = element.CurrentControlType().ok().map(|t| t.0).unwrap_or(0);
        let role_name = role(control_type, !name.trim().is_empty()).unwrap_or("").to_string();
        let rect = element.CurrentBoundingRectangle().ok().map(|r| (r.left, r.top, r.right, r.bottom)).unwrap_or((0, 0, 0, 0));
        Some((role_name, name, rect))
    }
}

#[cfg(not(windows))]
fn uia_point_info(_point: (i32, i32)) -> Option<(String, String, (i32, i32, i32, i32))> {
    None
}

#[cfg(windows)]
fn check_uia_aim_once(uia: &super::background::ResolvedTarget) -> Result<(i32, i32), String> {
    use windows::Win32::Foundation::POINT;
    unsafe {
        let automation = automation().map_err(|error| format!("aim_missed: UI Automation unavailable: {error}"))?;
        let target_element = find_runtime_element(uia.root, &uia.runtime_id)
            .map_err(|_| format!("aim_missed: {} \"{}\" could not be re-found", uia.role, uia.name))?;
        let r = target_element
            .CurrentBoundingRectangle()
            .map_err(|_| format!("aim_missed: {} \"{}\" has no bounds", uia.role, uia.name))?;
        let current_rect = (r.left, r.top, r.right, r.bottom);
        if !has_area(current_rect) {
            return Err(format!("aim_missed: {} \"{}\" has empty bounds", uia.role, uia.name));
        }
        let aim = aim_point(&uia.role, current_rect);
        let point_element = automation
            .ElementFromPoint(POINT { x: aim.0, y: aim.1 })
            .map_err(|_| format!("aim_missed: nothing under {} \"{}\"", uia.role, uia.name))?;
        let point_rect = point_element
            .CurrentBoundingRectangle()
            .map(|pr| (pr.left, pr.top, pr.right, pr.bottom))
            .unwrap_or((0, 0, 0, 0));
        let point_ancestors = element_ancestors_runtime_ids(&automation, &point_element, AIM_MAX_PARENTS);
        let target_ancestors = element_ancestors_runtime_ids(&automation, &target_element, AIM_MAX_PARENTS);
        if point_element_matches(&uia.runtime_id, current_rect, &point_ancestors, &target_ancestors, point_rect) {
            return Ok(aim);
        }
        let found_name = point_element.CurrentName().ok().map(|b| b.to_string()).unwrap_or_default();
        let found_type = point_element.CurrentControlType().ok().map(|t| t.0).unwrap_or(0);
        let found_role = role(found_type, !found_name.trim().is_empty()).unwrap_or("control");
        if uia.role == "text" && field_over_text(current_rect, found_role, point_rect) {
            return Ok(aim);
        }
        Err(format!(
            "aim_missed: expected {} \"{}\" at that spot, but {found_role} \"{found_name}\" is there",
            uia.role, uia.name
        ))
    }
}

#[cfg(windows)]
fn verify_and_aim_before_press(step: &Step, target: &ResolvedTarget) -> Result<(i32, i32), String> {
    if let Some(uia) = target.uia.as_ref() {
        if let Ok(aim) = check_uia_aim_once(uia) {
            return Ok(aim);
        }
        // Re-resolve once before giving up. The list may have been read again since the target was picked, so its number can now
        // belong to another item: only the same control counts, or else the name the step gave.
        let listed = crate::lock_recovering(&LAST).as_ref().and_then(|snap| listed_again(&snap.elements, uia));
        let reacquired = listed
            .and_then(|element| reacquire_element(&element, true, read_root_window_elements).ok())
            .map(|element| ResolvedTarget::from_element(&element))
            .or_else(|| step.name.as_ref().and_then(|_| resolve_target(step).ok().flatten()));
        if let Some(fresh_uia) = reacquired.as_ref().and_then(|t| t.uia.as_ref()) {
            return check_uia_aim_once(fresh_uia);
        }
        return check_uia_aim_once(uia);
    }
    if target.source.is_none() && step.id.is_none() && step.name.is_none() {
        if let Some((point_role, point_name, point_rect)) = uia_point_info(target.point) {
            check_described_point(step.target.as_deref().unwrap_or_default(), &point_role, &point_name)?;
            if is_small_snap_control(&point_role, &point_name, point_rect) {
                return Ok(snap_plain_point(target.point, &point_role, &point_name, point_rect));
            }
        }
        if matches!(step.action.as_str(), "click" | "double_click" | "right_click") {
            return Ok(try_refine_plain_click_with_pointer(target.point, &target.name));
        }
        return Ok(target.point);
    }
    if matches!(target.source, Some(ItemSource::Ground | ItemSource::Ocr | ItemSource::Icon)) {
        if let Some((point_role, point_name, _)) = uia_point_info(target.point) {
            check_ground_point_name(&target.name, &point_role, &point_name)?;
        }
        return Ok(target.point);
    }
    Ok(target.point)
}

/// How long a page gets to show what it hides until the pointer is over it.
const HOVER_REVEAL: Duration = Duration::from_millis(150);

/// Moves the pointer onto the target and makes sure the target is still what lies under it. The page or window can
/// change while the pointer is on its way (a side tab strip opens under it, controls hide), and a press would then land
/// on whatever took the target's place.
fn travel_to_target(step: &Step, target: &ResolvedTarget, stop: &dyn Fn() -> bool) -> Result<(i32, i32), String> {
    let aim = verify_and_aim_before_press(step, target)?;
    let named = target.source.is_some();
    let under = if named { runtime_id_at(aim) } else { None };
    super::input::travel_cursor_to(aim.0, aim.1, stop)?;
    if !named || runtime_id_at(aim) == under {
        return Ok(aim);
    }
    let aim = verify_and_aim_before_press(step, target)?;
    super::input::travel_cursor_to(aim.0, aim.1, stop)?;
    Ok(aim)
}

#[cfg(windows)]
fn runtime_id_at(point: (i32, i32)) -> Option<String> {
    use windows::Win32::Foundation::POINT;
    let automation = automation().ok()?;
    let element = unsafe { automation.ElementFromPoint(POINT { x: point.0, y: point.1 }) }.ok()?;
    runtime_id_of(&element)
}

#[cfg(not(windows))]
fn runtime_id_at(_point: (i32, i32)) -> Option<String> {
    None
}

/// The pointer model's 0..=1000 point for `description` in one picture, asked from its own thread so callers stay synchronous.
fn ask_pointer_model(description: &str, jpeg: Vec<u8>, timeout: Duration) -> Result<(f64, f64), String> {
    let description = description.to_string();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("charlie-pointer".into())
        .spawn(move || {
            let _ = sender.send(tauri::async_runtime::block_on(crate::brain::refine_pointer_point(&description, &jpeg, timeout)));
        })
        .map_err(|error| error.to_string())?;
    receiver.recv_timeout(timeout).map_err(|_| "the pointer model did not answer in time".to_string())?
}

/// Finds something without a name in the list by sight. A pointer model returns a point even for things that are not
/// there, so it is asked twice, over the whole window and then close up, and a point counts only when both agree.
fn ground_by_pointer(
    frame: &GroundFrame,
    window_rect: (i32, i32, i32, i32),
    ask: &dyn Fn(Vec<u8>) -> Result<(f64, f64), String>,
) -> Result<(i32, i32), String> {
    let picture = |frame: &GroundFrame| {
        let (width, height, bgra) = crate::platform::capture_dxgi::downscale_bgra_capped_bgra(frame.width, frame.height, &frame.bgra, GROUND_GRID_MAX_WIDTH, GROUND_GRID_MAX_HEIGHT);
        crate::platform::capture_dxgi::jpeg_encode_bgra(&bgra, width, height)
    };
    let missing = || "it could not be found on the screen for certain".to_string();
    let whole = (0, 0, frame.width as i32, frame.height as i32);
    let (x, y) = ask(picture(frame)?)?;
    let first = map_pointer_crop_point(whole, x, y, 0, 0).ok_or_else(missing)?;
    let close = pointer_crop_bounds(first.0, first.1, frame.width, frame.height, POINTER_CROP_SIZE_PX).ok_or_else(missing)?;
    let (x, y) = ask(picture(&crop_ground_frame(frame, close)?)?)?;
    let second = map_pointer_crop_point(close, x, y, 0, 0).ok_or_else(missing)?;
    if (first.0 - second.0).abs().max((first.1 - second.1).abs()) > POINTER_AGREE_PX {
        return Err(missing());
    }
    Ok((window_rect.0 + second.0, window_rect.1 + second.1))
}

/// The spot a pointer model found for a described picture, added to the list like any other item.
fn ground_described_picture(snapshot: &Snapshot, description: &str) -> Result<Element, String> {
    let not_found = |reason: String| format!("target_not_in_list: \"{description}\" was not clicked: {reason}.");
    let window_rect = window_screen_rect(snapshot.window).ok_or_else(|| not_found("there is no window in front".into()))?;
    let frame = capture_window_ground_frame(snapshot.window, window_rect).map_err(not_found)?;
    let ask = |jpeg| ask_pointer_model(description, jpeg, Duration::from_millis(POINTER_FIND_TIMEOUT_MS));
    let (x, y) = super::stages::timed(super::stages::Stage::Pointer, || ground_by_pointer(&frame, window_rect, &ask)).map_err(not_found)?;
    let mut last = crate::lock_recovering(&LAST);
    let current = last.as_mut().filter(|current| current.generation == snapshot.generation && current.window == snapshot.window);
    let current = current.ok_or_else(|| not_found("the window changed while looking".into()))?;
    let half = POINTER_AGREE_PX / 2;
    let element = append_ground_element(current, (x - half, y - half, x + half, y + half), description);
    record_last_target(element.rect);
    Ok(element)
}

#[cfg(windows)]
fn try_refine_plain_click_with_pointer(point: (i32, i32), description: &str) -> (i32, i32) {
    if !should_refine_plain_click(description, in_repeat_batch()) || !crate::brain::pointer_model_configured() {
        return point;
    }
    super::stages::timed(super::stages::Stage::Pointer, || {
        let Some(monitor) = crate::platform::monitors::monitor_rect_for_point(point.0, point.1)
            .or_else(crate::platform::monitors::front_monitor_rect)
        else {
            return point;
        };
        let Ok(frame) = crate::platform::screen_capture::with_overlay_protected(|| {
            crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor))
        }) else {
            return point;
        };
        let local_x = point.0 - monitor.0;
        let local_y = point.1 - monitor.1;
        let Some(crop) = pointer_crop_bounds(local_x, local_y, frame.width, frame.height, POINTER_CROP_SIZE_PX) else {
            return point;
        };
        let Some((crop_w, crop_h, crop_bgra)) = crate::platform::screen_capture::crop_bgra_frame(
            &frame,
            (monitor.0 + crop.0, monitor.1 + crop.1, monitor.0 + crop.2, monitor.1 + crop.3),
        ) else {
            return point;
        };
        let Ok(jpeg) = crate::platform::capture_dxgi::jpeg_encode_bgra(&crop_bgra, crop_w, crop_h) else {
            return point;
        };
        let Ok((norm_x, norm_y)) = ask_pointer_model(description, jpeg, Duration::from_millis(POINTER_TIMEOUT_MS)) else {
            return point;
        };
        map_pointer_crop_point(crop, norm_x, norm_y, monitor.0, monitor.1).unwrap_or(point)
    })
}

#[cfg(not(windows))]
fn try_refine_plain_click_with_pointer(point: (i32, i32), _description: &str) -> (i32, i32) {
    point
}

#[cfg(not(windows))]
fn verify_and_aim_before_press(_step: &Step, target: &ResolvedTarget) -> Result<(i32, i32), String> {
    Ok(target.point)
}

fn perform_action(step: &Step, stop: &dyn Fn() -> bool) -> Result<String, String> {
    if window_binding(step) == WindowBinding::Listed {
        ensure_same_window(step)?;
    }
    focus_item_window(step)?;
    match step.action.as_str() {
        "look" => Ok("Looked.".into()),
        "photo" => Ok("Photo requested.".into()),
        "open" => {
            let app = step.app.as_deref().unwrap_or_default().trim();
            // The address sometimes arrives where the app's name belongs.
            let (app, address) = if open_text_url(Some(app)).is_some() { ("", Some(app)) } else { (app, step.text.as_deref()) };
            if let Some(url) = open_text_url(address) {
                let browser = url_browser(app, crate::system::default_browser::process_name().as_deref());
                open_url_in(&browser, url)?;
                let front = bring_browser_forward(&browser);
                *crate::lock_recovering(&LAST) = Some(snapshot_with(String::new(), front, 1, Vec::new()));
                return Ok(opened_url_report(url, &browser, &title_of_window(front), &window_process_name(front)));
            }
            let focused = focus_or_open(app);
            if focused.get("ok").and_then(Value::as_bool) == Some(true) {
                // A new window: ids from the old list no longer apply, but typing and keys may go to this one.
                *crate::lock_recovering(&LAST) = Some(snapshot_with(String::new(), foreground(), 1, Vec::new()));
                Ok(format!("{app} is in front."))
            } else {
                Err(format!("{app} could not be opened or brought to the front"))
            }
        }
        "focus" => {
            let window = step.window.as_deref().unwrap_or_default().trim();
            // Not a window title? It may be a tab in an open browser window, even one behind the front app.
            let line = desktop_windows::focus_matching(window).or_else(|error| focus_browser_tab(window).ok_or(error))?;
            *crate::lock_recovering(&LAST) = Some(snapshot_with(String::new(), foreground(), 1, Vec::new()));
            Ok(line)
        }
        "snap" => perform_snap(step),
        "resize" => perform_resize(step, false, stop),
        "move" if points_only(step) => {
            let target = take_cached_target()
                .map_or_else(|| resolve_target(step), |t| Ok(Some(t)))?
                .ok_or_else(|| "move needs id, name, or x and y".to_string())?;
            super::input::travel_cursor_to(target.point.0, target.point.1, stop)?;
            std::thread::sleep(HOVER_REVEAL);
            Ok(format!("Pointer on {}.", target.describe()))
        }
        "move" => perform_move(step, false, stop),
        "click" | "double_click" | "right_click" => {
            let target = take_cached_target()
                .map_or_else(|| resolve_target(step), |t| Ok(Some(t)))?
                .ok_or_else(|| format!("{} needs id, name, or x and y", step.action))?;
            let (px, py) = travel_to_target(step, &target, stop)?;
            let coordinate = step.id.is_none() && step.name.is_none();
            let before = foreground();
            let root = if coordinate { root_window_at_point(px, py) } else { None };
            let button = if step.action == "right_click" {
                super::input::MouseButton::Right
            } else {
                super::input::MouseButton::Left
            };
            super::input::holding(&step.keys, || super::input::mouse_click_pixels_button(px, py, button, step.action == "double_click"))?;
            if coordinate {
                sync_snapshot_to_foreground(before, root);
            } else if step.id.is_some() {
                sync_after_item_action();
            }
            Ok(format!("{} {}.", step.action.replace('_', "-"), target.describe()))
        }
        "type" => {
            let text = step.text.as_deref().unwrap_or_default();
            let target = take_cached_target().map_or_else(|| resolve_target(step), |t| Ok(Some(t)))?;
            if let Some(target) = target {
                if let Some(bg) = target.uia.as_ref().filter(|bg| is_text_field_role(&bg.role)) {
                    if halted(stop) {
                        return Err("stopped".into());
                    }
                    let uia = background_uia();
                    match super::background::drive_type_value(step, bg, uia) {
                        super::background::DriveTypeOutcome::Filled(line) => {
                            if halted(stop) {
                                return Err("stopped".into());
                            }
                            if step.id.is_some() {
                                sync_after_item_action();
                            }
                            return Ok(line);
                        }
                        super::background::DriveTypeOutcome::Stop { stop, .. } => {
                            return Err(super::stops::refusal(stop));
                        }
                        super::background::DriveTypeOutcome::FallbackToKeyboard { .. } => {}
                    }
                }
                let focus_before = focused_descriptor();
                let held = cursor_before(Some(&target));
                let (px, py) = travel_to_target(step, &target, stop)?;
                let coordinate_click = step.id.is_none() && step.name.is_none();
                let before = foreground();
                let root = if coordinate_click { root_window_at_point(px, py) } else { None };
                super::input::mouse_click_pixels_button(px, py, super::input::MouseButton::Left, false)?;
                if coordinate_click {
                    sync_snapshot_to_foreground(before, root);
                    let fg = foreground();
                    click_target_verdict(root, fg, is_charlie(fg)).map_err(str::to_owned)?;
                } else if step.id.is_some() {
                    sync_after_item_action();
                }
                settle_focus_after_click(&focus_before, Duration::from_millis(60));
                move_cursor_into(Some(&target), held.as_ref())?;
                let clicked_point = Some((px, py));
                super::stops::password_guard()?;
                if let Some(point) = clicked_point {
                    let front = super::stops::front_at_point(point);
                    if let Some(stop) = super::stops::post_focus_click_stop(&front, "type", false) {
                        return Err(super::stops::refusal(stop));
                    }
                }
            }
            type_verified_inner(text, step.state.as_deref(), false, &|| stop() || super::take_back::check().is_err(), false)
        }
        "press" => {
            refuse_command_line()?;
            if step.on.as_deref() == Some("beat") {
                return perform_press_beat(step, stop);
            }
            let rounds = step.amount.unwrap_or(1);
            // The whole loop runs here at keyboard speed; moving the mouse, Esc or Stop ends it between key presses.
            let chord = super::input::has_modifier(&step.keys);
            let presses: Vec<&[String]> = if chord { vec![step.keys.as_slice()] } else { step.keys.chunks(1).collect() };
            for _ in 0..rounds {
                for keys in &presses {
                    if stop() || super::take_back::check().is_err() {
                        return Err("stopped".into());
                    }
                    super::input::send_global_hotkey(keys)?;
                    std::thread::sleep(Duration::from_millis(PRESS_GAP_MS));
                }
            }
            Ok(format!("Pressed {} {rounds} time(s).", step.keys.join(if chord { "+" } else { ", " })))
        }
        "key" => {
            refuse_command_line()?;
            super::input::send_global_hotkey(&step.keys)?;
            // Text taken out on purpose may be typed again.
            if step.keys.iter().any(|key| matches!(key.to_ascii_lowercase().as_str(), "backspace" | "delete" | "x" | "z")) {
                super::typing::remember_unseen(None);
            }
            Ok(format!("Pressed {}.", step.keys.join("+")))
        }
        "scroll" => {
            let (px, py) = if step.id.is_some() || step.name.is_some() {
                resolve_target(step)?.map(|target| target.point).ok_or("no target")?
            } else if step.x.is_some() && step.y.is_some() {
                free_point(step.x, step.y)?
            } else {
                foreground_center().ok_or("no window to scroll")?
            };
            let direction = step.direction.as_deref().unwrap_or("down");
            let before = capture_frame_probe();
            let asked = step.amount.unwrap_or(5);
            scroll(px, py, direction, asked.clamp(1, MAX_NOTCHES))?;
            if step.id.is_some() {
                sync_after_item_action();
            }
            let moved = before.is_none_or(|before| scroll_moved(&before, stop));
            Ok(scroll_report(direction, asked, moved))
        }
        "drag" => {
            let start = take_cached_target()
                .map_or_else(|| resolve_target(step), |t| Ok(Some(t)))?
                .ok_or("drag needs a start")?;
            let from = if (step.id.is_some() || step.name.is_some()) && step.from.is_some() {
                start
                    .uia
                    .as_ref()
                    .map(|u| u.rect)
                    .or_else(|| listed_target_for(step).map(|item| item.rect))
                    .and_then(|rect| desktop_windows::grab_point(rect, step.from.as_deref()))
                    .unwrap_or(start.point)
            } else {
                start.point
            };
            let (to, to_desc) = if let Some(id) = step.to_id {
                (id_point(id)?, describe(step.to_id))
            } else if let Some(to_name) = step.to_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let end_step = Step { action: "click".into(), name: Some(to_name.to_string()), ..Default::default() };
                let end_target = resolve_target(&end_step)?.ok_or_else(|| format!("drag end \"{to_name}\" was not found"))?;
                (end_target.point, end_target.describe())
            } else if let (Some(dx), Some(dy)) = (step.dx, step.dy) {
                let vs = super::input::virtual_screen().ok_or("virtual screen metrics unavailable")?;
                (desktop_windows::drag_end_from_delta(from, dx, dy, vs), format!("offset ({dx},{dy})"))
            } else {
                (free_point(step.to_x, step.to_y)?, describe(None))
            };
            let coordinate = step.id.is_none() && step.name.is_none() && step.to_id.is_none() && step.to_name.is_none();
            let before = foreground();
            let root = if coordinate { root_window_at_point(from.0, from.1) } else { None };
            super::input::travel_cursor_to(from.0, from.1, stop)?;
            super::input::mouse_drag_pixels_checked(
                from,
                to,
                super::input::MouseButton::Left,
                &[],
                &|| stop() || super::take_back::check().is_err(),
            )?;
            if coordinate {
                sync_snapshot_to_foreground(before, root);
            } else if step.id.is_some() || step.to_id.is_some() {
                sync_after_item_action();
            }
            Ok(format!("Dragged {} to {to_desc}.", start.describe()))
        }
        "wait" => perform_wait_step(step, stop),
        "track" => perform_track(step, stop),
        "repeat" => Err("repeat is run by the plan runner".into()),
        "learn" => {
            let key = crate::lock_recovering(&LAST).as_ref().map(|s| s.key.clone()).unwrap_or_default();
            if key.is_empty() {
                return Err("no app window was read yet; look first, then learn".into());
            }
            remember(&key, step.text.as_deref().unwrap_or_default().trim())?;
            Ok("Lesson saved.".into())
        }
        other => Err(format!("unknown action {other}")),
    }
}

/// Runs a window snap step and invalidates cached element coordinates.
pub(crate) fn perform_snap(step: &Step) -> Result<String, String> {
    let state = step.state.as_deref().unwrap_or_default();
    let line = desktop_windows::snap_matching(step.window.as_deref(), state)?;
    *crate::lock_recovering(&LAST) = Some(snapshot_with(String::new(), foreground(), 1, Vec::new()));
    Ok(line)
}

/// Runs a window resize step (`background_only` uses SetWindowPos directly without dragging).
pub(crate) fn perform_resize(step: &Step, background_only: bool, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let percent = step.percent.ok_or("resize needs percent: 20 to 400")?;
    let line = desktop_windows::resize_matching(step.window.as_deref(), step.edge.as_deref(), percent, background_only, stop)?;
    *crate::lock_recovering(&LAST) = Some(snapshot_with(String::new(), foreground(), 1, Vec::new()));
    Ok(line)
}

/// Runs a window move step (`background_only` uses SetWindowPos directly without dragging).
pub(crate) fn perform_move(step: &Step, background_only: bool, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let target = if let Some(corner) = step.state.as_deref().filter(|s| desktop_windows::is_corner(s)) {
        desktop_windows::MoveTarget::Corner(corner)
    } else if let (Some(tx), Some(ty)) = (step.to_x, step.to_y) {
        desktop_windows::MoveTarget::Center(tx, ty)
    } else {
        return Err("move needs to_x,to_y or state (top_left, top_right, bottom_left, bottom_right)".into());
    };
    let line = desktop_windows::move_matching(step.window.as_deref(), target, background_only, stop)?;
    *crate::lock_recovering(&LAST) = Some(snapshot_with(String::new(), foreground(), 1, Vec::new()));
    Ok(line)
}

/// After a coordinate click, drag or type-click, follow the foreground window so a following key or type step
/// reaches the window that was clicked, while element ids from the previous window are no longer accepted.
fn sync_snapshot_to_foreground(before: isize, click_root: Option<isize>) {
    settle_foreground_after_click(before, click_root);
    let fg = foreground();
    let aligned = click_alignment(click_root, fg);
    let previous = crate::lock_recovering(&LAST).as_ref().map(|snapshot| snapshot.window);
    match foreground_sync(previous, fg, is_charlie(fg) || !aligned) {
        ForegroundSync::Keep => {}
        ForegroundSync::Adopt(window) => {
            *crate::lock_recovering(&LAST) = Some(snapshot_with(String::new(), window, 1, Vec::new()));
        }
        ForegroundSync::Clear => {
            *crate::lock_recovering(&LAST) = None;
        }
    }
}

/// Minimum shared prefix length for tolerant word-boundary name matching.
const TOLERANT_PREFIX_MIN_CHARS: usize = 8;

/// Pure: whether two names match by prefix on a word boundary when the shorter is at least 8 chars.
/// Handles dynamic suffixes appended to item names (e.g. tab tooltips or status suffixes) without app-specific rules.
pub(crate) fn prefix_name_matches(a: &str, b: &str) -> bool {
    let a = a.trim().to_lowercase();
    let b = b.trim().to_lowercase();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (shorter, longer) = if a.len() <= b.len() { (a.as_str(), b.as_str()) } else { (b.as_str(), a.as_str()) };
    if shorter.chars().count() < TOLERANT_PREFIX_MIN_CHARS {
        return false;
    }
    let Some(rest) = longer.strip_prefix(shorter) else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let last_short = shorter.chars().next_back();
    let first_rest = rest.chars().next();
    last_short.is_some_and(|c| !c.is_alphanumeric()) || first_rest.is_some_and(|c| !c.is_alphanumeric())
}

/// Pure: unique tolerant prefix match (word boundary, min 8 chars). Returns empty when zero or multiple items match.
fn tolerant_prefix_match_indices(elements: &[Element], name: &str, role: Option<&str>) -> Vec<usize> {
    let matches: Vec<usize> = elements
        .iter()
        .enumerate()
        .filter(|(_, element)| {
            role.is_none_or(|role| element.role.eq_ignore_ascii_case(role.trim()))
                && prefix_name_matches(&element.name, name)
        })
        .map(|(index, _)| index)
        .collect();
    if matches.len() == 1 {
        matches
    } else {
        Vec::new()
    }
}

/// Unique whole-word phrase match inside a control's label (e.g. "reload page" matches "Reload this page").
fn phrase_matching_indices(elements: &[Element], name: &str, role: Option<&str>) -> Vec<usize> {
    let wanted = name.trim().to_ascii_lowercase();
    if wanted.is_empty() || wanted.chars().count() > 80 {
        return Vec::new();
    }
    elements
        .iter()
        .enumerate()
        .filter(|(_, element)| {
            role.is_none_or(|role| element.role.eq_ignore_ascii_case(role.trim())) && {
                let label = element.name.trim().to_ascii_lowercase();
                label.match_indices(&wanted).any(|(at, _)| {
                    let before = label[..at].chars().next_back();
                    let after = label[at + wanted.len()..].chars().next();
                    before.is_none_or(|c| !c.is_alphanumeric()) && after.is_none_or(|c| !c.is_alphanumeric())
                })
            }
        })
        .map(|(index, _)| index)
        .collect()
}

/// Pure: several items with one name are one control when a single clickable one holds all the others, as a menu entry holds its label.
fn is_one_control(elements: &[Element], matches: &[usize]) -> bool {
    let mut controls = matches.iter().filter(|&&index| CLICKABLE.iter().any(|role| elements[index].role.eq_ignore_ascii_case(role)));
    let (Some(&control), None) = (controls.next(), controls.next()) else { return false };
    let middle = |(left, top, right, bottom): (i32, i32, i32, i32)| ((left + right) / 2, (top + bottom) / 2);
    matches.iter().all(|&index| point_inside_rect(middle(elements[index].rect), elements[control].rect))
}

/// Named targets match one current UI Automation element exactly (case-insensitive) on the front window.
fn matching_element_indices(elements: &[Element], name: &str, role: Option<&str>) -> Vec<usize> {
    let wanted = name.trim().to_lowercase();
    if wanted.is_empty() {
        return Vec::new();
    }
    elements
        .iter()
        .enumerate()
        .filter(|(_, element)| {
            element.name.trim().to_lowercase() == wanted
                && role.is_none_or(|role| element.role.eq_ignore_ascii_case(role.trim()))
        })
        .map(|(index, _)| index)
        .collect()
}

/// A grounded target for an action: the listed/matched element when there is one, and its physical action point.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedTarget {
    pub(crate) role: String,
    pub(crate) name: String,
    pub(crate) point: (i32, i32),
    pub(crate) source: Option<ItemSource>,
    pub(crate) uia: Option<super::background::ResolvedTarget>,
}

impl ResolvedTarget {
    fn from_element(element: &Element) -> Self {
        let uia = if element.source == ItemSource::Uia {
            let root = root_of(element.window);
            element
                .runtime_id
                .as_deref()
                .filter(|id| root != 0 && !id.trim().is_empty())
                .map(|runtime_id| super::background::ResolvedTarget {
                    root,
                    runtime_id: runtime_id.to_string(),
                    role: element.role.to_string(),
                    name: element.name.clone(),
                    rect: element.rect,
                    password: element.password,
                })
        } else {
            None
        };
        Self {
            role: element.role.to_string(),
            name: element.name.clone(),
            point: aim_point(element.role, element.rect),
            source: Some(element.source),
            uia,
        }
    }

    pub(crate) fn describe(&self) -> String {
        if self.name.trim().is_empty() {
            format!("at {},{}", self.point.0, self.point.1)
        } else {
            format!("{} \"{}\"", self.role, self.name)
        }
    }
}

/// Outcome of checking whether a step visibly changed the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VerifyOutcome {
    Changed,
    NoChange,
    /// Pixels changed, but only outside the target region and with no target UIA event.
    ChangedElsewhere,
    TargetLost,
}

impl VerifyOutcome {
    pub(crate) fn is_changed(self) -> bool {
        matches!(self, Self::Changed)
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Changed => "changed",
            Self::NoChange => "no_change",
            Self::ChangedElsewhere => "changed_elsewhere",
            Self::TargetLost => "target_lost",
        }
    }
}

/// Everything verification reads before and after one step.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct StepSignals {
    pub target_lost: bool,
    pub target_present: bool,
    pub target_ground: bool,
    pub target_name: Option<String>,
    pub target_rect: Option<(i32, i32, i32, i32)>,
    /// Target rectangle converted into the frame gate's pixel coordinates.
    pub target_frame_rect: Option<(i32, i32, i32, i32)>,
    pub target_value: String,
    pub target_selected: Option<bool>,
    pub target_toggled: Option<bool>,
    pub target_expanded: Option<bool>,
    pub target_focused: bool,
    pub focused: String,
    pub focused_value: String,
    pub scroll_percent: Option<f64>,
    pub scroll_horizontal_percent: Option<f64>,
}

fn names_target(event: &str, target: &str) -> bool {
    let event = event.trim().to_lowercase();
    let target = target.trim().to_lowercase();
    !event.is_empty() && !target.is_empty() && (event == target || event.contains(&target))
}

fn signals_summary(signals: &StepSignals) -> String {
    format!(
        "present={} name={:?} value={:?} selected={:?} toggled={:?} expanded={:?} focused={} focused_value={:?} scroll={:?} scroll_x={:?}",
        signals.target_present,
        signals.target_name.as_deref().unwrap_or(""),
        signals.target_value,
        signals.target_selected,
        signals.target_toggled,
        signals.target_expanded,
        signals.focused,
        signals.focused_value,
        signals.scroll_percent,
        signals.scroll_horizontal_percent
    )
}

/// What a step acts on; every message puts the action itself in front.
fn step_label(step: &Step) -> String {
    step.name
        .clone()
        .or_else(|| step.id.map(|id| format!("#{id}")))
        .or_else(|| step.text.clone().map(|text| text.chars().take(24).collect::<String>()))
        .or_else(|| step.target.clone())
        .unwrap_or_else(|| "that spot".to_string())
}

/// Pure: clicking a selection-type item that was already selected before and after the click is a success.
fn is_already_selected_click(step: &Step, before: &StepSignals, after: &StepSignals) -> bool {
    step.action == "click" && before.target_selected == Some(true) && after.target_selected == Some(true)
}

fn uia_evidence(step: &Step, before: &StepSignals, after: &StepSignals, target_name: &str, event_target: Option<&str>) -> Vec<&'static str> {
    let mut evidence: Vec<&str> = Vec::new();
    if is_already_selected_click(step, before, after) {
        evidence.push("already_selected");
    }
    if event_target.is_some_and(|event| names_target(event, target_name)) {
        evidence.push("uia_event_target");
    }
    if before.target_selected != after.target_selected && (before.target_selected.is_some() || after.target_selected.is_some()) {
        evidence.push("selection_state_changed");
    }
    if before.target_toggled != after.target_toggled && (before.target_toggled.is_some() || after.target_toggled.is_some()) {
        evidence.push("toggle_state_changed");
    }
    if before.target_expanded != after.target_expanded && (before.target_expanded.is_some() || after.target_expanded.is_some()) {
        evidence.push("expand_state_changed");
    }
    if let (Some(before_scroll), Some(after_scroll)) = (before.scroll_percent, after.scroll_percent) {
        if (before_scroll - after_scroll).abs() >= 0.005 {
            evidence.push("scroll_percent_changed");
        }
    }
    if let (Some(before_scroll), Some(after_scroll)) = (before.scroll_horizontal_percent, after.scroll_horizontal_percent) {
        if (before_scroll - after_scroll).abs() >= 0.005 {
            evidence.push("scroll_percent_changed");
        }
    }
    if before.focused_value != after.focused_value
        && (step.action == "type" || !before.focused_value.is_empty() || !after.focused_value.is_empty())
    {
        evidence.push("focused_value_changed");
    }
    if step.action == "type" {
        if let Some(typed) = step.text.as_deref() {
            let mode = TypeMode::of(step);
            if readback_matches(&before.focused_value, &after.focused_value, typed, mode)
                || readback_matches(&before.target_value, &after.target_value, typed, mode)
            {
                evidence.push("typed_readback_matches");
            }
        }
    }
    if before.focused != after.focused && (names_target(&after.focused, target_name) || names_target(&before.focused, target_name)) {
        evidence.push("focus_changed");
    }
    if !before.target_focused && after.target_focused {
        evidence.push("target_focused");
    }
    if before.target_value != after.target_value && (before.target_present || after.target_present) {
        evidence.push("target_value_changed");
    }
    if before.target_present && !after.target_present {
        evidence.push("target_disappeared");
    }
    if let (Some(before_rect), Some(after_rect)) = (before.target_rect, after.target_rect) {
        let moved = (before_rect.0 - after_rect.0).abs() > 4
            || (before_rect.1 - after_rect.1).abs() > 4
            || (before_rect.2 - after_rect.2).abs() > 4
            || (before_rect.3 - after_rect.3).abs() > 4;
        if moved || before.target_name != after.target_name {
            evidence.push("target_moved_or_renamed");
        }
    }
    evidence
}

fn uia_verified(step: &Step, before: &StepSignals, after: &StepSignals, target: Option<&str>, event_target: Option<&str>) -> bool {
    if before.target_lost || after.target_lost || before.target_ground || after.target_ground {
        return false;
    }
    let target_name = target.or(before.target_name.as_deref()).or(after.target_name.as_deref()).unwrap_or("").trim();
    !uia_evidence(step, before, after, target_name, event_target).is_empty()
}

/// Pure: whether the last thing a plan did was a shortcut, whose effect nothing has checked yet.
fn ends_with_a_shortcut(steps: &[Step]) -> bool {
    steps.last().is_some_and(|step| step.action == "key")
}

/// Pure: whether a listed control or text is gone or reads differently now.
fn words_changed(listed: &[Element], now: &[Element]) -> bool {
    listed.iter().filter(|item| item.source == ItemSource::Uia).any(|item| !now.iter().any(|other| other.role == item.role && other.name == item.name))
}

/// How long a press that seems to have done nothing gets before it is pressed again.
const LATE_ANSWER: Duration = Duration::from_millis(250);

/// Whether a press that showed no change did arrive: the change came late, or is one the coarse picture check cannot see,
/// such as a single digit. Asked only before a second press, so a press that worked at once is never slowed down.
fn answered_after_all(outcome: VerifyOutcome, watch: &UiaEventWatch, stop: &dyn Fn() -> bool, trace: &mut RunTrace) -> bool {
    if outcome != VerifyOutcome::NoChange {
        return false;
    }
    let changed = || {
        let listed = crate::lock_recovering(&LAST).as_ref().map(|last| (last.window, last.elements.clone()));
        let here = front_window().map_or(0, |window| window as isize);
        listed.is_some_and(|(window, items)| window != here || read_front_window().is_ok_and(|(_, _, now)| words_changed(&items, &now)))
    };
    let first = capture_frame_probe();
    let mut arrived = changed();
    if !arrived {
        let started = Instant::now();
        while started.elapsed() < LATE_ANSWER && !stop() {
            watch.wait(SETTLE_SLICE);
        }
        arrived = frame_changed_box(first.as_ref(), capture_frame_probe().as_ref()).is_some() || changed();
    }
    if arrived {
        trace.outcome = Some(VerifyOutcome::ChangedElsewhere);
    }
    arrived
}

/// Pure: reading order, row by row and from left to right.
fn sort_for_reading(elements: &mut [Element]) {
    let height = |e: &Element| (e.rect.3 - e.rect.1).max(1);
    let middle = |e: &Element| (e.rect.1 + e.rect.3) / 2;
    let holds = |outer: &Element, inner: &Element| (outer.rect.1..outer.rect.3).contains(&middle(inner));
    elements.sort_by_key(|e| (e.rect.1, e.rect.0));
    let mut start = 0;
    for index in 1..=elements.len() {
        // A page or a panel is no row: only things of about the same height stand beside each other.
        let same_row = elements.get(index).is_some_and(|next| {
            let first = &elements[start];
            holds(first, next) && holds(next, first) && height(first).max(height(next)) <= 4 * height(first).min(height(next))
        });
        if !same_row {
            elements[start..index].sort_by_key(|e| e.rect.0);
            start = index;
        }
    }
}

fn should_settle(navigated: bool, outcome: Option<VerifyOutcome>) -> bool {
    navigated && outcome != Some(VerifyOutcome::Changed)
}

/// One verification path for every step: UIA events naming the target, SelectionItem/Toggle/scroll/focus/value
/// read-back, and the frame gate's changed box overlapping the target region, then the local judge's done check.
/// A change only elsewhere is `changed_elsewhere`, which callers treat like no change.
pub(crate) fn verify_step(
    step: &Step,
    target: Option<&str>,
    before: &StepSignals,
    after: &StepSignals,
    event_target: Option<&str>,
    changed_box: Option<ChangedBox>,
    judge: impl FnOnce(&str, &str, &str, &str, &str) -> bool,
) -> VerifyOutcome {
    if before.target_lost || after.target_lost {
        return VerifyOutcome::TargetLost;
    }
    if before.target_ground || after.target_ground {
        let Some(changed) = changed_box else {
            return VerifyOutcome::NoChange;
        };
        let target_frame_rect = after
            .target_frame_rect
            .or(before.target_frame_rect)
            .or(after.target_rect)
            .or(before.target_rect);
        let overlaps = target_frame_rect.is_some_and(|target| {
            rects_overlap((changed.left, changed.top, changed.right, changed.bottom), target)
        });
        return if overlaps { VerifyOutcome::Changed } else { VerifyOutcome::ChangedElsewhere };
    }
    let target_name = target
        .or(before.target_name.as_deref())
        .or(after.target_name.as_deref())
        .unwrap_or("")
        .trim()
        .to_string();
    let mut evidence = uia_evidence(step, before, after, &target_name, event_target);
    let target_frame_rect = after
        .target_frame_rect
        .or(before.target_frame_rect)
        .or(after.target_rect)
        .or(before.target_rect);
    let frame_overlap = changed_box
        .zip(target_frame_rect)
        .is_some_and(|(changed, target)| rects_overlap((changed.left, changed.top, changed.right, changed.bottom), target));
    if frame_overlap {
        evidence.push("frame_region_changed");
    }
    // A field that does not show its text gives no other sign of typing than the screen changing.
    let hides_text = step.action == "type"
        && [&before.focused_value, &after.focused_value, &before.target_value, &after.target_value].iter().all(|value| value.trim().is_empty());
    if hides_text && changed_box.is_some() {
        evidence.push("screen_changed_while_typing");
    }
    let elsewhere = changed_box.is_some() && !frame_overlap && !hides_text;
    let evidence_text = if evidence.is_empty() {
        if elsewhere {
            "changed_elsewhere: pixels changed only outside the target".to_string()
        } else {
            "no_change".to_string()
        }
    } else {
        evidence.join(", ")
    };
    let judged_done = if evidence.is_empty() && !elsewhere {
        let before_summary = signals_summary(before);
        let after_summary = signals_summary(after);
        let label = step_label(step);
        judge(&step.action, &label, &before_summary, &after_summary, &evidence_text)
    } else {
        false
    };
    if !evidence.is_empty() {
        return VerifyOutcome::Changed;
    }
    if elsewhere {
        return VerifyOutcome::ChangedElsewhere;
    }
    if judged_done {
        VerifyOutcome::Changed
    } else {
        VerifyOutcome::NoChange
    }
}

/// Maps a physical target rectangle into frame-gate pixels for the monitor the frame covers.
pub(crate) fn frame_rect_for_target(
    rect: (i32, i32, i32, i32),
    monitor: (i32, i32, u32, u32),
    frame_width: u32,
    frame_height: u32,
) -> Option<(i32, i32, i32, i32)> {
    let (mx, my, mw, mh) = monitor;
    if frame_width == 0 || frame_height == 0 || mw == 0 || mh == 0 {
        return None;
    }
    let sx = f64::from(frame_width) / f64::from(mw);
    let sy = f64::from(frame_height) / f64::from(mh);
    let left = (((f64::from(rect.0) - f64::from(mx)) * sx).floor() as i64).clamp(0, i64::from(frame_width)) as i32;
    let top = (((f64::from(rect.1) - f64::from(my)) * sy).floor() as i64).clamp(0, i64::from(frame_height)) as i32;
    let right = (((f64::from(rect.2) - f64::from(mx)) * sx).ceil() as i64).clamp(0, i64::from(frame_width)) as i32;
    let bottom = (((f64::from(rect.3) - f64::from(my)) * sy).ceil() as i64).clamp(0, i64::from(frame_height)) as i32;
    (right > left && bottom > top).then_some((left, top, right, bottom))
}

/// A keyboard shortcut read from a listed item's label, offered instead of clicking an absent target or one
/// without a UIA Invoke pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyboardRoute {
    pub item_id: Option<usize>,
    pub label: String,
    pub keys: Vec<String>,
}

impl KeyboardRoute {
    pub(crate) fn shortcut(&self) -> String {
        self.keys
            .iter()
            .map(|key| match key.as_str() {
                "ctrl" => "Ctrl".to_string(),
                "alt" => "Alt".to_string(),
                "shift" => "Shift".to_string(),
                "win" => "Win".to_string(),
                other => other.to_uppercase(),
            })
            .collect::<Vec<_>>()
            .join("+")
    }

    pub(crate) fn offer(&self) -> String {
        format!(
            "keyboard_route: \"{}\" has shortcut {}; next step: key {} instead of clicking",
            self.label,
            self.shortcut(),
            serde_json::to_string(&self.keys).unwrap_or_else(|_| "[]".into())
        )
    }
}

fn shortcut_keys(token: &str) -> Option<Vec<String>> {
    let trimmed = token.trim().trim_matches(|c| matches!(c, '(' | ')' | '[' | ']')).trim();
    if !trimmed.contains('+') {
        return None;
    }
    let keys: Vec<String> = trimmed
        .split('+')
        .map(|part| part.trim().to_ascii_lowercase())
        .filter(|part| !part.is_empty())
        .collect();
    if keys.is_empty() || super::input::global_hotkey_vks(&keys).is_err() {
        return None;
    }
    Some(keys)
}

/// Pure: splits "Save Ctrl+S" or "Save (Ctrl+S)" into its visible label and a valid key chord.
pub(crate) fn label_shortcut(name: &str) -> Option<(String, Vec<String>)> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.rsplitn(2, char::is_whitespace);
    let tail = parts.next().unwrap_or_default();
    let head = parts.next().unwrap_or_default().trim();
    if let Some(keys) = shortcut_keys(tail) {
        if !head.is_empty() {
            return Some((head.to_string(), keys));
        }
    }
    if let Some(open) = trimmed.rfind('(') {
        if trimmed.ends_with(')') {
            let keys = shortcut_keys(&trimmed[open + 1..trimmed.len() - 1])?;
            let head = trimmed[..open].trim();
            if !head.is_empty() {
                return Some((head.to_string(), keys));
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix('&') {
        let mut chars = rest.chars();
        if let Some(letter) = chars.next().filter(|c| c.is_ascii_alphanumeric()) {
            let label = format!("{}{}", letter, chars.as_str()).trim().to_string();
            let keys = vec!["alt".to_string(), letter.to_ascii_lowercase().to_string()];
            if super::input::global_hotkey_vks(&keys).is_ok() {
                return Some((label, keys));
            }
        }
    }
    None
}

/// Pure: finds an item whose visible label or shortcut matches `target`, returning the key chord to press.
pub(crate) fn keyboard_route(target: &str, items: &[ItemSnapshot]) -> Option<KeyboardRoute> {
    let wanted = target.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    let mut candidates: Vec<KeyboardRoute> = items
        .iter()
        .filter_map(|item| {
            let (label, keys) = label_shortcut(&item.name)?;
            let base = label.trim().to_lowercase();
            let whole = item.name.trim().to_lowercase();
            (base == wanted || whole == wanted).then(|| KeyboardRoute {
                item_id: Some(item.id),
                label,
                keys,
            })
        })
        .collect();
    candidates.sort_by_key(|route| route.item_id);
    candidates.into_iter().next()
}

pub(crate) fn keyboard_route_for(target: &str) -> Option<KeyboardRoute> {
    if let Some(summary) = current_summary() {
        if let Some(route) = keyboard_route(target, &summary.items) {
            return Some(route);
        }
    }
    let (_, _, elements) = read_front_window().ok()?;
    let items: Vec<ItemSnapshot> = elements.iter().map(element_snapshot).collect();
    keyboard_route(target, &items)
}

fn element_snapshot(element: &Element) -> ItemSnapshot {
    ItemSnapshot {
        id: element.id,
        source: element.source.as_str(),
        role: element.role,
        name: element.name.clone(),
        value: element.value.clone(),
        rect: element.rect,
    }
}

/// Pure: retained-absence policy. A high absence score scrolls the container up to three times or expands a
/// named menu first, then asks rather than clicking a guessed nearby target.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AbsentOutcome {
    Found,
    Ask(String),
}

#[cfg(test)]
pub(crate) const ABSENT_SCROLL_TRIES: usize = 3;

#[cfg(test)]
pub(crate) fn recover_absent(
    target: &str,
    absent: f32,
    threshold: f32,
    menu: Option<&str>,
    mut find: impl FnMut() -> bool,
    mut expand: impl FnMut(&str) -> bool,
    mut scroll: impl FnMut() -> bool,
) -> AbsentOutcome {
    if !absent.is_finite() || absent < threshold {
        return AbsentOutcome::Ask(format!("target_not_in_list: no element named \"{target}\"; look again or ask the user"));
    }
    if let Some(menu) = menu.map(str::trim).filter(|menu| !menu.is_empty()) {
        if expand(menu) && find() {
            return AbsentOutcome::Found;
        }
    }
    for _ in 0..ABSENT_SCROLL_TRIES {
        if !scroll() {
            break;
        }
        if find() {
            return AbsentOutcome::Found;
        }
    }
    AbsentOutcome::Ask(format!(
        "couldn't find \"{target}\" after scrolling; ask the user where it is instead of clicking nearby"
    ))
}

const CANVAS_GRID_COLUMNS: u32 = 8;
const CANVAS_GRID_ROWS: u32 = 6;
const CANVAS_MIN_UIA_ITEMS: usize = 3;
const GROUND_GRID_MAX_WIDTH: u32 = 1280;
const GROUND_GRID_MAX_HEIGHT: u32 = 720;
const GROUND_DIGITS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

#[derive(Debug, Clone)]
pub(crate) struct GroundFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone)]
pub(crate) struct GridChoiceRequest {
    pub jpeg: Vec<u8>,
    pub columns: u32,
    pub rows: u32,
    pub target: String,
}

type GroundCapture<'a> = dyn Fn((i32, i32, i32, i32)) -> Result<GroundFrame, String> + 'a;
type GridChooser<'a> = dyn Fn(&GridChoiceRequest) -> Result<u32, String> + 'a;

fn usable_uia_count(elements: &[Element], window: isize) -> usize {
    elements
        .iter()
        .filter(|element| {
            element.source == ItemSource::Uia
                && (window == 0 || element.window == window)
                && element.enabled
                && !element.offscreen
                && has_area(element.rect)
        })
        .count()
}

/// Pure: picture-grid fallback is only for a sparse target window with no item already matching the name.
fn canvas_fallback_allowed(elements: &[Element], window: isize, name: &str) -> bool {
    let wanted = name.trim();
    if wanted.is_empty() {
        return false;
    }
    usable_uia_count(elements, window) < CANVAS_MIN_UIA_ITEMS
        && matching_element_indices(elements, wanted, None).is_empty()
}

fn blend_ground_pixel(bgra: &mut [u8], width: u32, height: u32, x: i32, y: i32, color: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x as u32 >= width || y as u32 >= height {
        return;
    }
    let index = ((y as u32 * width + x as u32) * 4) as usize;
    let Some(pixel) = bgra.get_mut(index..index + 3) else { return };
    for (channel, value) in pixel.iter_mut().enumerate() {
        let base = f32::from(*value);
        *value = (base * (1.0 - alpha) + f32::from(color[channel]) * alpha).round() as u8;
    }
}

fn draw_grid_label(bgra: &mut [u8], width: u32, height: u32, cell_x: u32, cell_y: u32, cell_w: u32, cell_h: u32, number: u32) {
    let text = number.to_string();
    let characters = text.chars().count() as u32;
    if characters == 0 || cell_w < 4 || cell_h < 4 {
        return;
    }
    let scale = (cell_h / 12)
        .clamp(1, 3)
        .min((cell_w.saturating_sub(4) / (characters * 3 + characters.saturating_sub(1))).max(1));
    let glyph = 3 * scale;
    let gap = scale;
    let text_width = characters * glyph + characters.saturating_sub(1) * gap;
    let box_width = text_width + 4;
    let box_height = 5 * scale + 4;
    let origin_x = cell_x + 3;
    let origin_y = cell_y + 3;
    for y in origin_y..(origin_y + box_height).min(height) {
        for x in origin_x..(origin_x + box_width).min(width) {
            blend_ground_pixel(bgra, width, height, x as i32, y as i32, [0, 0, 0], 0.65);
        }
    }
    for (position, character) in text.chars().enumerate() {
        let Some(digit) = character.to_digit(10).map(|digit| digit as usize) else { continue };
        let glyph_x = origin_x + 2 + position as u32 * (glyph + gap);
        let glyph_y = origin_y + 2;
        for (row, bits) in GROUND_DIGITS[digit].iter().enumerate() {
            for column in 0..3u32 {
                if bits & (1 << (2 - column)) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = glyph_x + column * scale + dx;
                        let py = glyph_y + row as u32 * scale + dy;
                        blend_ground_pixel(bgra, width, height, px as i32, py as i32, [255, 255, 255], 0.95);
                    }
                }
            }
        }
    }
}

fn draw_numbered_grid(bgra: &mut [u8], width: u32, height: u32, columns: u32, rows: u32) {
    if columns == 0 || rows == 0 || width < 2 || height < 2 {
        return;
    }
    let line = [0, 210, 90];
    for column in 1..columns {
        let x = (width * column / columns).min(width - 1);
        for y in 0..height {
            blend_ground_pixel(bgra, width, height, x as i32, y as i32, line, 0.55);
        }
    }
    for row in 1..rows {
        let y = (height * row / rows).min(height - 1);
        for x in 0..width {
            blend_ground_pixel(bgra, width, height, x as i32, y as i32, line, 0.55);
        }
    }
    for row in 0..rows {
        for column in 0..columns {
            let x0 = width * column / columns;
            let x1 = width * (column + 1) / columns;
            let y0 = height * row / rows;
            let y1 = height * (row + 1) / rows;
            draw_grid_label(bgra, width, height, x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0), row * columns + column + 1);
        }
    }
}

fn grid_choice_request(frame: &GroundFrame, columns: u32, rows: u32, target: &str) -> Result<GridChoiceRequest, String> {
    if frame.width == 0 || frame.height == 0 || frame.bgra.len() < (frame.width as usize) * (frame.height as usize) * 4 {
        return Err("the target window frame has no pixels".into());
    }
    let (width, height, mut bgra) = crate::platform::capture_dxgi::downscale_bgra_capped_bgra(
        frame.width,
        frame.height,
        &frame.bgra,
        GROUND_GRID_MAX_WIDTH,
        GROUND_GRID_MAX_HEIGHT,
    );
    if width == 0 || height == 0 {
        return Err("the target window frame has no pixels".into());
    }
    draw_numbered_grid(&mut bgra, width, height, columns, rows);
    let jpeg = crate::platform::capture_dxgi::jpeg_encode_bgra(&bgra, width, height)?;
    Ok(GridChoiceRequest { jpeg, columns, rows, target: target.to_string() })
}

fn grid_cell_rect(rect: (i32, i32, i32, i32), columns: u32, rows: u32, cell: u32) -> Result<(i32, i32, i32, i32), String> {
    let cells = columns.checked_mul(rows).filter(|cells| *cells > 0).ok_or_else(|| "the grid has no cells".to_string())?;
    if cell == 0 || cell > cells {
        return Err(format!("grid cell {cell} is outside 1..={cells}"));
    }
    let width = i64::from(rect.2) - i64::from(rect.0);
    let height = i64::from(rect.3) - i64::from(rect.1);
    if width <= 0 || height <= 0 {
        return Err("the target area has no size".into());
    }
    let column = i64::from((cell - 1) % columns);
    let row = i64::from((cell - 1) / columns);
    let x0 = i64::from(rect.0) + width * column / i64::from(columns);
    let x1 = i64::from(rect.0) + width * (column + 1) / i64::from(columns);
    let y0 = i64::from(rect.1) + height * row / i64::from(rows);
    let y1 = i64::from(rect.1) + height * (row + 1) / i64::from(rows);
    if x1 <= x0 || y1 <= y0 {
        return Err("the grid cell has no area".into());
    }
    Ok((x0 as i32, y0 as i32, x1 as i32, y1 as i32))
}

fn crop_ground_frame(frame: &GroundFrame, rect: (i32, i32, i32, i32)) -> Result<GroundFrame, String> {
    let x0 = rect.0.clamp(0, frame.width as i32) as u32;
    let y0 = rect.1.clamp(0, frame.height as i32) as u32;
    let x1 = rect.2.clamp(0, frame.width as i32) as u32;
    let y1 = rect.3.clamp(0, frame.height as i32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return Err("the grid cell has no pixels".into());
    }
    let (width, height) = (x1 - x0, y1 - y0);
    let mut bgra = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in y0..y1 {
        let start = ((y * frame.width + x0) * 4) as usize;
        let end = ((y * frame.width + x1) * 4) as usize;
        let Some(row) = frame.bgra.get(start..end) else {
            return Err("the target window frame is incomplete".into());
        };
        bgra.extend_from_slice(row);
    }
    Ok(GroundFrame { width, height, bgra })
}

fn ground_by_picture(
    target: &str,
    window_rect: (i32, i32, i32, i32),
    columns: u32,
    rows: u32,
    capture: &GroundCapture<'_>,
    choose: &GridChooser<'_>,
) -> Result<(i32, i32, i32, i32), String> {
    if !has_area(window_rect) {
        return Err("the target window has no area".into());
    }
    let frame = capture(window_rect)?;
    let first = grid_choice_request(&frame, columns, rows, target)?;
    let first_cell = choose(&first)?;
    let first_rect = grid_cell_rect(window_rect, columns, rows, first_cell)?;
    let local_rect = grid_cell_rect((0, 0, frame.width as i32, frame.height as i32), columns, rows, first_cell)?;
    let crop = crop_ground_frame(&frame, local_rect)?;
    let second = grid_choice_request(&crop, columns, rows, target)?;
    let second_cell = choose(&second)?;
    grid_cell_rect(first_rect, columns, rows, second_cell)
}

fn append_ground_element(snapshot: &mut Snapshot, rect: (i32, i32, i32, i32), label: &str) -> Element {
    let id = snapshot.elements.len() + 1;
    let (cx, cy) = centre(rect);
    let element = Element {
        id,
        role: "image",
        name: clip(label.trim(), 120),
        value: format!("grounded at x {cx}, y {cy} ({}x{})", rect.2 - rect.0, rect.3 - rect.1),
        rect,
        window: snapshot.window,
        window_title: String::new(),
        source: ItemSource::Ground,
        runtime_id: None,
        password: false,
        enabled: true,
        offscreen: false,
    };
    snapshot.elements.push(element.clone());
    element
}

#[cfg(test)]
fn ground_canvas_item_with(
    snapshot: &mut Snapshot,
    name: &str,
    window_rect: (i32, i32, i32, i32),
    capture: &GroundCapture<'_>,
    choose: &GridChooser<'_>,
) -> Result<Element, String> {
    if !canvas_fallback_allowed(&snapshot.elements, snapshot.window, name) {
        return Err("the picture grid fallback does not apply to this window and target".into());
    }
    let rect = ground_by_picture(name, window_rect, CANVAS_GRID_COLUMNS, CANVAS_GRID_ROWS, capture, choose)?;
    record_last_target(rect);
    Ok(append_ground_element(snapshot, rect, name))
}

fn choose_grid_cell_with_brain(request: &GridChoiceRequest) -> Result<u32, String> {
    let (target, columns, rows, jpeg) = (request.target.clone(), request.columns, request.rows, request.jpeg.clone());
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("charlie-grid-pick".into())
        .spawn(move || {
            let result = tauri::async_runtime::block_on(crate::brain::pick_grid_cell(&target, columns, rows, &jpeg));
            let _ = sender.send(result);
        })
        .map_err(|error| error.to_string())?;
    receiver
        .recv_timeout(Duration::from_secs(30))
        .map_err(|_| "the picture grid picker did not answer".to_string())?
}

fn capture_window_ground_frame(hwnd: isize, rect: (i32, i32, i32, i32)) -> Result<GroundFrame, String> {
    let monitor = monitor_rect_for_window(hwnd)
        .or_else(crate::platform::monitors::front_monitor_rect)
        .ok_or_else(|| "no monitor holds the target window".to_string())?;
    let frame = crate::platform::screen_capture::with_overlay_protected(|| {
        crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor))
    })?;
    let (width, height, bgra) = crate::platform::screen_capture::crop_bgra_frame(&frame, rect)
        .ok_or_else(|| "the target window could not be cropped from the screen".to_string())?;
    Ok(GroundFrame { width, height, bgra })
}

fn ground_named_canvas(snapshot: &Snapshot, name: &str) -> Option<Element> {
    if !canvas_fallback_allowed(&snapshot.elements, snapshot.window, name) {
        return None;
    }
    let window_rect = window_screen_rect(snapshot.window)?;
    let capture = |rect| capture_window_ground_frame(snapshot.window, rect);
    let choose = |request: &GridChoiceRequest| choose_grid_cell_with_brain(request);
    let rect = ground_by_picture(name, window_rect, CANVAS_GRID_COLUMNS, CANVAS_GRID_ROWS, &capture, &choose).ok()?;
    let mut last = crate::lock_recovering(&LAST);
    let current = last.as_mut()?;
    if current.generation != snapshot.generation || current.window != snapshot.window {
        return None;
    }
    let element = append_ground_element(current, rect, name);
    record_last_target(element.rect);
    Some(element)
}

/// Whether a step targets a picture-grounded snapshot item by id or visible label.
#[cfg(test)]
pub(crate) fn step_targets_ground(step: &Step) -> bool {
    let last = crate::lock_recovering(&LAST);
    let Some(snapshot) = last.as_ref() else { return false };
    if let Some(id) = step.id {
        return snapshot
            .elements
            .get(id.checked_sub(1).unwrap_or(usize::MAX))
            .is_some_and(|element| element.source == ItemSource::Ground);
    }
    let name = step.name.as_deref().map(str::trim).filter(|name| !name.is_empty());
    name.is_some_and(|name| {
        snapshot.elements.iter().any(|element| {
            element.source == ItemSource::Ground
                && element.name.trim().eq_ignore_ascii_case(name)
                && step.role.as_deref().is_none_or(|role| element.role.eq_ignore_ascii_case(role.trim()))
        })
    })
}

fn judge_pick(goal: &str, candidates: &[crate::brain::judge::Candidate]) -> crate::brain::judge::PickResult {
    let generation = current_summary().map(|summary| summary.generation).unwrap_or(0);
    crate::brain::judge::pick_configured(foreground(), generation, goal, candidates)
}

static LAST_AMBIGUOUS: Mutex<Option<String>> = Mutex::new(None);

/// Pure: among exact-name matches, the top-most (then left-most) one with a clickable role, else the top-most.
fn first_clickable(elements: &[Element], matches: &[usize]) -> usize {
    *matches
        .iter()
        .min_by_key(|&&index| {
            let element = &elements[index];
            (!CLICKABLE.iter().any(|role| element.role.eq_ignore_ascii_case(role)), element.rect.1, element.rect.0)
        })
        .unwrap_or(&matches[0])
}

/// A stale id plus a name that now matches several items: ids drift by a few as a live page inserts items, so the
/// exact match listed nearest the old id (clickable roles first on a tie) is the one the model meant.
fn nearest_named_id(step: &Step, id: usize) -> Option<usize> {
    let snapshot = crate::lock_recovering(&LAST).clone()?;
    let matches = matching_element_indices(&snapshot.elements, step.name.as_deref()?.trim(), step.role.as_deref());
    nearest_listed(&snapshot.elements, &matches, id).map(|index| index + 1)
}

/// Pure: of the matched indices, the one whose listed id (index + 1) is nearest `id`; clickable roles win a tie.
fn nearest_listed(elements: &[Element], matches: &[usize], id: usize) -> Option<usize> {
    let nearest = matches.iter().map(|&index| (index + 1).abs_diff(id)).min()?;
    let tied: Vec<usize> = matches.iter().copied().filter(|&index| (index + 1).abs_diff(id) == nearest).collect();
    Some(first_clickable(elements, &tied))
}

/// Exact visible label matched against the current snapshot, with the local
/// judge ranking snapshot items only when the exact name does not uniquely match.
/// When the last step of a plan finished: what it opened may still be on its way.
static STEP_DONE: Mutex<Option<Instant>> = Mutex::new(None);
const STILL_OPENING: Duration = Duration::from_secs(2);
/// A menu can take a second to show its entries.
const NAME_WAIT: Duration = Duration::from_millis(1200);

/// Pure: a name the list had no room for joins it with the next free number; the numbers already given stay.
fn bring_in_unlisted(snapshot: &mut Snapshot, name: &str, role: Option<&str>) {
    if !matching_element_indices(&snapshot.elements, name, role).is_empty() {
        return;
    }
    for index in matching_element_indices(&snapshot.unlisted, name, role) {
        let mut element = snapshot.unlisted[index].clone();
        element.id = snapshot.elements.len() + 1;
        snapshot.elements.push(element);
    }
}

/// Right after a step, a name that is not in the list yet is looked for again before anything that only resembles it is taken.
fn await_exact_name(name: &str, role: Option<&str>, just_acted: bool, read: impl Fn()) {
    let started = Instant::now();
    let missing = || {
        crate::lock_recovering(&LAST).as_mut().is_some_and(|snapshot| {
            bring_in_unlisted(snapshot, name, role);
            matching_element_indices(&snapshot.elements, name, role).is_empty() && tolerant_prefix_match_indices(&snapshot.elements, name, role).is_empty()
        })
    };
    while missing() && just_acted && started.elapsed() < NAME_WAIT && super::take_back::check().is_ok() {
        read();
    }
}

fn named_target(step: &Step) -> Result<(usize, Element), String> {
    let name = step.name.as_deref().unwrap_or_default().trim();
    let role = step.role.as_deref().map(str::trim).filter(|role| !role.is_empty());
    let just_acted = crate::lock_recovering(&STEP_DONE).is_some_and(|at| at.elapsed() < STILL_OPENING);
    await_exact_name(name, role, just_acted, refresh_snapshot_for_wait);
    let snapshot = crate::lock_recovering(&LAST)
        .clone()
        .ok_or_else(|| format!("target_not_in_list: there is no element list yet to find \"{name}\"; look again before acting"))?;
    let elements = &snapshot.elements;
    let matches = matching_element_indices(elements, name, role);
    let thresholds = crate::behavior::judge_thresholds();
    let element = match matches.as_slice() {
        [index] => (*index + 1, elements[*index].clone()),
        [] => match tolerant_prefix_match_indices(elements, name, role).as_slice() {
            [index] => (*index + 1, elements[*index].clone()),
            _ => match phrase_matching_indices(elements, name, role).as_slice() {
                [index] => (*index + 1, elements[*index].clone()),
                _ if role.is_some_and(|role| role.eq_ignore_ascii_case("image")) && crate::brain::pointer_model_configured() => {
                    let element = ground_described_picture(&snapshot, name)?;
                    (element.id, element)
                }
                _ => match ground_named_canvas(&snapshot, name) {
                    Some(element) => (element.id, element),
                    None => match ground_named_absent(elements, name, role, 0, thresholds, judge_pick) {
                        Ok(element) => (element.id, element),
                        Err(error) => return Err(named_grounding_error(name, role, elements, error)),
                    },
                },
            },
        },
        many if is_one_control(elements, many) => {
            let index = first_clickable(elements, many);
            (index + 1, elements[index].clone())
        }
        many => {
            // Asked for the same ambiguous name again instead of an id: take the top-most clickable one rather than loop.
            let key = format!("{}|{}", name.to_ascii_lowercase(), role.unwrap_or_default().to_ascii_lowercase());
            let mut last = crate::lock_recovering(&LAST_AMBIGUOUS);
            if last.as_deref() == Some(key.as_str()) {
                *last = None;
                let index = first_clickable(elements, many);
                (index + 1, elements[index].clone())
            } else {
                match ground_named_absent(elements, name, role, many.len(), thresholds, judge_pick) {
                    Ok(element) => (element.id, element),
                    Err(error) => {
                        *last = Some(key);
                        return Err(named_grounding_error(name, role, elements, error));
                    }
                }
            }
        }
    };
    let (id, element) = element;
    let id = if id == 0 {
        let index = elements
            .iter()
            .position(|candidate| candidate.role == element.role && candidate.name == element.name && candidate.rect == element.rect)
            .ok_or_else(|| format!("target_not_in_list: no element named \"{name}\" in the current list; look again before acting"))?;
        index + 1
    } else {
        id
    };
    let grounded = ground_id(id)?;
    Ok((id, grounded))
}

fn named_grounding_error(name: &str, role: Option<&str>, elements: &[Element], error: String) -> String {
    if role.is_none() {
        let items: Vec<ItemSnapshot> = elements.iter().map(element_snapshot).collect();
        if let Some(route) = keyboard_route(name, &items) {
            return route.offer();
        }
    }
    error
}

#[cfg(test)]
/// Phrase grounding fallback after exact-name matching did not uniquely match.
/// A confident judge pick is used; otherwise the existing not-listed/ambiguous
/// refusal asks the brain to look again instead of guessing.
fn ground_named_with_judge(
    elements: &[Element],
    name: &str,
    role: Option<&str>,
    exact_matches: usize,
    thresholds: crate::brain::judge::JudgeThresholds,
    pick: impl FnOnce(&str, &[crate::brain::judge::Candidate]) -> crate::brain::judge::PickResult,
) -> Result<Element, String> {
    ground_named_absent(elements, name, role, exact_matches, thresholds, pick)
}

fn ground_named_absent(
    elements: &[Element],
    name: &str,
    role: Option<&str>,
    exact_matches: usize,
    thresholds: crate::brain::judge::JudgeThresholds,
    pick: impl FnOnce(&str, &[crate::brain::judge::Candidate]) -> crate::brain::judge::PickResult,
) -> Result<Element, String> {
    let role_label = role.map(str::to_ascii_lowercase).unwrap_or_else(|| "element".into());
    let filtered: Vec<(usize, &Element)> = elements
        .iter()
        .enumerate()
        .filter(|(_, element)| role.is_none_or(|role| element.role.eq_ignore_ascii_case(role.trim())))
        .filter(|(_, element)| !element.name.trim().is_empty() || !element.value.trim().is_empty())
        .collect();
    let candidates: Vec<crate::brain::judge::Candidate> = filtered
        .iter()
        .map(|(index, element)| crate::brain::judge::Candidate::new(*index, element.role, &element.name, &element.value, element.rect))
        .collect();
    let result = if candidates.is_empty() {
        crate::brain::judge::PickResult::empty(0)
    } else {
        pick(name, &candidates)
    };
    if let crate::brain::judge::PickDecision::Act(id) = result.decision(thresholds) {
        if let Some((index, element)) = filtered.iter().find(|(index, _)| *index == id) {
            let mut element = (*element).clone();
            element.id = index + 1;
            record_last_target(element.rect);
            return Ok(element);
        }
    }
    let ranked: Vec<(usize, &Element, f32)> = filtered
        .iter()
        .enumerate()
        .map(|(slot, (index, element))| {
            // Exact-name duplicates are always offered, whatever the lexical score.
            let exact = element.name.trim().eq_ignore_ascii_case(name.trim());
            (*index, *element, if exact { 1.0 } else { result.scores.get(slot).copied().unwrap_or(0.0) })
        })
        .collect();
    let choices = choice_list(&ranked);
    Err(if exact_matches > 1 {
        format!("ambiguous: {exact_matches} elements match {role_label} \"{name}\"; act again with the id of the right one.{choices}")
    } else {
        format!("target_not_in_list: no {role_label} named \"{name}\" in the front window; act again with an id below if one is it, otherwise look again.{choices}")
    })
}

/// Pure: up to five scored candidates as listed ids, ordered top-to-bottom then left-to-right so duplicates can be told apart.
fn choice_list(ranked: &[(usize, &Element, f32)]) -> String {
    let mut best: Vec<&(usize, &Element, f32)> = ranked.iter().filter(|(_, _, score)| *score > 0.0).collect();
    best.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    best.truncate(5);
    best.sort_by_key(|(_, element, _)| (element.rect.1, element.rect.0));
    if best.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = best
        .iter()
        .enumerate()
        .map(|(order, (index, element, _))| format!("#{} {} \"{}\" ({} of {}, top to bottom)", index + 1, element.role, clip(&element.name, 60), order + 1, best.len()))
        .collect();
    format!(" Choices: {}", lines.join("; "))
}

fn target_lost_message(subject: &str) -> String {
    format!("target_lost: {subject} is no longer on screen; look again before acting")
}

fn rect_iou(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> f64 {
    let intersection_w = i64::from(a.2.min(b.2)) - i64::from(a.0.max(b.0));
    let intersection_h = i64::from(a.3.min(b.3)) - i64::from(a.1.max(b.1));
    let intersection = intersection_w.max(0) as f64 * intersection_h.max(0) as f64;
    let area = |rect: (i32, i32, i32, i32)| {
        (i64::from(rect.2) - i64::from(rect.0)).max(0) as f64 * (i64::from(rect.3) - i64::from(rect.1)).max(0) as f64
    };
    let union = area(a) + area(b) - intersection;
    if union > 0.0 {
        intersection / union
    } else {
        0.0
    }
}

/// Re-match a stale listed element against a fresh read: runtime id when present, otherwise same role+name with IoU >= 0.5.
fn rematch_element(stale: &Element, fresh: &[Element]) -> Option<Element> {
    if let Some(runtime_id) = stale.runtime_id.as_deref().filter(|id| !id.trim().is_empty()) {
        let by_id = fresh
            .iter()
            .filter(|element| element.runtime_id.as_deref() == Some(runtime_id))
            .max_by(|a, b| rect_iou(a.rect, stale.rect).total_cmp(&rect_iou(b.rect, stale.rect)))
            .cloned();
        // Web pages rebuild controls with new runtime ids on re-render; fall back to role, name and place.
        if by_id.is_some() {
            return by_id;
        }
    }
    let exact = fresh
        .iter()
        .filter(|element| {
            element.role == stale.role
                && element.name == stale.name
                && rect_iou(element.rect, stale.rect) >= 0.5
        })
        .max_by(|a, b| rect_iou(a.rect, stale.rect).total_cmp(&rect_iou(b.rect, stale.rect)))
        .cloned();
    if exact.is_some() {
        return exact;
    }
    let tolerant: Vec<&Element> = fresh
        .iter()
        .filter(|element| {
            element.role == stale.role
                && prefix_name_matches(&element.name, &stale.name)
                && rect_iou(element.rect, stale.rect) >= 0.5
        })
        .collect();
    if tolerant.len() == 1 {
        Some(tolerant[0].clone())
    } else {
        None
    }
}

fn reacquire_element(
    element: &Element,
    stale: bool,
    fresh_reader: impl FnOnce(isize) -> Result<Vec<Element>, String>,
) -> Result<Element, String> {
    super::stages::timed(super::stages::Stage::Resolve, || {
        if element.source == ItemSource::Ground {
            return Ok(element.clone());
        }
        if !stale {
            return Ok(element.clone());
        }
        let subject = format!("{} \"{}\"", element.role, element.name);
        if element.window == 0 {
            return Err(target_lost_message(&subject));
        }
        let fresh = fresh_reader(element.window).map_err(|_| target_lost_message(&subject))?;
        rematch_element(element, &fresh).ok_or_else(|| target_lost_message(&subject))
    })
}

fn ground_element_with(
    snapshot: &Snapshot,
    id: usize,
    stale: bool,
    fresh_reader: impl FnOnce(isize) -> Result<Vec<Element>, String>,
) -> Result<Element, String> {
    let element = id
        .checked_sub(1)
        .and_then(|index| snapshot.elements.get(index))
        .cloned()
        .ok_or_else(|| format!("target_lost: element {id} is not in the last list; look again before acting"))?;
    reacquire_element(&element, stale, fresh_reader)
        .map_err(|_| format!("target_lost: element {id} \"{}\" is no longer on screen; look again before acting", element.name))
}

#[cfg(windows)]
fn read_root_window_elements(window: isize) -> Result<Vec<Element>, String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
    if window == 0 {
        return Err("no window handle".into());
    }
    let root = unsafe { GetAncestor(window as _, GA_ROOT) };
    let hwnd = if root.is_null() { window } else { root as isize };
    read_window_for_platform(hwnd).map(|(_, _, elements)| elements)
}

#[cfg(not(windows))]
fn read_root_window_elements(window: isize) -> Result<Vec<Element>, String> {
    if window == 0 {
        return Err("no window handle".into());
    }
    read_window_for_platform(window).map(|(_, _, elements)| elements)
}

/// True when the latest screen snapshot (OCR text, control name/value or window title) contains the text.
pub(crate) fn screen_has_text(needle: &str) -> bool {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return false;
    }
    let last = crate::lock_recovering(&LAST);
    last.as_ref().is_some_and(|snapshot| {
        snapshot.elements.iter().chain(&snapshot.unlisted).any(|element| {
            element.name.to_lowercase().contains(&needle)
                || element.value.to_lowercase().contains(&needle)
                || element.window_title.to_lowercase().contains(&needle)
        })
    })
}

/// Words found only inside a longer text may have been there all along, such as "Folder" in "File folder": an item with exactly
/// that name gets this long to show up first.
const EXACT_NAME_WAIT: Duration = Duration::from_millis(600);

/// Pure: whether a wait for words to appear is over.
fn has_appeared(found: bool, exact: bool, waited: Duration) -> bool {
    found && (exact || waited >= EXACT_NAME_WAIT)
}

fn screen_has_exact_name(name: &str) -> bool {
    crate::lock_recovering(&LAST).as_ref().is_some_and(|snapshot| {
        [&snapshot.elements, &snapshot.unlisted].into_iter().any(|elements| !matching_element_indices(elements, name, None).is_empty())
    })
}

const WAIT_REFRESH_EVERY: Duration = Duration::from_millis(250);

fn snapshot_needs_refresh(max_age: Duration) -> bool {
    let last = crate::lock_recovering(&LAST);
    last.as_ref().is_none_or(|snapshot| snapshot.read_at.elapsed() >= max_age)
}

fn refresh_snapshot_for_wait() {
    let monitor = crate::platform::monitors::active_monitor_rect().unwrap_or((0, 0, 1920, 1080));
    let frame = super::stages::timed(super::stages::Stage::See, || crate::platform::screen_capture::capture_monitor_observation(monitor));
    let items = screen_items(monitor, frame.as_ref(), &Focus::default());
    let _ = use_items(Some(items));
}

/// Waits locally until the screen shows or no longer shows a piece of text.
/// Pure: whether an item's name still contains the name the model gave with its id (letters and digits only).
fn id_matches_name(element_name: &str, given: &str) -> bool {
    // The list shows long names cut off with "…" and fields as `name = "value"`; compare only the name part.
    let given = given.split(" = ").next().unwrap_or(given).trim_end_matches(['…', '.']);
    let (given, element) = (desktop_windows::fold(given), desktop_windows::fold(element_name));
    // Either way round: the model may shorten the name or add the role to it ("document \"2048\"").
    given.is_empty() || element.contains(&given) || (!element.is_empty() && given.contains(&element))
}

/// Most rounds one `press` step may repeat its keys.
const PRESS_MAX_ROUNDS: u32 = 300;
/// Pause after each key of a `press` loop, so the app can draw its new state before the next key.
const PRESS_GAP_MS: u64 = 60;

/// Pure: a plan that ends on a screen watch gets its reaction appended (a click on the watched spot), so the reaction
/// fires locally the instant the spot changes instead of a cloud round trip later.
fn with_reaction(steps: &[Step]) -> Vec<Step> {
    let mut steps = steps.to_vec();
    if let Some(click) = steps.last().and_then(reaction_click) {
        steps.push(click);
    }
    steps
}

fn reaction_click(watch: &Step) -> Option<Step> {
    if !reacts_to_watch(watch) {
        return None;
    }
    let (x, y) = (watch.x?, watch.y?);
    let (x, y) = match (watch.w, watch.h) {
        (Some(w), Some(h)) => (x + w / 2.0, y + h / 2.0),
        _ => (x, y),
    };
    Some(Step { action: "click".into(), x: Some(x), y: Some(y), ..Default::default() })
}

/// Pure: whether a plan has no screen-changing step that needs the closing control re-read.
fn skips_closing_look(steps: &[Step]) -> bool {
    steps.iter().all(|step| match step.action.as_str() {
        "key" | "press" | "scroll" | "wait" | "track" | "assist" | "system" => true,
        "repeat" => skips_closing_look(&step.steps),
        _ => false,
    })
}

/// The most wheel notches of one scroll step.
const MAX_NOTCHES: u32 = 30;
/// A page that has not moved by then is not going to.
const SCROLL_WAIT: Duration = Duration::from_millis(250);

/// Whether the screen changed after a scroll; returns once it came to rest, so the next picture shows where it ended.
fn scroll_moved(before: &FrameProbe, stop: &dyn Fn() -> bool) -> bool {
    let started = Instant::now();
    let mut last: Option<FrameProbe> = None;
    loop {
        // A screen that cannot be read says nothing about the page.
        let Some(now) = capture_frame_probe() else { return true };
        let moved = frame_changed_box(Some(before), Some(&now)).is_some();
        let resting = last.is_some() && frame_changed_box(last.as_ref(), Some(&now)).is_none();
        if moved && resting || started.elapsed() >= SCROLL_WAIT || stop() {
            return moved || stop();
        }
        last = Some(now);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn scroll_report(direction: &str, asked: u32, moved: bool) -> String {
    if !moved {
        return format!("The page did not seem to move {direction}: it is at its end there, or this part does not scroll. Scrolling further that way does nothing; read the list, open a closed section, or point the scroll at the part that scrolls with x and y.");
    }
    let most = if asked > MAX_NOTCHES { format!(" {MAX_NOTCHES} is the most for one step.") } else { String::new() };
    format!("Scrolled {direction}.{most}")
}

fn step_navigates(step: &Step) -> bool {
    match step.action.as_str() {
        "click" | "double_click" | "key" | "open" | "focus" => true,
        "repeat" => step.steps.iter().any(step_navigates),
        _ => false,
    }
}

fn step_needs_read(step: &Step) -> bool {
    match step.action.as_str() {
        "look" | "type" | "drag" | "scroll" => true,
        "repeat" => step.steps.iter().any(step_needs_read),
        _ => false,
    }
}

/// Pure: a click aimed only by x,y, whose gate does not depend on a re-read list.
fn is_point_click(step: &Step) -> bool {
    matches!(step.action.as_str(), "click" | "double_click" | "right_click") && step.id.is_none() && step.name.is_none() && step.x.is_some() && step.y.is_some()
}

/// Pure: whether a step is a screen watch, so the step after it is the reaction.
fn reacts_to_watch(step: &Step) -> bool {
    step.action == "wait" && matches!(step.state.as_deref(), Some("change" | "color"))
}

fn wait_for_text(text: &str, absent: bool, timeout_ms: u64, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let started = Instant::now();
    let deadline = started + Duration::from_millis(timeout_ms);
    let mut stats = super::conditions::CheckStats::default();
    loop {
        if stop() || super::take_back::check().is_err() {
            return Err("stopped".into());
        }
        let check_started = Instant::now();
        if snapshot_needs_refresh(WAIT_REFRESH_EVERY) {
            refresh_snapshot_for_wait();
        }
        let found = screen_has_text(text);
        stats.record(check_started.elapsed());
        let over = if absent { !found } else { has_appeared(found, screen_has_exact_name(text), started.elapsed()) };
        if over {
            let elapsed = started.elapsed().as_millis();
            return Ok(if absent {
                format!("Gone: \"{text}\" {}.", stats.note(elapsed))
            } else {
                format!("Seen: \"{text}\" {}.", stats.note(elapsed))
            });
        }
        if Instant::now() >= deadline {
            return Err(if absent {
                format!("wait timed out: \"{text}\" is still on screen {}", stats.note(started.elapsed().as_millis()))
            } else {
                format!("wait timed out: \"{text}\" did not appear {}", stats.note(started.elapsed().as_millis()))
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Ground a listed id: fresh snapshots use the listed element; stale ones re-read its root window UI Automation and re-match.
fn ground_id(id: usize) -> Result<Element, String> {
    let snapshot = crate::lock_recovering(&LAST)
        .clone()
        .ok_or_else(|| format!("target_lost: there is no element list yet; look again before acting on item {id}"))?;
    let stale = snapshot_is_stale(&snapshot);
    let element = ground_element_with(&snapshot, id, stale, read_root_window_elements)?;
    record_last_target(element.rect);
    Ok(element)
}

fn point_inside_rect((x, y): (i32, i32), rect: (i32, i32, i32, i32)) -> bool {
    x >= rect.0 && x < rect.2 && y >= rect.1 && y < rect.3
}

/// Resolve a step's target: listed id, checked name+point, exact snapshot name, or a screen point given as x,y.
pub(crate) fn resolve_target(step: &Step) -> Result<Option<ResolvedTarget>, String> {
    if let Some(id) = step.id {
        let grounded = ground_id(id);
        // An id read from an older list can now name a different item. When the model also gave the item's name and
        // the id no longer matches it, find the item by that name instead of clicking the wrong one.
        match (&grounded, step.name.as_deref()) {
            (Ok(element), Some(name)) if !id_matches_name(&element.name, name) => {}
            (Err(_), Some(_)) => {}
            _ => return grounded.map(|element| Some(ResolvedTarget::from_element(&element))),
        }
        let element = match named_target(&Step { id: None, ..step.clone() }) {
            Ok((_, element)) => element,
            Err(error) => ground_id(nearest_named_id(step, id).ok_or(error)?)?,
        };
        return Ok(Some(ResolvedTarget::from_element(&element)));
    }
    if let (Some(name), Some(x), Some(y)) = (step.name.as_deref(), step.x, step.y) {
        let point = free_point(Some(x), Some(y))?;
        let snapshot = crate::lock_recovering(&LAST)
            .clone()
            .ok_or_else(|| format!("target_not_in_list: there is no element list yet to check \"{name}\"; look again before acting"))?;
        let element = check_aim_against_elements(&snapshot.elements, name, step.role.as_deref(), point)?;
        record_last_target(element.rect);
        return Ok(Some(ResolvedTarget::from_element(&element)));
    }
    if step.name.is_some() {
        let (_, element) = named_target(step)?;
        return Ok(Some(ResolvedTarget::from_element(&element)));
    }
    if let (Some(x), Some(y)) = (step.x, step.y) {
        let point = free_point(Some(x), Some(y))?;
        let hit = crate::lock_recovering(&LAST)
            .as_ref()
            .and_then(|snapshot| {
                snapshot
                    .elements
                    .iter()
                    .find(|element| has_area(element.rect) && point_inside_rect(point, element.rect))
                    .filter(|element| !element.name.trim().is_empty())
                    .map(|element| format!("{} \"{}\"", element.role, element.name))
            });
        return Ok(Some(ResolvedTarget {
            role: "point".to_string(),
            name: hit.or_else(|| step.target.as_deref().map(|target| clip(target.trim(), 120))).unwrap_or_default(),
            point,
            source: None,
            uia: None,
        }));
    }
    Ok(None)
}

/// Before an id click or keyboard input: the window the list came from must still be in front.
/// After push-to-talk Charlie's own window can hold focus; the listed window is brought back first.
/// A listed item tagged with its own window may act once that window is in front.
fn ensure_same_window(step: &Step) -> Result<(), String> {
    let listed = crate::lock_recovering(&LAST).as_ref().map(|s| s.window).filter(|w| *w != 0);
    let fg = foreground();
    let item = step.id.and_then(item_window).unwrap_or(0);
    if item_window_ready(item, fg, is_charlie(fg)) {
        return Ok(());
    }
    if let Some(window) = listed {
        if is_charlie(foreground()) {
            bring_to_front(window);
        }
    }
    let fg = foreground();
    same_window_verdict(fg, is_charlie(fg), listed).map_err(str::to_owned)
}

/// After clicking a field, waits only until focus visibly moves (bounded by the same cap as the old fixed pause).
fn settle_focus_after_click(focus_before: &str, cap: Duration) {
    let started = Instant::now();
    while started.elapsed() < cap && focused_descriptor() == focus_before {
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// Terminals and the Run box execute what is typed, so typing there is a shell command.
pub(crate) fn is_command_line_app(app: &str) -> bool {
    const COMMAND_LINES: [&str; 18] = [
        "powershell", "pwsh", "cmd", "command prompt", "terminal", "windows terminal", "windowsterminal", "wt",
        "bash", "wsl", "git bash", "ubuntu", "mintty", "conhost", "openconsole", "run", "run box", "run dialog",
    ];
    let mut tokens = crate::system::system_control::tokenize(app);
    if tokens.last().is_some_and(|t| t == "exe") {
        tokens.pop();
    }
    let app = tokens.join(" ");
    COMMAND_LINES.contains(&app.as_str()) || app.ends_with(" terminal") || app.contains("powershell")
}

/// Pure: a terminal process, or the Run dialog (Explorer's "Run" box).
fn command_line_window(process: &str, class: &str, title: &str) -> bool {
    is_command_line_app(process) || (class == "#32770" && process.eq_ignore_ascii_case("explorer.exe") && title.trim() == "Run")
}

/// Pure: whether the focused element is a terminal built into another app, such as an editor's terminal panel: the
/// web terminal's own input class, a numbered "Terminal 1" name, or a terminal id.
fn terminal_panel_focused(class_name: &str, name: &str, automation_id: &str) -> bool {
    class_name.contains("xterm-helper-textarea")
        || name.to_ascii_lowercase().strip_prefix("terminal ").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        || automation_id.to_ascii_lowercase().contains("terminal")
}

const COMMAND_LINE_REFUSED: &str =
    "a terminal or the Run box is in front, so nothing was typed. Do not try again here: system op command runs a command out of sight and gives you its output, but cannot change this window";

/// Keystrokes reach the foreground window; refuse when that window runs what is typed.
fn refuse_command_line() -> Result<(), String> {
    if front_is_command_line() {
        Err(COMMAND_LINE_REFUSED.into())
    } else {
        Ok(())
    }
}

fn type_verified_inner(
    text: &str,
    state: Option<&str>,
    allow_command_line: bool,
    stop: &dyn Fn() -> bool,
    retarget_charlie: bool,
) -> Result<String, String> {
    if is_charlie(foreground()) {
        if !retarget_charlie {
            return Err("Charlie's own window is in front, so nothing was typed".into());
        }
        if let Some(window) = front_window() {
            bring_to_front(window as isize);
        }
    }
    if !allow_command_line {
        refuse_command_line()?;
    }
    let password_focused = super::stops::password_focused_guard();
    let holder = holder_once_ready(keyboard_holder, stop);
    let (pace, real_keys) = typing_pace(text, foreground_is_notepad());
    let mut send_keys = |keys: &[&str]| -> Result<(), String> {
        let owned: Vec<String> = keys.iter().map(|key| (*key).to_string()).collect();
        super::input::send_global_hotkey(&owned)
    };
    let mut read = || focused_text().filter(|value| value.len() <= super::typing::READ_BACK_LIMIT);
    let mut send_text = |text: &str| {
        let clipboard = if super::typing::goes_in_whole(text) { crate::system::clipboard::Borrowed::take().ok() } else { None };
        match clipboard {
            Some(clipboard) => insert_whole(text, &clipboard),
            None => super::input::send_text_paced(text, pace, real_keys, stop),
        }
    };
    let window = foreground();
    let field = text_cursor();
    let mut unseen = super::typing::unseen(window);
    let typed = super::typing::type_verified(text, state, password_focused, holder, window, &mut unseen, stop, &mut send_keys, &mut read, &mut send_text);
    if typed.is_ok() && may_be_lost(text, field.as_ref(), focused_text().as_deref()) {
        super::typing::remember_unseen(None);
        return Err("no text field had the text cursor, so this text may have gone nowhere. Look: if it is not there, click the place it belongs and type it again".into());
    }
    super::typing::remember_unseen(unseen);
    // Naming the field shows the model at once when the text went somewhere it did not mean.
    typed.map(|line| match field.filter(|field| !field.name.trim().is_empty()) {
        Some(field) => format!("{line} Field: {} \"{}\".", field.role, clip(field.name.trim(), 80)),
        None => line,
    })
}

/// How long a name box gets to open in a list after the key that asked for it.
const NAME_BOX_WAIT: Duration = Duration::from_millis(600);

/// What has the keyboard, once a name box that is still opening in a list had its time.
fn holder_once_ready(read: impl Fn() -> super::typing::Holder, stop: &dyn Fn() -> bool) -> super::typing::Holder {
    let started = Instant::now();
    loop {
        let holder = read();
        if holder != super::typing::Holder::Row || started.elapsed() >= NAME_BOX_WAIT || stop() {
            return holder;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Pure: long text sent while no text field had the keyboard, and nothing that has it now shows any text. Short text is left alone:
/// games and pages take single keys without a field.
fn may_be_lost(text: &str, field: Option<&Cursor>, shown: Option<&str>) -> bool {
    super::typing::goes_in_whole(text) && field.is_none() && shown.is_none()
}

/// The app must have read the text before the user's own clipboard goes back.
const TEXT_TAKEN: Duration = Duration::from_millis(800);

/// Puts longer text in at once through the clipboard, which the user gets back.
fn insert_whole(text: &str, clipboard: &crate::system::clipboard::Borrowed) -> Result<usize, usize> {
    let before = focused_text();
    clipboard.put(text).map_err(|_| 0usize)?;
    super::input::send_global_hotkey(&["ctrl".into(), "v".into()]).map_err(|_| 0usize)?;
    let started = Instant::now();
    while started.elapsed() < TEXT_TAKEN {
        std::thread::sleep(Duration::from_millis(15));
        if focused_text() != before {
            break;
        }
    }
    Ok(text.chars().count())
}

/// Pure: the pace, and whether characters go as real key presses, which games and shortcuts listen for. The WinUI Notepad
/// drops unicode key packets and fast keys; elsewhere line breaks go as unicode so that Enter does not send a message.
fn typing_pace(text: &str, foreground_is_notepad: bool) -> (Duration, bool) {
    if foreground_is_notepad {
        (super::input::NOTEPAD_PACE, true)
    } else {
        (super::input::TYPE_PACE, !text.contains('\n'))
    }
}

#[cfg(windows)]
fn foreground_is_notepad() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let hwnd = foreground();
    if hwnd == 0 {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd as _, &mut pid) };
    crate::system::app_control::process_exe_name(pid).eq_ignore_ascii_case("notepad.exe")
}

#[cfg(not(windows))]
fn foreground_is_notepad() -> bool {
    false
}

/// Physical pixel at a listed element's grounded centre.
fn id_point(id: usize) -> Result<(i32, i32), String> {
    Ok(ResolvedTarget::from_element(&ground_id(id)?).point)
}

/// Physical pixel for a free 0..1000 desktop position (drag end or scroll spot).
fn free_point(x: Option<f64>, y: Option<f64>) -> Result<(i32, i32), String> {
    let (Some(x), Some(y)) = (x, y) else {
        return Err("no target given".into());
    };
    let vs = super::input::virtual_screen().ok_or("screen metrics unavailable")?;
    let target = super::input::screen_fraction_to_pixel(x / 1000.0, y / 1000.0, vs);
    record_last_target((
        target.0.saturating_sub(TARGET_POINT_RADIUS),
        target.1.saturating_sub(TARGET_POINT_RADIUS),
        target.0.saturating_add(TARGET_POINT_RADIUS),
        target.1.saturating_add(TARGET_POINT_RADIUS),
    ));
    Ok(target)
}

/// Physical pixel back to the 0..1 desktop fraction the shared mouse helpers take.
fn fraction((px, py): (i32, i32)) -> Result<(f64, f64), String> {
    let vs = super::input::virtual_screen().ok_or("screen metrics unavailable")?;
    Ok((
        f64::from(px - vs.x) / f64::from(vs.width.saturating_sub(1).max(1)),
        f64::from(py - vs.y) / f64::from(vs.height.saturating_sub(1).max(1)),
    ))
}

fn describe(id: Option<usize>) -> String {
    let last = crate::lock_recovering(&LAST);
    id.and_then(|id| last.as_ref()?.elements.get(id.checked_sub(1)?).map(|e| format!("{} \"{}\"", e.role, e.name)))
        .unwrap_or_else(|| "that spot".into())
}

/// Same names in the same order and the same window title: the page has stopped changing.
fn same_view(a: &(String, String, Vec<Element>), b: &(String, String, Vec<Element>)) -> bool {
    a.0 == b.0 && a.2.len() == b.2.len() && a.2.iter().zip(&b.2).all(|(x, y)| x.role == y.role && x.name == y.name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LookPage {
    First,
    Next,
    Page(u32),
}

const SETTLE_CAP: Duration = Duration::from_millis(350);
const SETTLE_NAV_CAP: Duration = Duration::from_millis(3000);
const SETTLE_QUIET: Duration = Duration::from_millis(50);
const SETTLE_EVENT_QUIET: Duration = Duration::from_millis(50);

fn settle_cap_for(navigates: bool) -> Duration {
    if navigates { SETTLE_NAV_CAP } else { SETTLE_CAP }
}

/// Pure: whether settling is complete at `now`, given when settling `started`, the timestamp of the
/// most recent desktop frame or UIA event (`last_activity`), and whether the step navigated.
fn settle_complete(started: Instant, last_activity: Instant, now: Instant, navigates: bool) -> bool {
    let cap = settle_cap_for(navigates);
    if now.saturating_duration_since(started) >= cap {
        return true;
    }
    now.saturating_duration_since(last_activity) >= SETTLE_QUIET
}

/// Pure: whether a wake keeps settling open. Frames count only inside `SETTLE_CAP`: animated pages, video and
/// blinking carets repaint forever, so past it only UIA focus/structure events (a page actually loading) extend
/// the wait toward the navigation cap.
fn settle_activity(elapsed: Duration, uia_event: bool, frame_event: bool) -> bool {
    uia_event || (frame_event && elapsed < SETTLE_CAP)
}

#[cfg(windows)]
fn desktop_frame_arrived() -> bool {
    let Some(monitor) = crate::platform::monitors::active_monitor_rect() else {
        return false;
    };
    matches!(crate::platform::capture_dxgi::windows_capture_monitor_bgra_if_new(Some(monitor)), Ok(Some(_)))
}

#[cfg(not(windows))]
fn desktop_frame_arrived() -> bool {
    false
}

/// Waits up to the given time for the screen to do something: a new frame, or a focus or structure event.
pub(super) fn screen_activity() -> impl FnMut(Duration) -> bool {
    let watch = UiaEventWatch::start();
    move |slice| watch.wait(slice) | desktop_frame_arrived()
}

/// Waits with no full window reads until no new desktop frame or UIA focus/structure event arrives for
/// `SETTLE_QUIET` (50 ms), capped at `SETTLE_CAP` (350 ms) or `SETTLE_NAV_CAP` (3000 ms) when navigating.
fn wait_until_settled(
    watch: &UiaEventWatch,
    navigates: bool,
    stop: &dyn Fn() -> bool,
    mut has_new_frame: impl FnMut() -> bool,
) -> Duration {
    let started = Instant::now();
    let cap = settle_cap_for(navigates);
    let mut last_activity = started;
    loop {
        let now = Instant::now();
        if stop() || settle_complete(started, last_activity, now, navigates) {
            break;
        }
        let remaining_cap = cap.saturating_sub(now.saturating_duration_since(started));
        let remaining_quiet = SETTLE_QUIET.saturating_sub(now.saturating_duration_since(last_activity));
        let slice = SETTLE_SLICE.min(remaining_cap).min(remaining_quiet);
        let uia_event = watch.wait(slice);
        let frame_event = has_new_frame();
        if settle_activity(started.elapsed(), uia_event, frame_event) {
            last_activity = Instant::now();
        }
    }
    started.elapsed()
}

fn look_page_number(request: LookPage, previous: Option<u32>) -> u32 {
    match request {
        LookPage::First => 1,
        LookPage::Page(page) => page.max(1),
        LookPage::Next => previous.map_or(1, |page| page.saturating_add(1)),
    }
}

/// Event-driven settle: waits for UIA focus/structure events in short slices, reads after each quiet period,
/// and stops once the view agrees or the quiet window passes after events; bounded by `cap` and `stop`.
fn settle_view<V>(
    mut view: V,
    cap: Duration,
    stop: &dyn Fn() -> bool,
    mut wait_event: impl FnMut(Duration) -> bool,
    mut read: impl FnMut() -> Result<V, String>,
    same: impl Fn(&V, &V) -> bool,
) -> V {
    let started = Instant::now();
    let mut saw_event = false;
    let mut quiet_elapsed = Duration::ZERO;
    loop {
        if stop() || started.elapsed() >= cap {
            break;
        }
        let remaining = cap.saturating_sub(started.elapsed());
        let quiet = if saw_event { SETTLE_EVENT_QUIET } else { SETTLE_QUIET };
        let slice = SETTLE_SLICE.min(quiet).min(remaining);
        if wait_event(slice) {
            saw_event = true;
        } else {
            quiet_elapsed += slice;
            if quiet_elapsed < quiet && started.elapsed() < cap && !stop() {
                continue;
            }
        }
        quiet_elapsed = Duration::ZERO;
        let Ok(next) = read() else {
            continue;
        };
        let stable = same(&view, &next);
        view = next;
        if stable {
            if saw_event {
                // Let a burst of follow-up events finish before accepting the view.
                let mut quiet = Duration::ZERO;
                while quiet < SETTLE_EVENT_QUIET && started.elapsed() < cap && !stop() {
                    let remaining = cap.saturating_sub(started.elapsed());
                    let slice = SETTLE_SLICE.min(SETTLE_EVENT_QUIET - quiet).min(remaining);
                    if wait_event(slice) {
                        quiet = Duration::ZERO;
                    } else {
                        quiet += slice;
                    }
                }
            }
            break;
        }
    }
    view
}

const SETTLE_SLICE: Duration = Duration::from_millis(15);

/// Read the front window's elements (after a UIA event-driven settle when asked), keep them for the next steps, and render them for the model.
#[cfg(test)]
fn look_settled(settle: bool, request: LookPage) -> Result<String, String> {
    let watch = UiaEventWatch::start();
    look_settled_with(settle, request, &watch, &|| false)
}

fn look_settled_with(settle: bool, request: LookPage, watch: &UiaEventWatch, stop: &dyn Fn() -> bool) -> Result<String, String> {
    let items_gen = ITEMS_GEN.load(std::sync::atomic::Ordering::Acquire);
    // A page that is still loading makes UI Automation fail for a moment; retry briefly.
    let mut attempt = read_front_window();
    for _ in 0..3 {
        if attempt.is_ok() || stop() {
            break;
        }
        for _ in 0..8 {
            if stop() {
                break;
            }
            watch.wait(SETTLE_SLICE);
        }
        attempt = read_front_window();
    }
    let mut view = attempt?;
    if settle {
        view = super::stages::timed(super::stages::Stage::Settle, || {
            settle_view(
                view,
                SETTLE_CAP,
                stop,
                |timeout| watch.wait(timeout) || desktop_frame_arrived(),
                read_front_window,
                same_view,
            )
        });
    }
    let (title, process, elements) = view;
    let key = lesson_key(&process, &elements);
    let notes = notes_for(&key);
    let page = look_page_number(
        request,
        crate::lock_recovering(&LAST).as_ref().map(|snapshot| snapshot.page),
    );
    let hwnd = front_window().map_or(0, |w| w as isize);
    let previous_ground: Vec<Element> = crate::lock_recovering(&LAST)
        .as_ref()
        .filter(|snapshot| hwnd != 0 && snapshot.window == hwnd)
        .map(|snapshot| snapshot.elements.iter().filter(|element| element.source == ItemSource::Ground).cloned().collect())
        .unwrap_or_default();
    let mut controls = elements;
    if usable_uia_count(&controls, hwnd) < CANVAS_MIN_UIA_ITEMS {
        for mut ground in previous_ground {
            if matching_element_indices(&controls, &ground.name, None).is_empty() {
                ground.id = 0;
                controls.push(ground);
            }
        }
    }
    let rendered = render_items_page(
        &title,
        &process,
        hwnd,
        &controls,
        &[],
        &notes,
        &Focus::default(),
        last_target_rect(),
        ITEMS_RENDER_CHARS,
        MAX_ITEMS,
        page,
    );
    let mut text = rendered.text;
    let overview = desktop_windows::overview();
    if !overview.is_empty() {
        text.push('\n');
        text.push_str(&overview);
    }
    let snapshot = Snapshot { unlisted: rendered.unlisted, ..snapshot_with(key, hwnd, rendered.page, rendered.elements) };
    let mut last = crate::lock_recovering(&LAST);
    if ITEMS_GEN.load(std::sync::atomic::Ordering::Acquire) == items_gen {
        *last = Some(snapshot);
    }
    Ok(text)
}

/// The numbered list sent with a question, not yet the list ids resolve against.
pub(crate) struct Items {
    pub text: String,
    snapshot: Snapshot,
}

/// Smaller than a look: it goes with every question.
const ITEMS_RENDER_CHARS: usize = 9_000;
const MAX_ITEMS: usize = 160;

/// Where the user is looking: the cursor, or the circled area when there is one.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Focus {
    pub cursor: Option<(i32, i32)>,
    pub region: Option<(i32, i32, i32, i32)>,
}

impl Focus {
    fn distance(&self, (x, y): (i32, i32)) -> Option<f64> {
        if let Some((left, top, right, bottom)) = self.region {
            let dx = (left - x).max(x - right).max(0) as f64;
            let dy = (top - y).max(y - bottom).max(0) as f64;
            return Some(dx.hypot(dy));
        }
        let (cx, cy) = self.cursor?;
        Some(f64::from(cx - x).hypot(f64::from(cy - y)))
    }
}

struct FrontItems {
    hwnd: isize,
    title: String,
    process: String,
    controls: Vec<Element>,
    cursor_controls: Vec<Element>,
}

/// The front window's controls being read on a thread started alongside the screenshot.
pub(crate) struct ItemsRead(std::thread::JoinHandle<Option<FrontItems>>);

/// Starts the accessibility read now so it overlaps the capture; only OCR waits for the frame.
pub(crate) fn start_items_read() -> ItemsRead {
    ItemsRead(std::thread::spawn(|| {
        use crate::platform::traits::{backend, Seeing, SnapshotRequest};
        let snapshot = Seeing::snapshot(backend(), SnapshotRequest::front()).ok()?;
        let (hwnd, title, process, controls) = snapshot_parts(snapshot);
        let (mut on_top, cursor_controls) = read_other_windows(hwnd, &controls);
        // An open menu comes first, so that a long window behind it cannot push it off the list.
        on_top.extend(controls);
        Some(FrontItems { hwnd, title, process, controls: on_top, cursor_controls })
    }))
}

#[cfg(windows)]
fn read_other_windows(front: isize, controls: &[Element]) -> (Vec<Element>, Vec<Element>) {
    let app = process_of(front);
    let shown = desktop_focus::windows_from_top();
    let windows = windows_on_top(controls, front, |x, y| desktop_focus::highest_at(&shown, x, y), |window| process_of(window) == app);
    let read = |window: isize| read_window_for_platform(window).map(|(_, _, controls)| controls).unwrap_or_default();
    let under_cursor = cursor_position()
        .and_then(|(x, y)| window_at_point(x, y))
        .filter(|window| *window != 0 && *window != front && !windows.contains(window));
    (windows.iter().copied().flat_map(read).collect(), under_cursor.map(read).unwrap_or_default())
}

#[cfg(windows)]
fn process_of(window: isize) -> u32 {
    let mut process = 0u32;
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(window as _, &mut process) };
    process
}

#[cfg(not(windows))]
fn read_other_windows(_front: isize, _controls: &[Element]) -> (Vec<Element>, Vec<Element>) {
    (Vec::new(), Vec::new())
}

#[cfg(windows)]
fn cursor_position() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

#[cfg(not(windows))]
fn cursor_position() -> Option<(i32, i32)> {
    None
}

impl ItemsRead {
    /// Finishes the read: filters and tags controls, OCRs the frame, ranks both against the focus and renders the budgeted list.
    pub(crate) fn finish(self, monitor: (i32, i32, u32, u32), frame: Option<&crate::platform::capture_dxgi::CapturedFrame>, focus: &Focus) -> Items {
        let front = self.0.join().ok().flatten();
        let (hwnd, title, process, raw_controls) = match front {
            Some(FrontItems { hwnd, title, process, controls, cursor_controls }) => {
                let mut combined = controls;
                for element in cursor_controls {
                    if !combined.contains(&element) {
                        combined.push(element);
                    }
                }
                (hwnd, title, process, combined)
            }
            None => (0, String::new(), String::new(), Vec::new()),
        };
        let windows = desktop_focus::windows_from_top();
        let controls = visible_controls(on_monitor(raw_controls, monitor), |x, y| desktop_focus::highest_at(&windows, x, y));
        // OCR is expensive; normal windows expose plenty through UI Automation already.
        let words = if controls.len() < 8 {
            frame.and_then(|frame| crate::platform::ocr::recognize_frame(frame).ok()).map(crate::platform::ocr::lines).unwrap_or_default()
        } else {
            Vec::new()
        };
        let text = screen_text_elements(words, |cx, cy| {
            let (window, window_title) = match window_at_point(cx, cy) {
                Some(window) => (window, if window == hwnd { title.clone() } else { title_of_window(window) }),
                None => (hwnd, title.clone()),
            };
            Some((window, window_title))
        });
        let mut text = with_screen_text(&controls, text);
        if let Some(frame) = frame {
            if crate::icon_detect::available() && controls.len() + text.len() < 20 {
                if let Ok(icons) = crate::icon_detect::detect_frame(frame) {
                    let existing: Vec<Element> = controls.iter().chain(text.iter()).cloned().collect();
                    let icons = icon_elements(&icons, &existing, |cx, cy| {
                        let window = window_at_point(cx, cy).unwrap_or(hwnd);
                        Some((window, if window == hwnd { title.clone() } else { title_of_window(window) }))
                    });
                    text.extend(icons);
                }
            }
        }
        let key = lesson_key(&process, controls.iter().chain(text.iter()));
        let rendered = render_items_page(&title, &process, hwnd, &controls, &text, &notes_for(&key), focus, last_target_rect(), ITEMS_RENDER_CHARS, MAX_ITEMS, 1);
        let snapshot = Snapshot { unlisted: rendered.unlisted, ..snapshot_with(key, hwnd, rendered.page, rendered.elements) };
        Items { text: rendered.text, snapshot }
    }
}

impl Items {
    /// How many numbered items this read produced.
    pub(crate) fn len(&self) -> usize {
        self.snapshot.elements.len()
    }

    /// Read-only copy of the listed items for the frame gate.
    pub(crate) fn summary(&self) -> ScreenSummary {
        self.snapshot.summary()
    }
}

/// Read-only summary of the last list used by steps and questions.
pub(crate) fn current_summary() -> Option<ScreenSummary> {
    let last = crate::lock_recovering(&LAST);
    last.as_ref().map(Snapshot::summary)
}

/// UIA state of one listed item, read for the task executor's separate screen check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ItemUiaState {
    pub value: String,
    pub selected: Option<bool>,
    pub toggled: Option<bool>,
    pub focused: bool,
}

/// Focused control value for read-back verification; password fields read as empty.
pub(crate) fn focused_value_text() -> String {
    crate::platform::com::on_com_thread(|| focused_text().unwrap_or_default())
}

/// Title of the front window, used to notice window changes in a task observation.
pub(crate) fn current_window_title() -> String {
    front_window().map(|window| title_of_window(window as isize)).unwrap_or_default()
}

/// Live UIA state for one listed item; None when it has no RuntimeId or state cannot be read.
pub(crate) fn item_uia_state(id: usize) -> Option<ItemUiaState> {
    let (root, runtime_id) = {
        let last = crate::lock_recovering(&LAST);
        let element = last.as_ref()?.elements.get(id.checked_sub(1)?)?;
        let runtime_id = element.runtime_id.clone().filter(|id| !id.trim().is_empty())?;
        (root_of(element.window), runtime_id)
    };
    let state = crate::platform::com::on_com_thread(move || background_uia().state(root, &runtime_id))?;
    Some(ItemUiaState { value: state.value, selected: state.selected, toggled: state.toggled, focused: state.focused })
}

/// Latest diagnostic read for the live debug view; never used for acting.
static DEBUG_LAST: Mutex<Option<ScreenSummary>> = Mutex::new(None);

/// Read-only copy of the latest live debug snapshot.
pub(crate) fn debug_summary() -> Option<ScreenSummary> {
    crate::lock_recovering(&DEBUG_LAST).clone()
}

pub(crate) fn clear_debug_summary() {
    *crate::lock_recovering(&DEBUG_LAST) = None;
}

/// Reads the screen for the live debug view without replacing the snapshot that actions resolve against.
pub(crate) fn capture_debug_summary(monitor: (i32, i32, u32, u32)) -> Option<ScreenSummary> {
    let reading = start_items_read();
    let frame = super::stages::timed(super::stages::Stage::See, || crate::platform::screen_capture::capture_monitor_observation(monitor));
    let items = reading.finish(monitor, frame.as_ref(), &Focus::default());
    let summary = items.summary();
    *crate::lock_recovering(&DEBUG_LAST) = Some(summary.clone());
    Some(summary)
}

/// Synchronous read: starts the UI Automation read and waits for the frame's OCR.
pub(crate) fn screen_items(monitor: (i32, i32, u32, u32), frame: Option<&crate::platform::capture_dxgi::CapturedFrame>, focus: &Focus) -> Items {
    start_items_read().finish(monitor, frame, focus)
}

fn is_interactive(role: &str) -> bool {
    matches!(role, "button" | "checkbox" | "combobox" | "edit" | "link" | "listitem" | "menuitem" | "radio" | "slider" | "tab" | "treeitem" | "item" | "splitbutton" | "icon")
}

/// Pure: relevance of an item for the list, higher first; visibility is enforced by the filters before ranking.
fn relevance(element: &Element, focus: &Focus, last_target: Option<(i32, i32, i32, i32)>) -> i32 {
    let mut score = 0;
    if is_interactive(element.role) {
        score += 30;
    }
    if !element.name.trim().is_empty() || !element.value.trim().is_empty() {
        score += 20;
    }
    if last_target.is_some_and(|target| rects_overlap(element.rect, target)) {
        score += LAST_TARGET_BOOST;
    }
    if let Some(distance) = focus.distance(centre(element.rect)) {
        score += (50.0 - distance / 20.0).clamp(0.0, 50.0) as i32;
    }
    score
}

fn ranked_indices(elements: &[Element], focus: &Focus, last_target: Option<(i32, i32, i32, i32)>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..elements.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(relevance(&elements[index], focus, last_target)));
    order
}

fn element_line(element: &Element, id: usize, front_window: isize) -> String {
    let mut line = format!("\n[{id}] {} \"{}\"", element.role, element.name);
    if !element.value.is_empty() {
        line.push_str(&format!(" = \"{}\"", element.value));
    }
    if element.window != 0 && element.window != front_window && !element.window_title.trim().is_empty() {
        line.push_str(&format!(" (in \"{}\")", clip(&element.window_title, 60)));
    }
    line
}

struct RenderedPage {
    text: String,
    elements: Vec<Element>,
    unlisted: Vec<Element>,
    page: u32,
}

fn icon_label_reserve(id_width: usize) -> usize {
    let max_label = "right of".len() + 1 + 1 + id_width + 1 + ICON_REFERENCE_NAME_CHARS + 1;
    max_label.saturating_sub("icon".len())
}

fn patch_icon_labels(listed: &mut [Element]) {
    for index in 0..listed.len() {
        if listed[index].role != "icon" {
            continue;
        }
        let label = {
            let icon = &listed[index];
            let (icx, icy) = centre(icon.rect);
            let reference = listed
                .iter()
                .enumerate()
                .filter(|(other, element)| *other != index && element.role != "icon" && !element.name.trim().is_empty())
                .min_by_key(|(_, element)| {
                    let (cx, cy) = centre(element.rect);
                    let dx = i64::from(icx) - i64::from(cx);
                    let dy = i64::from(icy) - i64::from(cy);
                    dx * dx + dy * dy
                })
                .map(|(_, element)| element);
            reference.map(|reference| {
                let (rcx, rcy) = centre(reference.rect);
                let dx = i64::from(icx) - i64::from(rcx);
                let dy = i64::from(icy) - i64::from(rcy);
                let direction = if dx.abs() >= dy.abs() {
                    if dx >= 0 {
                        "right of"
                    } else {
                        "left of"
                    }
                } else if dy >= 0 {
                    "below"
                } else {
                    "above"
                };
                format!("{direction} #{} {}", reference.id, clip(&reference.name, ICON_REFERENCE_NAME_CHARS))
            })
        };
        if let Some(label) = label {
            listed[index].name = label;
        }
    }
}

/// Picks items by relevance under a character and count budget, keeping at least a third for OCR text; returns the text and the listed items in id order.
#[cfg(test)]
fn render_items(
    title: &str,
    process: &str,
    front_window: isize,
    controls: &[Element],
    text: &[Element],
    notes: &[String],
    focus: &Focus,
    last_target: Option<(i32, i32, i32, i32)>,
    max_chars: usize,
    max_items: usize,
) -> (String, Vec<Element>) {
    let rendered = render_items_page(title, process, front_window, controls, text, notes, focus, last_target, max_chars, max_items, 1);
    (rendered.text, rendered.elements)
}

fn render_items_page(
    title: &str,
    process: &str,
    front_window: isize,
    controls: &[Element],
    text: &[Element],
    notes: &[String],
    focus: &Focus,
    last_target: Option<(i32, i32, i32, i32)>,
    max_chars: usize,
    max_items: usize,
    page: u32,
) -> RenderedPage {
    let header = format!("Front window: \"{title}\" ({process}). Items (point at or act on by id):");
    let mut lessons = String::new();
    for note in notes {
        lessons.push_str(&format!("\nLesson from before: {note}"));
    }
    let fixed = header.chars().count() + lessons.chars().count() + OMITTED_NOTE_RESERVE;
    let budget = max_chars.saturating_sub(fixed);
    let width = max_items.max(1).to_string().len();
    let placeholder = 10usize.pow(width as u32) - 1;
    let icon_reserve = icon_label_reserve(width);
    let length = |element: &Element| {
        element_line(element, placeholder, front_window).chars().count()
            + if element.role == "icon" { icon_reserve } else { 0 }
    };
    let control_rank = ranked_indices(controls, focus, last_target);
    let text_rank = ranked_indices(text, focus, last_target);
    let choose = |remaining_controls: &[usize], remaining_text: &[usize]| -> (Vec<usize>, Vec<usize>) {
        let (mut picked_controls, mut picked_text) = (Vec::new(), Vec::new());
        let (mut used_chars, mut used_items) = (0usize, 0usize);
        let reserve_chars = budget.div_ceil(3);
        let reserve_items = max_items.div_ceil(3);
        for &index in remaining_text {
            if used_items >= max_items || (used_chars >= reserve_chars && picked_text.len() >= reserve_items) {
                break;
            }
            let line_chars = length(&text[index]);
            if used_chars + line_chars > budget {
                break;
            }
            picked_text.push(index);
            used_chars += line_chars;
            used_items += 1;
        }
        let reserved_text = picked_text.len();
        for &index in remaining_controls {
            if used_items >= max_items {
                break;
            }
            let line_chars = length(&controls[index]);
            if used_chars + line_chars > budget {
                continue;
            }
            picked_controls.push(index);
            used_chars += line_chars;
            used_items += 1;
        }
        for &index in remaining_text.iter().skip(reserved_text) {
            if used_items >= max_items {
                break;
            }
            let line_chars = length(&text[index]);
            if used_chars + line_chars > budget {
                continue;
            }
            picked_text.push(index);
            used_chars += line_chars;
            used_items += 1;
        }
        (picked_controls, picked_text)
    };
    let requested = page.max(1) as usize;
    let mut remaining_controls = control_rank;
    let mut remaining_text = text_rank;
    let mut first_page: Option<(Vec<usize>, Vec<usize>)> = None;
    let mut chosen: (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let mut actual_page = 1u32;
    for page_index in 1..=requested {
        let picked = choose(&remaining_controls, &remaining_text);
        if page_index == 1 {
            first_page = Some(picked.clone());
        }
        if page_index == requested {
            if picked.0.is_empty() && picked.1.is_empty() && page_index > 1 {
                chosen = first_page.clone().unwrap_or_default();
                actual_page = 1;
            } else {
                chosen = picked;
                actual_page = page_index as u32;
            }
            break;
        }
        if picked.0.is_empty() && picked.1.is_empty() {
            chosen = first_page.clone().unwrap_or_default();
            actual_page = 1;
            break;
        }
        remaining_controls.retain(|index| !picked.0.contains(index));
        remaining_text.retain(|index| !picked.1.contains(index));
    }
    let (mut picked_controls, mut picked_text) = chosen;
    picked_controls.sort_unstable();
    picked_text.sort_unstable();
    let mut listed = Vec::with_capacity(picked_controls.len() + picked_text.len());
    for &index in &picked_controls {
        let id = listed.len() + 1;
        let mut element = controls[index].clone();
        element.id = id;
        listed.push(element);
    }
    for &index in &picked_text {
        let id = listed.len() + 1;
        let mut element = text[index].clone();
        element.id = id;
        listed.push(element);
    }
    patch_icon_labels(&mut listed);
    let mut body = String::new();
    for element in &listed {
        body.push_str(&element_line(element, element.id, front_window));
    }
    let total = controls.len() + text.len();
    if total == 0 {
        body.push_str("\n(none readable: use a photo and x,y positions)");
    } else if total > listed.len() {
        body.push_str(&format!("\n({} more elements not listed: scroll, or use a photo step)", total - listed.len()));
    }
    let left_out = |all: &[Element], picked: &[usize]| -> Vec<Element> {
        all.iter().enumerate().filter(|(index, _)| picked.binary_search(index).is_err()).map(|(_, element)| element.clone()).collect()
    };
    let mut unlisted = left_out(controls, &picked_controls);
    unlisted.extend(left_out(text, &picked_text));
    RenderedPage { text: format!("{header}{body}{lessons}"), elements: listed, unlisted, page: actual_page }
}

/// Makes these items the list ids resolve against, and returns their text for the model.
pub(crate) fn use_items(items: Option<Items>) -> Option<String> {
    let mut last = crate::lock_recovering(&LAST);
    ITEMS_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    // Without a list, ids from an older one must not resolve: unknown ids are then dropped (marks) or refused (acts).
    let (text, snapshot) = items.map(|items| (items.text, items.snapshot)).unzip();
    *last = snapshot;
    text
}

/// A background frame read (Live's once-a-second screen upload): it never renumbers a list the model already holds
/// ids for, since the model only sees the list in its last act result. A held list that goes stale is re-matched per
/// id on a fresh read (`ground_id`); with no list held yet, the frame's list becomes the one ids resolve against.
pub(crate) fn offer_items(items: Option<Items>) -> Option<String> {
    let mut last = crate::lock_recovering(&LAST);
    let installs = last.is_none();
    let text = offer_into(&mut last, items);
    if installs {
        ITEMS_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
    text
}

/// Pure: installs the offered list only into an empty slot; returns its text either way.
fn offer_into(held: &mut Option<Snapshot>, items: Option<Items>) -> Option<String> {
    let (text, snapshot) = items.map(|items| (items.text, items.snapshot)).unzip();
    if held.is_none() {
        *held = snapshot;
    }
    text
}

/// Current numbered items as fast-lane candidates (used by the fast-lane test fixtures and probes).
#[cfg(test)]
pub(crate) fn item_candidates() -> Vec<crate::fast_lane::Candidate> {
    let last = crate::lock_recovering(&LAST);
    last.as_ref()
        .map(|snapshot| {
            snapshot
                .elements
                .iter()
                .filter_map(|element| {
                    let source = match element.source {
                        ItemSource::Uia => crate::fast_lane::CandidateSource::Uia,
                        ItemSource::Ocr => crate::fast_lane::CandidateSource::Ocr,
                        ItemSource::Icon => crate::fast_lane::CandidateSource::Icon,
                        ItemSource::Ground => return None,
                    };
                    Some(crate::fast_lane::Candidate {
                        source,
                        role: element.role.to_string(),
                        name: element.name.clone(),
                        value: element.value.clone(),
                        rect: element.rect,
                        score: 0.0,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Brings an open window to the front by title or app name.
pub(crate) fn focus_window(query: &str) -> Result<String, String> {
    desktop_windows::focus_matching(query)
}

/// Opens or focuses an app by its visible label.
pub(crate) fn open_app(name: &str) -> Result<String, String> {
    let app = name.trim();
    if app.is_empty() || is_command_line_app(app) {
        return Err("That app cannot be opened that way.".into());
    }
    let focused = focus_or_open(app);
    if focused.get("ok").and_then(Value::as_bool) == Some(true) {
        *crate::lock_recovering(&LAST) = Some(snapshot_with(String::new(), foreground(), 1, Vec::new()));
        Ok(format!("Opened {app}."))
    } else {
        Err(format!("{app} could not be opened or brought to the front"))
    }
}

/// Live rectangle for item `id`: re-reads its window's controls and finds the same role/name/value nearest the old box.
pub(crate) fn resolve_item_rect(id: usize) -> Option<(i32, i32, i32, i32)> {
    let element = {
        let last = crate::lock_recovering(&LAST);
        last.as_ref()?.elements.get(id.checked_sub(1)?)?.clone()
    };
    if element.source == ItemSource::Ground {
        return Some(element.rect);
    }
    if element.window == 0 {
        return None;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
        if unsafe { IsWindow(element.window as _) } == 0 {
            return None;
        }
        let (_, _, fresh) = read_window_for_platform(element.window).ok()?;
        let (cx, cy) = centre(element.rect);
        fresh
            .into_iter()
            .filter(|e| e.role == element.role && e.name == element.name && e.value == element.value)
            .min_by_key(|e| {
                let (nx, ny) = centre(e.rect);
                let dx = i64::from(nx) - i64::from(cx);
                let dy = i64::from(ny) - i64::from(cy);
                dx * dx + dy * dy
            })
            .map(|e| e.rect)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The physical rectangle of item `id` in the current list.
#[cfg(test)]
pub(crate) fn item_rect(id: usize) -> Option<(i32, i32, i32, i32)> {
    let last = crate::lock_recovering(&LAST);
    last.as_ref()?.elements.get(id.checked_sub(1)?).map(|element| element.rect)
}

/// The window item `id` belongs to in the current list.
pub(crate) fn item_window(id: usize) -> Option<isize> {
    let last = crate::lock_recovering(&LAST);
    last.as_ref()?.elements.get(id.checked_sub(1)?).map(|element| element.window)
}

/// Snapshot facts a highlight needs to refine its target and bring a background window forward.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ItemTarget {
    pub role: &'static str,
    pub name: String,
    pub rect: (i32, i32, i32, i32),
    pub window: isize,
    pub source: ItemSource,
    pub generation: u64,
}

pub(crate) fn item_target(id: usize) -> Option<ItemTarget> {
    let last = crate::lock_recovering(&LAST);
    let snapshot = last.as_ref()?;
    let element = snapshot.elements.get(id.checked_sub(1)?)?;
    Some(ItemTarget {
        role: element.role,
        name: element.name.clone(),
        rect: element.rect,
        window: element.window,
        source: element.source,
        generation: snapshot.generation,
    })
}

/// Visible controls of one window for highlight refinement.
pub(crate) fn window_controls(window: isize) -> Vec<(&'static str, String, (i32, i32, i32, i32))> {
    if window == 0 {
        return Vec::new();
    }
    read_window_for_platform(window)
        .map(|(_, _, elements)| elements.into_iter().map(|element| (element.role, element.name, element.rect)).collect())
        .unwrap_or_default()
}

/// Pure: whether a highlight target lives in another (background) window and should be brought forward.
pub(crate) fn highlight_needs_foreground(item_window: isize, foreground: isize, target_is_charlie: bool) -> bool {
    item_window != 0 && item_window != foreground && !target_is_charlie
}

/// Brings a background highlight target's window to the front before it is marked and read.
pub(crate) fn focus_highlight_window(window: isize) -> bool {
    if !highlight_needs_foreground(window, foreground(), is_charlie(window)) {
        return false;
    }
    bring_window_to_front(window)
}

/// Pure: the window an id action must focus first, when the item lives in another window.
fn focus_target(item_window: isize, foreground: isize) -> Option<isize> {
    (item_window != 0 && item_window != foreground).then_some(item_window)
}

/// Pure: whether the foreground is already the item's own window, so an id step may act there.
fn item_window_ready(item_window: isize, foreground: isize, foreground_is_charlie: bool) -> bool {
    item_window != 0 && item_window == foreground && !foreground_is_charlie
}

/// Brings the window that owns the item named by `step` to the front before a step touches it.
pub(crate) fn focus_item_window(step: &Step) -> Result<(), String> {
    let Some(id) = step.id else { return Ok(()) };
    let Some(target) = item_window(id).and_then(|window| focus_target(window, foreground())) else { return Ok(()) };
    if is_charlie(target) {
        return Ok(());
    }
    if bring_window_to_front(target) {
        Ok(())
    } else {
        Err(format!("the window holding item {id} could not be brought to the front"))
    }
}

/// After an id action that focused another window, drop the old window's ids; the next look re-reads the new window.
fn sync_after_item_action() {
    let foreground = foreground();
    let previous = crate::lock_recovering(&LAST).as_ref().map(|snapshot| snapshot.window);
    if previous.is_some_and(|window| window != foreground) {
        sync_snapshot_to_foreground(foreground, Some(foreground));
    }
}

/// Item `id` as listed, for checks.
#[cfg(test)]
pub(crate) fn item_line(id: usize) -> Option<String> {
    let last = crate::lock_recovering(&LAST);
    last.as_ref()?.elements.get(id.checked_sub(1)?).map(|e| format!("{} \"{}\"", e.role, clip(&e.name, 40)))
}

/// Pure: where to click an item. A wide tab or list row is clicked near its start (icon and label), not its middle:
/// a collapsed vertical tab strip reports the expanded width, so the middle lands beside the tab.
fn aim_point(role: &str, rect: (i32, i32, i32, i32)) -> (i32, i32) {
    let (cx, cy) = centre(rect);
    let (width, height) = (rect.2 - rect.0, rect.3 - rect.1);
    // A tab's middle and right hold its audio (mute) and close buttons, even when tabs are squeezed narrow.
    if role == "tab" && width > 0 {
        return (rect.0 + (width / 4).min(height), cy);
    }
    if matches!(role, "listitem" | "treeitem") && width > height * 3 {
        return (rect.0 + height, cy);
    }
    (cx, cy)
}

/// The window's own caption buttons say they act on the whole app, so "close the tab" never picks the one that quits it.
fn caption_button_name(role: &str, name: &str, rect: (i32, i32, i32, i32), window: (i32, i32, i32, i32)) -> Option<String> {
    let caption = matches!(name, "Close" | "Minimize" | "Maximize" | "Restore");
    let top_right = rect.1 - window.1 < 60 && window.2 - rect.2 < 200;
    (role == "button" && caption && top_right).then(|| format!("{name} whole app"))
}

/// A close button inside a tab says so: by its own name it looks like the one of a panel or dialog on the page.
fn name_tab_close_buttons(elements: &mut [Element]) {
    let tabs: Vec<_> = elements.iter().filter(|e| e.role == "tab").map(|e| (e.rect, clip(&e.name, 40))).collect();
    for button in elements.iter_mut().filter(|e| e.role == "button" && e.name == "Close") {
        let (x, y) = centre(button.rect);
        if let Some((_, tab)) = tabs.iter().find(|(rect, _)| (rect.0..rect.2).contains(&x) && (rect.1..rect.3).contains(&y)) {
            button.name = format!("Close the tab {tab}");
        }
    }
}

fn centre(rect: (i32, i32, i32, i32)) -> (i32, i32) {
    (((rect.0 as i64 + rect.2 as i64) / 2) as i32, ((rect.1 as i64 + rect.3 as i64) / 2) as i32)
}

fn has_area(rect: (i32, i32, i32, i32)) -> bool {
    rect.2 > rect.0 && rect.3 > rect.1
}

/// Controls whose centre is on the monitor.
fn on_monitor(elements: Vec<Element>, (mx, my, mw, mh): (i32, i32, u32, u32)) -> Vec<Element> {
    let (right, bottom) = (mx as i64 + mw as i64, my as i64 + mh as i64);
    elements
        .into_iter()
        .filter(|e| {
            let (cx, cy) = ((e.rect.0 as i64 + e.rect.2 as i64) / 2, (e.rect.1 as i64 + e.rect.3 as i64) / 2);
            (mx as i64..right).contains(&cx) && (my as i64..bottom).contains(&cy)
        })
        .collect()
}

/// Pure: the app's own windows that lie over the one in front, such as an open menu. What stands in them is read from them,
/// because everything else at that spot is hidden.
fn windows_on_top(controls: &[Element], front: isize, top_window: impl Fn(i32, i32) -> Option<isize>, same_app: impl Fn(isize) -> bool) -> Vec<isize> {
    let mut found: Vec<isize> = Vec::new();
    for control in controls.iter().filter(|control| has_area(control.rect)) {
        let (x, y) = centre(control.rect);
        if let Some(window) = top_window(x, y).filter(|window| *window != 0 && *window != front && !found.contains(window)) {
            if same_app(window) {
                found.push(window);
            }
        }
    }
    found
}

/// Controls with a real rectangle whose centre is not covered by another window.
fn visible_controls(elements: Vec<Element>, top_window: impl Fn(i32, i32) -> Option<isize>) -> Vec<Element> {
    elements
        .into_iter()
        .filter(|e| {
            if !has_area(e.rect) {
                return false;
            }
            let (cx, cy) = centre(e.rect);
            !matches!(top_window(cx, cy), Some(window) if window != 0 && window != e.window)
        })
        .collect()
}

/// OCR lines as text items, each tagged with the window at its centre.
fn screen_text_elements(lines: Vec<crate::platform::ocr::OcrWord>, tag: impl Fn(i32, i32) -> Option<(isize, String)>) -> Vec<Element> {
    lines
        .into_iter()
        .filter_map(|line| {
            let text = clip(&line.text, 120);
            if text.is_empty() || !has_area(line.rect) {
                return None;
            }
            let (cx, cy) = centre(line.rect);
            let (window, window_title) = tag(cx, cy).unwrap_or((0, String::new()));
            Some(Element {
                id: 0,
                role: "text",
                name: text,
                value: String::new(),
                rect: line.rect,
                window,
                window_title,
                source: ItemSource::Ocr,
                runtime_id: None,
                password: false,
                enabled: true,
                offscreen: false,
            })
        })
        .collect()
}

/// Unnamed icons from the icon detector that no control or text item already covers.
fn icon_elements(icons: &[crate::icon_detect::IconBox], existing: &[Element], tag: impl Fn(i32, i32) -> Option<(isize, String)>) -> Vec<Element> {
    icons
        .iter()
        .filter_map(|icon| {
            let (cx, cy) = centre(icon.rect);
            let covered = existing.iter().any(|e| {
                let (l, t, r, b) = e.rect;
                (l..=r).contains(&cx) && (t..=b).contains(&cy)
            });
            if covered || !has_area(icon.rect) {
                return None;
            }
            let (window, window_title) = tag(cx, cy).unwrap_or((0, String::new()));
            Some(Element {
                id: 0,
                role: "icon",
                name: "icon".into(),
                value: String::new(),
                rect: icon.rect,
                window,
                window_title,
                source: ItemSource::Icon,
                runtime_id: None,
                password: false,
                enabled: true,
                offscreen: false,
            })
        })
        .collect()
}

/// Drops OCR lines sitting on a control that already names them.
fn with_screen_text(controls: &[Element], lines: Vec<Element>) -> Vec<Element> {
    lines
        .into_iter()
        .filter(|line| {
            let lower = line.name.to_lowercase();
            let (cx, cy) = centre(line.rect);
            !controls.iter().any(|e| {
                let (l, t, r, b) = e.rect;
                (l..=r).contains(&cx) && (t..=b).contains(&cy) && (e.name.to_lowercase().contains(&lower) || e.value.to_lowercase().contains(&lower))
            })
        })
        .collect()
}

const OMITTED_NOTE_RESERVE: usize = 120;

#[cfg(test)]
fn render(title: &str, process: &str, elements: &[Element], notes: &[String]) -> String {
    render_items_page(title, process, 0, elements, &[], notes, &Focus::default(), None, 15_000, 160, 1).text
}

/// UI Automation control type id to a short role, or None for structure the model never needs.
fn role(control_type: i32, named: bool) -> Option<&'static str> {
    Some(match control_type {
        50000 => "button",
        50002 => "checkbox",
        50003 => "combobox",
        50004 => "edit",
        50005 => "link",
        50007 => "listitem",
        50011 => "menuitem",
        50013 => "radio",
        50015 => "slider",
        50019 => "tab",
        50024 => "treeitem",
        50029 => "item",
        50031 => "splitbutton",
        50020 if named => "text",
        50006 if named => "image",
        50030 if named => "document",
        50026 if named => "group",
        _ => return None,
    })
}

fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        s
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

#[cfg(windows)] fn front_window() -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, GWL_EXSTYLE, GW_HWNDNEXT, GW_OWNER, WS_EX_TOOLWINDOW,
    };
    // The owner's window: the foreground one, or, when Charlie's own window has focus (push-to-talk), the next real window below it.
    let usable = |hwnd: windows_sys::Win32::Foundation::HWND| unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid != std::process::id()
            && IsWindowVisible(hwnd) != 0
            && IsIconic(hwnd) == 0
            && GetWindowTextLengthW(hwnd) > 0
            && GetWindow(hwnd, GW_OWNER).is_null()
            && (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW) == 0
    };
    let initial = unsafe { GetForegroundWindow() };
    if !initial.is_null() && !usable(initial) && is_charlie(initial as isize) {
        let last = LAST_USER_WINDOW.load(Ordering::Relaxed);
        if last != 0 && last != initial as isize && usable(last as windows_sys::Win32::Foundation::HWND) {
            return Some(last as windows_sys::Win32::Foundation::HWND);
        }
    }
    let mut hwnd = initial;
    for _ in 0..64 {
        if hwnd.is_null() || usable(hwnd) {
            break;
        }
        hwnd = unsafe { GetWindow(hwnd, GW_HWNDNEXT) };
    }
    (!hwnd.is_null()).then_some(hwnd)
}

/// UI Automation with timeouts, so a frozen app fails the read in seconds instead of hanging Charlie.
/// Callers must run on a COM-initialized thread (`platform::com::on_com_thread` or the dedicated act thread).
#[cfg(windows)] fn automation() -> windows::core::Result<windows::Win32::UI::Accessibility::IUIAutomation> {
    use windows::core::Interface;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2};
    unsafe {
        let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        automation.SetConnectionTimeout(2_000)?;
        automation.SetTransactionTimeout(3_000)?;
        automation.cast::<IUIAutomation>()
    }
}

#[cfg(windows)] fn foreground() -> isize {
    let hwnd = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as isize };
    if hwnd != 0 && !is_charlie(hwnd) {
        LAST_USER_WINDOW.store(hwnd, Ordering::Relaxed);
    }
    hwnd
}

#[cfg(windows)] fn is_charlie(hwnd: isize) -> bool {
    let mut pid = 0u32;
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd as _, &mut pid) };
    hwnd != 0 && pid == std::process::id()
}

#[cfg(windows)] fn bring_to_front(hwnd: isize) {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd as _) };
    std::thread::sleep(Duration::from_millis(120));
}

#[cfg(windows)]
fn bring_window_to_front(window: isize) -> bool {
    crate::platform::foreground::force_foreground(window)
}

#[cfg(not(windows))]
fn bring_window_to_front(_window: isize) -> bool {
    false
}

/// Top-level window under a screen point, preferring `WindowFromPoint` and falling back past Charlie's own windows.
#[cfg(windows)]
fn window_at_point(x: i32, y: i32) -> Option<isize> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT};
    let hwnd = unsafe { WindowFromPoint(POINT { x, y }) };
    if !hwnd.is_null() {
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        let root = if root.is_null() { hwnd } else { root } as isize;
        if root != 0 && !is_charlie(root) {
            return Some(root);
        }
    }
    root_window_at_point(x, y)
}

#[cfg(not(windows))]
fn window_at_point(_x: i32, _y: i32) -> Option<isize> {
    None
}

/// Root top-level window under a physical screen point via WindowFromPoint + GetAncestor(GA_ROOT), skipping Charlie's own windows.
#[cfg(windows)]
pub(crate) fn root_window_under_point((x, y): (i32, i32)) -> Option<isize> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT};
    let hwnd = unsafe { WindowFromPoint(POINT { x, y }) };
    if !hwnd.is_null() {
        let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
        let root = if root.is_null() { hwnd } else { root } as isize;
        if root != 0 && !is_charlie(root) {
            return Some(root);
        }
    }
    root_window_at_point(x, y)
}

#[cfg(not(windows))]
pub(crate) fn root_window_under_point(_point: (i32, i32)) -> Option<isize> {
    None
}

#[cfg(windows)]
fn title_of_window(hwnd: isize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let mut title = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd as _, title.as_mut_ptr(), title.len() as i32) };
    String::from_utf16_lossy(&title[..len.max(0) as usize])
}

#[cfg(not(windows))]
fn title_of_window(_hwnd: isize) -> String {
    String::new()
}

#[cfg(windows)]
fn window_screen_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    if hwnd == 0 {
        return None;
    }
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    (unsafe { GetWindowRect(hwnd as _, &mut rect) } != 0).then_some((rect.left, rect.top, rect.right, rect.bottom))
}

#[cfg(not(windows))]
fn window_screen_rect(_hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    None
}

#[cfg(windows)]
fn monitor_rect_for_window(hwnd: isize) -> Option<(i32, i32, u32, u32)> {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    if hwnd == 0 {
        return None;
    }
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST), &mut info) } == 0 {
        return None;
    }
    let rect = info.rcMonitor;
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    (width > 0 && height > 0).then_some((rect.left, rect.top, width as u32, height as u32))
}

#[cfg(not(windows))]
fn monitor_rect_for_window(_hwnd: isize) -> Option<(i32, i32, u32, u32)> {
    None
}

#[cfg(windows)] fn front_is_command_line() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return false;
    }
    let text = |buf: &[u16], len: i32| String::from_utf16_lossy(&buf[..len.max(0) as usize]);
    let mut class_buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32) };
    let class = text(&class_buf, len);
    let mut title_buf = [0u16; 64];
    let len = unsafe { GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32) };
    let title = text(&title_buf, len);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let exe = crate::system::app_control::process_exe_name(pid);
    command_line_window(&exe, &class, &title) || terminal_panel_in_focus()
}

/// Whether the element with the keyboard is a terminal panel inside another app.
#[cfg(windows)] fn terminal_panel_in_focus() -> bool {
    unsafe {
        let Some(element) = automation().ok().and_then(|a| a.GetFocusedElement().ok()) else { return false };
        let text = |v: windows::core::Result<windows::core::BSTR>| v.map(|b| b.to_string()).unwrap_or_default();
        terminal_panel_focused(
            &text(element.CurrentClassName()),
            &text(element.CurrentName()),
            &text(element.CurrentAutomationId()),
        )
    }
}

#[cfg(windows)] pub(crate) fn foreground_center() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let hwnd = front_window()?;
    let mut r: RECT = unsafe { std::mem::zeroed() };
    (unsafe { GetWindowRect(hwnd, &mut r) } != 0).then_some(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
}

fn root_of(window: isize) -> isize {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};
        if window == 0 {
            return 0;
        }
        let root = unsafe { GetAncestor(window as _, GA_ROOT) };
        if root.is_null() { window } else { root as isize }
    }
    #[cfg(not(windows))]
    {
        window
    }
}

pub(crate) fn foreground_root() -> isize {
    #[cfg(windows)]
    {
        front_window().map(|window| root_of(window as isize)).unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        0
    }
}

pub(crate) fn background_snapshot_targets() -> Vec<super::background::SnapshotItem> {
    let last = crate::lock_recovering(&LAST);
    last.as_ref()
        .map(|snapshot| {
            snapshot
                .elements
                .iter()
                .map(|element| super::background::SnapshotItem {
                    id: element.id,
                    root: root_of(element.window),
                    role: element.role.to_string(),
                    name: element.name.clone(),
                    runtime_id: element.runtime_id.clone(),
                    rect: element.rect,
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn background_uia() -> &'static dyn super::background::Uia {
    &SystemBackgroundUia
}

struct SystemBackgroundUia;

fn element_to_background(element: Element) -> super::background::BgElement {
    super::background::BgElement {
        role: element.role.to_string(),
        name: element.name,
        value: element.value,
        runtime_id: element.runtime_id,
        rect: element.rect,
        password: element.password,
    }
}

impl super::background::Uia for SystemBackgroundUia {
    fn read_root(&self, root: isize) -> Result<Vec<super::background::BgElement>, String> {
        #[cfg(windows)]
        {
            read_window_for_platform(root).map(|(_, _, elements)| elements.into_iter().map(element_to_background).collect())
        }
        #[cfg(not(windows))]
        {
            let _ = root;
            Err("desktop control is only implemented on Windows".into())
        }
    }

    fn front(&self, root: isize) -> super::stops::Front {
        super::stops::window_front(root)
    }

    fn invoke_supported(&self, root: isize, runtime_id: &str) -> bool {
        #[cfg(windows)]
        {
            use windows::Win32::UI::Accessibility::*;
            let Ok(element) = find_runtime_element(root, runtime_id) else { return false };
            unsafe {
                element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).is_ok()
                    || element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).is_ok()
                    || element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).is_ok()
                    || element
                        .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
                        .ok()
                        .and_then(|pattern| pattern.CurrentExpandCollapseState().ok())
                        == Some(ExpandCollapseState_Collapsed)
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (root, runtime_id);
            false
        }
    }

    fn value_writable(&self, root: isize, runtime_id: &str) -> bool {
        #[cfg(windows)]
        {
            use windows::Win32::UI::Accessibility::*;
            let Ok(element) = find_runtime_element(root, runtime_id) else { return false };
            unsafe {
                if element.CurrentIsPassword().ok().is_some_and(|flag| flag.as_bool()) {
                    return false;
                }
                let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) else {
                    return false;
                };
                !pattern.CurrentIsReadOnly().ok().is_some_and(|flag| flag.as_bool())
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (root, runtime_id);
            false
        }
    }

    fn invoke(&self, root: isize, runtime_id: &str) -> Result<String, String> {
        #[cfg(windows)]
        {
            use windows::Win32::UI::Accessibility::*;
            let element = find_runtime_element(root, runtime_id)?;
            let name = unsafe { element.CurrentName().map(|b| b.to_string()).unwrap_or_default() };
            let wanted = if name.trim().is_empty() { runtime_id.to_string() } else { name };
            unsafe {
                if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                    pattern.Invoke().map_err(|error| format!("The control refused the background action: {error}"))?;
                    return Ok(format!("Activated {wanted}."));
                }
                if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                    pattern.Select().map_err(|error| format!("The control refused the background selection: {error}"))?;
                    return Ok(format!("Selected {wanted}."));
                }
                if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                    pattern.Toggle().map_err(|error| format!("The control refused the background toggle: {error}"))?;
                    return Ok(format!("Toggled {wanted}."));
                }
                if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                    if pattern.CurrentExpandCollapseState().ok() == Some(ExpandCollapseState_Collapsed) {
                        pattern.Expand().map_err(|error| format!("The control refused to open in the background: {error}"))?;
                        return Ok(format!("Opened {wanted}."));
                    }
                }
                if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) {
                    if let Ok(()) = pattern.DoDefaultAction() {
                        return Ok(format!("Activated {wanted}."));
                    }
                }
                Err(format!("\"{wanted}\" cannot be activated in the background; switch to Hands on."))
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (root, runtime_id);
            Err("Background mode is available on Windows only.".into())
        }
    }

    fn set_value(&self, root: isize, runtime_id: &str, text: &str) -> Result<(), String> {
        #[cfg(windows)]
        {
            use windows::core::BSTR;
            use windows::Win32::UI::Accessibility::*;
            let element = find_runtime_element(root, runtime_id)?;
            let name = unsafe { element.CurrentName().map(|b| b.to_string()).unwrap_or_default() };
            let label = if name.trim().is_empty() { runtime_id.to_string() } else { name };
            unsafe {
                if element.CurrentIsPassword().ok().is_some_and(|flag| flag.as_bool()) {
                    return Err(super::stops::refusal(super::stops::Stop::Password));
                }
                let pattern = element
                    .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .map_err(|_| format!("\"{label}\" does not accept typing in the background; switch to Hands on."))?;
                if pattern.CurrentIsReadOnly().ok().is_some_and(|flag| flag.as_bool()) {
                    return Err(format!("\"{label}\" is read-only; switch to Hands on."));
                }
                pattern
                    .SetValue(&BSTR::from(text))
                    .map_err(|error| format!("The field refused the text: {error}"))?;
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (root, runtime_id, text);
            Err("Background mode is available on Windows only.".into())
        }
    }

    fn scroll_once(&self, root: isize, runtime_id: Option<&str>, action: super::background::ScrollAction) -> Result<String, String> {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::Accessibility::*;
            let element = if let Some(runtime_id) = runtime_id {
                find_runtime_element(root, runtime_id)?
            } else {
                unsafe {
                    let automation = automation().map_err(|error| format!("UI Automation unavailable: {error}"))?;
                    let focused = automation.GetFocusedElement().ok();
                    let root_element = automation.ElementFromHandle(HWND(root as _)).ok();
                    focused
                        .into_iter()
                        .chain(root_element)
                        .find(|element| element.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId).is_ok())
                        .ok_or_else(|| "no scrollable control in the background; switch to Hands on.".to_string())?
                }
            };
            unsafe {
                let pattern = element
                    .GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
                    .map_err(|_| "the target cannot be scrolled in the background; switch to Hands on.".to_string())?;
                let amount = |positive: bool| {
                    if positive {
                        if action.large { ScrollAmount_LargeIncrement } else { ScrollAmount_SmallIncrement }
                    } else if action.large {
                        ScrollAmount_LargeDecrement
                    } else {
                        ScrollAmount_SmallDecrement
                    }
                };
                let (horizontal, vertical) = match action.axis {
                    super::background::ScrollAxis::Up => (ScrollAmount_NoAmount, amount(false)),
                    super::background::ScrollAxis::Down => (ScrollAmount_NoAmount, amount(true)),
                    super::background::ScrollAxis::Left => (amount(false), ScrollAmount_NoAmount),
                    super::background::ScrollAxis::Right => (amount(true), ScrollAmount_NoAmount),
                };
                pattern
                    .Scroll(horizontal, vertical)
                    .map_err(|error| format!("The control refused the background scroll: {error}"))?;
            }
            Ok(format!("Scrolled {}.", super::background::scroll_label(action.axis)))
        }
        #[cfg(not(windows))]
        {
            let _ = (root, runtime_id, action);
            Err("Background mode is available on Windows only.".into())
        }
    }

    fn state(&self, root: isize, runtime_id: &str) -> Option<super::background::TargetState> {
        #[cfg(windows)]
        {
            use windows::Win32::UI::Accessibility::*;
            unsafe {
                let element = find_runtime_element(root, runtime_id).ok()?;
                let name = element.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                let password = element.CurrentIsPassword().ok().is_some_and(|flag| flag.as_bool());
                let value = if password {
                    String::new()
                } else {
                    element
                        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                        .ok()
                        .and_then(|pattern| pattern.CurrentValue().ok())
                        .map(|value| value.to_string())
                        .unwrap_or_default()
                };
                let r = element.CurrentBoundingRectangle().ok()?;
                let selected = element
                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                    .ok()
                    .and_then(|pattern| pattern.CurrentIsSelected().ok().map(|flag| flag.as_bool()));
                let toggled = element
                    .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                    .ok()
                    .and_then(|pattern| pattern.CurrentToggleState().ok().map(|state| state != ToggleState_Off));
                let (scroll_vertical, scroll_horizontal) = element
                    .GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
                    .ok()
                    .map(|pattern| {
                        let vertical = pattern.CurrentVerticalScrollPercent().ok().filter(|percent| percent.is_finite());
                        let horizontal = pattern.CurrentHorizontalScrollPercent().ok().filter(|percent| percent.is_finite());
                        (vertical, horizontal)
                    })
                    .unwrap_or((None, None));
                let focused = element.CurrentHasKeyboardFocus().ok().is_some_and(|flag| flag.as_bool());
                Some(super::background::TargetState {
                    name,
                    value,
                    rect: (r.left, r.top, r.right, r.bottom),
                    selected,
                    toggled,
                    scroll_vertical,
                    scroll_horizontal,
                    focused,
                })
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (root, runtime_id);
            None
        }
    }
}

#[cfg(windows)]
fn find_runtime_element(root: isize, runtime_id: &str) -> Result<windows::Win32::UI::Accessibility::IUIAutomationElement, String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Accessibility::*;
    if root == 0 {
        return Err("no target window".into());
    }
    unsafe {
        let automation = automation().map_err(|error| format!("UI Automation unavailable: {error}"))?;
        let root_element = automation
            .ElementFromHandle(HWND(root as _))
            .map_err(|error| format!("Target window unavailable: {error}"))?;
        if runtime_id_of(&root_element).as_deref() == Some(runtime_id) {
            return Ok(root_element);
        }
        let condition = automation
            .CreateTrueCondition()
            .map_err(|error| format!("Control lookup failed: {error}"))?;
        let found = root_element
            .FindAll(TreeScope_Descendants, &condition)
            .map_err(|error| format!("Control lookup failed: {error}"))?;
        for index in 0..found.Length().map_err(|error| format!("Control lookup failed: {error}"))? {
            if let Ok(element) = found.GetElement(index) {
                if runtime_id_of(&element).as_deref() == Some(runtime_id) {
                    return Ok(element);
                }
            }
        }
    }
    Err("target_lost: the target is no longer in its window; look again before acting".into())
}

fn format_runtime_id(parts: &[i32]) -> Option<String> {
    (!parts.is_empty()).then(|| parts.iter().map(i32::to_string).collect::<Vec<_>>().join(","))
}

#[cfg(windows)]
fn read_safearray_i32(array: *const windows::Win32::System::Com::SAFEARRAY) -> Option<String> {
    use windows::Win32::System::Ole::{SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound};
    if array.is_null() {
        return None;
    }
    unsafe {
        let lower = SafeArrayGetLBound(array, 1).ok()?;
        let upper = SafeArrayGetUBound(array, 1).ok()?;
        let mut parts = Vec::with_capacity(upper.saturating_sub(lower).saturating_add(1).max(0) as usize);
        for index in lower..=upper {
            let mut value = 0i32;
            if SafeArrayGetElement(array, &index, &mut value as *mut i32 as *mut core::ffi::c_void).is_err() {
                return None;
            }
            parts.push(value);
        }
        format_runtime_id(&parts)
    }
}

#[cfg(windows)]
fn runtime_id_of(element: &windows::Win32::UI::Accessibility::IUIAutomationElement) -> Option<String> {
    use windows::Win32::System::Ole::SafeArrayDestroy;
    unsafe {
        let array = element.GetRuntimeId().ok()?;
        if array.is_null() {
            return None;
        }
        let id = read_safearray_i32(array as *const _);
        let _ = SafeArrayDestroy(array as *const _);
        id
    }
}

#[cfg(windows)]
fn cached_runtime_id(element: &windows::Win32::UI::Accessibility::IUIAutomationElement) -> Option<String> {
    use windows::Win32::System::Variant::{VT_ARRAY, VT_I4};
    use windows::Win32::UI::Accessibility::UIA_RuntimeIdPropertyId;
    unsafe {
        let variant = element.GetCachedPropertyValue(UIA_RuntimeIdPropertyId).ok()?;
        let inner = &variant.as_raw().Anonymous.Anonymous;
        if inner.vt != (VT_ARRAY | VT_I4).0 {
            return None;
        }
        // VARIANT owns the SAFEARRAY and releases it on drop; do not destroy it here.
        read_safearray_i32(inner.Anonymous.parray as *const _)
    }
}

#[cfg(windows)]
fn snapshot_from_elements(
    window: isize,
    title: String,
    process: String,
    elements: Vec<Element>,
) -> PlatformSnapshot {
    PlatformSnapshot {
        window,
        title,
        process,
        elements: elements
            .into_iter()
            .map(|element| PlatformSnapshotElement {
                role: element.role,
                name: element.name,
                value: element.value,
                rect: element.rect,
                window: element.window,
                window_title: element.window_title,
                runtime_id: element.runtime_id,
                password: element.password,
                enabled: element.enabled,
                offscreen: element.offscreen,
            })
            .collect(),
    }
}

fn snapshot_parts(snapshot: PlatformSnapshot) -> (isize, String, String, Vec<Element>) {
    let elements = snapshot
        .elements
        .into_iter()
        .map(|element| Element {
            id: 0,
            role: element.role,
            name: element.name,
            value: element.value,
            rect: element.rect,
            window: element.window,
            window_title: element.window_title,
            source: ItemSource::Uia,
            runtime_id: element.runtime_id,
            password: element.password,
            enabled: element.enabled,
            offscreen: element.offscreen,
        })
        .collect();
    (snapshot.window, snapshot.title, snapshot.process, elements)
}

/// The front window snapshot, read through the selected platform backend.
fn read_front_window() -> Result<(String, String, Vec<Element>), String> {
    super::stages::timed(super::stages::Stage::Read, || {
        use crate::platform::traits::{backend, Seeing};
        let snapshot = Seeing::snapshot(backend(), SnapshotRequest::front())?;
        let (_, title, process, elements) = snapshot_parts(snapshot);
        Ok((title, process, elements))
    })
}

/// One window snapshot, read through the selected platform backend.
fn read_window_for_platform(window: isize) -> Result<(String, String, Vec<Element>), String> {
    super::stages::timed(super::stages::Stage::Read, || {
        use crate::platform::traits::{backend, Seeing};
        let snapshot = Seeing::snapshot(backend(), SnapshotRequest::window(window))?;
        let (_, title, process, elements) = snapshot_parts(snapshot);
        Ok((title, process, elements))
    })
}

#[cfg(windows)]
pub(crate) fn windows_snapshot(request: SnapshotRequest) -> Result<PlatformSnapshot, String> {
    crate::platform::com::on_com_thread(move || windows_snapshot_on_com(request))
}

#[cfg(windows)]
fn windows_snapshot_on_com(request: SnapshotRequest) -> Result<PlatformSnapshot, String> {
    use crate::platform::traits::SnapshotTarget;
    let (window, title, process, elements) = match request.target {
        SnapshotTarget::Front => {
            let hwnd = front_window().ok_or("no window is in front")?;
            let (title, process, elements) = read_window(hwnd)?;
            (hwnd as isize, title, process, elements)
        }
        SnapshotTarget::Window(window) => {
            let hwnd: windows_sys::Win32::Foundation::HWND = window as _;
            let (title, process, elements) = read_window(hwnd)?;
            (window, title, process, elements)
        }
    };
    Ok(snapshot_from_elements(window, title, process, elements))
}

/// Finds a tab named like `query` in any open browser window (read in place, without bringing it forward), brings
/// that window to the front and clicks the tab with a real click.
#[cfg(windows)]
fn focus_browser_tab(query: &str) -> Option<String> {
    let windows = crate::system::app_control::desktop_windows();
    for window in windows.iter().filter(|window| !window.minimized && is_browser(&window.process_name)) {
        let Ok((_, _, elements)) = read_window(window.window_id as windows_sys::Win32::Foundation::HWND) else { continue };
        let tabs: Vec<(String, (i32, i32, i32, i32))> = elements.iter().filter(|element| element.role == "tab").map(|element| (element.name.clone(), element.rect)).collect();
        let Some((name, rect)) = desktop_windows::pick_tab(&tabs, query) else { continue };
        if !crate::platform::foreground::force_foreground(window.window_id as isize) {
            continue;
        }
        let (x, y) = aim_point("tab", *rect);
        super::input::mouse_click_pixels_button(x, y, super::input::MouseButton::Left, false).ok()?;
        return Some(format!("Switched to the tab \"{}\" in {}.", clip(name, 80), window.process_name.trim_end_matches(".exe")));
    }
    None
}

#[cfg(not(windows))]
fn focus_browser_tab(_query: &str) -> Option<String> {
    None
}

#[cfg(windows)] fn read_window(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<(String, String, Vec<Element>), String> {
    super::stages::timed(super::stages::Stage::Read, || read_window_inner(hwnd))
}

#[cfg(windows)] fn read_window_inner(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<(String, String, Vec<Element>), String> {
    use windows::core::VARIANT;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Accessibility::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowTextW, GetWindowThreadProcessId};

    let mut title = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
    let title = String::from_utf16_lossy(&title[..len.max(0) as usize]);
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let process = crate::system::app_control::process_exe_name(pid);

    let to_err = |e: windows::core::Error| format!("UI Automation failed: {e}");
    unsafe {
        let automation = automation().map_err(to_err)?;
        let root = automation.ElementFromHandle(HWND(hwnd as _)).map_err(to_err)?;
        let window_rect = root.CurrentBoundingRectangle().map_err(to_err)?;
        let visible = automation.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false)).map_err(to_err)?;
        let control = automation.CreatePropertyCondition(UIA_IsControlElementPropertyId, &VARIANT::from(true)).map_err(to_err)?;
        let condition = automation.CreateAndCondition(&visible, &control).map_err(to_err)?;
        let cache = automation.CreateCacheRequest().map_err(to_err)?;
        for property in [
            UIA_NamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_ValueValuePropertyId,
            UIA_IsPasswordPropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_RuntimeIdPropertyId,
        ] {
            cache.AddProperty(property).map_err(to_err)?;
        }
        let found = root.FindAllBuildCache(TreeScope_Descendants, &condition, &cache).map_err(to_err)?;
        let mut elements = Vec::new();
        for i in 0..found.Length().map_err(to_err)? {
            let Ok(element) = found.GetElement(i) else { continue };
            let name = element.CachedName().map(|b| b.to_string()).unwrap_or_default();
            let named = !name.trim().is_empty();
            let Some(role) = role(element.CachedControlType().map(|t| t.0).unwrap_or(0), named) else { continue };
            let Ok(r) = element.CachedBoundingRectangle() else { continue };
            let inside = r.right > r.left
                && r.bottom > r.top
                && r.left < window_rect.right
                && r.right > window_rect.left
                && r.top < window_rect.bottom
                && r.bottom > window_rect.top;
            if !inside {
                continue;
            }
            let password = element.CachedIsPassword().map(|flag| flag.as_bool()).unwrap_or(false);
            let value = if password {
                String::new()
            } else {
                element
                    .GetCachedPropertyValue(UIA_ValueValuePropertyId)
                    .ok()
                    .and_then(|v| windows::core::BSTR::try_from(&v).ok())
                    .map(|b| b.to_string())
                    .unwrap_or_default()
            };
            if !named && value.is_empty() && role != "edit" {
                continue;
            }
            let enabled = element.CachedIsEnabled().map(|flag| flag.as_bool()).unwrap_or(true);
            let offscreen = element.CachedIsOffscreen().map(|flag| flag.as_bool()).unwrap_or(false);
            let runtime_id = cached_runtime_id(&element);
            let rect = (r.left, r.top, r.right, r.bottom);
            let window_box = (window_rect.left, window_rect.top, window_rect.right, window_rect.bottom);
            let name = caption_button_name(role, &name, rect, window_box).unwrap_or(name);
            elements.push(Element {
                id: 0,
                role,
                name: clip(&name, 80),
                value: clip(&value, 60),
                rect: (r.left, r.top, r.right, r.bottom),
                window: hwnd as isize,
                window_title: title.clone(),
                source: ItemSource::Uia,
                runtime_id,
                password,
                enabled,
                offscreen,
            });
        }
        name_tab_close_buttons(&mut elements);
        // Reading order; the caller keeps the first page of items and says how many it left out.
        sort_for_reading(&mut elements);
        elements.dedup_by(|a, b| a.role == b.role && a.name == b.name && a.rect == b.rect);
        Ok((title, process, elements))
    }
}

#[cfg(windows)]
pub(crate) fn windows_focused_descriptor() -> String {
    crate::platform::com::on_com_thread(windows_focused_descriptor_on_com)
}

#[cfg(windows)]
fn windows_focused_descriptor_on_com() -> String {
    unsafe {
        let Ok(automation) = automation() else { return String::new() };
        let Ok(element) = automation.GetFocusedElement() else { return String::new() };
        let name = element.CurrentName().map(|b| b.to_string()).unwrap_or_default();
        let control_type = element.CurrentControlType().map(|t| t.0).unwrap_or(0);
        let role = role(control_type, !name.trim().is_empty()).or_else(|| role(control_type, true));
        match role {
            Some(role) => format!("{role}:{}", clip(&name, 80)),
            None if !name.trim().is_empty() => format!("element:{}", clip(&name, 80)),
            None => String::new(),
        }
    }
}

fn focused_descriptor() -> String {
    use crate::platform::traits::{backend, Seeing};
    Seeing::focused_descriptor(backend())
}

#[cfg(windows)] fn text_cursor() -> Option<Cursor> {
    unsafe {
        let element = automation().ok()?.GetFocusedElement().ok()?;
        let role = role(element.CurrentControlType().ok()?.0, true).filter(|role| is_text_field_role(role))?;
        let rect = element.CurrentBoundingRectangle().map(|r| (r.left, r.top, r.right, r.bottom)).unwrap_or_default();
        let name = element.CurrentName().map(|name| name.to_string()).unwrap_or_default();
        Some(Cursor { id: runtime_id_of(&element)?, role: role.to_string(), name, rect })
    }
}

#[cfg(windows)] fn focus_element(target: &super::background::ResolvedTarget) {
    if let Ok(element) = find_runtime_element(target.root, &target.runtime_id) {
        let _ = unsafe { element.SetFocus() };
    }
}

#[cfg(windows)] fn focused_text() -> Option<String> {
    use windows::Win32::UI::Accessibility::*;
    unsafe {
        let automation = automation().ok()?;
        let element = automation.GetFocusedElement().ok()?;
        if element.CurrentIsPassword().ok().is_some_and(|flag| flag.as_bool()) {
            return None;
        }
        if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            if let Ok(text) = pattern.DocumentRange().and_then(|range| range.GetText(-1)) {
                let text = text.to_string();
                // An editor that draws its own page gives its label here in place of the text it hides.
                let value = || element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|pattern| pattern.CurrentValue()).map(|value| value.to_string());
                let label = !text.is_empty() && element.CurrentName().is_ok_and(|name| name.to_string() == text) && value().is_ok_and(|value| value.is_empty());
                return if label { None } else { Some(text) };
            }
        }
        let pattern = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?;
        pattern.CurrentValue().ok().map(|value| value.to_string())
    }
}

#[cfg(windows)] fn scroll(px: i32, py: i32, direction: &str, notches: u32) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT,
    };
    let (fx, fy) = fraction((px, py))?;
    super::input::mouse_move_screen(fx, fy)?;
    let (flags, sign) = match direction {
        "up" => (MOUSEEVENTF_WHEEL, 1),
        "down" => (MOUSEEVENTF_WHEEL, -1),
        "left" => (MOUSEEVENTF_HWHEEL, -1),
        _ => (MOUSEEVENTF_HWHEEL, 1),
    };
    for _ in 0..notches {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: (sign * 120) as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 },
            },
        };
        if unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) } != 1 {
            return Err("scroll was not sent".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Ok(())
}

#[cfg(not(windows))] fn front_is_command_line() -> bool {
    false
}

#[cfg(not(windows))] fn foreground() -> isize {
    0
}

#[cfg(not(windows))] fn is_charlie(_hwnd: isize) -> bool {
    false
}

#[cfg(not(windows))] fn bring_to_front(_hwnd: isize) {}

#[cfg(not(windows))] fn front_window() -> Option<isize> {
    None
}

#[cfg(not(windows))] pub(crate) fn foreground_center() -> Option<(i32, i32)> {
    None
}

#[cfg(not(windows))] fn text_cursor() -> Option<Cursor> {
    None
}

#[cfg(not(windows))] fn focus_element(_target: &super::background::ResolvedTarget) {}

#[cfg(windows)] fn keyboard_holder() -> super::typing::Holder {
    use windows::Win32::UI::Accessibility::*;
    let read = || unsafe {
        let element = automation().ok()?.GetFocusedElement().ok()?;
        let shows_text = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).is_ok();
        Some(super::typing::Holder::of(element.CurrentControlType().ok()?.0, shows_text))
    };
    read().unwrap_or(super::typing::Holder::Other)
}

#[cfg(not(windows))] fn keyboard_holder() -> super::typing::Holder {
    super::typing::Holder::Field
}

#[cfg(not(windows))] fn focused_text() -> Option<String> {
    None
}

#[cfg(not(windows))] fn scroll(_px: i32, _py: i32, _direction: &str, _notches: u32) -> Result<(), String> {
    Err("desktop control is only implemented on Windows".into())
}

fn notes_path() -> Option<std::path::PathBuf> {
    super::notes_path()
}

/// Save one lesson for an app (or browser site), written to a temp file then renamed so a crash never leaves half a file.
fn remember(key: &str, text: &str) -> Result<(), String> {
    if crate::memory::looks_sensitive(text) {
        return Err("Lesson not saved: it appears to contain sensitive material.".into());
    }
    let path = notes_path().ok_or("notes folder unavailable")?;
    let file = with_lesson(&std::fs::read_to_string(&path).unwrap_or_default(), key, text);
    let temp = path.with_extension("jsonl.tmp");
    std::fs::write(&temp, file).and_then(|()| std::fs::rename(&temp, &path)).map_err(|e| format!("lesson not saved: {e}"))
}

/// Pure: the lessons file with one lesson added. A repeat of a saved lesson moves to newest instead of doubling,
/// each app keeps only its newest NOTES_PER_APP, and the file keeps at most 300 lines.
fn with_lesson(file: &str, key: &str, text: &str) -> String {
    let key = key.to_lowercase();
    let new = json!({"app": key, "text": text});
    let mut lines: Vec<Value> = file
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|v| *v != new)
        .collect();
    lines.push(new);
    let mut seen = 0usize;
    for index in (0..lines.len()).rev() {
        if lines[index]["app"] == json!(key) {
            seen += 1;
            if seen > NOTES_PER_APP {
                lines.remove(index);
            }
        }
    }
    let keep = lines.len().saturating_sub(300);
    lines[keep..].iter().map(|v| v.to_string() + "\n").collect()
}

/// Pure: lessons key on the exe; in a browser also on the site in the address bar, so each site gets its own.
fn lesson_key<'a>(process: &str, elements: impl IntoIterator<Item = &'a Element>) -> String {
    let process = process.to_lowercase();
    if !is_browser(&process) {
        return process;
    }
    let host = elements
        .into_iter()
        .filter(|e| e.role == "edit" && !e.value.is_empty())
        .find(|e| ["address", "url", "search or enter", "location"].iter().any(|n| e.name.to_lowercase().contains(n)))
        .map(|e| {
            let v = e.value.trim().trim_end_matches('…');
            let v = v.split_once("://").map_or(v, |(_, rest)| rest);
            v.split(['/', '?', '#']).next().unwrap_or_default().trim_start_matches("www.").to_lowercase()
        })
        .filter(|h| h.contains('.') && !h.contains(' '));
    host.map_or(process.clone(), |h| format!("{process} {h}"))
}

fn notes_for(key: &str) -> Vec<String> {
    let Some(path) = notes_path() else { return Vec::new() };
    latest_notes(&std::fs::read_to_string(path).unwrap_or_default(), key)
}

/// Pure: the newest NOTES_PER_APP lessons saved for this app, newest last.
fn latest_notes(file: &str, process: &str) -> Vec<String> {
    let app = process.to_lowercase();
    let mut notes: Vec<String> = file
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|v| !app.is_empty() && v["app"] == json!(app))
        .filter_map(|v| v["text"].as_str().filter(|text| !crate::memory::looks_sensitive(text)).map(str::to_owned))
        .collect();
    let skip = notes.len().saturating_sub(NOTES_PER_APP);
    notes.drain(..skip);
    notes
}

/// Whether app_control::focus brought the window to the front.
fn focus_verified(focused: &Value) -> bool {
    focused.get("ok").and_then(Value::as_bool) == Some(true)
        && focused.get("focus_verified").and_then(Value::as_bool) == Some(true)
}

/// Pure: whether the name means File Explorer, whose explorer.exe shell is always running.
fn is_file_explorer(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "explorer" | "explorer.exe" | "file explorer" | "files" | "this pc"
    )
}

/// File Explorer is the running shell, so focus/launch through the app catalogue cannot open a new folder window;
/// run explorer.exe directly instead.
fn open_file_explorer() -> Value {
    #[cfg(windows)]
    {
        crate::platform::foreground::allow_foreground_for_any();
        match std::process::Command::new("explorer.exe").spawn() {
            Ok(_) => json!({"ok": true, "name": "File Explorer", "state": "launched"}),
            Err(error) => json!({"ok": false, "name": "File Explorer", "state": "denied", "error": error.to_string()}),
        }
    }
    #[cfg(not(windows))]
    {
        json!({"ok": false, "name": "File Explorer", "state": "denied", "error": "File Explorer is only available on Windows"})
    }
}

/// Longest URL accepted as an `open` step's text.
const OPEN_URL_LIMIT: usize = 2048;

/// Pure: `text` on an `open` step is a URL only when it is http(s), has no whitespace or control characters and is at most 2048 characters.
pub(crate) fn open_text_url(text: Option<&str>) -> Option<&str> {
    let text = text?;
    if text.is_empty() || text.chars().count() > OPEN_URL_LIMIT || text.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")).then_some(text)
}

/// Pure: the ShellExecute file and parameters for opening `url` in a resolved executable or the default browser.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UrlLaunch {
    file: String,
    parameters: Option<String>,
}

fn url_launch_plan(exe: Option<&str>, url: &str) -> UrlLaunch {
    match exe {
        Some(exe) => UrlLaunch { file: exe.to_string(), parameters: Some(url.to_string()) },
        None => UrlLaunch { file: url.to_string(), parameters: None },
    }
}

/// Pure: the browser a URL opens in: the one the user named, else the default one ("" when Windows names none).
pub(crate) fn url_browser(requested: &str, default: Option<&str>) -> String {
    let requested = requested.trim();
    if !matches!(requested.to_lowercase().as_str(), "" | "browser" | "web browser" | "the browser" | "default" | "default browser") {
        return requested.to_string();
    }
    default.unwrap_or_default().trim_end_matches(".exe").to_string()
}

/// Pure: an honest report of which window is in front after opening `url`.
pub(crate) fn opened_url_report(url: &str, browser: &str, front_title: &str, front_process: &str) -> String {
    let front = front_process.to_lowercase();
    let wanted = browser.to_lowercase();
    let reached = if wanted.is_empty() { is_browser(&front) } else { front.trim_end_matches(".exe").contains(wanted.trim_end_matches(".exe")) };
    let named = if browser.is_empty() { "the default browser" } else { browser };
    if reached {
        format!("Opened {url} in {named}; \"{front_title}\" ({front_process}) is in front.")
    } else {
        format!("Asked {named} to open {url}, but \"{front_title}\" ({front_process}) is still in front; focus the browser window before acting.")
    }
}

/// Waits up to ~3 s for the browser's window and brings it to the front; returns the front window.
fn bring_browser_forward(browser: &str) -> isize {
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(150));
        if !browser.is_empty() && !focus_verified(&crate::system::app_control::focus(browser)) {
            continue;
        }
        let front = foreground();
        if is_browser(&window_process_name(front)) {
            return front;
        }
    }
    foreground()
}

/// Opens `url` in the app the owner named, resolved like any other app (its executable gets the URL);
/// an unresolvable name falls back to the default browser.
fn open_url_in(app: &str, url: &str) -> Result<(), String> {
    launch_url(app_executable(app), url).map_err(|error| format!("{url} could not be opened in {app}: {error}"))
}

fn exe_candidate(target: &str) -> Option<String> {
    let path = std::path::Path::new(target);
    (path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("exe")) && path.is_file()).then(|| target.to_string())
}

fn app_executable(app: &str) -> Option<String> {
    crate::system::app_control::resolve(app).ok().and_then(|candidate| exe_candidate(&candidate.target))
}

#[cfg(windows)]
fn launch_url(exe: Option<String>, url: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }
    let plan = url_launch_plan(exe.as_deref(), url);
    crate::platform::foreground::allow_foreground_for_any();
    let file = wide(OsStr::new(&plan.file));
    let parameters = plan.parameters.as_deref().map(|value| wide(OsStr::new(value)));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
    info.lpFile = file.as_ptr();
    if let Some(parameters) = &parameters {
        info.lpParameters = parameters.as_ptr();
    }
    info.nShow = SW_SHOWNORMAL as i32;
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
        return Err(format!("Windows refused to start it (error {code})"));
    }
    if !info.hProcess.is_null() {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(info.hProcess) };
    }
    Ok(())
}

#[cfg(not(windows))]
fn launch_url(_exe: Option<String>, _url: &str) -> Result<(), String> {
    Err("Opening a web address is only available on Windows.".into())
}

/// Bring the app to the front, opening it first when it has no window; polls up to ~8s for a launched window.
fn focus_or_open(app: &str) -> Value {
    if is_file_explorer(app) {
        return open_file_explorer();
    }
    let mut focused = crate::system::app_control::focus(app);
    if focus_verified(&focused) {
        return focused;
    }
    let not_running = focused.get("state").and_then(Value::as_str) == Some("not_running");
    if not_running {
        crate::system::app_control::launch(app);
    }
    let tries = if not_running { 30 } else { 4 };
    for _ in 0..tries {
        std::thread::sleep(std::time::Duration::from_millis(120));
        focused = crate::system::app_control::focus(app);
        if focus_verified(&focused) {
            break;
        }
    }
    focused
}

/// Registers UIA focus and structure-changed handlers for one settle/verify window; falls back to no events if UIA fails.
struct UiaEventWatch {
    #[cfg(windows)]
    inner: uia_events::Watch,
}

impl UiaEventWatch {
    fn start() -> Self {
        #[cfg(windows)]
        {
            Self { inner: uia_events::Watch::start() }
        }
        #[cfg(not(windows))]
        {
            Self {}
        }
    }

    fn clear(&self) {
        #[cfg(windows)]
        self.inner.clear();
    }

    /// Waits up to `timeout` for a focus or structure-changed event; true when one arrived.
    fn wait(&self, timeout: Duration) -> bool {
        #[cfg(windows)]
        {
            self.inner.wait(timeout)
        }
        #[cfg(not(windows))]
        {
            let _ = timeout;
            false
        }
    }

    fn last_name(&self) -> Option<String> {
        #[cfg(windows)]
        {
            self.inner.last_name()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

#[cfg(windows)]
mod uia_events {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Condvar, Mutex};

    use windows::core::{GUID, HRESULT, Interface};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Accessibility::{
        IUIAutomationCacheRequest, IUIAutomationElement, IUIAutomationFocusChangedEventHandler,
        IUIAutomationStructureChangedEventHandler, StructureChangeType, TreeScope_Subtree,
    };

    use super::{automation, front_window};

    #[derive(Default)]
    struct Inner {
        generation: u64,
        last_name: String,
    }

    #[derive(Default)]
    struct State {
        inner: Mutex<Inner>,
        changed: Condvar,
    }

    impl State {
        fn record(&self, name: String) {
            let mut inner = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.generation = inner.generation.wrapping_add(1);
            if !name.trim().is_empty() {
                inner.last_name = name;
            }
            self.changed.notify_all();
        }

        fn name(&self) -> Option<String> {
            let inner = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (!inner.last_name.trim().is_empty()).then(|| inner.last_name.clone())
        }
    }

    #[repr(C)]
    struct Handler {
        vtable: *const c_void,
        refs: AtomicU32,
        state: Arc<State>,
    }

    type QueryInterfaceFn = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
    type RefFn = unsafe extern "system" fn(*mut c_void) -> u32;

    #[repr(C)]
    struct FocusVtbl {
        query_interface: QueryInterfaceFn,
        add_ref: RefFn,
        release: RefFn,
        handle_focus: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
    }

    #[repr(C)]
    struct StructureVtbl {
        query_interface: QueryInterfaceFn,
        add_ref: RefFn,
        release: RefFn,
        handle_structure: unsafe extern "system" fn(*mut c_void, *mut c_void, StructureChangeType, *const c_void) -> HRESULT,
    }

    fn handler(this: *mut c_void) -> &'static Handler {
        unsafe { &*(this as *const Handler) }
    }

    fn element_name(sender: *mut c_void) -> String {
        if sender.is_null() {
            return String::new();
        }
        unsafe {
            let Some(element) = <IUIAutomationElement as Interface>::from_raw_borrowed(&sender) else {
                return String::new();
            };
            element.CurrentName().ok().map(|name| name.to_string()).unwrap_or_default()
        }
    }

    unsafe extern "system" fn focus_query_interface(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        query_interface(this, iid, out, <IUIAutomationFocusChangedEventHandler as Interface>::IID)
    }

    unsafe extern "system" fn structure_query_interface(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        query_interface(this, iid, out, <IUIAutomationStructureChangedEventHandler as Interface>::IID)
    }

    fn query_interface(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void, interface_iid: GUID) -> HRESULT {
        if iid.is_null() || out.is_null() {
            return HRESULT(0x8000_4003u32 as i32);
        }
        let iid = unsafe { *iid };
        if iid == <windows::core::IUnknown as Interface>::IID || iid == interface_iid {
            unsafe {
                *out = this;
                add_ref(this);
            }
            HRESULT(0)
        } else {
            unsafe { *out = std::ptr::null_mut() };
            HRESULT(0x8000_4002u32 as i32)
        }
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        handler(this).refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        let current = handler(this);
        let before = current.refs.fetch_sub(1, Ordering::Release);
        if before == 1 {
            unsafe {
                drop(Box::from_raw(this as *mut Handler));
            }
            0
        } else {
            before - 1
        }
    }

    unsafe extern "system" fn focus_handle_focus(this: *mut c_void, sender: *mut c_void) -> HRESULT {
        if !this.is_null() {
            handler(this).state.record(element_name(sender));
        }
        HRESULT(0)
    }

    unsafe extern "system" fn structure_handle_change(this: *mut c_void, sender: *mut c_void, _change: StructureChangeType, _runtime_id: *const c_void) -> HRESULT {
        if !this.is_null() {
            handler(this).state.record(element_name(sender));
        }
        HRESULT(0)
    }

    static FOCUS_VTABLE: FocusVtbl = FocusVtbl {
        query_interface: focus_query_interface,
        add_ref,
        release,
        handle_focus: focus_handle_focus,
    };
    static STRUCTURE_VTABLE: StructureVtbl = StructureVtbl {
        query_interface: structure_query_interface,
        add_ref,
        release,
        handle_structure: structure_handle_change,
    };

    fn new_handler(vtable: *const c_void, state: Arc<State>) -> *mut c_void {
        Box::into_raw(Box::new(Handler { vtable, refs: AtomicU32::new(1), state })) as *mut c_void
    }

    /// Adding or removing these handlers takes Windows about a quarter of a second, so a thread of its own does both and
    /// no action waits for it. Until the handlers are in place, settling goes by new desktop frames alone.
    pub(super) struct Watch {
        state: Arc<State>,
        _open: std::sync::mpsc::Sender<()>,
    }

    struct Registration {
        automation: windows::Win32::UI::Accessibility::IUIAutomation,
        focus: Option<IUIAutomationFocusChangedEventHandler>,
        structure: Option<(IUIAutomationElement, IUIAutomationStructureChangedEventHandler)>,
    }

    impl Watch {
        pub(super) fn start() -> Self {
            let state = Arc::new(State::default());
            let (open, closed) = std::sync::mpsc::channel::<()>();
            let (events, front) = (state.clone(), front_window().map(|window| window as isize));
            let _ = std::thread::Builder::new().name("charlie-uia-watch".into()).spawn(move || {
                crate::platform::com::on_com_thread(move || {
                    let registration = register(events, front);
                    // Ends when the watch is dropped.
                    let _ = closed.recv();
                    drop(registration);
                });
            });
            Self { state, _open: open }
        }

        pub(super) fn clear(&self) {
            let mut inner = self.state.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.last_name.clear();
        }

        pub(super) fn wait(&self, timeout: std::time::Duration) -> bool {
            let inner = self.state.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let generation = inner.generation;
            let (inner, _) = self
                .state
                .changed
                .wait_timeout_while(inner, timeout, |inner| inner.generation == generation)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.generation != generation
        }

        pub(super) fn last_name(&self) -> Option<String> {
            self.state.name()
        }
    }

    impl Drop for Registration {
        fn drop(&mut self) {
            unsafe {
                if let Some(focus) = &self.focus {
                    let _ = self.automation.RemoveFocusChangedEventHandler(focus);
                }
                if let Some((root, structure)) = &self.structure {
                    let _ = self.automation.RemoveStructureChangedEventHandler(root, structure);
                }
            }
        }
    }

    fn register(state: Arc<State>, front: Option<isize>) -> Option<Registration> {
        let automation = automation().ok()?;
        let root = unsafe {
            front
                .and_then(|window| automation.ElementFromHandle(HWND(window as _)).ok())
                .or_else(|| automation.GetRootElement().ok())
        };
        let focus_raw = new_handler(&FOCUS_VTABLE as *const _ as *const c_void, state.clone());
        let focus: IUIAutomationFocusChangedEventHandler = unsafe { Interface::from_raw(focus_raw) };
        let focus = unsafe { automation.AddFocusChangedEventHandler(None::<&IUIAutomationCacheRequest>, &focus) }
            .ok()
            .map(|_| focus);
        let structure = root.and_then(|root| {
            let raw = new_handler(&STRUCTURE_VTABLE as *const _ as *const c_void, state);
            let handler: IUIAutomationStructureChangedEventHandler = unsafe { Interface::from_raw(raw) };
            unsafe {
                automation
                    .AddStructureChangedEventHandler(&root, TreeScope_Subtree, None::<&IUIAutomationCacheRequest>, &handler)
                    .ok()
            }
            .map(|_| (root, handler))
        });
        (!focus.is_none() || structure.is_some()).then_some(Registration { automation, focus, structure })
    }
}

/// A before/after screen capture for frame-region verification.
struct FrameProbe {
    signature: crate::frame_gate::PixelSignature,
    width: u32,
    height: u32,
    monitor: (i32, i32, u32, u32),
}

fn capture_frame_probe() -> Option<FrameProbe> {
    super::stages::timed(super::stages::Stage::See, || {
        let monitor = crate::platform::monitors::active_monitor_rect()?;
        let frame = crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor)).ok()?;
        let signature = crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height);
        Some(FrameProbe { signature, width: frame.width, height: frame.height, monitor })
    })
}

fn frame_changed_box(before: Option<&FrameProbe>, after: Option<&FrameProbe>) -> Option<ChangedBox> {
    let (before, after) = (before?, after?);
    crate::frame_gate::pixel_changes(&before.signature, &after.signature, crate::behavior::frame_threshold())
}

/// Pure: roles a click only focuses (a caret appears, little else changes on screen).
pub(crate) fn is_text_field_role(role: &str) -> bool {
    matches!(
        role.trim().to_ascii_lowercase().as_str(),
        "edit" | "combobox" | "combo box" | "search" | "textbox" | "text field" | "searchbox"
    )
}

/// Pure: whether verification confirms the step; a click that lands on a listed text field succeeds on focus.
fn verification_passed(step: &Step, outcome: VerifyOutcome, listed_role: Option<&str>) -> bool {
    outcome.is_changed()
        || (step.action == "click" && outcome != VerifyOutcome::TargetLost && listed_role.is_some_and(is_text_field_role))
}

/// A click at a bare point changes nothing on screen when its field already has the keyboard. It still did its work: typing can go on.
fn plain_click_can_type(step: &Step, target: Option<&ResolvedTarget>) -> bool {
    let Some(target) = target.filter(|target| step.action == "click" && target.source.is_none()) else { return false };
    let (Some(field), Some(screen)) = (text_cursor(), super::input::virtual_screen()) else { return false };
    let under = uia_point_info(target.point).map(|(role, ..)| role).unwrap_or_default();
    typing_field_at(target.point, &under, field.rect, (screen.x, screen.y, screen.x + screen.width as i32, screen.y + screen.height as i32))
}

/// Pure: the point lies in the field that has the keyboard, or that field is hidden off the screen, as in editors that draw their
/// own page, and the point is not on a control. A field seen somewhere else means the click missed.
fn typing_field_at(point: (i32, i32), under: &str, field: (i32, i32, i32, i32), screen: (i32, i32, i32, i32)) -> bool {
    point_inside_rect(point, field) || (!rects_overlap(field, screen) && !CLICKABLE.contains(&under))
}

fn listed_target_for(step: &Step) -> Option<ItemSnapshot> {
    let summary = current_summary()?;
    if let Some(id) = step.id {
        let by_id = summary.items.iter().find(|item| item.id == id).cloned();
        // A stale id whose item no longer carries the given name is judged by that name, the same way resolve_target clicks it.
        match (&by_id, step.name.as_deref()) {
            (Some(item), Some(name)) if !id_matches_name(&item.name, name) => {}
            (None, Some(_)) => {}
            _ => return by_id,
        }
    }
    if let Some(name) = step.name.as_deref() {
        let wanted = name.trim().to_lowercase();
        let matches: Vec<&ItemSnapshot> = summary
            .items
            .iter()
            .filter(|item| {
                item.name.trim().to_lowercase() == wanted
                    && step.role.as_deref().is_none_or(|role| item.role.eq_ignore_ascii_case(role.trim()))
            })
            .collect();
        if matches.len() == 1 {
            return Some(matches[0].clone());
        }
        if matches.is_empty() {
            let prefix: Vec<&ItemSnapshot> = summary
                .items
                .iter()
                .filter(|item| {
                    prefix_name_matches(&item.name, name)
                        && step.role.as_deref().is_none_or(|role| item.role.eq_ignore_ascii_case(role.trim()))
                })
                .collect();
            if prefix.len() == 1 {
                return Some(prefix[0].clone());
            }
        }
        return summary.items.iter().find(|item| item.name.trim().to_lowercase() == wanted).cloned();
    }
    None
}

struct UiaElementState {
    name: String,
    value: String,
    rect: (i32, i32, i32, i32),
    selected: Option<bool>,
    toggled: Option<bool>,
    expanded: Option<bool>,
    scroll_vertical: Option<f64>,
    scroll_horizontal: Option<f64>,
    focused: bool,
}

#[cfg(windows)]
fn read_target_state_by_runtime_id(root: isize, runtime_id: &str) -> Option<UiaElementState> {
    use windows::Win32::UI::Accessibility::*;
    let element = find_runtime_element(root, runtime_id).ok()?;
    unsafe {
        let name = element.CurrentName().ok().map(|b| b.to_string()).unwrap_or_default();
        let password = element.CurrentIsPassword().ok().is_some_and(|flag| flag.as_bool());
        let value = if password {
            String::new()
        } else {
            element
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()
                .and_then(|pattern| pattern.CurrentValue().ok())
                .map(|value| value.to_string())
                .unwrap_or_default()
        };
        let rect = element
            .CurrentBoundingRectangle()
            .ok()
            .map(|r| (r.left, r.top, r.right, r.bottom))
            .unwrap_or((0, 0, 0, 0));
        let selected = element
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            .ok()
            .and_then(|pattern| pattern.CurrentIsSelected().ok().map(|flag| flag.as_bool()));
        let toggled = element
            .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            .ok()
            .and_then(|pattern| pattern.CurrentToggleState().ok().map(|state| state != ToggleState_Off));
        let expanded = element
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .ok()
            .and_then(|pattern| pattern.CurrentExpandCollapseState().ok())
            .and_then(|state| {
                if state == ExpandCollapseState_Expanded || state == ExpandCollapseState_PartiallyExpanded {
                    Some(true)
                } else if state == ExpandCollapseState_Collapsed {
                    Some(false)
                } else {
                    None
                }
            });
        let (scroll_vertical, scroll_horizontal) = element
            .GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
            .ok()
            .map(|pattern| {
                let vertical = pattern.CurrentVerticalScrollPercent().ok().filter(|percent| percent.is_finite());
                let horizontal = pattern.CurrentHorizontalScrollPercent().ok().filter(|percent| percent.is_finite());
                (vertical, horizontal)
            })
            .unwrap_or((None, None));
        let focused = element.CurrentHasKeyboardFocus().ok().is_some_and(|flag| flag.as_bool());
        Some(UiaElementState { name, value, rect, selected, toggled, expanded, scroll_vertical, scroll_horizontal, focused })
    }
}

#[cfg(not(windows))]
fn read_target_state_by_runtime_id(_root: isize, _runtime_id: &str) -> Option<UiaElementState> {
    None
}

fn observe_signals_for(step: &Step, target: Option<&ResolvedTarget>, after_action: bool) -> StepSignals {
    // Only type steps read back focused_text; other steps inspect the target element directly and frame diff.
    let focused_value = if step.action == "type" { focused_text().unwrap_or_default() } else { String::new() };
    let mut signals = StepSignals {
        focused: focused_descriptor(),
        focused_value,
        ..Default::default()
    };
    let has_explicit_target = step.id.is_some() || step.name.is_some();
    let needs_target = has_explicit_target
        || (matches!(step.action.as_str(), "click" | "double_click" | "right_click" | "drag")
            && step.x.is_some()
            && step.y.is_some());
    if let Some(item) = listed_target_for(step) {
        signals.target_present = true;
        signals.target_ground = item.source == "ground";
        signals.target_name = Some(item.name.clone());
        signals.target_rect = Some(item.rect);
        signals.target_value = item.value.clone();
    } else if let Some(rect) = last_target_rect().filter(|_| needs_target && !has_explicit_target) {
        signals.target_rect = Some(rect);
    } else if let Some(name) = step.name.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
        signals.target_name = Some(name.to_string());
    } else if let Some(id) = step.id {
        signals.target_name = Some(format!("#{id}"));
    }
    if let Some(uia) = target.and_then(|t| t.uia.as_ref()) {
        match read_target_state_by_runtime_id(uia.root, &uia.runtime_id) {
            Some(state) => {
                signals.target_present = true;
                signals.target_name = Some(if state.name.trim().is_empty() { uia.name.clone() } else { state.name });
                signals.target_rect = Some(if has_area(state.rect) { state.rect } else { uia.rect });
                signals.target_value = state.value;
                signals.target_selected = state.selected;
                signals.target_toggled = state.toggled;
                signals.target_expanded = state.expanded;
                signals.scroll_percent = state.scroll_vertical;
                signals.scroll_horizontal_percent = state.scroll_horizontal;
                signals.target_focused = state.focused;
            }
            None if !after_action => signals.target_lost = true,
            None => {}
        }
        return signals;
    }
    if has_explicit_target && !signals.target_present && !after_action {
        signals.target_lost = true;
    }
    signals
}

/// Keys and scrolls aimed at nothing in particular (a game's arrow keys, scrolling the page) have no target to
/// check, and a key can rightly change nothing visible; they run without the before/after check.
fn verifiable_action(step: &Step) -> bool {
    let aimed = step.id.is_some() || step.name.is_some() || step.x.is_some();
    match step.action.as_str() {
        "click" | "double_click" | "right_click" | "type" | "drag" => true,
        "key" => aimed,
        _ => false,
    }
}

fn describe_verify_outcome(outcome: VerifyOutcome) -> &'static str {
    match outcome {
        VerifyOutcome::Changed => "changed",
        VerifyOutcome::NoChange => "nothing changed",
        VerifyOutcome::ChangedElsewhere => "changed_elsewhere",
        VerifyOutcome::TargetLost => "target_lost",
    }
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;
