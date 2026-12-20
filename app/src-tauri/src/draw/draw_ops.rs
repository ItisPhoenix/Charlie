//! Validated drawing operations for `buddy_draw` (`companion://draw`).
//! Coordinates use a 1280x720 virtual canvas so Gemini Live's 720p frames
//! map 1:1 onto the companion overlay without exposing raw OS pixels.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const CANVAS_WIDTH: f64 = 1280.0;
pub const CANVAS_HEIGHT: f64 = 720.0;
pub const MAX_DRAW_OPS: usize = 16;
pub const DEFAULT_TTL_MS: u32 = 20_000;
pub const MIN_TTL_MS: u32 = 500;
pub const MAX_TTL_MS: u32 = 120_000;
pub const MAX_LABEL_CHARS: usize = 80;
pub const MAX_ELEMENT_CHARS: usize = 120;
pub const DEFAULT_COLOR: &str = "#7a2cff";
pub const MAX_DELAY_MS: u32 = 5_000;
pub const MAX_MONITOR_INDEX: u32 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrawOpKind {
    Circle,
    Arrow,
    Underline,
    Frame,
    Label,
    Path,
    Target,
    Connect,
    Check,
    Cross,
    Write,
    Clear,
    Point,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RawDrawOp {
    pub kind: DrawOpKind,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub w: Option<f64>,
    pub h: Option<f64>,
    pub to_x: Option<f64>,
    pub to_y: Option<f64>,
    pub text: Option<String>,
    pub element: Option<String>,
    pub to_element: Option<String>,
    /// A numbered screen item the mark sits on (an arrow points at it), placed exactly by `place_on_items`.
    pub id: Option<usize>,
    /// The numbered item a connect line or arrow ends at.
    pub to_id: Option<usize>,
    pub color: Option<String>,
    pub fill: Option<String>,
    pub closed: Option<bool>,
    pub points: Option<Vec<[f64; 2]>>,
    pub line_width: Option<f64>,
    pub delay_ms: Option<u32>,
    pub ttl_ms: Option<u32>,
}

#[derive(Deserialize)]
struct RawDrawOpWire {
    kind: DrawOpKind,
    #[serde(default)]
    x: Option<f64>,
    #[serde(default)]
    y: Option<f64>,
    #[serde(default)]
    w: Option<f64>,
    #[serde(default)]
    h: Option<f64>,
    #[serde(default)]
    to_x: Option<f64>,
    #[serde(default)]
    to_y: Option<f64>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    element: Option<String>,
    #[serde(default)]
    to_element: Option<String>,
    #[serde(default)]
    id: Option<usize>,
    #[serde(default)]
    to_id: Option<usize>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    fill: Option<String>,
    #[serde(default)]
    closed: Option<bool>,
    #[serde(default)]
    points: Option<Vec<[f64; 2]>>,
    #[serde(default)]
    line_width: Option<f64>,
    #[serde(default)]
    delay_ms: Option<u32>,
    #[serde(default)]
    ttl_ms: Option<u32>,
    #[serde(default)]
    monitor: Option<u32>,
}

impl<'de> Deserialize<'de> for RawDrawOp {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = RawDrawOpWire::deserialize(deserializer)?;
        if let Some(index) = wire.monitor {
            if wire.kind != DrawOpKind::Point {
                return Err(<D::Error as serde::de::Error>::custom("Only point ops take a monitor index."));
            }
            if index > MAX_MONITOR_INDEX {
                return Err(<D::Error as serde::de::Error>::custom("Point monitor index is out of range."));
            }
        }
        Ok(Self {
            kind: wire.kind,
            x: wire.x,
            y: wire.y,
            w: wire.w,
            h: wire.h,
            to_x: wire.to_x,
            to_y: wire.to_y,
            text: wire.text,
            element: wire.element,
            to_element: wire.to_element,
            id: wire.id,
            to_id: wire.to_id,
            color: wire.color,
            fill: wire.fill,
            closed: wire.closed,
            points: wire.points,
            line_width: wire.line_width,
            delay_ms: wire.delay_ms,
            ttl_ms: wire.ttl_ms,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedDrawOp {
    pub kind: DrawOpKind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub to_x: f64,
    pub to_y: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_element: Option<String>,
    pub color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default)]
    pub closed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub points: Vec<[f64; 2]>,
    pub line_width: f64,
    pub delay_ms: u32,
    pub ttl_ms: u32,
}

fn clamp_x(v: Option<f64>, default: f64) -> f64 {
    let val = v.filter(|n| n.is_finite()).unwrap_or(default);
    val.clamp(0.0, CANVAS_WIDTH)
}

fn clamp_y(v: Option<f64>, default: f64) -> f64 {
    let val = v.filter(|n| n.is_finite()).unwrap_or(default);
    val.clamp(0.0, CANVAS_HEIGHT)
}

fn sanitize_color(color: Option<&str>) -> String {
    let raw = match color.map(str::trim) {
        Some(c) if !c.is_empty() => c.to_ascii_lowercase(),
        _ => return DEFAULT_COLOR.to_string(),
    };
    if raw.len() == 7 && raw.starts_with('#') && raw.bytes().skip(1).all(|b| b.is_ascii_hexdigit()) {
        return raw;
    }
    match raw.as_str() {
        "white" => "#f1f5f9",
        "silver" | "light_gray" | "lightgray" => "#cbd5e1",
        "gray" | "grey" | "dark_gray" => "#64748b",
        "black" | "dark" => "#1e293b",
        "red" | "crimson" => "#ef4444",
        "orange" => "#f97316",
        "amber" | "gold" | "yellow" => "#f59e0b",
        "green" | "emerald" => "#22c55e",
        "cyan" | "aqua" | "teal" => "#22d3ee",
        "blue" | "sky" => "#3b82f6",
        "indigo" => "#6366f1",
        "violet" | "purple" => "#7a2cff",
        "pink" | "magenta" => "#ec4899",
        _ => DEFAULT_COLOR,
    }
    .to_string()
}

fn sanitize_text_limit(text: Option<&str>, max_chars: usize) -> Option<String> {
    let trimmed = text?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(max_chars).collect())
}

fn sanitize_text(text: Option<&str>) -> Option<String> {
    sanitize_text_limit(text, MAX_LABEL_CHARS)
}

fn sanitize_element(text: Option<&str>) -> Option<String> {
    sanitize_text_limit(text, MAX_ELEMENT_CHARS)
}

fn validate_one(op: RawDrawOp) -> Result<ValidatedDrawOp, String> {
    let ttl_ms = op
        .ttl_ms
        .unwrap_or(DEFAULT_TTL_MS)
        .clamp(MIN_TTL_MS, MAX_TTL_MS);
    let color = sanitize_color(op.color.as_deref());
    let text = sanitize_text(op.text.as_deref());
    let element = sanitize_element(op.element.as_deref());
    let to_element = sanitize_element(op.to_element.as_deref());

    if matches!(op.kind, DrawOpKind::Label | DrawOpKind::Write) && text.is_none() {
        return Err("Label and write ops require non-empty text.".to_string());
    }
    if op.kind == DrawOpKind::Point {
        if op.id == Some(0) {
            return Err("Point op item id must be positive.".to_string());
        }
        if op.x.is_some_and(|value| !value.is_finite()) || op.y.is_some_and(|value| !value.is_finite()) {
            return Err("Point coordinates must be finite numbers.".to_string());
        }
        if op.id.is_none() {
            if op.x.is_none() || op.y.is_none() {
                return Err("Point op requires an item id or both x and y.".to_string());
            }
        }
    }
    if matches!(op.kind, DrawOpKind::Connect)
        && to_element.is_none()
        && (op.to_x.is_none() || op.to_y.is_none())
    {
        return Err("Connect op requires to_element or to_x with to_y.".to_string());
    }
    let raw_points = op.points.unwrap_or_default();
    if op.kind == DrawOpKind::Path && raw_points.iter().flatten().any(|value| !value.is_finite()) {
        return Err("Path points must be finite numbers.".to_string());
    }
    let points: Vec<[f64; 2]> = raw_points
        .into_iter()
        .take(64)
        .map(|[px, py]| [clamp_x(Some(px), 0.0), clamp_y(Some(py), 0.0)])
        .collect();
    if matches!(op.kind, DrawOpKind::Path) && points.len() < 2 {
        return Err("Path op requires at least 2 points.".to_string());
    }
    let fill = op
        .fill
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(|value| sanitize_color(Some(value)));
    let closed = op.closed.unwrap_or(false);
    let line_width = op
        .line_width
        .filter(|n| n.is_finite() && *n > 0.0)
        .unwrap_or(3.25)
        .clamp(1.0, 12.0);
    let delay_ms = op.delay_ms.unwrap_or(0).min(MAX_DELAY_MS);

    let x = clamp_x(op.x, CANVAS_WIDTH * 0.5);
    let y = clamp_y(op.y, CANVAS_HEIGHT * 0.5);
    let w = op
        .w
        .filter(|n| n.is_finite() && *n > 0.0)
        .unwrap_or(96.0)
        .clamp(12.0, CANVAS_WIDTH);
    let h = op
        .h
        .filter(|n| n.is_finite() && *n > 0.0)
        .unwrap_or(44.0)
        .clamp(12.0, CANVAS_HEIGHT);
    let to_x = clamp_x(op.to_x, x);
    let to_y = clamp_y(op.to_y, y);

    Ok(ValidatedDrawOp {
        kind: op.kind,
        x,
        y,
        w,
        h,
        to_x,
        to_y,
        text,
        element,
        to_element,
        color,
        fill,
        closed,
        points,
        line_width,
        delay_ms,
        ttl_ms,
    })
}

/// Validate, clamp, and cap a batch of `buddy_draw` operations.
pub fn validate_draw_ops(raw_ops: Vec<RawDrawOp>) -> Result<Vec<ValidatedDrawOp>, String> {
    if raw_ops.is_empty() || raw_ops.len() > MAX_DRAW_OPS {
        return Err("Draw op count out of range.".to_string());
    }
    raw_ops.into_iter().map(validate_one).collect()
}

/// Lenient batch validation for model output: drops only malformed ops (and extra ops past the cap) so one bad mark never costs the rest.
pub fn validate_draw_ops_lenient(raw_ops: Vec<RawDrawOp>) -> Vec<ValidatedDrawOp> {
    raw_ops.into_iter().filter_map(|op| validate_one(op).ok()).take(MAX_DRAW_OPS).collect()
}

/// Pre-placement plausibility check for model marks: a connect op aimed at `to_id` becomes valid once items are placed.
pub fn raw_mark_is_plausible(op: &RawDrawOp) -> bool {
    if matches!(op.kind, DrawOpKind::Connect) && op.to_id.is_some() {
        return true;
    }
    validate_one(op.clone()).is_ok()
}

/// Build the `companion://draw` event payload from validated ops.
pub fn build_draw_payload(ops: &[ValidatedDrawOp], group_id: &str) -> Value {
    json!({
        "groupId": group_id,
        "canvasWidth": CANVAS_WIDTH,
        "canvasHeight": CANVAS_HEIGHT,
        "ops": ops,
    })
}

/// Map a physical-pixel rectangle `(left, top, right, bottom)` on a monitor
/// `(left, top, width, height)` into the 1280x720 virtual canvas.
pub(crate) fn physical_rect_to_canvas(
    rect: (i32, i32, i32, i32),
    monitor: (i32, i32, u32, u32),
) -> Option<(f64, f64, f64, f64)> {
    let (mx, my, mw, mh) = monitor;
    if mw == 0 || mh == 0 {
        return None;
    }
    let mx_right = mx as i64 + mw as i64;
    let my_bottom = my as i64 + mh as i64;
    let left = (rect.0 as i64).max(mx as i64);
    let top = (rect.1 as i64).max(my as i64);
    let right = (rect.2 as i64).min(mx_right);
    let bottom = (rect.3 as i64).min(my_bottom);
    if right <= left || bottom <= top {
        return None;
    }
    let paper_left = (left - mx as i64) as f64 * CANVAS_WIDTH / mw as f64;
    let paper_top = (top - my as i64) as f64 * CANVAS_HEIGHT / mh as f64;
    let paper_width = (right - left) as f64 * CANVAS_WIDTH / mw as f64;
    let paper_height = (bottom - top) as f64 * CANVAS_HEIGHT / mh as f64;
    Some((paper_left, paper_top, paper_width, paper_height))
}

/// The virtual-canvas bounding box for luma sampling.
pub(crate) fn op_canvas_box(op: &ValidatedDrawOp) -> (f64, f64, f64, f64) {
    match op.kind {
        DrawOpKind::Circle | DrawOpKind::Target | DrawOpKind::Point => (op.x - op.w * 0.5, op.y - op.h * 0.5, op.w, op.h),
        DrawOpKind::Arrow | DrawOpKind::Connect => {
            let left = op.x.min(op.to_x);
            let top = op.y.min(op.to_y);
            let right = op.x.max(op.to_x);
            let bottom = op.y.max(op.to_y);
            (left, top, (right - left).max(12.0), (bottom - top).max(12.0))
        }
        DrawOpKind::Path if !op.points.is_empty() => {
            let mut left = f64::INFINITY;
            let mut top = f64::INFINITY;
            let mut right = f64::NEG_INFINITY;
            let mut bottom = f64::NEG_INFINITY;
            for [x, y] in &op.points {
                left = left.min(*x);
                top = top.min(*y);
                right = right.max(*x);
                bottom = bottom.max(*y);
            }
            (left, top, (right - left).max(12.0), (bottom - top).max(12.0))
        }
        _ => (op.x, op.y, op.w, op.h),
    }
}

/// Where a mark sits on a canvas box: circles, targets, checks and crosses centre on it, underlines run under it, labels go just below it, the rest cover it.
fn anchor(kind: DrawOpKind, left: f64, top: f64, width: f64, height: f64) -> (f64, f64, f64, f64) {
    let (width, height) = (width.max(12.0), height.max(12.0));
    match kind {
        DrawOpKind::Circle | DrawOpKind::Target | DrawOpKind::Point | DrawOpKind::Check | DrawOpKind::Cross => (left + width * 0.5, top + height * 0.5, width, height),
        DrawOpKind::Underline => (left, top + height, width, height),
        DrawOpKind::Label => (left, top + height + 4.0, width, height),
        _ => (left, top, width, height),
    }
}

fn apply_canvas_box(op: &mut ValidatedDrawOp, left: f64, top: f64, width: f64, height: f64) {
    (op.x, op.y, op.w, op.h) = anchor(op.kind, left, top, width, height);
    op.x = op.x.clamp(0.0, CANVAS_WIDTH);
    op.y = op.y.clamp(0.0, CANVAS_HEIGHT);
    op.w = op.w.clamp(12.0, CANVAS_WIDTH);
    op.h = op.h.clamp(12.0, CANVAS_HEIGHT);
}

/// Pins marks that name numbered screen items to those items' exact boxes on the monitor's canvas. A mark naming a number
/// that is not on the list is dropped rather than drawn somewhere wrong.
pub(crate) fn place_on_items(
    ops: &mut Vec<RawDrawOp>,
    monitor: (i32, i32, u32, u32),
    rect_of: impl Fn(usize) -> Option<(i32, i32, i32, i32)>,
) {
    let canvas = |id: Option<usize>| id.map(|id| rect_of(id).and_then(|rect| physical_rect_to_canvas(rect, monitor)));
    ops.retain_mut(|op| {
        let (at, to) = (canvas(op.id.take()), canvas(op.to_id.take()));
        if matches!(at, Some(None)) || matches!(to, Some(None)) {
            return false;
        }
        let (at, to) = (at.flatten(), to.flatten());
        if let Some((left, top, width, height)) = to {
            (op.to_x, op.to_y) = (Some(left + width * 0.5), Some(top + height * 0.5));
        }
        let Some((left, top, width, height)) = at else { return true };
        match op.kind {
            DrawOpKind::Arrow if to.is_none() => {
                // Tip just left of the item, tail up and to the left (from the right near the left edge, from below near the top) unless the model gave one.
                let tip = (left - 4.0, top + height * 0.5);
                let tail_x = if tip.0 >= 130.0 { tip.0 - 120.0 } else { left + width + 120.0 };
                (op.to_x, op.to_y) = (Some(if tip.0 >= 130.0 { tip.0 } else { left + width + 4.0 }), Some(tip.1));
                // A tail the model put on the item itself would make a stub; it is replaced.
                let inside = op.x.zip(op.y).is_some_and(|(x, y)| (left..=left + width).contains(&x) && (top..=top + height).contains(&y));
                if inside || op.x.is_none() || op.y.is_none() {
                    op.x = Some(tail_x.clamp(0.0, CANVAS_WIDTH));
                    op.y = Some(if tip.1 >= 80.0 { tip.1 - 70.0 } else { tip.1 + 70.0 });
                }
            }
            DrawOpKind::Arrow | DrawOpKind::Connect => (op.x, op.y) = (Some(left + width * 0.5), Some(top + height * 0.5)),
            _ => {
                let (x, y, w, h) = anchor(op.kind, left, top, width, height);
                (op.x, op.y, op.w, op.h) = (Some(x), Some(y), Some(w), Some(h));
            }
        }
        true
    });
}

/// Snap element-targeted ops to live UIA rectangles in the selected monitor's
/// virtual canvas. Unresolved elements keep the model's coordinates.
pub fn snap_draw_ops(
    ops: &mut [ValidatedDrawOp],
    monitor: Option<(i32, i32, u32, u32)>,
    resolve: &mut dyn FnMut(&str) -> Option<(i32, i32, i32, i32)>,
) {
    let Some(monitor) = monitor else {
        return;
    };
    for op in ops.iter_mut() {
        if matches!(op.kind, DrawOpKind::Path | DrawOpKind::Clear) {
            continue;
        }
        let start = op
            .element
            .as_deref()
            .and_then(|query| resolve(query))
            .and_then(|rect| physical_rect_to_canvas(rect, monitor));
        let end = op
            .to_element
            .as_deref()
            .and_then(|query| resolve(query))
            .and_then(|rect| physical_rect_to_canvas(rect, monitor));
        if let Some((left, top, width, height)) = start {
            if matches!(op.kind, DrawOpKind::Arrow | DrawOpKind::Connect) {
                op.x = left + width * 0.5;
                op.y = top + height * 0.5;
            } else {
                apply_canvas_box(op, left, top, width, height);
            }
        }
        if let Some((left, top, width, height)) = end {
            op.to_x = (left + width * 0.5).clamp(0.0, CANVAS_WIDTH);
            op.to_y = (top + height * 0.5).clamp(0.0, CANVAS_HEIGHT);
        }
    }
}

/// Pick ink that stays visible against the sampled background luma.
pub(crate) fn ink_for_luma(luma: f64) -> &'static str {
    if luma >= 0.62 {
        "#1e293b"
    } else if luma <= 0.28 {
        "#f1f5f9"
    } else {
        DEFAULT_COLOR
    }
}

/// Override only model-default ink when a background sample is available.
pub fn apply_contrast_ink(
    ops: &mut [ValidatedDrawOp],
    sample: &dyn Fn(&ValidatedDrawOp) -> Option<f64>,
) {
    for op in ops.iter_mut() {
        if op.color != DEFAULT_COLOR {
            continue;
        }
        if let Some(luma) = sample(op) {
            let ink = ink_for_luma(luma);
            if ink != DEFAULT_COLOR {
                op.color = ink.to_string();
            }
        }
    }
}

pub const MAX_3D_PARTS: usize = 64;
pub const MAX_3D_PARENT_DEPTH: usize = 4;
pub const MAX_3D_HOLES: usize = 32;
pub const MAX_3D_OUTLINE_STEPS: usize = 256;
pub const MAX_3D_BEVEL_SEGMENTS: u32 = 6;
pub const MAX_GEAR_TEETH: u32 = 64;
pub const MIN_GEAR_TEETH: u32 = 4;
pub const MAX_3D_MAGNITUDE: f64 = 1_000_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part3dShape {
    Cylinder,
    Cone,
    Box,
    Sphere,
    Torus,
    Lathe,
    Extrude,
    Tube,
    RoundedBox,
    Capsule,
    Gear,
    Shape,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Material3d {
    Metal,
    Brushed,
    #[default]
    Plastic,
    Gloss,
    Glass,
    Rubber,
    Matte,
    Glow,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Scene3dMode {
    #[default]
    Studio,
    Davinci,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawBevel3d {
    #[serde(default)]
    pub size: Option<f64>,
    #[serde(default)]
    pub segments: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedBevel3d {
    pub size: f64,
    pub segments: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawHole3d {
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub r: Option<f64>,
    #[serde(default)]
    pub points: Option<Vec<[f64; 2]>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedHole3d {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawArc2d {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub from: f64,
    pub to: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedArc2d {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub from: f64,
    pub to: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawOutlineStep {
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub arc: Option<RawArc2d>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedOutlineStep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<ValidatedArc2d>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawPart3d {
    pub shape: Part3dShape,
    #[serde(default)]
    pub pos: [f64; 3],
    #[serde(default)]
    pub rot: [f64; 3],
    #[serde(default)]
    pub scale: Option<[f64; 3]>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub outline: Option<bool>,
    #[serde(default)]
    pub material: Option<Material3d>,
    #[serde(default)]
    pub profile: Option<Vec<[f64; 2]>>,
    #[serde(default)]
    pub path: Option<Vec<[f64; 3]>>,
    #[serde(default)]
    pub holes: Option<Vec<RawHole3d>>,
    #[serde(default)]
    pub bevel: Option<RawBevel3d>,
    #[serde(default)]
    pub depth: Option<f64>,
    #[serde(default)]
    pub radius: Option<f64>,
    #[serde(default)]
    pub teeth: Option<u32>,
    #[serde(default)]
    pub outer_radius: Option<f64>,
    #[serde(default)]
    pub inner_radius: Option<f64>,
    #[serde(default)]
    pub hole_radius: Option<f64>,
    #[serde(default)]
    pub outline2d: Option<Vec<RawOutlineStep>>,
    #[serde(default)]
    pub lathe: Option<bool>,
    #[serde(default)]
    pub parent: Option<usize>,
    #[serde(default)]
    pub subtract: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedPart3d {
    pub shape: Part3dShape,
    pub pos: [f64; 3],
    pub rot: [f64; 3],
    pub scale: [f64; 3],
    pub color: String,
    pub outline: bool,
    pub material: Material3d,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub profile: Vec<[f64; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub path: Vec<[f64; 3]>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub holes: Vec<ValidatedHole3d>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bevel: Option<ValidatedBevel3d>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub teeth: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outer_radius: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inner_radius: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hole_radius: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub outline2d: Vec<ValidatedOutlineStep>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lathe: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<usize>,
    #[serde(default)]
    pub subtract: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawLabel3d {
    #[serde(default)]
    pub pos: Option<[f64; 3]>,
    pub text: String,
    #[serde(default)]
    pub part: Option<usize>,
    #[serde(default)]
    pub say: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedLabel3d {
    pub pos: [f64; 3],
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub say: Option<String>,
}

pub const MAX_ANCHOR_ITEM_ID: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RawSceneAnchor {
    ItemId(usize),
    Item { id: usize },
    Region { x: f64, y: f64, w: f64, h: f64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SceneAnchor {
    Item { id: usize },
    Region { x: f64, y: f64, w: f64, h: f64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawScene3d {
    #[serde(default)]
    pub clear: bool,
    #[serde(default)]
    pub parts: Vec<RawPart3d>,
    #[serde(default)]
    pub labels: Vec<RawLabel3d>,
    #[serde(default)]
    pub mode: Scene3dMode,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub w: Option<f64>,
    #[serde(default)]
    pub h: Option<f64>,
    #[serde(default)]
    pub spin_y: Option<f64>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub ttl_ms: Option<u32>,
    #[serde(default)]
    pub anchor: Option<RawSceneAnchor>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedScene3d {
    pub clear: bool,
    pub parts: Vec<ValidatedPart3d>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub labels: Vec<ValidatedLabel3d>,
    pub mode: Scene3dMode,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub spin_y: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub ttl_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<SceneAnchor>,
}

fn finite_3d(value: f64, label: &str) -> Result<f64, String> {
    if !value.is_finite() {
        return Err(format!("{label} must be a finite number."));
    }
    if value.abs() > MAX_3D_MAGNITUDE {
        return Err(format!("{label} is too large."));
    }
    Ok(value)
}

fn optional_3d(value: Option<f64>, label: &str, fallback: f64) -> Result<f64, String> {
    value.map_or(Ok(fallback), |value| finite_3d(value, label))
}

fn clamp_vec3(v: [f64; 3], min: f64, max: f64, fallback: f64) -> [f64; 3] {
    [
        if v[0].is_finite() { v[0].clamp(min, max) } else { fallback },
        if v[1].is_finite() { v[1].clamp(min, max) } else { fallback },
        if v[2].is_finite() { v[2].clamp(min, max) } else { fallback },
    ]
}

fn checked_vec3(v: [f64; 3], label: &str, min: f64, max: f64) -> Result<[f64; 3], String> {
    let mut out = [0.0; 3];
    for (index, value) in v.iter().enumerate() {
        let clean = finite_3d(*value, &format!("{label}[{index}]"))?;
        out[index] = clean.clamp(min, max);
    }
    Ok(out)
}

fn checked_pair(pair: [f64; 2], label: &str) -> Result<[f64; 2], String> {
    let x = finite_3d(pair[0], &format!("{label}[0]"))?;
    let y = finite_3d(pair[1], &format!("{label}[1]"))?;
    Ok([x.clamp(-12.0, 12.0), y.clamp(-12.0, 12.0)])
}

fn validate_scene_anchor(raw: RawSceneAnchor) -> Result<SceneAnchor, String> {
    match raw {
        RawSceneAnchor::ItemId(id) | RawSceneAnchor::Item { id } => {
            if id == 0 || id > MAX_ANCHOR_ITEM_ID {
                return Err("Scene anchor item id is out of range.".to_string());
            }
            Ok(SceneAnchor::Item { id })
        }
        RawSceneAnchor::Region { x, y, w, h } => {
            for (value, name) in [(x, "x"), (y, "y"), (w, "w"), (h, "h")] {
                finite_3d(value, &format!("Scene anchor {name}"))?;
            }
            if w <= 0.0 || h <= 0.0 {
                return Err("Scene anchor region needs positive width and height.".to_string());
            }
            let left = x.clamp(0.0, CANVAS_WIDTH - 1.0);
            let top = y.clamp(0.0, CANVAS_HEIGHT - 1.0);
            Ok(SceneAnchor::Region {
                x: left,
                y: top,
                w: w.clamp(1.0, CANVAS_WIDTH - left),
                h: h.clamp(1.0, CANVAS_HEIGHT - top),
            })
        }
    }
}

/// Validate and clamp the 2D holes cut through an extrude, lathe or shape part.
fn validate_holes(raw: Vec<RawHole3d>, index: usize) -> Result<Vec<ValidatedHole3d>, String> {
    if raw.len() > MAX_3D_HOLES {
        return Err(format!("Part {index} has too many holes (max {MAX_3D_HOLES})."));
    }
    let mut holes = Vec::with_capacity(raw.len());
    for (hole_index, hole) in raw.into_iter().enumerate() {
        let label = format!("Part {index} hole {hole_index}");
        let polygon = hole.points.filter(|points| !points.is_empty());
        let circle = hole.x.is_some() || hole.y.is_some() || hole.r.is_some();
        match (polygon, circle) {
            (Some(points), false) => {
                if points.len() < 3 {
                    return Err(format!("{label} polygon needs at least 3 points."));
                }
                if points.len() > 64 {
                    return Err(format!("{label} polygon has too many points (max 64)."));
                }
                let clean: Vec<[f64; 2]> = points
                    .into_iter()
                    .enumerate()
                    .map(|(point_index, pair)| checked_pair(pair, &format!("{label} point {point_index}")))
                    .collect::<Result<_, _>>()?;
                holes.push(ValidatedHole3d { x: None, y: None, r: None, points: clean });
            }
            (None, true) => {
                let (Some(x), Some(y), Some(r)) = (hole.x, hole.y, hole.r) else {
                    return Err(format!("{label} needs a circle (x, y, r) or polygon points."));
                };
                let x = finite_3d(x, &format!("{label} x"))?.clamp(-12.0, 12.0);
                let y = finite_3d(y, &format!("{label} y"))?.clamp(-12.0, 12.0);
                let r = finite_3d(r, &format!("{label} r"))?;
                if r <= 0.0 {
                    return Err(format!("{label} radius must be positive."));
                }
                holes.push(ValidatedHole3d { x: Some(x), y: Some(y), r: Some(r.clamp(0.01, 12.0)), points: Vec::new() });
            }
            _ => return Err(format!("{label} must be a circle (x, y, r) or polygon points.")),
        }
    }
    Ok(holes)
}

fn validate_bevel(raw: RawBevel3d, index: usize) -> Result<ValidatedBevel3d, String> {
    let size = finite_3d(optional_3d(raw.size, &format!("Part {index} bevel.size"), 0.03)?, &format!("Part {index} bevel.size"))?;
    let segments = raw.segments.unwrap_or(2).clamp(1, MAX_3D_BEVEL_SEGMENTS);
    Ok(ValidatedBevel3d { size: size.clamp(0.0, 0.25), segments })
}

fn validate_outline_steps(raw: Vec<RawOutlineStep>, index: usize) -> Result<Vec<ValidatedOutlineStep>, String> {
    if raw.len() > MAX_3D_OUTLINE_STEPS {
        return Err(format!("Part {index} outline has too many points (max {MAX_3D_OUTLINE_STEPS})."));
    }
    let mut steps = Vec::with_capacity(raw.len());
    for (step_index, step) in raw.into_iter().enumerate() {
        let label = format!("Part {index} outline step {step_index}");
        if let Some(arc) = step.arc {
            let x = finite_3d(arc.x, &format!("{label} arc x"))?;
            let y = finite_3d(arc.y, &format!("{label} arc y"))?;
            let r = finite_3d(arc.r, &format!("{label} arc r"))?;
            let from = finite_3d(arc.from, &format!("{label} arc from"))?;
            let to = finite_3d(arc.to, &format!("{label} arc to"))?;
            if r <= 0.0 {
                return Err(format!("{label} arc radius must be positive."));
            }
            steps.push(ValidatedOutlineStep {
                x: None,
                y: None,
                arc: Some(ValidatedArc2d {
                    x: x.clamp(-12.0, 12.0),
                    y: y.clamp(-12.0, 12.0),
                    r: r.clamp(0.01, 12.0),
                    from: from.clamp(-std::f64::consts::TAU, std::f64::consts::TAU),
                    to: to.clamp(-std::f64::consts::TAU, std::f64::consts::TAU),
                }),
            });
        } else if let (Some(x), Some(y)) = (step.x, step.y) {
            let x = finite_3d(x, &format!("{label} x"))?.clamp(-12.0, 12.0);
            let y = finite_3d(y, &format!("{label} y"))?.clamp(-12.0, 12.0);
            steps.push(ValidatedOutlineStep { x: Some(x), y: Some(y), arc: None });
        } else {
            return Err(format!("{label} needs x and y or an arc."));
        }
    }
    Ok(steps)
}

/// Validate and clamp a `buddy_draw3d` scene recipe.
pub fn validate_scene_3d(raw: RawScene3d) -> Result<ValidatedScene3d, String> {
    if raw.parts.len() > MAX_3D_PARTS {
        return Err(format!("3D scene has too many parts (max {MAX_3D_PARTS})."));
    }
    if !raw.clear && raw.parts.is_empty() {
        return Err("3D scene needs at least one part.".to_string());
    }
    let anchor = raw.anchor.map(validate_scene_anchor).transpose()?;
    let mut parts: Vec<ValidatedPart3d> = Vec::new();
    let mut depths: Vec<usize> = Vec::new();
    let mut subtracts: Vec<bool> = Vec::new();
    for (index, p) in raw.parts.into_iter().enumerate() {
        let label = format!("Part {index}");
        let parent = match p.parent {
            Some(parent) if parent >= index => {
                return Err(format!("{label} parent must point to an earlier part."));
            }
            Some(parent) if subtracts[parent] => {
                return Err(format!("{label} parent cannot be a subtract part."));
            }
            other => other,
        };
        let depth = parent.map_or(0, |parent| depths[parent] + 1);
        if depth > MAX_3D_PARENT_DEPTH {
            return Err(format!("{label} parent depth exceeds {MAX_3D_PARENT_DEPTH}."));
        }
        let pos = checked_vec3(p.pos, &format!("{label} pos"), -12.0, 12.0)?;
        let rot = checked_vec3(p.rot, &format!("{label} rot"), -std::f64::consts::TAU, std::f64::consts::TAU)?;
        let scale = checked_vec3(p.scale.unwrap_or([1.0, 1.0, 1.0]), &format!("{label} scale"), 0.05, 8.0)?;
        let profile: Vec<[f64; 2]> = p
            .profile
            .unwrap_or_default()
            .into_iter()
            .take(64)
            .enumerate()
            .map(|(point_index, pair)| checked_pair(pair, &format!("{label} profile point {point_index}")))
            .collect::<Result<_, _>>()?;
        let path: Vec<[f64; 3]> = p
            .path
            .unwrap_or_default()
            .into_iter()
            .take(64)
            .enumerate()
            .map(|(point_index, point)| {
                let prefix = format!("{label} path point {point_index}");
                Ok([
                    finite_3d(point[0], &format!("{prefix} x"))?.clamp(-12.0, 12.0),
                    finite_3d(point[1], &format!("{prefix} y"))?.clamp(-12.0, 12.0),
                    finite_3d(point[2], &format!("{prefix} z"))?.clamp(-12.0, 12.0),
                ])
            })
            .collect::<Result<Vec<[f64; 3]>, String>>()?;
        let holes = validate_holes(p.holes.unwrap_or_default(), index)?;
        if !holes.is_empty() && !matches!(p.shape, Part3dShape::Extrude | Part3dShape::Lathe | Part3dShape::Shape) {
            return Err(format!("{label} holes are only for extrude, lathe or shape parts."));
        }
        let bevel = p.bevel.map(|bevel| validate_bevel(bevel, index)).transpose()?;
        let part_depth = p.depth.map(|value| finite_3d(value, &format!("{label} depth")).map(|clean| clean.clamp(0.05, 4.0))).transpose()?;
        let radius = p.radius.map(|value| finite_3d(value, &format!("{label} radius"))).transpose()?;
        let teeth = p.teeth;
        let outer_radius = p.outer_radius.map(|value| finite_3d(value, &format!("{label} outer_radius"))).transpose()?;
        let inner_radius = p.inner_radius.map(|value| finite_3d(value, &format!("{label} inner_radius"))).transpose()?;
        let hole_radius = p.hole_radius.map(|value| finite_3d(value, &format!("{label} hole_radius"))).transpose()?;
        let outline2d = validate_outline_steps(p.outline2d.unwrap_or_default(), index)?;
        let subtract = p.subtract.unwrap_or(false);
        let mut normalized_radius = radius.map(|value| value.clamp(0.01, 0.5));
        let mut normalized_teeth = teeth;
        let mut normalized_outer = outer_radius.map(|value| value.clamp(0.1, 4.0));
        let mut normalized_inner = inner_radius.map(|value| value.clamp(0.05, 4.0));
        let mut normalized_hole_radius = hole_radius.map(|value| value.clamp(0.01, 4.0));

        match p.shape {
            Part3dShape::Lathe if profile.len() < 2 => {
                return Err(format!("{label} lathe needs a profile of at least 2 points."));
            }
            Part3dShape::Extrude if profile.len() < 3 => {
                return Err(format!("{label} extrude needs a profile of at least 3 points."));
            }
            Part3dShape::Tube
                if path.len() < 2
                    || path.windows(2).any(|pair| {
                        pair[0] == pair[1]
                            || (pair[0][0] - pair[1][0]).abs()
                                + (pair[0][1] - pair[1][1]).abs()
                                + (pair[0][2] - pair[1][2]).abs()
                                < 1e-6
                    }) =>
            {
                return Err(format!("{label} tube needs at least 2 distinct path points."));
            }
            Part3dShape::RoundedBox => {
                normalized_radius = Some(radius.unwrap_or(0.12).clamp(0.01, 0.5));
            }
            Part3dShape::Capsule => {
                normalized_radius = Some(radius.unwrap_or(0.35).clamp(0.05, 0.5));
            }
            Part3dShape::Gear => {
                let count = teeth.unwrap_or(12);
                if !(MIN_GEAR_TEETH..=MAX_GEAR_TEETH).contains(&count) {
                    return Err(format!("{label} gear teeth must be {MIN_GEAR_TEETH} to {MAX_GEAR_TEETH}."));
                }
                normalized_teeth = Some(count);
                let outer = outer_radius.unwrap_or(0.9);
                if outer <= 0.0 {
                    return Err(format!("{label} gear outer_radius must be positive."));
                }
                let outer = outer.clamp(0.1, 4.0);
                let inner = inner_radius.unwrap_or(outer * 0.78);
                if inner <= 0.0 || inner >= outer {
                    return Err(format!("{label} gear inner_radius must be smaller than outer_radius."));
                }
                let hole = hole_radius.unwrap_or(outer * 0.28);
                if hole <= 0.0 || hole >= inner {
                    return Err(format!("{label} gear hole_radius must be smaller than inner_radius."));
                }
                normalized_outer = Some(outer);
                normalized_inner = Some(inner);
                normalized_hole_radius = Some(hole);
            }
            Part3dShape::Shape => {
                let lathed = p.lathe.unwrap_or(false);
                let minimum = if lathed { 2 } else { 3 };
                if outline2d.len() < minimum {
                    return Err(format!("{label} shape outline needs at least {minimum} entries."));
                }
            }
            _ => {}
        }
        if subtract {
            let Some(parent_index) = parent else {
                return Err(format!("{label} subtract needs a parent part."));
            };
            if !matches!(parts[parent_index].shape, Part3dShape::Extrude | Part3dShape::Lathe | Part3dShape::Shape) {
                return Err(format!("{label} subtract parent must be an extrude, lathe or shape part."));
            }
            let has_outline = match p.shape {
                Part3dShape::Extrude => profile.len() >= 3,
                Part3dShape::Shape => outline2d.len() >= 3,
                Part3dShape::Gear => normalized_teeth.is_some(),
                _ => false,
            };
            if !has_outline {
                return Err(format!("{label} subtract needs an extrude, gear or shape outline."));
            }
        }
        depths.push(depth);
        subtracts.push(subtract);
        parts.push(ValidatedPart3d {
            shape: p.shape,
            pos,
            rot,
            scale,
            color: sanitize_color(p.color.as_deref()),
            outline: p.outline.unwrap_or(true),
            material: p.material.unwrap_or_default(),
            profile,
            path,
            holes,
            bevel,
            depth: part_depth,
            radius: normalized_radius,
            teeth: normalized_teeth,
            outer_radius: normalized_outer,
            inner_radius: normalized_inner,
            hole_radius: normalized_hole_radius,
            outline2d,
            lathe: if p.shape == Part3dShape::Shape { Some(p.lathe.unwrap_or(false)) } else { None },
            parent,
            subtract,
        });
    }
    let part_count = parts.len();
    let mut labels = Vec::new();
    for (label_index, label) in raw.labels.into_iter().take(24).enumerate() {
        let prefix = format!("Label {label_index}");
        let text_clean = sanitize_text(Some(&label.text));
        let Some(text) = text_clean else { continue };
        let part = match label.part {
            Some(part) if part >= part_count => return Err(format!("{prefix} part index is out of range.")),
            other => other,
        };
        let pos_raw = label.pos.unwrap_or(if part.is_some() { [0.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] });
        let pos = checked_vec3(pos_raw, &format!("{prefix} pos"), -12.0, 12.0)?;
        let say = label.say.map(|value| value.trim().chars().take(120).collect::<String>()).filter(|value| !value.is_empty());
        labels.push(ValidatedLabel3d { pos, text, part, say });
    }

    let x_raw = raw.x.map(|value| finite_3d(value, "Scene x")).transpose()?;
    let y_raw = raw.y.map(|value| finite_3d(value, "Scene y")).transpose()?;
    let w_raw = raw.w.map(|value| finite_3d(value, "Scene w")).transpose()?;
    let h_raw = raw.h.map(|value| finite_3d(value, "Scene h")).transpose()?;
    let spin_raw = raw.spin_y.map(|value| finite_3d(value, "Scene spin_y")).transpose()?;
    let mut x = clamp_x(x_raw, CANVAS_WIDTH * 0.5);
    let mut y = clamp_y(y_raw, CANVAS_HEIGHT * 0.5);
    let mut w = w_raw.filter(|n| *n > 0.0).unwrap_or(420.0).clamp(120.0, CANVAS_WIDTH);
    let mut h = h_raw.filter(|n| *n > 0.0).unwrap_or(420.0).clamp(120.0, CANVAS_HEIGHT);
    if let Some(SceneAnchor::Region { x: rx, y: ry, w: rw, h: rh }) = &anchor {
        w = w.min(*rw).max(1.0);
        h = h.min(*rh).max(1.0);
        x = (rx + rw * 0.5).clamp(0.0, CANVAS_WIDTH);
        y = (ry + rh * 0.5).clamp(0.0, CANVAS_HEIGHT);
    }
    Ok(ValidatedScene3d {
        clear: raw.clear,
        parts,
        labels,
        mode: raw.mode,
        x,
        y,
        w,
        h,
        spin_y: spin_raw.unwrap_or(0.012).clamp(-0.1, 0.1),
        title: sanitize_text(raw.title.as_deref()),
        ttl_ms: raw.ttl_ms.unwrap_or(30_000).clamp(MIN_TTL_MS, MAX_TTL_MS),
        anchor,
    })
}

fn monitor_contains((mx, my, mw, mh): (i32, i32, u32, u32), (cx, cy): (f64, f64)) -> bool {
    cx >= f64::from(mx) && cx < f64::from(mx) + f64::from(mw) && cy >= f64::from(my) && cy < f64::from(my) + f64::from(mh)
}

/// Centers a scene on an item's box on the canvas; the scene keeps its size. Returns `None` when the box is off-monitor.
pub(crate) fn place_scene_on_item(scene: &ValidatedScene3d, rect: (i32, i32, i32, i32), monitor: (i32, i32, u32, u32)) -> Option<ValidatedScene3d> {
    let (left, top, width, height) = physical_rect_to_canvas(rect, monitor)?;
    let mut placed = scene.clone();
    placed.x = (left + width * 0.5).clamp(0.0, CANVAS_WIDTH);
    placed.y = (top + height * 0.5).clamp(0.0, CANVAS_HEIGHT);
    placed.w = placed.w.clamp(12.0, CANVAS_WIDTH);
    placed.h = placed.h.clamp(12.0, CANVAS_HEIGHT);
    Some(placed)
}

fn scene_for_payload(scene: &ValidatedScene3d) -> ValidatedScene3d {
    let Some(SceneAnchor::Item { id }) = scene.anchor else { return scene.clone() };
    let Some(rect) = crate::act::item_rect(id) else { return scene.clone() };
    let center = (f64::from(rect.0) + f64::from(rect.2) * 0.5, f64::from(rect.1) + f64::from(rect.3) * 0.5);
    let monitor = crate::companion::overlay_rects()
        .into_iter()
        .map(|(_, monitor)| monitor)
        .find(|monitor| monitor_contains(*monitor, center))
        .or_else(|| crate::platform::monitors::active_monitor_rect().filter(|monitor| monitor_contains(*monitor, center)));
    monitor.and_then(|monitor| place_scene_on_item(scene, rect, monitor)).unwrap_or_else(|| scene.clone())
}

/// Build the `companion://draw3d` event payload from a validated scene.
pub fn build_draw3d_payload(scene: &ValidatedScene3d, group_id: &str) -> Value {
    let placed = scene_for_payload(scene);
    json!({
        "groupId": group_id,
        "canvasWidth": CANVAS_WIDTH,
        "canvasHeight": CANVAS_HEIGHT,
        "scene": placed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_clamps_draw_ops() {
        let ops = validate_draw_ops(vec![RawDrawOp {
            kind: DrawOpKind::Circle,
            id: None,
            to_id: None,
            x: Some(1500.0),
            y: Some(-20.0),
            w: Some(120.0),
            h: Some(40.0),
            to_x: None,
            to_y: None,
            text: Some("  Save button  ".into()),
            element: None,
            to_element: None,
            color: Some("#22D3EE".into()),
            fill: None,
            closed: None,
            points: None,
            line_width: None,
            delay_ms: None,
            ttl_ms: Some(100),
        }])
        .expect("valid circle");

        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].x, CANVAS_WIDTH);
        assert_eq!(ops[0].y, 0.0);
        assert_eq!(ops[0].color, "#22d3ee");
        assert_eq!(ops[0].ttl_ms, MIN_TTL_MS);
        assert_eq!(ops[0].text.as_deref(), Some("Save button"));
    }

    #[test]
    fn validates_path_op_and_rejects_short_path() {
        let valid = validate_draw_ops(vec![RawDrawOp {
            kind: DrawOpKind::Path,
            id: None,
            to_id: None,
            x: None,
            y: None,
            w: None,
            h: None,
            to_x: None,
            to_y: None,
            text: None,
            element: None,
            to_element: None,
            color: Some("#7A2CFF".into()),
            fill: Some("#22D3EE".into()),
            closed: Some(true),
            points: Some(vec![[640.0, 120.0], [680.0, 220.0], [600.0, 220.0]]),
            line_width: Some(4.0),
            delay_ms: None,
            ttl_ms: None,
        }])
        .expect("valid closed path");
        assert_eq!(valid[0].points.len(), 3);
        assert!(valid[0].closed);
        assert_eq!(valid[0].fill.as_deref(), Some("#22d3ee"));

        assert!(validate_draw_ops(vec![RawDrawOp {
            kind: DrawOpKind::Path,
            id: None,
            to_id: None,
            x: None,
            y: None,
            w: None,
            h: None,
            to_x: None,
            to_y: None,
            text: None,
            element: None,
            to_element: None,
            color: None,
            fill: None,
            closed: None,
            points: Some(vec![[100.0, 100.0]]),
            line_width: None,
            delay_ms: None,
            ttl_ms: None,
        }])
        .is_err());
    }

    #[test]
    fn rejects_empty_batch_and_empty_label() {
        assert!(validate_draw_ops(vec![]).is_err());
        assert!(validate_draw_ops(vec![RawDrawOp {
            kind: DrawOpKind::Label,
            id: None,
            to_id: None,
            x: Some(100.0),
            y: Some(100.0),
            w: None,
            h: None,
            to_x: None,
            to_y: None,
            text: Some("   ".into()),
            element: None,
            to_element: None,
            color: None,
            fill: None,
            closed: None,
            points: None,
            line_width: None,
            delay_ms: None,
            ttl_ms: None,
        }])
        .is_err());
    }

    fn raw_op(value: Value) -> RawDrawOp {
        serde_json::from_value(value).expect("raw draw op")
    }

    #[test]
    fn clamps_optional_draw_delay() {
        let ops = validate_draw_ops(vec![
            raw_op(json!({"kind":"frame","delay_ms":200})),
            raw_op(json!({"kind":"frame","delay_ms":99999})),
        ])
        .expect("ops");
        assert_eq!(ops[0].delay_ms, 200);
        assert_eq!(ops[1].delay_ms, MAX_DELAY_MS);
    }

    #[test]
    fn validates_new_draw_helpers() {
        let ops = validate_draw_ops(vec![
            raw_op(json!({"kind":"target","x":100,"y":100})),
            raw_op(json!({"kind":"check","x":100,"y":100})),
            raw_op(json!({"kind":"cross","x":120,"y":100})),
            raw_op(json!({"kind":"write","x":100,"y":100,"text":"Try this"})),
            raw_op(json!({"kind":"connect","x":10,"y":10,"to_x":80,"to_y":90})),
        ])
        .expect("new helpers validate");
        assert_eq!(ops.len(), 5);
        assert!(validate_draw_ops(vec![raw_op(json!({"kind":"write","x":1,"y":2}))]).is_err());
        assert!(validate_draw_ops(vec![raw_op(json!({"kind":"connect","x":1,"y":2}))]).is_err());
    }

    #[test]
    fn lenient_validation_drops_only_bad_ops_and_caps_valid_survivors() {
        let mut ops = vec![
            raw_op(json!({"kind":"circle","x":10,"y":20})),
            raw_op(json!({"kind":"label"})),
            raw_op(json!({"kind":"path","points":[[1,2]]})),
        ];
        ops.extend((0..30).map(|i| raw_op(json!({"kind":"frame","x":i,"y":i}))));
        let kept = validate_draw_ops_lenient(ops);
        assert_eq!(kept.len(), MAX_DRAW_OPS);
        assert_eq!(kept[0].kind, DrawOpKind::Circle);
        assert!(validate_draw_ops(vec![raw_op(json!({"kind":"circle"})), raw_op(json!({"kind":"label"}))]).is_err());
        let connect = raw_op(json!({"kind":"connect","id":1,"to_id":2}));
        assert!(raw_mark_is_plausible(&connect), "connect by item id is valid before placement");
        assert!(!raw_mark_is_plausible(&raw_op(json!({"kind":"label"}))));
        assert!(raw_mark_is_plausible(&raw_op(json!({"kind":"connect","x":1,"y":2,"to_x":30,"to_y":40}))));
    }

    #[test]
    fn snaps_ops_to_uia_rects_on_canvas() {
        let mut ops = validate_draw_ops(vec![
            raw_op(json!({"kind":"frame","element":"Save"})),
            raw_op(json!({"kind":"circle","element":"Save"})),
            raw_op(json!({"kind":"connect","element":"Start","to_element":"Save"})),
            raw_op(json!({"kind":"frame","element":"Missing","x":30,"y":40,"w":50,"h":20})),
            raw_op(json!({"kind":"underline","element":"Save"})),
        ])
        .expect("ops");
        let monitor = (0, 0, 1920, 1080);
        let mut resolve = |name: &str| match name {
            "Save" => Some((960, 540, 1152, 594)),
            "Start" => Some((0, 0, 192, 108)),
            _ => None,
        };
        snap_draw_ops(&mut ops, Some(monitor), &mut resolve);
        assert_eq!((ops[0].x, ops[0].y, ops[0].w, ops[0].h), (640.0, 360.0, 128.0, 36.0));
        assert_eq!((ops[1].x, ops[1].y), (704.0, 378.0));
        assert_eq!((ops[2].x, ops[2].y, ops[2].to_x, ops[2].to_y), (64.0, 36.0, 704.0, 378.0));
        assert_eq!((ops[3].x, ops[3].y, ops[3].w, ops[3].h), (30.0, 40.0, 50.0, 20.0));
        assert_eq!((ops[4].x, ops[4].y, ops[4].w, ops[4].h), (640.0, 396.0, 128.0, 36.0));
    }

    #[test]
    fn marks_on_numbered_items_land_on_their_exact_boxes() {
        let monitor = (-1920, 0, 1920, 1080);
        let rect_of = |id: usize| match id {
            1 => Some((-1920 + 300, 150, -1920 + 600, 210)),
            2 => Some((-1920 + 30, 600, -1920 + 90, 630)),
            _ => None,
        };
        let mut ops = vec![
            raw_op(json!({ "kind": "circle", "id": 1 })),
            raw_op(json!({ "kind": "underline", "id": 1 })),
            raw_op(json!({ "kind": "arrow", "id": 1 })),
            raw_op(json!({ "kind": "arrow", "id": 2, "x": 40, "y": 410 })),
            raw_op(json!({ "kind": "connect", "id": 1, "to_id": 2 })),
            raw_op(json!({ "kind": "circle", "id": 9 })),
            raw_op(json!({ "kind": "circle", "x": 5, "y": 6 })),
        ];
        place_on_items(&mut ops, monitor, rect_of);
        assert_eq!(ops.len(), 6, "a mark on an unknown item is dropped");
        let at = |op: &RawDrawOp| (op.x.unwrap(), op.y.unwrap());
        assert_eq!((at(&ops[0]), ops[0].w, ops[0].h), ((300.0, 120.0), Some(200.0), Some(40.0)));
        assert_eq!(at(&ops[1]), (200.0, 140.0));
        assert_eq!((ops[2].to_x, ops[2].to_y, at(&ops[2])), (Some(196.0), Some(120.0), (76.0, 50.0)));
        assert!(ops[3].to_x.unwrap() > 60.0 && at(&ops[3]).0 > ops[3].to_x.unwrap(), "a tail on the item is replaced, and near the left edge it comes from the right");
        assert_eq!((at(&ops[4]), ops[4].to_x, ops[4].to_y), ((300.0, 120.0), Some(40.0), Some(410.0)));
        assert_eq!(at(&ops[5]), (5.0, 6.0));
        assert!(ops.iter().all(|op| op.id.is_none() && op.to_id.is_none()));
    }

    #[test]
    fn physical_rect_to_canvas_handles_offsets_and_clips() {
        assert_eq!(
            physical_rect_to_canvas((-960, 0, 0, 540), (-1920, 0, 1920, 1080)),
            Some((640.0, 0.0, 640.0, 360.0))
        );
        assert_eq!(physical_rect_to_canvas((0, 0, 10, 10), (100, 100, 200, 200)), None);
        assert_eq!(physical_rect_to_canvas((0, 0, 10, 10), (0, 0, 0, 100)), None);
    }

    #[test]
    fn validates_lathe_extrude_tube_labels_and_mode() {
        let scene: RawScene3d = serde_json::from_value(json!({
            "mode": "davinci",
            "labels": [{"pos":[0,1,0],"text":"Nose"}],
            "parts": [
                {"shape":"lathe","profile":[[0,0],[0.4,0],[0.3,1],[0,1.2]]},
                {"shape":"extrude","profile":[[0,0],[1,0],[1,1],[0,1]]},
                {"shape":"tube","path":[[0,0,0],[0.5,0.5,0],[1,0,0]]}
            ]
        }))
        .expect("raw scene");
        let scene = validate_scene_3d(scene).expect("scene");
        assert_eq!(scene.mode, Scene3dMode::Davinci);
        assert_eq!(scene.parts.len(), 3);
        assert_eq!(scene.labels.len(), 1);
        assert_eq!(scene.labels[0].text, "Nose");
        let bad: RawScene3d = serde_json::from_value(json!({"parts":[{"shape":"tube","path":[[0,0,0]]}]})).unwrap();
        assert!(validate_scene_3d(bad).is_err());
        let duplicate: RawScene3d = serde_json::from_value(json!({
            "parts":[{"shape":"tube","path":[[0,0,0],[0,0,0]]}]
        }))
        .unwrap();
        assert!(validate_scene_3d(duplicate).is_err());
    }

    #[test]
    fn path_contrast_box_uses_point_bounds() {
        let ops = validate_draw_ops(vec![raw_op(json!({
            "kind":"path",
            "points":[[100,50],[300,50],[300,150]],
        }))])
        .expect("path");
        assert_eq!(op_canvas_box(&ops[0]), (100.0, 50.0, 200.0, 100.0));
    }

    #[test]
    fn contrast_ink_only_changes_default_color() {
        assert_eq!(ink_for_luma(0.9), "#1e293b");
        assert_eq!(ink_for_luma(0.1), "#f1f5f9");
        assert_eq!(ink_for_luma(0.5), DEFAULT_COLOR);
        let mut ops = validate_draw_ops(vec![
            raw_op(json!({"kind":"frame","x":10,"y":10})),
            raw_op(json!({"kind":"frame","x":10,"y":10,"color":"#ef4444"})),
        ])
        .expect("ops");
        apply_contrast_ink(&mut ops, &|_| Some(0.85));
        assert_eq!(ops[0].color, "#1e293b");
        assert_eq!(ops[1].color, "#ef4444");
    }

    #[test]
    fn point_op_validates_and_clamps() {
        let ops = validate_draw_ops(vec![
            raw_op(json!({"kind":"point","id":14})),
            raw_op(json!({"kind":"point","x":2000,"y":-25,"monitor":2})),
            raw_op(json!({"kind":"point","x":-10,"y":900})),
        ])
        .expect("valid points");
        assert_eq!(ops[0].kind, DrawOpKind::Point);
        assert_eq!((ops[1].x, ops[1].y), (CANVAS_WIDTH, 0.0));
        assert_eq!((ops[2].x, ops[2].y), (0.0, CANVAS_HEIGHT));

        let monitor = (0, 0, 1920, 1080);
        let rect = (960, 540, 1152, 594);
        let mut raw = vec![raw_op(json!({"kind":"point","id":1}))];
        place_on_items(&mut raw, monitor, |id| (id == 1).then_some(rect));
        let placed = validate_draw_ops(raw).expect("placed point");
        assert_eq!((placed[0].x, placed[0].y, placed[0].w, placed[0].h), (704.0, 378.0, 128.0, 36.0));

        assert!(validate_draw_ops(vec![raw_op(json!({"kind":"point"}))]).is_err());
        assert!(validate_draw_ops(vec![raw_op(json!({"kind":"point","x":10}))]).is_err());
        assert!(validate_draw_ops(vec![raw_op(json!({"kind":"point","id":0}))]).is_err());
        let mut nan = raw_op(json!({"kind":"point","x":10,"y":10}));
        nan.x = Some(f64::NAN);
        assert!(validate_draw_ops(vec![nan]).is_err());
        let mut infinite = raw_op(json!({"kind":"point","x":10,"y":10}));
        infinite.y = Some(f64::INFINITY);
        assert!(validate_draw_ops(vec![infinite]).is_err());
        assert!(serde_json::from_value::<RawDrawOp>(json!({"kind":"point","x":1,"y":2,"monitor":MAX_MONITOR_INDEX + 1})).is_err());
        assert!(serde_json::from_value::<RawDrawOp>(json!({"kind":"point","x":1,"y":2,"monitor":-1})).is_err());
        assert!(serde_json::from_value::<RawDrawOp>(json!({"kind":"circle","x":1,"y":2,"monitor":0})).is_err());
        assert!(raw_mark_is_plausible(&raw_op(json!({"kind":"point","id":3}))));
        assert!(!raw_mark_is_plausible(&raw_op(json!({"kind":"point"}))));
    }

    #[test]
    fn scene_anchor_validates_and_places() {
        let raw: RawScene3d = serde_json::from_value(json!({"parts":[{"shape":"box"}],"anchor":14})).unwrap();
        let scene = validate_scene_3d(raw).unwrap();
        assert_eq!(scene.anchor, Some(SceneAnchor::Item { id: 14 }));
        let placed = place_scene_on_item(&scene, (960, 540, 1152, 594), (0, 0, 1920, 1080)).expect("placed on item");
        assert_eq!((placed.x, placed.y), (704.0, 378.0));
        assert_eq!((placed.w, placed.h), (scene.w, scene.h));
        let payload = build_draw3d_payload(&scene, "g");
        assert_eq!(payload["scene"]["anchor"]["kind"], "item");
        assert_eq!(payload["scene"]["anchor"]["id"], 14);

        let region: RawScene3d = serde_json::from_value(json!({
            "parts":[{"shape":"box"}],"w":500,"h":400,"anchor":{"x":100,"y":80,"w":300,"h":200}
        }))
        .unwrap();
        let scene = validate_scene_3d(region).unwrap();
        assert_eq!(scene.anchor, Some(SceneAnchor::Region { x: 100.0, y: 80.0, w: 300.0, h: 200.0 }));
        assert_eq!((scene.x, scene.y, scene.w, scene.h), (250.0, 180.0, 300.0, 200.0));

        let huge: RawScene3d = serde_json::from_value(json!({
            "parts":[{"shape":"box"}],"anchor":{"x":-50,"y":700,"w":5000,"h":5000}
        }))
        .unwrap();
        let scene = validate_scene_3d(huge).unwrap();
        assert_eq!(scene.anchor, Some(SceneAnchor::Region { x: 0.0, y: 700.0, w: 1280.0, h: 20.0 }));
        assert_eq!((scene.x, scene.y, scene.w, scene.h), (640.0, 710.0, 420.0, 20.0));

        for bad in [
            json!({"parts":[{"shape":"box"}],"anchor":0}),
            json!({"parts":[{"shape":"box"}],"anchor":{"x":0,"y":0,"w":0,"h":10}}),
        ] {
            let raw: RawScene3d = serde_json::from_value(bad).unwrap();
            assert!(validate_scene_3d(raw).is_err());
        }
        let raw = RawScene3d {
            clear: false,
            parts: vec![RawPart3d {
                shape: Part3dShape::Box,
                pos: [0.0; 3],
                rot: [0.0; 3],
                scale: None,
                color: None,
                outline: None,
                material: None,
                profile: None,
                path: None,
                holes: None,
                bevel: None,
                depth: None,
                radius: None,
                teeth: None,
                outer_radius: None,
                inner_radius: None,
                hole_radius: None,
                outline2d: None,
                lathe: None,
                parent: None,
                subtract: None,
            }],
            labels: Vec::new(),
            mode: Scene3dMode::Studio,
            x: None,
            y: None,
            w: None,
            h: None,
            spin_y: None,
            title: None,
            ttl_ms: None,
            anchor: Some(RawSceneAnchor::Region { x: f64::NAN, y: 0.0, w: 10.0, h: 10.0 }),
        };
        assert!(validate_scene_3d(raw).is_err());
    }

    fn scene_json(value: Value) -> Result<ValidatedScene3d, String> {
        let raw: RawScene3d = serde_json::from_value(value).map_err(|error| error.to_string())?;
        validate_scene_3d(raw)
    }

    #[test]
    fn validates_new_shapes_materials_holes_bevel_and_bounds() {
        let scene = scene_json(json!({
            "parts": [
                {"shape": "extrude", "profile": [[-1,-1],[1,-1],[1,1],[-1,1]], "depth": 0.6, "material": "metal",
                 "holes": [{"x": 0, "y": 0, "r": 0.3}, {"points": [[-0.2,-0.2],[0.2,-0.2],[0.2,0.2]]}],
                 "bevel": {"size": 0.05, "segments": 9}},
                {"shape": "lathe", "profile": [[0,0],[0.5,0],[0.5,1],[0,1]], "holes": [{"x": 0.25, "y": 0.5, "r": 0.1}]},
                {"shape": "rounded_box", "radius": 0.2, "material": "gloss"},
                {"shape": "capsule", "material": "glass"},
                {"shape": "gear", "teeth": 16, "outer_radius": 1.0, "inner_radius": 0.75, "hole_radius": 0.25, "material": "brushed"},
                {"shape": "shape", "outline2d": [{"x": 0, "y": 0}, {"arc": {"x": 0.5, "y": 0.5, "r": 0.5, "from": 0, "to": 3.14}}, {"x": 1, "y": 0}], "depth": 0.4, "material": "glow"},
                {"shape": "shape", "lathe": true, "outline2d": [{"x": 0, "y": 0}, {"x": 0.4, "y": 1}], "material": "rubber"}
            ],
            "labels": [{"part": 4, "text": "Gear", "say": "this gear"}, {"pos": [0, 1, 0], "text": "Top"}]
        }))
        .expect("valid scene");
        assert_eq!(scene.parts.len(), 7);
        assert_eq!(scene.parts[0].material, Material3d::Metal);
        assert_eq!(scene.parts[0].holes.len(), 2);
        assert_eq!(scene.parts[0].bevel.as_ref().map(|b| b.segments), Some(MAX_3D_BEVEL_SEGMENTS));
        assert_eq!(scene.parts[0].depth, Some(0.6));
        assert_eq!(scene.parts[1].holes.len(), 1);
        assert_eq!(scene.parts[2].radius, Some(0.2));
        assert_eq!(scene.parts[3].radius, Some(0.35));
        assert_eq!(scene.parts[4].teeth, Some(16));
        assert_eq!(scene.parts[4].outer_radius, Some(1.0));
        assert_eq!(scene.parts[5].material, Material3d::Glow);
        assert_eq!(scene.parts[6].lathe, Some(true));
        assert_eq!(scene.labels[0].part, Some(4));
        assert_eq!(scene.labels[0].say.as_deref(), Some("this gear"));

        for bad in [
            json!({"parts": [{"shape": "extrude", "profile": [[0,0],[1,0],[1,1]], "holes": (0..33).map(|_| json!({"x": 0, "y": 0, "r": 0.1})).collect::<Vec<_>>()}]}),
            json!({"parts": [{"shape": "gear", "teeth": 3}]}),
            json!({"parts": [{"shape": "gear", "teeth": 65}]}),
            json!({"parts": [{"shape": "gear", "teeth": 12, "inner_radius": 1.0, "outer_radius": 1.0}]}),
            json!({"parts": [{"shape": "box", "holes": [{"x": 0, "y": 0, "r": 0.2}]}]}),
            json!({"parts": [{"shape": "extrude", "profile": [[0,0],[1,0],[1,1]], "holes": [{"r": 0.2}]}]}),
            json!({"parts": [{"shape": "extrude", "profile": [[0,0],[1,0],[1,1]], "holes": [{"points": [[0,0],[1,1]]}]}]}),
            json!({"parts": [{"shape": "shape", "outline2d": [{"x": 0, "y": 0}, {"x": 1, "y": 0}]}]}),
            json!({"parts": [{"shape": "box", "material": "chrome"}]}),
        ] {
            assert!(scene_json(bad.clone()).is_err(), "expected rejection: {bad}");
        }
        let too_many: Vec<Value> = (0..65).map(|_| json!({"shape": "box"})).collect();
        assert!(scene_json(json!({"parts": too_many})).is_err());
        let too_many_points: Vec<Value> = (0..257).map(|i| json!({"x": i as f64 * 0.01, "y": 0.0})).collect();
        assert!(scene_json(json!({"parts": [{"shape": "shape", "outline2d": too_many_points}]})).is_err());
    }

    #[test]
    fn validates_parents_subtract_and_rejects_nan_and_huge_numbers() {
        let scene = scene_json(json!({
            "parts": [
                {"shape": "extrude", "profile": [[-1,-1],[1,-1],[1,1],[-1,1]], "depth": 0.5},
                {"shape": "extrude", "profile": [[-0.3,-0.3],[0.3,-0.3],[0.3,0.3],[-0.3,0.3]], "parent": 0, "subtract": true},
                {"shape": "box", "pos": [0, 1, 0], "parent": 0},
                {"shape": "box", "parent": 2},
                {"shape": "box", "parent": 3},
                {"shape": "box", "parent": 4}
            ]
        }))
        .expect("nested parts within depth 4");
        assert_eq!(scene.parts[1].parent, Some(0));
        assert!(scene.parts[1].subtract);
        assert_eq!(scene.parts[5].parent, Some(4));

        let rejects = [
            (json!({"parts": [{"shape": "box", "parent": 0}]}), "self parent"),
            (json!({"parts": [{"shape": "box", "parent": 1}, {"shape": "box"}]}), "forward parent"),
            (json!({"parts": [{"shape": "box"},{"shape": "box","parent":0},{"shape": "box","parent":1},{"shape": "box","parent":2},{"shape": "box","parent":3},{"shape": "box","parent":4}]}), "too deep"),
            (json!({"parts": [{"shape": "box", "subtract": true}]}), "subtract needs parent"),
            (json!({"parts": [{"shape": "box"},{"shape": "extrude","profile":[[0,0],[1,0],[1,1]],"parent":0,"subtract":true}]}), "subtract parent shape"),
            (json!({"parts": [{"shape": "extrude","profile":[[0,0],[1,0],[1,1]]},{"shape": "box","parent":0,"subtract":true}]}), "subtract needs outline"),
        ];
        for (bad, why) in rejects {
            let error = scene_json(bad).expect_err(why);
            assert!(!error.is_empty() && error.len() < 120, "{why}: {error}");
        }
        let mut nan = RawScene3d {
            clear: false,
            parts: vec![serde_json::from_value(json!({"shape": "box"})).unwrap()],
            labels: Vec::new(),
            mode: Scene3dMode::Studio,
            x: Some(f64::NAN),
            y: None,
            w: None,
            h: None,
            spin_y: None,
            title: None,
            ttl_ms: None,
            anchor: None,
        };
        assert!(validate_scene_3d(nan.clone()).is_err());
        nan.x = Some(f64::INFINITY);
        assert!(validate_scene_3d(nan.clone()).is_err());
        nan.x = Some(MAX_3D_MAGNITUDE + 1.0);
        assert!(validate_scene_3d(nan.clone()).is_err());
        nan.x = None;
        nan.parts[0].pos = [f64::NAN, 0.0, 0.0];
        assert!(validate_scene_3d(nan.clone()).is_err());
        nan.parts[0].pos = [MAX_3D_MAGNITUDE * 2.0, 0.0, 0.0];
        assert!(validate_scene_3d(nan.clone()).is_err());
        nan.parts[0].pos = [0.0; 3];
        nan.parts[0].outline2d = Some(vec![RawOutlineStep { x: None, y: None, arc: Some(RawArc2d { x: f64::NAN, y: 0.0, r: 1.0, from: 0.0, to: 1.0 }) }]);
        assert!(validate_scene_3d(nan.clone()).is_err());
        let raw_shape: RawScene3d = serde_json::from_value(json!({"parts":[{"shape":"shape","outline2d":[{"x":0,"y":0},{"x":1,"y":0},{"x":1,"y":1}]}]})).unwrap();
        assert!(validate_scene_3d(raw_shape).is_ok());
        assert!(validate_scene_3d(serde_json::from_value::<RawScene3d>(json!({"parts":[{"shape":"box"}],"labels":[{"part":2,"text":"Bad"}]})).unwrap()).is_err());
        let good_label: RawScene3d = serde_json::from_value(json!({"parts":[{"shape":"box"}],"labels":[{"part":0,"text":"Ok","say":"this box"}]})).unwrap();
        assert_eq!(validate_scene_3d(good_label).unwrap().labels[0].say.as_deref(), Some("this box"));
    }

    #[test]
    fn draw_and_scene_validators_fuzz_bounds_types_and_unicode() {
        let mut op = raw_op(json!({"kind": "label", "text": "  é  ", "element": "  Button  "}));
        op.x = Some(f64::NAN);
        op.y = Some(f64::INFINITY);
        op.w = Some(-5.0);
        op.h = Some(f64::NAN);
        op.to_x = Some(1e300);
        op.to_y = Some(-1e300);
        op.color = Some("#ABCDEF".into());
        op.fill = Some("not-a-color".into());
        op.line_width = Some(f64::NAN);
        op.ttl_ms = Some(999_999);
        op.delay_ms = Some(u32::MAX);
        let clean = validate_draw_ops(vec![op.clone()]).unwrap().remove(0);
        assert_eq!((clean.x, clean.y), (CANVAS_WIDTH * 0.5, CANVAS_HEIGHT * 0.5));
        assert_eq!((clean.w, clean.h), (96.0, 44.0));
        assert_eq!((clean.to_x, clean.to_y), (CANVAS_WIDTH, 0.0));
        assert_eq!(clean.color, "#abcdef");
        assert_eq!(clean.fill.as_deref(), Some(DEFAULT_COLOR));
        assert_eq!(clean.line_width, 3.25);
        assert_eq!(clean.ttl_ms, MAX_TTL_MS);
        assert_eq!(clean.delay_ms, MAX_DELAY_MS);
        assert_eq!(clean.text.as_deref(), Some("é"));
        assert_eq!(clean.element.as_deref(), Some("Button"));
        op.line_width = Some(0.2);
        op.w = Some(9999.0);
        op.ttl_ms = Some(1);
        let clamped = validate_draw_ops(vec![op.clone()]).unwrap().remove(0);
        assert_eq!((clamped.line_width, clamped.w, clamped.ttl_ms), (1.0, CANVAS_WIDTH, MIN_TTL_MS));
        let mut unicode = op.clone();
        unicode.text = Some("é".repeat(100));
        unicode.element = Some("é".repeat(200));
        let clean = validate_draw_ops(vec![unicode]).unwrap().remove(0);
        assert_eq!(clean.text.as_deref().unwrap().chars().count(), MAX_LABEL_CHARS);
        assert_eq!(clean.element.as_deref().unwrap().chars().count(), MAX_ELEMENT_CHARS);
        assert!(validate_draw_ops(vec![op.clone(); MAX_DRAW_OPS + 1]).is_err());
        assert_eq!(validate_draw_ops_lenient(vec![op; MAX_DRAW_OPS + 3]).len(), MAX_DRAW_OPS);

        let mut point_nan = raw_op(json!({"kind": "point", "x": 1, "y": 2}));
        point_nan.x = Some(f64::NAN);
        assert!(validate_draw_ops(vec![point_nan]).is_err());
        let mut bad_path = raw_op(json!({"kind": "path", "points": [[0, 0], [1, 1]]}));
        bad_path.points = Some(vec![[0.0, 0.0], [f64::NAN, 1.0]]);
        assert!(validate_draw_ops(vec![bad_path]).is_err());
        let wire: Result<RawDrawOp, _> = serde_json::from_value(json!({"kind": "circle", "monitor": 0}));
        assert!(wire.is_err());
        assert!(serde_json::from_value::<RawDrawOp>(json!({"kind": "point", "x": 1, "y": 1, "monitor": 16})).is_err());
        assert!(serde_json::from_value::<RawDrawOp>(json!({"kind": "point", "x": 1, "y": 1, "monitor": 15})).is_ok());

        let ok = scene_json(json!({"clear": true, "parts": []})).expect("clear-only scene");
        assert!(ok.parts.is_empty());
        let scene = scene_json(json!({
            "parts": [
                {"shape": "rounded_box", "radius": 99.0, "bevel": {"size": 9.0, "segments": 99}},
                {"shape": "capsule", "radius": -1.0},
                {"shape": "extrude", "profile": [[0, 0], [1, 0], [1, 1]],
                 "holes": [{"points": [[0, 0], [1, 0], [1, 1]]}]},
                {"shape": "shape", "outline2d": [{"x": 0, "y": 0}, {"arc": {"x": 0, "y": 0, "r": 0.5, "from": -99.0, "to": 99.0}}, {"x": 1, "y": 0}]}
            ],
            "labels": (0..30).map(|i| json!({"text": format!("L{i}"), "part": 0, "say": "é".repeat(300)})).collect::<Vec<_>>(),
            "title": "é".repeat(100),
            "x": 999999.0,
            "y": -1.0,
            "w": 1.0,
            "h": 9999.0,
            "spin_y": 999.0,
            "ttl_ms": 1,
            "anchor": 10000
        }))
        .expect("bounded scene");
        assert_eq!(scene.parts[0].radius, Some(0.5));
        assert_eq!(scene.parts[0].bevel.as_ref().map(|b| b.segments), Some(MAX_3D_BEVEL_SEGMENTS));
        assert_eq!(scene.parts[0].bevel.as_ref().map(|b| b.size), Some(0.25));
        assert_eq!(scene.parts[1].radius, Some(0.05));
        assert_eq!(scene.parts[3].outline2d[1].arc.as_ref().map(|arc| arc.to), Some(std::f64::consts::TAU));
        assert_eq!(scene.labels.len(), 24, "labels are capped");
        assert_eq!(scene.labels[0].say.as_ref().unwrap().chars().count(), 120);
        assert_eq!(scene.title.as_ref().unwrap().chars().count(), MAX_LABEL_CHARS);
        assert_eq!((scene.x, scene.y, scene.w, scene.h), (CANVAS_WIDTH, 0.0, 120.0, 720.0));
        assert_eq!(scene.spin_y, 0.1);
        assert_eq!(scene.ttl_ms, MIN_TTL_MS);
        assert_eq!(scene.anchor, Some(SceneAnchor::Item { id: 10000 }));

        for bad in [
            json!({"parts": [{"shape": "box"}], "anchor": 0}),
            json!({"parts": [{"shape": "box"}], "anchor": 10001}),
            json!({"parts": [{"shape": "box"}], "labels": [{"text": "x", "part": 1}]}),
            json!({"parts": [{"shape": "extrude", "profile": [[0, 0], [1, 0], [1, 1]], "holes": [{"points": (0..65).map(|i| json!([i as f64 * 0.01, 0.0])).collect::<Vec<_>>()}]}]}),
            json!({"parts": [{"shape": "shape", "outline2d": [{"x": 0, "y": 0}, {"arc": {"x": 0, "y": 0, "r": 0.0, "from": 0, "to": 1}}, {"x": 1, "y": 0}]}]}),
        ] {
            assert!(scene_json(bad.clone()).is_err(), "expected rejection: {bad}");
        }
        let mut hollow = RawScene3d { clear: false, parts: vec![serde_json::from_value(json!({"shape": "extrude", "profile": [[0,0],[1,0],[1,1]]})).unwrap()], labels: vec![], mode: Scene3dMode::Studio, x: None, y: None, w: None, h: None, spin_y: None, title: None, ttl_ms: None, anchor: None };
        hollow.parts[0].bevel = Some(RawBevel3d { size: Some(f64::NAN), segments: None });
        assert!(validate_scene_3d(hollow.clone()).is_err());
        hollow.parts[0].bevel = None;
        hollow.parts[0].profile = Some(vec![[0.0, 0.0]; 200]);
        assert_eq!(validate_scene_3d(hollow).unwrap().parts[0].profile.len(), 64);
    }

    #[test]
    fn no_mark_emitted_on_hands_on_click() {
        let line = crate::brain::parse_line(r#"{"say":"Clicking Save.","act":[{"action":"click","name":"Save"}]}"#).expect("click line");
        assert!(line.draw.is_empty());
        assert_eq!(line.act.len(), 1);
        let step: crate::act::Step = serde_json::from_value(line.act[0].clone()).expect("click step");
        assert_eq!(step.action, "click");
        assert_eq!(step.name.as_deref(), Some("Save"));
        assert!(line.scene.is_empty());
        assert!(crate::brain::draw_payload(line.draw.clone(), "click").is_none());
    }

    #[test]
    fn show_me_request_does_not_act() {
        for phrase in [
            "show me where Save is",
            "where is Save",
            "show me how to save a file",
            "point at Save",
            "can you show me the Save button",
        ] {
            assert!(crate::local_command::parse_command(phrase).is_none(), "{phrase}");
        }
        let line = crate::brain::parse_line(r#"{"say":"Save is here.","draw":[{"kind":"point","id":14}]}"#).expect("show-me line");
        assert!(line.act.is_empty());
        assert_eq!(line.draw.len(), 1);
        assert_eq!(line.draw[0].kind, DrawOpKind::Point);
    }

    #[test]
    fn prompts_draw_only_on_ask() {
        let brain = format!("{}\n\n{}", include_str!("../brain/prompt_core.md"), include_str!("../brain/prompt.md"));
        let brain_adapter = include_str!("../brain/prompt.md");
        let live_adapter = include_str!("../live/prompt.md");
        let live = crate::live::PROMPT;
        let rules = [
            "Draw or point only when the user asks to see, find, point at, circle, explain or draw something; otherwise answer in words without marks.",
            "A \"show me\", \"where is\" or \"how do I\" request is answered by pointing or drawing at the target with a short explanation; do not click, type or call act for it.",
        ];
        for rule in rules {
            assert!(brain.contains(rule), "brain prompt missing rule: {rule}");
            assert!(live.contains(rule), "live prompt missing rule: {rule}");
            assert!(brain_adapter.contains(rule));
            assert!(live_adapter.contains(rule));
        }
    }
}
