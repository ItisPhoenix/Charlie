//! Pure luma shift estimation used when annotations follow a scroll without
//! UIA child rectangles (browser canvas, Electron content, custom lists).
//!
//! Two estimators live here:
//! - [`best_shift_both_ways`]: the original integer search (kept unchanged for
//!   existing callers/tests).
//! - [`best_shift_refined`]: coarse-to-fine search on a fine grid with
//!   reliability guards (detail, zero-shift margin, ambiguity, quadrant
//!   support). Returns `None` for unreliable shifts instead of guessing.
//!
//! The activity clock at the bottom is the single wakeup source for the
//! draw-follow worker: [`note_input_activity`] stamps the last-input time and
//! bumps a generation counter that waiters sleep on via
//! [`wait_for_activity_change`]. No OS events are handled here.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Coarse grid the refined estimator searches first (80x45).
pub(crate) const COARSE_GRID_W: u32 = 80;
/// Coarse grid height.
pub(crate) const COARSE_GRID_H: u32 = 45;
/// Fine grid the refined estimator refines on (160x90 = 2x the coarse grid).
pub(crate) const FINE_GRID_W: u32 = 160;
/// Fine grid height.
pub(crate) const FINE_GRID_H: u32 = 90;

/// Downsample a top-down RGBA/BGRA-ish frame to a small Rec.709 luma grid.
pub(crate) fn luma_grid(
    pixels: &[u8],
    width: u32,
    height: u32,
    grid_width: u32,
    grid_height: u32,
) -> Vec<u8> {
    if width == 0 || height == 0 || grid_width == 0 || grid_height == 0 {
        return Vec::new();
    }
    let mut out = vec![0u8; (grid_width * grid_height) as usize];
    for gy in 0..grid_height {
        let y0 = (gy as u32 * height) / grid_height;
        let y1 = (((gy + 1) as u32 * height) / grid_height)
            .max(y0 + 1)
            .min(height);
        for gx in 0..grid_width {
            let x0 = (gx as u32 * width) / grid_width;
            let x1 = (((gx + 1) as u32 * width) / grid_width)
                .max(x0 + 1)
                .min(width);
            let mut total = 0.0;
            let mut count = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y as usize) * width as usize + x as usize) * 4;
                    if i + 2 >= pixels.len() {
                        continue;
                    }
                    // Caller passes RGBA after downscale or BGRA from DXGI; luma
                    // differences are small enough that channel order is not
                    // critical for shift matching, so use R/G/B consistently.
                    let r = pixels[i] as f64;
                    let g = pixels[i + 1] as f64;
                    let b = pixels[i + 2] as f64;
                    total += 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    count += 1;
                }
            }
            out[(gy * grid_width + gx) as usize] = if count > 0 {
                (total / count as f64).round().clamp(0.0, 255.0) as u8
            } else {
                0
            };
        }
    }
    out
}

/// Find the integer `(dx, dy)` that best aligns `before` content inside
/// `after`, where a positive shift means content moved right/down.
pub(crate) fn best_shift_both_ways(
    before: &[u8],
    after: &[u8],
    width: usize,
    height: usize,
    max_dx: i32,
    max_dy: i32,
) -> Option<(i32, i32, f32)> {
    if width == 0 || height == 0 || before.len() < width * height || after.len() < width * height {
        return None;
    }
    let max_dx = max_dx.clamp(0, width as i32 - 1);
    let max_dy = max_dy.clamp(0, height as i32 - 1);
    let total_pixels = (width * height) as usize;
    let mut best: Option<(i32, i32, f32)> = None;
    for dy in -max_dy..=max_dy {
        for dx in -max_dx..=max_dx {
            let y_start = (-dy).max(0) as usize;
            let y_end = (height as i32 - dy).min(height as i32).max(0) as usize;
            let x_start = (-dx).max(0) as usize;
            let x_end = (width as i32 - dx).min(width as i32).max(0) as usize;
            if y_end <= y_start || x_end <= x_start {
                continue;
            }
            let overlap = (y_end - y_start) * (x_end - x_start);
            if overlap * 4 < total_pixels {
                continue;
            }
            let mut diff = 0u64;
            for y in y_start..y_end {
                let before_row = y * width;
                let after_row = ((y as i32 + dy) as usize) * width;
                for x in x_start..x_end {
                    let b = before[before_row + x] as i32;
                    let a = after[after_row + (x as i32 + dx) as usize] as i32;
                    diff += (b - a).unsigned_abs() as u64;
                }
            }
            let mean_diff = diff as f64 / overlap as f64;
            let score = (1.0 - mean_diff / 255.0) as f32;
            let candidate = (dx, dy, score);
            let better = match best {
                None => true,
                Some((bdx, bdy, bscore)) => {
                    score > bscore + 1e-4
                        || ((score - bscore).abs() <= 1e-4
                            && (dx.abs() + dy.abs()) < (bdx.abs() + bdy.abs()))
                }
            };
            if better {
                best = Some(candidate);
            }
        }
    }
    best.filter(|(_, _, score)| *score >= 0.55)
}

// ---------------------------------------------------------------------------
// Refined (coarse-to-fine) estimator with reliability guards
// ---------------------------------------------------------------------------

/// Minimum luma standard deviation a grid must have to be shift-matchable.
const MIN_STDDEV: f64 = 6.0;
/// Minimum mean absolute neighbour gradient a grid must have.
const MIN_GRADIENT: f64 = 2.0;
/// Minimum alignment score for the winning shift.
const MIN_BEST_SCORE: f32 = 0.70;
/// How far the winning score must beat the zero-shift score (nonzero shifts).
const MIN_ZERO_MARGIN: f32 = 0.02;
/// A distant candidate within this score of the winner makes the match ambiguous.
const AMBIGUITY_MARGIN: f32 = 0.015;
/// A quadrant "supports" the winner when its score at the winner is within this.
const QUADRANT_SUPPORT_TOL: f32 = 0.10;
/// At least this many quadrants must support the winner.
const MIN_QUADRANT_SUPPORT: usize = 2;

/// `(population stddev, mean absolute gradient)` of a luma grid, or `None`
/// for undersized inputs. Flat frames score near zero on both.
pub(crate) fn grid_detail(grid: &[u8], width: usize, height: usize) -> Option<(f64, f64)> {
    if width < 2 || height < 2 || grid.len() < width * height {
        return None;
    }
    let n = (width * height) as f64;
    let mean = grid[..width * height]
        .iter()
        .map(|&v| v as f64)
        .sum::<f64>()
        / n;
    let variance = grid[..width * height]
        .iter()
        .map(|&v| (v as f64 - mean).powi(2))
        .sum::<f64>()
        / n;
    let mut grad_sum = 0.0;
    let mut grad_count = 0.0;
    for y in 0..height {
        for x in 0..width {
            let v = grid[y * width + x] as f64;
            if x + 1 < width {
                grad_sum += (v - grid[y * width + x + 1] as f64).abs();
                grad_count += 1.0;
            }
            if y + 1 < height {
                grad_sum += (v - grid[(y + 1) * width + x] as f64).abs();
                grad_count += 1.0;
            }
        }
    }
    let gradient = if grad_count > 0.0 {
        grad_sum / grad_count
    } else {
        0.0
    };
    Some((variance.sqrt(), gradient))
}

/// Whether a grid carries enough detail for shift matching.
pub(crate) fn grid_is_detailed(grid: &[u8], width: usize, height: usize) -> bool {
    match grid_detail(grid, width, height) {
        Some((stddev, gradient)) => stddev >= MIN_STDDEV && gradient >= MIN_GRADIENT,
        None => false,
    }
}

/// Average each 2x2 block down to a half-resolution grid (ceil sizes).
pub(crate) fn downsample_grid_2x(
    grid: &[u8],
    width: usize,
    height: usize,
) -> (Vec<u8>, usize, usize) {
    if width == 0 || height == 0 || grid.len() < width * height {
        return (Vec::new(), 0, 0);
    }
    let cw = (width + 1) / 2;
    let ch = (height + 1) / 2;
    let mut out = vec![0u8; cw * ch];
    for cy in 0..ch {
        for cx in 0..cw {
            let mut total = 0u32;
            let mut count = 0u32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let x = cx * 2 + dx;
                    let y = cy * 2 + dy;
                    if x < width && y < height {
                        total += grid[y * width + x] as u32;
                        count += 1;
                    }
                }
            }
            out[cy * cw + cx] = if count > 0 {
                ((total + count / 2) / count) as u8
            } else {
                0
            };
        }
    }
    (out, cw, ch)
}

/// Alignment score (`1 - mean_abs_diff/255`) of `before` shifted by `(dx, dy)`
/// against `after`, restricted to the before-rectangle `(x0, y0, x1, y1)`
/// clipped to the overlap. `None` when the region has too little overlap.
fn score_at(
    before: &[u8],
    after: &[u8],
    width: usize,
    height: usize,
    dx: i32,
    dy: i32,
    rect: (usize, usize, usize, usize),
) -> Option<f32> {
    let (rx0, ry0, rx1, ry1) = rect;
    let x_start = ((-dx).max(0) as usize).max(rx0);
    let x_end = ((width as i32 - dx).min(width as i32).max(0) as usize).min(rx1);
    let y_start = ((-dy).max(0) as usize).max(ry0);
    let y_end = ((height as i32 - dy).min(height as i32).max(0) as usize).min(ry1);
    if x_end <= x_start || y_end <= y_start {
        return None;
    }
    let region_area = (rx1 - rx0) * (ry1 - ry0);
    let overlap = (x_end - x_start) * (y_end - y_start);
    if region_area == 0 || overlap * 4 < region_area {
        return None;
    }
    let mut diff = 0u64;
    for y in y_start..y_end {
        let before_row = y * width;
        let after_row = (y as i32 + dy) as usize * width;
        for x in x_start..x_end {
            let b = before[before_row + x] as i32;
            let a = after[after_row + (x as i32 + dx) as usize] as i32;
            diff += (b - a).unsigned_abs() as u64;
        }
    }
    Some((1.0 - (diff as f64 / overlap as f64) / 255.0) as f32)
}

fn full_rect(width: usize, height: usize) -> (usize, usize, usize, usize) {
    (0, 0, width, height)
}

/// All scored candidates in the inclusive range, winner first (ties broken by
/// smaller Manhattan distance, matching [`best_shift_both_ways`]).
fn ranked_candidates(
    before: &[u8],
    after: &[u8],
    width: usize,
    height: usize,
    dx_range: std::ops::RangeInclusive<i32>,
    dy_range: std::ops::RangeInclusive<i32>,
) -> Vec<(i32, i32, f32)> {
    let mut out = Vec::new();
    for dy in dy_range {
        for dx in dx_range.clone() {
            if let Some(score) = score_at(
                before,
                after,
                width,
                height,
                dx,
                dy,
                full_rect(width, height),
            ) {
                out.push((dx, dy, score));
            }
        }
    }
    out.sort_by(|a, b| {
        b.2.partial_cmp(&a.2)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| (a.0.abs() + a.1.abs()).cmp(&(b.0.abs() + b.1.abs())))
    });
    out
}

/// Vertex offset of a parabola through `(-1, s-)`, `(0, s0)`, `(1, s+)`,
/// clamped to half a cell; `0.0` when the three points do not peak at `s0`.
fn parabolic_offset(s_minus: f32, s0: f32, s_plus: f32) -> f64 {
    let denom = s_minus - 2.0 * s0 + s_plus;
    if denom >= -1e-6 {
        return 0.0;
    }
    (0.5 * (s_minus - s_plus) as f64 / denom as f64).clamp(-0.5, 0.5)
}

/// Coarse-to-fine shift estimate on FINE luma grids: the coarse stage derives
/// an 80x45-equivalent grid by 2x2 downsampling (for a 160x90 fine grid) and
/// searches the full `max_dx`/`max_dy` range; the fine stage searches ±2 fine
/// cells around the coarse winner, then applies sub-cell parabolic refinement.
///
/// Returns `(dx, dy, score)` in fine-cell units (fractional), or `None` when
/// the match is unreliable: either frame lacks detail, the best score is too
/// low, a nonzero winner does not beat the zero-shift score by a margin, a
/// distant candidate scores within [`AMBIGUITY_MARGIN`] of the winner
/// (repeated/tiled content), or fewer than [`MIN_QUADRANT_SUPPORT`] frame
/// quadrants support the winner at its shift.
pub(crate) fn best_shift_refined(
    before: &[u8],
    after: &[u8],
    width: usize,
    height: usize,
    max_dx: i32,
    max_dy: i32,
) -> Option<(f64, f64, f32)> {
    if width < 8 || height < 8 || before.len() < width * height || after.len() < width * height {
        return None;
    }
    let max_dx = max_dx.clamp(0, width as i32 - 1);
    let max_dy = max_dy.clamp(0, height as i32 - 1);
    if !grid_is_detailed(before, width, height) || !grid_is_detailed(after, width, height) {
        return None;
    }

    // Coarse stage over the full range.
    let (before_c, cw, ch) = downsample_grid_2x(before, width, height);
    let (after_c, _, _) = downsample_grid_2x(after, width, height);
    let coarse_max_dx = ((max_dx + 1) / 2).min(cw as i32 - 1).max(0);
    let coarse_max_dy = ((max_dy + 1) / 2).min(ch as i32 - 1).max(0);
    let coarse_ranked = ranked_candidates(
        &before_c,
        &after_c,
        cw,
        ch,
        -coarse_max_dx..=coarse_max_dx,
        -coarse_max_dy..=coarse_max_dy,
    );
    let (cdx, cdy, cbest_score) = *coarse_ranked.first()?;

    // Repeated/tiled content: a distant coarse candidate scoring within the
    // ambiguity margin of the winner means the shift is not identifiable.
    // Only a strong coarse peak can judge this: an odd fine-cell shift blurs
    // the 2x2-downsampled peak even when the fine match is exact, and the
    // fine stage below performs its own ambiguity check.
    let ambiguous = cbest_score >= 0.85
        && coarse_ranked.iter().skip(1).any(|&(dx, dy, score)| {
            (dx - cdx).abs().max((dy - cdy).abs()) > 1 && score >= cbest_score - AMBIGUITY_MARGIN
        });
    if ambiguous {
        return None;
    }

    // Fine stage around the coarse winner (scaled x2), ±2 fine cells.
    let center_dx = cdx * 2;
    let center_dy = cdy * 2;
    let fine_ranked = ranked_candidates(
        before,
        after,
        width,
        height,
        (center_dx - 2).max(-max_dx)..=(center_dx + 2).min(max_dx),
        (center_dy - 2).max(-max_dy)..=(center_dy + 2).min(max_dy),
    );
    let &(bdx, bdy, bscore) = fine_ranked.first()?;
    if bscore < MIN_BEST_SCORE {
        return None;
    }
    // Fine-level ambiguity (short-period tiles the coarse stage cannot see).
    let fine_ambiguous = fine_ranked.iter().skip(1).any(|&(dx, dy, score)| {
        (dx - bdx).abs().max((dy - bdy).abs()) > 1 && score >= bscore - AMBIGUITY_MARGIN
    });
    if fine_ambiguous {
        return None;
    }

    // Zero-shift margin for nonzero winners.
    let zero_score = score_at(before, after, width, height, 0, 0, full_rect(width, height))?;
    if (bdx != 0 || bdy != 0) && bscore - zero_score < MIN_ZERO_MARGIN {
        return None;
    }

    // Quadrant support: at least two quadrants must align well at the winner
    // (a fixed header/footer legitimately leaves the other two unsupported).
    let (mx, my) = (width / 2, height / 2);
    let quadrants = [
        (0, 0, mx, my),
        (mx, 0, width, my),
        (0, my, mx, height),
        (mx, my, width, height),
    ];
    let support = quadrants
        .iter()
        .filter_map(|&rect| score_at(before, after, width, height, bdx, bdy, rect))
        .filter(|&score| score >= bscore - QUADRANT_SUPPORT_TOL)
        .count();
    if support < MIN_QUADRANT_SUPPORT {
        return None;
    }

    // Sub-cell refinement from the score peak neighbours.
    let off_x = match (
        score_at(
            before,
            after,
            width,
            height,
            bdx - 1,
            bdy,
            full_rect(width, height),
        ),
        score_at(
            before,
            after,
            width,
            height,
            bdx + 1,
            bdy,
            full_rect(width, height),
        ),
    ) {
        (Some(sm), Some(sp)) => parabolic_offset(sm, bscore, sp),
        _ => 0.0,
    };
    let off_y = match (
        score_at(
            before,
            after,
            width,
            height,
            bdx,
            bdy - 1,
            full_rect(width, height),
        ),
        score_at(
            before,
            after,
            width,
            height,
            bdx,
            bdy + 1,
            full_rect(width, height),
        ),
    ) {
        (Some(sm), Some(sp)) => parabolic_offset(sm, bscore, sp),
        _ => 0.0,
    };
    Some((bdx as f64 + off_x, bdy as f64 + off_y, bscore))
}

// ---------------------------------------------------------------------------
// Input-activity clock + wakeup generation
// ---------------------------------------------------------------------------

static ACTIVITY_BASE: OnceLock<Instant> = OnceLock::new();
/// Milliseconds since base of the last noted input; `0` = never.
static LAST_ACTIVITY_MS: AtomicU64 = AtomicU64::new(0);
/// Wakeup generation: bumped by [`note_input_activity`] and [`wake`].
static ACTIVITY_STATE: Mutex<u64> = Mutex::new(0);
static ACTIVITY_CV: Condvar = Condvar::new();

fn activity_base() -> Instant {
    *ACTIVITY_BASE.get_or_init(Instant::now)
}

fn elapsed_ms() -> u64 {
    // Floor at 1 so millisecond truncation near the base instant can never
    // make a later reading smaller than a recorded stamp (`0` means never).
    (activity_base().elapsed().as_millis().min(u64::MAX as u128) as u64).max(1)
}

fn lock_activity() -> MutexGuard<'static, u64> {
    ACTIVITY_STATE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn bump_generation() {
    let mut guard = lock_activity();
    *guard = guard.wrapping_add(1);
    drop(guard);
    ACTIVITY_CV.notify_all();
}

/// Pure activity-window check (millisecond stamps; `last_ms == 0` = never).
fn activity_within(last_ms: u64, now_ms: u64, window_ms: u64) -> bool {
    last_ms != 0 && matches!(now_ms.checked_sub(last_ms), Some(elapsed) if elapsed <= window_ms)
}

/// Record user input activity now: stamps the activity clock and wakes any
/// [`wait_for_activity_change`] waiter (e.g. the draw-follow worker).
pub(crate) fn note_input_activity() {
    LAST_ACTIVITY_MS.store(elapsed_ms().max(1), Ordering::Release);
    bump_generation();
}

/// Wake [`wait_for_activity_change`] waiters without stamping activity
/// (e.g. a new follow group was registered and the worker should re-check).
pub(crate) fn wake() {
    bump_generation();
}

/// Whether input activity was noted within the last `window_ms` milliseconds.
pub(crate) fn input_active(window_ms: u64) -> bool {
    activity_within(
        LAST_ACTIVITY_MS.load(Ordering::Acquire),
        elapsed_ms(),
        window_ms,
    )
}

/// Current wakeup generation (see [`wait_for_activity_change`]).
pub(crate) fn activity_generation() -> u64 {
    *lock_activity()
}

/// Block until the generation differs from `previous` or `timeout` elapses;
/// returns the current generation. The generation also changes on
/// [`wake`], so callers re-check their own conditions after waking.
pub(crate) fn wait_for_activity_change(previous: u64, timeout: Duration) -> u64 {
    let mut guard = lock_activity();
    if *guard == previous && timeout > Duration::ZERO {
        guard = match ACTIVITY_CV.wait_timeout(guard, timeout) {
            Ok((guard, _)) => guard,
            Err(poison) => poison.into_inner().0,
        };
    }
    *guard
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_downscales_and_handles_empty_inputs() {
        let pixels = vec![255u8; 4 * 4 * 3];
        assert_eq!(luma_grid(&pixels, 4, 4, 2, 2), vec![255, 255, 255, 255]);
        assert!(luma_grid(&pixels, 0, 4, 2, 2).is_empty());
    }

    #[test]
    fn finds_known_shift_between_frames() {
        let width = 24usize;
        let height = 16usize;
        let mut before = vec![30u8; width * height];
        for y in 4..10 {
            for x in 4..16 {
                before[y * width + x] = 220;
            }
        }
        let shift = |dx: i32, dy: i32| {
            let mut after = vec![30u8; width * height];
            for y in 0..height as i32 {
                for x in 0..width as i32 {
                    let sx = x - dx;
                    let sy = y - dy;
                    if (0..width as i32).contains(&sx) && (0..height as i32).contains(&sy) {
                        after[(y as usize) * width + x as usize] =
                            before[(sy as usize) * width + sx as usize];
                    }
                }
            }
            after
        };
        let after = shift(2, 3);
        let result = best_shift_both_ways(&before, &after, width, height, 4, 4).unwrap();
        assert_eq!((result.0, result.1), (2, 3));
        assert!(result.2 > 0.9);
        assert!(best_shift_both_ways(&before, &after, 0, height, 4, 4).is_none());
    }

    /// Deterministic pseudo-random grid (LCG) with rich detail everywhere.
    fn random_grid(width: usize, height: usize, mut state: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(width * height);
        for _ in 0..width * height {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            out.push((state >> 33) as u8);
        }
        out
    }

    /// Shift content by `(dx, dy)`; vacated pixels get a constant fill that
    /// the overlap scoring never reads.
    fn shifted(src: &[u8], width: usize, height: usize, dx: i32, dy: i32) -> Vec<u8> {
        let mut out = vec![90u8; width * height];
        for y in 0..height as i32 {
            for x in 0..width as i32 {
                let (sx, sy) = (x - dx, y - dy);
                if (0..width as i32).contains(&sx) && (0..height as i32).contains(&sy) {
                    out[(y as usize) * width + x as usize] =
                        src[(sy as usize) * width + sx as usize];
                }
            }
        }
        out
    }

    #[test]
    fn refined_finds_known_shift() {
        let (w, h) = (64usize, 48usize);
        let before = random_grid(w, h, 0x1234_5678_9abc_def0);
        let after = shifted(&before, w, h, 3, -2);
        let (dx, dy, score) = best_shift_refined(&before, &after, w, h, 8, 8).expect("known shift");
        assert!((dx - 3.0).abs() < 0.75, "dx={dx}");
        assert!((dy + 2.0).abs() < 0.75, "dy={dy}");
        assert!(score > 0.9, "score={score}");
    }

    #[test]
    fn refined_accepts_zero_shift_on_detailed_frames() {
        let (w, h) = (64usize, 48usize);
        let before = random_grid(w, h, 0xdead_beef_cafe_f00d);
        let (dx, dy, score) =
            best_shift_refined(&before, &before, w, h, 8, 8).expect("static detailed frame");
        assert!(dx.abs() < 0.75 && dy.abs() < 0.75, "dx={dx} dy={dy}");
        assert!(score > 0.9);
    }

    #[test]
    fn refined_rejects_uniform_and_low_detail_frames() {
        let (w, h) = (64usize, 48usize);
        let uniform = vec![128u8; w * h];
        assert!(best_shift_refined(&uniform, &uniform, w, h, 8, 8).is_none());
        // Near-flat noise: stddev far below the detail floor.
        let flat: Vec<u8> = (0..w * h)
            .map(|i| 128 + ((i * 2654435761) >> 16) as u8 % 5)
            .collect();
        assert!(!grid_is_detailed(&flat, w, h));
        assert!(best_shift_refined(&flat, &flat, w, h, 8, 8).is_none());
    }

    #[test]
    fn refined_rejects_repeated_tiled_content() {
        let (w, h) = (64usize, 48usize);
        // Period-6 x period-5 tile: shifts by any tile multiple (and the
        // mirror candidates around a non-multiple shift) tie at the top.
        let tile: Vec<u8> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                ((x % 6) as u8 * 40).wrapping_add((y % 5) as u8 * 30)
            })
            .collect();
        assert!(grid_is_detailed(&tile, w, h));
        let by_period = shifted(&tile, w, h, 6, 0);
        assert!(best_shift_refined(&tile, &by_period, w, h, 10, 10).is_none());
        let off_period = shifted(&tile, w, h, 2, 0);
        assert!(best_shift_refined(&tile, &off_period, w, h, 10, 10).is_none());
    }

    #[test]
    fn refined_beats_coarse_only_precision_on_odd_shifts() {
        let (w, h) = (64usize, 48usize);
        // Smoothed (spatially correlated) content like a real frame: the
        // coarse stage must survive an odd fine-cell shift, which destroys
        // the coarse peak of uncorrelated per-cell noise.
        let blur = |src: &[u8]| {
            let mut out = src.to_vec();
            for y in 0..h {
                for x in 0..w {
                    let mut total = 0u32;
                    let mut count = 0u32;
                    for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                        for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                            total += src[yy * w + xx] as u32;
                            count += 1;
                        }
                    }
                    out[y * w + x] = (total / count) as u8;
                }
            }
            out
        };
        let before = blur(&blur(&random_grid(w, h, 0x0bad_5eed_1234_5678)));
        let after = shifted(&before, w, h, 5, 3);
        let (dx, dy, _) = best_shift_refined(&before, &after, w, h, 8, 8).expect("odd shift");
        // Coarse-only can only land on even fine offsets, so its x error is
        // at least one fine cell; the refined estimate must be closer.
        let (bc, cw, ch) = downsample_grid_2x(&before, w, h);
        let (ac, _, _) = downsample_grid_2x(&after, w, h);
        let (cdx, _, _) = best_shift_both_ways(&bc, &ac, cw, ch, 4, 4).expect("coarse shift");
        let coarse_err = (cdx as f64 * 2.0 - 5.0).abs();
        assert!(coarse_err >= 1.0, "coarse err={coarse_err}");
        assert!((dx - 5.0).abs() < coarse_err, "refined dx={dx}");
        assert!(
            (dx - 5.0).abs() < 0.75 && (dy - 3.0).abs() < 0.75,
            "dx={dx} dy={dy}"
        );
    }

    #[test]
    fn refined_rejects_unrelated_frames() {
        let (w, h) = (64usize, 48usize);
        let before = random_grid(w, h, 0x1111_2222_3333_4444);
        let after = random_grid(w, h, 0x5555_6666_7777_8888);
        assert!(best_shift_refined(&before, &after, w, h, 8, 8).is_none());
    }

    #[test]
    fn downsample_averages_2x2_blocks() {
        let grid = vec![0u8, 10, 20, 30];
        let (out, cw, ch) = downsample_grid_2x(&grid, 2, 2);
        assert_eq!((cw, ch), (1, 1));
        assert_eq!(out, vec![15]);
        assert!(downsample_grid_2x(&grid, 0, 2).0.is_empty());
    }

    #[test]
    fn parabolic_offset_peaks_between_cells() {
        assert!((parabolic_offset(0.5, 1.0, 0.5)).abs() < 1e-6);
        let right = parabolic_offset(0.5, 1.0, 0.9);
        assert!(right > 0.05 && right <= 0.5, "right={right}");
        let left = parabolic_offset(0.9, 1.0, 0.5);
        assert!(left < -0.05 && left >= -0.5, "left={left}");
        assert_eq!(parabolic_offset(1.0, 0.5, 1.0), 0.0);
    }

    #[test]
    fn activity_window_math() {
        assert!(!activity_within(0, 100, 1000));
        assert!(activity_within(100, 100, 0));
        assert!(activity_within(100, 1100, 1000));
        assert!(!activity_within(100, 1101, 1000));
        assert!(!activity_within(200, 100, 1000));
    }

    #[test]
    fn noted_activity_is_visible_and_bumps_generation() {
        let before_gen = activity_generation();
        note_input_activity();
        assert!(activity_generation() > before_gen);
        assert!(input_active(60_000));
        let gen = activity_generation();
        wake();
        assert!(activity_generation() > gen);
        // Waiting on the current generation with a zero timeout returns at once.
        assert_eq!(
            wait_for_activity_change(activity_generation(), Duration::ZERO),
            activity_generation()
        );
    }
}
