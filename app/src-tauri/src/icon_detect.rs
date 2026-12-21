//! Optional local icon detector (YOLOv8, single icon class) for
//! the fast lane. The model is gitignored and provisioned locally; when it is
//! absent or fails to load every entry point returns `Err` so callers degrade
//! to UIA/OCR and never block an auto-click on this tier.
//!
//! Model: `app/voice/models/omniparser-icon-detect/onnx/model.onnx` under the
//! workspace root (the same root `voice.rs` resolves speech models from), or
//! `$CHARLIE_OMNIPARSER_MODEL` (a model file, a directory containing
//! `onnx/model.onnx`, or a directory containing `model.onnx`). Input `images`
//! f32 `[1,3,H,W]`; output `output0` f32 `[1,5,N]` = cx, cy, w, h, confidence
//! per anchor. Preprocessing matches the shipped `preprocessor_config.json`
//! (longest edge 640, rescale /255, no normalize); the divisor is rounded up
//! from the configured 16 to 32 so both dims are YOLO-stride multiples, with
//! zero padding on the right/bottom only (no centering offset to invert).

use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Mutex;

/// SHA-256 of the provisioned fp32 `model.onnx` (optional gitignored model,
/// pinned like the speech assets; a mismatch refuses the detector).
pub(crate) const MODEL_SHA256: &str =
    "199626646b896fc40be49f30185f8c03a7ad066c24cb9ab73c17d0c6f3521f2c";

pub(crate) const CONFIDENCE_THRESHOLD: f32 = 0.25;
pub(crate) const NMS_IOU_THRESHOLD: f32 = 0.45;
pub(crate) const MAX_BOXES: usize = 64;

const LONGEST_EDGE: u32 = 640;
const PAD_DIVISOR: u32 = 32;
const MODEL_ENV: &str = "CHARLIE_OMNIPARSER_MODEL";

/// A detected icon in physical screen pixels `(left, top, right, bottom)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct IconBox {
    pub rect: (i32, i32, i32, i32),
    pub confidence: f32,
}

// ---------------------------------------------------------------------------
// Model path / availability
// ---------------------------------------------------------------------------

fn resolve_override_path(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|ext| ext == "onnx") {
        return path;
    }
    let nested = path.join("onnx").join("model.onnx");
    if nested.is_file() {
        return nested;
    }
    let flat = path.join("model.onnx");
    if flat.is_file() {
        return flat;
    }
    nested
}

pub(crate) fn model_path() -> PathBuf {
    if let Some(override_path) = std::env::var_os(MODEL_ENV).filter(|v| !v.is_empty()) {
        return resolve_override_path(PathBuf::from(override_path));
    }
    crate::downloads::models_root()
        .join("omniparser-icon-detect")
        .join("onnx")
        .join("model.onnx")
}

/// True when the model file exists (and is non-empty) and no earlier load
/// attempt in this process has failed. A failed load is cached: `detect_*`
/// keeps returning that error instead of retrying the load on every call.
pub(crate) fn available() -> bool {
    let path = model_path();
    path.is_file()
        && std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 0)
        && !matches!(
            &*crate::lock_recovering(&STATE),
            State::Failed(_)
        )
}

// ---------------------------------------------------------------------------
// Session (loaded once; inference serialized under the state lock)
// ---------------------------------------------------------------------------

struct Detector {
    // Kept alive for the session's lifetime; ort allows one environment per
    // process, built by `ort_environment` below.
    _env: ort::environment::Environment,
    session: ort::session::Session,
}

enum State {
    Unloaded,
    Ready(Detector, std::time::Instant),
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Unloaded);

/// Drops the cached icon-detector session if it has been unused for at least `max_idle`.
pub(crate) fn unload_idle(max_idle: std::time::Duration) -> bool {
    let Ok(mut guard) = STATE.try_lock() else { return false };
    let expired = matches!(&*guard, State::Ready(_, last_used) if last_used.elapsed() >= max_idle);
    if expired {
        *guard = State::Unloaded;
        return true;
    }
    false
}

fn load_detector(env: ort::environment::Environment) -> Result<Detector, String> {
    let path = model_path();
    if !path.is_file() {
        return Err(format!(
            "icon detector model not found at {}",
            path.display()
        ));
    }
    let bytes = std::fs::read(&path)
        .map_err(|error| format!("icon detector model read failed at {}: {error}", path.display()))?;
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != MODEL_SHA256 {
        return Err(format!(
            "icon detector model SHA-256 mismatch at {}: got {actual}, expected {MODEL_SHA256}",
            path.display()
        ));
    }
    let session = crate::voice::ort_session_optimized(&env, &path, "icon detector")?;
    Ok(Detector { _env: env, session })
}

fn with_detector<T>(
    run: impl FnOnce(&mut Detector) -> Result<T, String>,
) -> Result<T, String> {
    {
        let mut guard = crate::lock_recovering(&STATE);
        match &mut *guard {
            State::Ready(detector, last_used) => {
                *last_used = std::time::Instant::now();
                return run(detector);
            }
            State::Failed(error) => return Err(error.clone()),
            State::Unloaded => {}
        }
    }
    // Environment acquisition happens outside STATE: an environment error
    // (e.g. a transient runtime race) must not latch the detector as failed.
    let env = crate::downloads::ort_environment()?;
    let mut guard = crate::lock_recovering(&STATE);
    match &mut *guard {
        State::Ready(detector, last_used) => {
            *last_used = std::time::Instant::now();
            run(detector)
        }
        State::Failed(error) => Err(error.clone()),
        State::Unloaded => match load_detector(env) {
            Ok(detector) => {
                *guard = State::Ready(detector, std::time::Instant::now());
                match &mut *guard {
                    State::Ready(detector, last_used) => {
                        *last_used = std::time::Instant::now();
                        run(detector)
                    }
                    State::Failed(error) => Err(error.clone()),
                    State::Unloaded => Err("icon detector state inconsistent".into()),
                }
            }
            Err(error) => {
                *guard = State::Failed(error.clone());
                Err(error)
            }
        },
    }
}

impl Detector {
    fn predict(
        &mut self,
        input: Vec<f32>,
        padded_width: u32,
        padded_height: u32,
        scale: f64,
        orig_width: u32,
        orig_height: u32,
    ) -> Result<Vec<IconBox>, String> {
        let tensor = ort::value::Tensor::from_array((
            [1usize, 3usize, padded_height as usize, padded_width as usize],
            input,
        ))
        .map_err(|error| format!("icon detector input failed: {error}"))?;
        let outputs = self
            .session
            .run(ort::inputs! { "images" => tensor })
            .map_err(|error| format!("icon detector inference failed: {error}"))?;
        if !outputs
            .iter()
            .any(|(name, _)| name == "output0")
        {
            return Err("icon detector output missing output0".into());
        }
        let (shape, data) = outputs["output0"]
            .try_extract_tensor::<f32>()
            .map_err(|error| format!("icon detector output failed: {error}"))?;
        parse_output(shape, data, scale, orig_width, orig_height)
    }
}

// ---------------------------------------------------------------------------
// Preprocessing (pure)
// ---------------------------------------------------------------------------

fn valid_bgra(bgra: &[u8], width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .is_some_and(|needed| bgra.len() >= needed)
}

/// Longest edge resized to 640 (upscaling small frames too, matching the
/// model preprocessor), aspect preserved, each side at least 1px.
fn resize_dims(width: u32, height: u32) -> (u32, u32, f64) {
    let longest = f64::from(width.max(height));
    let scale = f64::from(LONGEST_EDGE) / longest;
    let side = |value: u32| ((f64::from(value) * scale).round() as u32).clamp(1, LONGEST_EDGE);
    (side(width), side(height), scale)
}

/// Round each side up to a multiple of `PAD_DIVISOR` (at least one multiple).
fn padded_dims(width: u32, height: u32) -> (u32, u32) {
    let pad = |value: u32| {
        ((value + PAD_DIVISOR - 1) / PAD_DIVISOR * PAD_DIVISOR).max(PAD_DIVISOR)
    };
    (pad(width), pad(height))
}

/// Area-average resize BGRA -> RGB (B/R swapped), mirroring the span logic in
/// `ocr.rs`; the span clamp also makes upscaling degenerate to nearest.
fn resize_bgra_to_rgb(
    bgra: &[u8],
    width: u32,
    height: u32,
    out_width: u32,
    out_height: u32,
) -> Option<Vec<u8>> {
    if out_width == 0
        || out_height == 0
        || !valid_bgra(bgra, width, height)
    {
        return None;
    }
    let span = |i: u32, limit: u32, scale: f64| {
        let start = ((i as f64 * scale) as u32).min(limit - 1);
        let end = (((i as f64 + 1.0) * scale) as u32).clamp(start + 1, limit);
        start..end
    };
    let scale_x = width as f64 / out_width as f64;
    let scale_y = height as f64 / out_height as f64;
    let mut out = vec![0u8; (out_width as usize) * (out_height as usize) * 3];
    for y in 0..out_height {
        let rows = span(y, height, scale_y);
        for x in 0..out_width {
            let (mut sum, mut count) = ([0u64; 3], 0u64);
            for sy in rows.clone() {
                let row_start = (sy as usize) * (width as usize) * 4;
                for sx in span(x, width, scale_x) {
                    let i = row_start + (sx as usize) * 4;
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += u64::from(bgra[i + channel]);
                    }
                    count += 1;
                }
            }
            let o = ((y * out_width + x) * 3) as usize;
            out[o] = (sum[2] / count) as u8;
            out[o + 1] = (sum[1] / count) as u8;
            out[o + 2] = (sum[0] / count) as u8;
        }
    }
    Some(out)
}

struct Prepared {
    input: Vec<f32>,
    padded_width: u32,
    padded_height: u32,
    scale: f64,
}

fn preprocess(bgra: &[u8], width: u32, height: u32) -> Result<Prepared, String> {
    if !valid_bgra(bgra, width, height) {
        return Err("icon detector source pixels invalid".into());
    }
    let (resized_width, resized_height, scale) = resize_dims(width, height);
    let rgb = resize_bgra_to_rgb(bgra, width, height, resized_width, resized_height)
        .ok_or("icon detector source pixels invalid")?;
    let (padded_width, padded_height) = padded_dims(resized_width, resized_height);
    let plane = (padded_width as usize) * (padded_height as usize);
    // Zero-filled: padding right/bottom stays black (0.0) after rescale.
    let mut input = vec![0.0f32; plane * 3];
    for y in 0..resized_height as usize {
        for x in 0..resized_width as usize {
            let src = (y * resized_width as usize + x) * 3;
            let dst = y * padded_width as usize + x;
            for channel in 0..3 {
                input[channel * plane + dst] = f32::from(rgb[src + channel]) / 255.0;
            }
        }
    }
    Ok(Prepared {
        input,
        padded_width,
        padded_height,
        scale,
    })
}

// ---------------------------------------------------------------------------
// Postprocessing (pure)
// ---------------------------------------------------------------------------

/// Model-space cx/cy/w/h -> original-pixel xyxy: unscale by the resize
/// factor (right/bottom padding adds no offset), clip to the frame, and
/// reject boxes that are degenerate or entirely outside it.
fn unscale_box(
    cx: f32,
    cy: f32,
    box_width: f32,
    box_height: f32,
    scale: f64,
    orig_width: u32,
    orig_height: u32,
) -> Option<(i32, i32, i32, i32)> {
    if !cx.is_finite()
        || !cy.is_finite()
        || !box_width.is_finite()
        || !box_height.is_finite()
        || box_width <= 0.0
        || box_height <= 0.0
        || !scale.is_finite()
        || scale <= 0.0
        || orig_width == 0
        || orig_height == 0
    {
        return None;
    }
    let map = |value: f64, limit: u32| ((value / scale).round() as i32).clamp(0, limit as i32);
    let half_w = f64::from(box_width) / 2.0;
    let half_h = f64::from(box_height) / 2.0;
    let left = map(f64::from(cx) - half_w, orig_width);
    let right = map(f64::from(cx) + half_w, orig_width);
    let top = map(f64::from(cy) - half_h, orig_height);
    let bottom = map(f64::from(cy) + half_h, orig_height);
    (right > left && bottom > top).then_some((left, top, right, bottom))
}

fn iou(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> f32 {
    let width = (a.2.min(b.2) - a.0.max(b.0)).max(0) as f32;
    let height = (a.3.min(b.3) - a.1.max(b.1)).max(0) as f32;
    let intersection = width * height;
    if intersection <= 0.0 {
        return 0.0;
    }
    let area = |r: (i32, i32, i32, i32)| {
        (r.2 - r.0).max(0) as f32 * (r.3 - r.1).max(0) as f32
    };
    let union = area(a) + area(b) - intersection;
    if union <= 0.0 {
        0.0
    } else {
        intersection / union
    }
}

/// Greedy NMS by descending confidence, capped at `MAX_BOXES`.
fn nms(mut boxes: Vec<IconBox>) -> Vec<IconBox> {
    boxes.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut kept: Vec<IconBox> = Vec::new();
    for candidate in boxes {
        if kept.len() >= MAX_BOXES {
            break;
        }
        if kept
            .iter()
            .all(|selected| iou(selected.rect, candidate.rect) < NMS_IOU_THRESHOLD)
        {
            kept.push(candidate);
        }
    }
    kept
}

/// Parse `output0`: `[1,5,N]` (cx,cy,w,h,conf per plane) or the transposed
/// `[1,N,5]` layout. Anything else is an error, never a guess.
fn parse_output(
    shape: &[i64],
    data: &[f32],
    scale: f64,
    orig_width: u32,
    orig_height: u32,
) -> Result<Vec<IconBox>, String> {
    if shape.len() != 3 || shape[0] != 1 {
        return Err(format!("unexpected icon detector output shape {shape:?}"));
    }
    let (anchors, transposed): (i64, bool) = if shape[1] == 5 {
        (shape[2], false)
    } else if shape[2] == 5 {
        (shape[1], true)
    } else {
        return Err(format!("unexpected icon detector output shape {shape:?}"));
    };
    let anchors = usize::try_from(anchors)
        .map_err(|_| format!("unexpected icon detector output shape {shape:?}"))?;
    let needed = anchors
        .checked_mul(5)
        .ok_or_else(|| format!("unexpected icon detector output shape {shape:?}"))?;
    if data.len() < needed {
        return Err("icon detector output shorter than expected".into());
    }
    let value = |anchor: usize, channel: usize| -> f32 {
        if transposed {
            data[anchor * 5 + channel]
        } else {
            data[channel * anchors + anchor]
        }
    };
    let mut boxes = Vec::new();
    for anchor in 0..anchors {
        let confidence = value(anchor, 4);
        if !confidence.is_finite() || confidence < CONFIDENCE_THRESHOLD {
            continue;
        }
        if let Some(rect) = unscale_box(
            value(anchor, 0),
            value(anchor, 1),
            value(anchor, 2),
            value(anchor, 3),
            scale,
            orig_width,
            orig_height,
        ) {
            boxes.push(IconBox { rect, confidence });
        }
    }
    Ok(nms(boxes))
}

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

/// Detect icons in a BGRA frame. Returned rects are frame-local pixels
/// (no monitor offset); see `detect_frame` for physical screen pixels.
pub(crate) fn detect_bgra(bgra: &[u8], width: u32, height: u32) -> Result<Vec<IconBox>, String> {
    if !valid_bgra(bgra, width, height) {
        return Err("icon detector source pixels invalid".into());
    }
    // Absence is not cached as a load failure: dropping the model in later
    // in the same process must be able to turn the tier on.
    let path = model_path();
    if !path.is_file() {
        return Err(format!(
            "icon detector model not found at {}",
            path.display()
        ));
    }
    let prepared = preprocess(bgra, width, height)?;
    let Prepared {
        input,
        padded_width,
        padded_height,
        scale,
    } = prepared;
    with_detector(|detector| {
        detector.predict(input, padded_width, padded_height, scale, width, height)
    })
}

/// Detect icons in a captured frame, mapped to physical screen pixels via
/// the frame's monitor bounds (same mapping as `ocr::recognize_active_monitor`).
pub(crate) fn detect_frame(
    frame: &crate::platform::capture_dxgi::CapturedFrame,
) -> Result<Vec<IconBox>, String> {
    let boxes = detect_bgra(&frame.bgra, frame.width, frame.height)?;
    let (mx, my, mw, mh) = frame.monitor;
    let sx = if frame.width > 0 {
        mw as f64 / frame.width as f64
    } else {
        1.0
    };
    let sy = if frame.height > 0 {
        mh as f64 / frame.height as f64
    } else {
        1.0
    };
    Ok(boxes
        .into_iter()
        .map(|icon| IconBox {
            rect: (
                mx + (icon.rect.0 as f64 * sx).round() as i32,
                my + (icon.rect.1 as f64 * sy).round() as i32,
                mx + (icon.rect.2 as f64 * sx).round() as i32,
                my + (icon.rect.3 as f64 * sy).round() as i32,
            ),
            confidence: icon.confidence,
        })
        .collect())
}

/// Capture the active monitor and detect icons on it, in physical pixels.
pub(crate) fn detect_active_monitor() -> Result<Vec<IconBox>, String> {
    let monitor = crate::platform::monitors::active_monitor_rect();
    let frame = crate::platform::screen_capture::with_overlay_protected(|| {
        crate::platform::capture_dxgi::capture_monitor_bgra(monitor)
    })?;
    detect_frame(&frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(rect: (i32, i32, i32, i32), confidence: f32) -> IconBox {
        IconBox { rect, confidence }
    }

    #[test]
    fn padded_dims_round_up_to_stride_multiple() {
        assert_eq!(padded_dims(640, 640), (640, 640));
        assert_eq!(padded_dims(640, 360), (640, 384));
        assert_eq!(padded_dims(1, 1), (32, 32));
        assert_eq!(padded_dims(33, 31), (64, 32));
    }

    #[test]
    fn resize_dims_put_longest_edge_at_640() {
        assert_eq!(resize_dims(1920, 1080), (640, 360, 640.0 / 1920.0));
        assert_eq!(resize_dims(320, 240), (640, 480, 2.0));
        assert_eq!(resize_dims(640, 640), (640, 640, 1.0));
        // Extreme aspect: the short side floors at 1px instead of 0.
        assert_eq!(resize_dims(10_000, 1).0, 640);
        assert_eq!(resize_dims(10_000, 1).1, 1);
    }

    #[test]
    fn resize_swaps_b_r_and_area_averages() {
        // 2x2 BGRA -> 1x1 RGB: channel means are B=15, G=30, R=45.
        let bgra = [0, 0, 0, 0, 10, 20, 30, 128, 20, 40, 60, 255, 30, 60, 90, 255];
        assert_eq!(resize_bgra_to_rgb(&bgra, 2, 2, 1, 1), Some(vec![45, 30, 15]));
        // 1x1 -> 2x2 upscale repeats the single pixel (as RGB).
        assert_eq!(
            resize_bgra_to_rgb(&[10, 20, 30, 255], 1, 1, 2, 2),
            Some(vec![30, 20, 10, 30, 20, 10, 30, 20, 10, 30, 20, 10])
        );
        assert_eq!(resize_bgra_to_rgb(&bgra, 2, 2, 0, 1), None);
        assert_eq!(resize_bgra_to_rgb(&[0; 4], 2, 2, 1, 1), None);
        assert_eq!(resize_bgra_to_rgb(&bgra, 0, 2, 1, 1), None);
    }

    #[test]
    fn unscale_box_inverts_resize_clips_and_rejects_degenerate() {
        // Scale 0.5 into a 100x100 frame: model (40..60) -> frame (80..100),
        // and model (0..20) -> frame (0..40).
        assert_eq!(unscale_box(50.0, 50.0, 20.0, 20.0, 0.5, 100, 100), Some((80, 80, 100, 100)));
        assert_eq!(unscale_box(10.0, 10.0, 20.0, 20.0, 0.5, 100, 100), Some((0, 0, 40, 40)));
        assert_eq!(unscale_box(50.0, 50.0, 0.0, 20.0, 0.5, 100, 100), None);
        assert_eq!(unscale_box(50.0, 50.0, -20.0, 20.0, 0.5, 100, 100), None);
        assert_eq!(unscale_box(f32::NAN, 50.0, 20.0, 20.0, 0.5, 100, 100), None);
        // Entirely in the right/bottom padding: clips to nothing.
        assert_eq!(unscale_box(1_000.0, 50.0, 20.0, 20.0, 0.5, 100, 100), None);
        assert_eq!(unscale_box(50.0, 50.0, 20.0, 20.0, 1.0, 0, 100), None);
        assert_eq!(unscale_box(50.0, 50.0, 20.0, 20.0, 0.0, 100, 100), None);
    }

    #[test]
    fn parse_output_filters_thresholds_and_suppresses_duplicates() {
        // [1,5,3] at scale 1.0 in a 200x200 frame: anchor0 conf .9 at
        // (100,100,40,40), anchor1 conf .2 (below threshold), anchor2 conf
        // .8 overlapping anchor0 (IoU ~0.82, suppressed by NMS).
        let planes = vec![
            100.0, 100.0, 100.0, // cx
            100.0, 20.0, 108.0,  // cy
            40.0, 40.0, 36.0,    // w
            40.0, 40.0, 36.0,    // h
            0.9, 0.2, 0.8,       // conf
        ];
        assert_eq!(
            parse_output(&[1, 5, 3], &planes, 1.0, 200, 200),
            Ok(vec![icon((80, 80, 120, 120), 0.9)])
        );
        // Transposed [1,3,5] layout parses identically.
        let rows = vec![
            100.0, 100.0, 40.0, 40.0, 0.9, //
            100.0, 20.0, 40.0, 40.0, 0.2, //
            100.0, 108.0, 36.0, 36.0, 0.8,
        ];
        assert_eq!(
            parse_output(&[1, 3, 5], &rows, 1.0, 200, 200),
            Ok(vec![icon((80, 80, 120, 120), 0.9)])
        );
        // Non-finite confidence is dropped, never sorted to the top.
        let nan_conf = vec![100.0f32, 100.0, 40.0, 40.0, f32::NAN];
        assert_eq!(parse_output(&[1, 5, 1], &nan_conf, 1.0, 200, 200), Ok(Vec::new()));
        assert!(parse_output(&[1, 4, 3], &planes, 1.0, 200, 200).is_err());
        assert!(parse_output(&[1, 5, 3], &planes[..4], 1.0, 200, 200).is_err());
        assert!(parse_output(&[2, 5, 3], &planes, 1.0, 200, 200).is_err());
    }

    #[test]
    fn nms_keeps_disjoint_sorts_by_confidence_and_caps() {
        let boxes = vec![
            icon((0, 0, 20, 20), 0.5),
            icon((100, 100, 120, 120), 0.9),
            icon((2, 2, 22, 22), 0.7), // overlaps the 0.5 box (IoU ~0.68)
        ];
        assert_eq!(
            nms(boxes),
            vec![icon((100, 100, 120, 120), 0.9), icon((2, 2, 22, 22), 0.7)]
        );
        assert_eq!(iou((0, 0, 20, 20), (100, 100, 120, 120)), 0.0);
        assert_eq!(iou((0, 0, 20, 20), (0, 0, 20, 20)), 1.0);
        // 70 disjoint boxes on a grid cap at MAX_BOXES, highest first.
        let many: Vec<IconBox> = (0..70)
            .map(|i| icon(((i as i32) * 100, 0, (i as i32) * 100 + 10, 10), 0.5))
            .collect();
        assert_eq!(nms(many).len(), MAX_BOXES);
    }

    #[test]
    fn invalid_frames_are_rejected_before_any_model_work() {
        assert!(detect_bgra(&[], 0, 10).is_err());
        assert!(detect_bgra(&[0; 4], 2, 2).is_err());
        assert!(valid_bgra(&[0; 16], 2, 2));
        assert!(!valid_bgra(&[0; 15], 2, 2));
        assert!(!valid_bgra(&[], u32::MAX, u32::MAX));
    }

    #[test]
    fn override_path_resolution_prefers_nested_onnx_model() {
        let dir = PathBuf::from("some-model-dir");
        assert_eq!(resolve_override_path(dir.join("model.onnx")), dir.join("model.onnx"));
        assert_eq!(
            resolve_override_path(dir.clone()),
            dir.join("onnx").join("model.onnx")
        );
    }

    #[test]
    #[ignore = "reads the live desktop and loads the icon detector model"]
    fn probe_live_icon_detect() {
        assert!(available(), "model missing at {}", model_path().display());
        let boxes = detect_active_monitor().expect("icon detect");
        println!(
            "{} icons: {:?}",
            boxes.len(),
            boxes.iter().take(16).collect::<Vec<_>>()
        );
    }
}
