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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawDrawOp {
    pub kind: DrawOpKind,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub w: Option<f64>,
    #[serde(default)]
    pub h: Option<f64>,
    #[serde(default)]
    pub to_x: Option<f64>,
    #[serde(default)]
    pub to_y: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub element: Option<String>,
    #[serde(default)]
    pub to_element: Option<String>,
    /// A numbered screen item the mark sits on (an arrow points at it), placed exactly by `place_on_items`.
    #[serde(default)]
    pub id: Option<usize>,
    /// The numbered item a connect line or arrow ends at.
    #[serde(default)]
    pub to_id: Option<usize>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub fill: Option<String>,
    #[serde(default)]
    pub closed: Option<bool>,
    #[serde(default)]
    pub points: Option<Vec<[f64; 2]>>,
    #[serde(default)]
    pub line_width: Option<f64>,
    #[serde(default)]
    pub delay_ms: Option<u32>,
    #[serde(default)]
    pub ttl_ms: Option<u32>,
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
    if matches!(op.kind, DrawOpKind::Connect)
        && to_element.is_none()
        && (op.to_x.is_none() || op.to_y.is_none())
    {
        return Err("Connect op requires to_element or to_x with to_y.".to_string());
    }
    let points: Vec<[f64; 2]> = op
        .points
        .unwrap_or_default()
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
        DrawOpKind::Circle | DrawOpKind::Target => (op.x - op.w * 0.5, op.y - op.h * 0.5, op.w, op.h),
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
        DrawOpKind::Circle | DrawOpKind::Target | DrawOpKind::Check | DrawOpKind::Cross => (left + width * 0.5, top + height * 0.5, width, height),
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

pub const MAX_3D_PARTS: usize = 24;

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
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Scene3dMode {
    #[default]
    Studio,
    Davinci,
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
    pub profile: Option<Vec<[f64; 2]>>,
    #[serde(default)]
    pub path: Option<Vec<[f64; 3]>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedPart3d {
    pub shape: Part3dShape,
    pub pos: [f64; 3],
    pub rot: [f64; 3],
    pub scale: [f64; 3],
    pub color: String,
    pub outline: bool,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub profile: Vec<[f64; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub path: Vec<[f64; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawLabel3d {
    pub pos: [f64; 3],
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ValidatedLabel3d {
    pub pos: [f64; 3],
    pub text: String,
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
}

fn clamp_vec3(v: [f64; 3], min: f64, max: f64, fallback: f64) -> [f64; 3] {
    [
        if v[0].is_finite() { v[0].clamp(min, max) } else { fallback },
        if v[1].is_finite() { v[1].clamp(min, max) } else { fallback },
        if v[2].is_finite() { v[2].clamp(min, max) } else { fallback },
    ]
}

/// Validate and clamp a `buddy_draw3d` scene recipe.
pub fn validate_scene_3d(raw: RawScene3d) -> Result<ValidatedScene3d, String> {
    if !raw.clear && (raw.parts.is_empty() || raw.parts.len() > MAX_3D_PARTS) {
        return Err("3D scene parts count out of range.".to_string());
    }
    let mut parts = Vec::new();
    for p in raw.parts.into_iter().take(MAX_3D_PARTS) {
        let profile: Vec<[f64; 2]> = p
            .profile
            .unwrap_or_default()
            .into_iter()
            .take(64)
            .map(|[x, y]| [
                if x.is_finite() { x.clamp(-12.0, 12.0) } else { 0.0 },
                if y.is_finite() { y.clamp(-12.0, 12.0) } else { 0.0 },
            ])
            .collect();
        let path: Vec<[f64; 3]> = p
            .path
            .unwrap_or_default()
            .into_iter()
            .take(64)
            .map(|point| clamp_vec3(point, -12.0, 12.0, 0.0))
            .collect();
        match p.shape {
            Part3dShape::Lathe if profile.len() < 2 => {
                return Err("Lathe part requires a profile of at least 2 points.".to_string());
            }
            Part3dShape::Extrude if profile.len() < 3 => {
                return Err("Extrude part requires a profile of at least 3 points.".to_string());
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
                return Err("Tube part requires at least 2 distinct path points.".to_string());
            }
            _ => {}
        }
        parts.push(ValidatedPart3d {
            shape: p.shape,
            pos: clamp_vec3(p.pos, -12.0, 12.0, 0.0),
            rot: clamp_vec3(p.rot, -std::f64::consts::TAU, std::f64::consts::TAU, 0.0),
            scale: clamp_vec3(p.scale.unwrap_or([1.0, 1.0, 1.0]), 0.05, 8.0, 1.0),
            color: sanitize_color(p.color.as_deref()),
            outline: p.outline.unwrap_or(true),
            profile,
            path,
        });
    }
    let labels = raw
        .labels
        .into_iter()
        .take(24)
        .filter_map(|label| {
            let text = sanitize_text(Some(&label.text))?;
            Some(ValidatedLabel3d {
                pos: clamp_vec3(label.pos, -12.0, 12.0, 0.0),
                text,
            })
        })
        .collect();

    Ok(ValidatedScene3d {
        clear: raw.clear,
        parts,
        labels,
        mode: raw.mode,
        x: clamp_x(raw.x, CANVAS_WIDTH * 0.5),
        y: clamp_y(raw.y, CANVAS_HEIGHT * 0.5),
        w: raw.w.filter(|n| n.is_finite() && *n > 0.0).unwrap_or(420.0).clamp(120.0, CANVAS_WIDTH),
        h: raw.h.filter(|n| n.is_finite() && *n > 0.0).unwrap_or(420.0).clamp(120.0, CANVAS_HEIGHT),
        spin_y: raw.spin_y.filter(|n| n.is_finite()).unwrap_or(0.012).clamp(-0.1, 0.1),
        title: sanitize_text(raw.title.as_deref()),
        ttl_ms: raw.ttl_ms.unwrap_or(30_000).clamp(MIN_TTL_MS, MAX_TTL_MS),
    })
}

/// Build the `companion://draw3d` event payload from a validated scene.
pub fn build_draw3d_payload(scene: &ValidatedScene3d, group_id: &str) -> Value {
    json!({
        "groupId": group_id,
        "canvasWidth": CANVAS_WIDTH,
        "canvasHeight": CANVAS_HEIGHT,
        "scene": scene,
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
}
