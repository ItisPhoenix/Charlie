//! Shared schema and pure helpers for local wait/repeat/track conditions.

use serde::Deserialize;
use std::time::Duration;

use crate::act::input::VirtualScreen;
use crate::platform::screen_capture::WATCH_SIDE;

pub(crate) const DEFAULT_COLOR_TOLERANCE: u32 = 24;

/// A 0..=1000 desktop rectangle used by local conditions and motion tracking.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Region {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A vertical (`x`) or horizontal (`y`) line on the 0..=1000 desktop scale.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct At {
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
}

/// Local condition a `repeat` step waits for after each round.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Until {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub gone: Option<String>,
    #[serde(default)]
    pub change: Option<Region>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub w: Option<f64>,
    #[serde(default)]
    pub h: Option<f64>,
    #[serde(default)]
    pub tolerance: Option<u32>,
}

/// Parses `#rrggbb` (leading `#` optional, case-insensitive).
pub(crate) fn parse_hex_color(raw: &str) -> Option<[u8; 3]> {
    let text = raw.trim();
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |start: usize| u8::from_str_radix(&hex[start..start + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// Per-channel colour tolerance; `tolerance` is clamped to 0..=255.
pub(crate) fn color_close(pixel: [u8; 3], target: [u8; 3], tolerance: u32) -> bool {
    let tolerance = tolerance.min(255) as u8;
    pixel
        .iter()
        .zip(target)
        .all(|(left, right)| left.abs_diff(right) <= tolerance)
}

/// Pure: whether at least half of the sampled BGRA pixels are within tolerance of the RGB target.
pub(crate) fn region_matches_color(
    bgra: &[u8],
    width: u32,
    height: u32,
    target: [u8; 3],
    tolerance: u32,
) -> bool {
    if width == 0 || height == 0 {
        return false;
    }
    let Some(total) = (width as usize).checked_mul(height as usize) else { return false };
    let Some(needed) = total.checked_mul(4) else { return false };
    if bgra.len() < needed {
        return false;
    }
    let stride = total.div_ceil(4096).max(1);
    let (mut matched, mut sampled) = (0usize, 0usize);
    let mut index = 0usize;
    while index < total {
        let offset = index * 4;
        let pixel = [bgra[offset + 2], bgra[offset + 1], bgra[offset]];
        if color_close(pixel, target, tolerance) {
            matched += 1;
        }
        sampled += 1;
        index += stride;
    }
    sampled > 0 && matched * 2 >= sampled
}

/// Pure: physical `(x, y, width, height)` for a normalized 0..=1000 desktop region.
pub(crate) fn region_pixels(vs: VirtualScreen, x: f64, y: f64, w: f64, h: f64) -> (i32, i32, i32, i32) {
    let (screen_w, screen_h) = (i64::from(vs.width.max(1)), i64::from(vs.height.max(1)));
    let map_x = |value: f64| -> i64 {
        let scaled = (value.clamp(0.0, 1000.0) / 1000.0) * screen_w as f64;
        i64::from(vs.x) + scaled.round() as i64
    };
    let map_y = |value: f64| -> i64 {
        let scaled = (value.clamp(0.0, 1000.0) / 1000.0) * screen_h as f64;
        i64::from(vs.y) + scaled.round() as i64
    };
    let (right_bound, bottom_bound) = (i64::from(vs.x) + screen_w, i64::from(vs.y) + screen_h);
    let left = map_x(x).clamp(i64::from(vs.x), right_bound - 1);
    let top = map_y(y).clamp(i64::from(vs.y), bottom_bound - 1);
    let right = map_x(x + w).clamp(left + 1, right_bound);
    let bottom = map_y(y + h).clamp(top + 1, bottom_bound);
    (left as i32, top as i32, (right - left) as i32, (bottom - top) as i32)
}

/// Pure: a clamped square around a physical point for point watches and colour checks.
pub(crate) fn watch_rect(center: (i32, i32), side: i32, vs: VirtualScreen) -> (i32, i32, i32, i32) {
    let side = side.max(1);
    let screen_w = i32::try_from(vs.width).unwrap_or(i32::MAX);
    let screen_h = i32::try_from(vs.height).unwrap_or(i32::MAX);
    let width = if screen_w == 0 { 0 } else { side.min(screen_w) };
    let height = if screen_h == 0 { 0 } else { side.min(screen_h) };
    let clamp_axis = |center: i32, origin: i32, span: i32, size: i32| -> i32 {
        let max = i64::from(origin) + i64::from(span) - i64::from(size);
        (i64::from(center) - i64::from(size / 2)).clamp(i64::from(origin), max) as i32
    };
    (clamp_axis(center.0, vs.x, screen_w, width), clamp_axis(center.1, vs.y, screen_h, height), width, height)
}

/// Pure: default square rect for a legacy `wait change` point.
pub(crate) fn point_watch_rect(vs: VirtualScreen, center: (i32, i32)) -> (i32, i32, i32, i32) {
    watch_rect(center, WATCH_SIDE, vs)
}

/// Accumulates check timings so each condition report can include detection latency and cost.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct CheckStats {
    pub checks: u64,
    pub total_check_ms: f64,
}

impl CheckStats {
    pub(crate) fn record(&mut self, check: Duration) {
        self.checks += 1;
        self.total_check_ms += check.as_secs_f64() * 1000.0;
    }

    pub(crate) fn avg_ms(&self) -> f64 {
        if self.checks == 0 {
            0.0
        } else {
            self.total_check_ms / self.checks as f64
        }
    }

    pub(crate) fn note(&self, elapsed_ms: u128) -> String {
        format!(
            "after {elapsed_ms} ms (checks {}, avg {:.2} ms/check)",
            self.checks,
            self.avg_ms()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_color_parse_accepts_rrggbb_with_or_without_hash() {
        assert_eq!(parse_hex_color("#00ff80"), Some([0, 255, 128]));
        assert_eq!(parse_hex_color("FF0000"), Some([255, 0, 0]));
        assert_eq!(parse_hex_color(" #123456 "), Some([0x12, 0x34, 0x56]));
        for bad in ["", "#fff", "#12345", "#1234567", "#gg0000", "red", "12345z"] {
            assert_eq!(parse_hex_color(bad), None, "{bad}");
        }
    }

    #[test]
    fn color_tolerance_is_per_channel_and_clamped() {
        assert!(color_close([100, 100, 100], [100, 100, 100], 0));
        assert!(color_close([110, 90, 100], [100, 100, 100], 10));
        assert!(!color_close([111, 100, 100], [100, 100, 100], 10));
        assert!(color_close([0, 0, 0], [255, 255, 255], 999));
        assert!(!color_close([0, 0, 0], [255, 255, 255], 254));
    }

    #[test]
    fn region_color_match_uses_bgra_order_and_majority() {
        // BGRA green = [B=0, G=255, R=0]. Target is RGB green.
        let green = [0u8, 255, 0, 255];
        let red = [0u8, 0, 255, 255];
        let mut pixels = Vec::new();
        for _ in 0..4 {
            pixels.extend_from_slice(&green);
        }
        for _ in 0..4 {
            pixels.extend_from_slice(&red);
        }
        assert!(region_matches_color(&pixels, 4, 2, [0, 255, 0], 0));
        let mut mostly_red = pixels.clone();
        for pixel in mostly_red.chunks_exact_mut(4).take(1) {
            pixel.copy_from_slice(&red);
        }
        assert!(!region_matches_color(&mostly_red, 4, 2, [0, 255, 0], 0));
        assert!(region_matches_color(&pixels, 4, 2, [20, 235, 10], 30));
        assert!(!region_matches_color(&[], 0, 0, [0, 0, 0], 255));
        assert!(!region_matches_color(&[0u8; 4], 2, 2, [0, 0, 0], 255));
    }

    #[test]
    fn region_pixels_cover_virtual_screen_and_clamp_edges() {
        let vs = VirtualScreen { x: -1920, y: 0, width: 3840, height: 1080 };
        assert_eq!(region_pixels(vs, 0.0, 0.0, 1000.0, 1000.0), (-1920, 0, 3840, 1080));
        assert_eq!(region_pixels(vs, 500.0, 500.0, 250.0, 250.0), (0, 540, 960, 270));
        // Negative origins map through the offset rather than clamping at zero.
        assert_eq!(region_pixels(vs, 0.0, 0.0, 500.0, 500.0), (-1920, 0, 1920, 540));
        // A zero-width region still paints its starting pixel and never leaves the screen.
        let (x, y, w, h) = region_pixels(vs, 1000.0, 1000.0, 0.0, 0.0);
        assert_eq!((x, y, w, h), (1919, 1079, 1, 1));
    }

    #[test]
    fn watch_rect_centers_clamps_and_fits_small_screens() {
        let vs = VirtualScreen { x: 0, y: 0, width: 1920, height: 1080 };
        assert_eq!(watch_rect((100, 200), 24, vs), (88, 188, 24, 24));
        assert_eq!(watch_rect((0, 0), 24, vs), (0, 0, 24, 24));
        assert_eq!(watch_rect((1920, 1080), 24, vs), (1896, 1056, 24, 24));
        assert_eq!(point_watch_rect(vs, (500, 400)), (488, 388, 24, 24));
        let tiny = VirtualScreen { x: -10, y: -5, width: 8, height: 6 };
        assert_eq!(watch_rect((0, 0), 24, tiny), (-10, -5, 8, 6));
    }

    #[test]
    fn small_region_color_check_is_well_under_ten_ms() {
        let pixels = vec![0u8; 24 * 24 * 4];
        let runs = 100u32;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            assert!(region_matches_color(&pixels, 24, 24, [0, 0, 0], 0));
        }
        let average_ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(runs);
        eprintln!("region_matches_color on 24x24: avg {average_ms:.4} ms/check");
        assert!(average_ms < 10.0, "avg {average_ms} ms");
    }

    #[test]
    fn check_stats_reports_average_and_latency() {
        let mut stats = CheckStats::default();
        stats.record(Duration::from_millis(2));
        stats.record(Duration::from_millis(4));
        assert_eq!(stats.checks, 2);
        assert!((stats.avg_ms() - 3.0).abs() < 1e-6);
        let note = stats.note(42);
        assert!(note.contains("after 42 ms") && note.contains("checks 2") && note.contains("avg 3.00 ms/check"), "{note}");
        assert_eq!(CheckStats::default().avg_ms(), 0.0);
    }

    #[test]
    fn region_color_match_handles_boundaries_strides_and_oversize_inputs() {
        let green = [0u8, 255, 0, 255];
        let mut half = Vec::new();
        half.extend_from_slice(&green);
        half.extend_from_slice(&green);
        half.extend_from_slice(&[0u8, 0, 255, 255]);
        half.extend_from_slice(&[0u8, 0, 255, 255]);
        assert!(region_matches_color(&half, 4, 1, [0, 255, 0], 0), "exactly half matches");
        let mut mostly_red = half.clone();
        mostly_red[0..4].copy_from_slice(&[0u8, 0, 255, 255]);
        assert!(!region_matches_color(&mostly_red, 4, 1, [0, 255, 0], 0), "less than half does not match");
        assert!(!region_matches_color(&[0u8; 10], 2, 2, [0, 0, 0], 255), "short buffer never matches");
        // More than 4096 pixels exercises the sampling stride; a uniform frame still matches.
        assert!(region_matches_color(&vec![0u8; 128 * 128 * 4], 128, 128, [0, 0, 0], 0));
        assert!(!region_matches_color(&[], u32::MAX, u32::MAX, [0, 0, 0], 255), "oversize dimensions fail closed");
        assert!(!region_matches_color(&[], 1_000_000, 1_000_000, [0, 0, 0], 255));
        assert!(!region_matches_color(&[0u8; 16], 0, 4, [0, 0, 0], 255));
        assert!(!region_matches_color(&[0u8; 16], 4, 0, [0, 0, 0], 255));
    }

    #[test]
    fn region_pixels_clamps_non_finite_values_and_tiny_screens() {
        let vs = VirtualScreen { x: -100, y: -50, width: 1920, height: 1080 };
        for (x, y, w, h) in [
            (f64::NAN, 0.0, 100.0, 100.0),
            (0.0, f64::NAN, 100.0, 100.0),
            (0.0, 0.0, f64::NAN, 100.0),
            (0.0, 0.0, 100.0, f64::INFINITY),
            (-500.0, 2000.0, 50.0, 50.0),
        ] {
            let (left, top, width, height) = region_pixels(vs, x, y, w, h);
            assert!(left >= vs.x && top >= vs.y, "{x},{y} -> {left},{top}");
            assert!(left + width <= vs.x + vs.width as i32 && top + height <= vs.y + vs.height as i32);
            assert!(width >= 1 && height >= 1);
        }
        let zero = VirtualScreen { x: 7, y: -3, width: 0, height: 0 };
        assert_eq!(region_pixels(zero, 0.0, 0.0, 500.0, 500.0), (7, -3, 1, 1));
    }

    #[test]
    fn watch_rect_clamps_negative_sides_zero_screens_and_extreme_centres() {
        let zero = VirtualScreen { x: 12, y: -9, width: 0, height: 0 };
        assert_eq!(watch_rect((i32::MIN, i32::MAX), 24, zero), (12, -9, 0, 0));
        let wide = VirtualScreen { x: i32::MIN, y: 0, width: u32::MAX, height: 1 };
        let (left, top, width, height) = watch_rect((i32::MAX, i32::MAX), i32::MAX, wide);
        assert_eq!(height, 1);
        assert_eq!((left, width), (i32::MIN, i32::MAX));
        assert_eq!(top, 0);
        let tiny = VirtualScreen { x: 0, y: 0, width: 1, height: 1 };
        assert_eq!(watch_rect((500, 500), -5, tiny), (0, 0, 1, 1), "negative side still covers one pixel");
        let normal = VirtualScreen { x: 0, y: 0, width: 1920, height: 1080 };
        assert_eq!(watch_rect((i32::MIN, i32::MAX), 24, normal), (0, 1056, 24, 24));
    }
}
