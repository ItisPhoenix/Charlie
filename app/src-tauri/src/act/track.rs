//! Pure motion tracking math: frame-difference centroids, least-squares motion fits and line intersections.

/// Per-channel difference above which a pixel counts as changed by a moving blob.
const MOVING_PIXEL_THRESHOLD: u8 = 24;
/// Difference masks smaller than this are noise, not a moving blob.
const MIN_CHANGED_PIXELS: usize = 3;
/// Recent samples used by the constant-acceleration least-squares fit.
pub(crate) const FIT_WINDOW: usize = 12;

/// Fitted motion at `at_ms`: position, velocity and acceleration in pixels and milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Motion {
    pub at_ms: f64,
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub ax: f64,
    pub ay: f64,
    pub samples: usize,
}

impl Motion {
    pub(crate) fn position_at(&self, ms: f64) -> (f64, f64) {
        let dt = ms - self.at_ms;
        (
            self.x + self.vx * dt + 0.5 * self.ax * dt * dt,
            self.y + self.vy * dt + 0.5 * self.ay * dt * dt,
        )
    }

    pub(crate) fn speed(&self) -> f64 {
        self.vx.hypot(self.vy)
    }
}

/// A vertical or horizontal line in physical desktop pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Line {
    Vertical(f64),
    Horizontal(f64),
}

/// Predicted point and time offset from the fit's reference sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Crossing {
    pub point: (f64, f64),
    pub eta_ms: f64,
}

/// Pure: centroid (pixel-centre coordinates) of pixels that changed between two BGRA frames.
pub(crate) fn moving_centroid(before: &[u8], after: &[u8], width: u32, height: u32) -> Option<(f64, f64)> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))?;
    if before.len() < expected || after.len() < expected {
        return None;
    }
    let width_usize = width as usize;
    let mut sum_x = 0u64;
    let mut sum_y = 0u64;
    let mut count = 0usize;
    for y in 0..height as usize {
        let row = y * width_usize;
        for x in 0..width_usize {
            let index = (row + x) * 4;
            if (0..3).any(|channel| before[index + channel].abs_diff(after[index + channel]) > MOVING_PIXEL_THRESHOLD) {
                sum_x += x as u64;
                sum_y += y as u64;
                count += 1;
            }
        }
    }
    (count >= MIN_CHANGED_PIXELS).then(|| {
        (
            sum_x as f64 / count as f64 + 0.5,
            sum_y as f64 / count as f64 + 0.5,
        )
    })
}

fn solve_linear(a: &mut [[f64; 3]; 3], b: &mut [f64; 3], size: usize) -> Option<[f64; 3]> {
    for column in 0..size {
        let pivot = (column..size).max_by(|&left, &right| a[left][column].abs().total_cmp(&a[right][column].abs()))?;
        if a[pivot][column].abs() < 1e-12 {
            return None;
        }
        if pivot != column {
            a.swap(pivot, column);
            b.swap(pivot, column);
        }
        for row in (column + 1)..size {
            let factor = a[row][column] / a[column][column];
            if factor == 0.0 {
                continue;
            }
            for k in column..size {
                a[row][k] -= factor * a[column][k];
            }
            b[row] -= factor * b[column];
        }
    }
    let mut solution = [0.0f64; 3];
    for row in (0..size).rev() {
        let mut value = b[row];
        for k in (row + 1)..size {
            value -= a[row][k] * solution[k];
        }
        solution[row] = value / a[row][row];
    }
    Some(solution)
}

fn fit_axis(samples: &[(f64, f64, f64)], t_ref: f64, axis: usize, quadratic: bool) -> Option<[f64; 3]> {
    let value = |sample: &(f64, f64, f64)| if axis == 0 { sample.1 } else { sample.2 };
    if quadratic {
        let mut matrix = [[0.0f64; 3]; 3];
        let mut rhs = [0.0f64; 3];
        for sample in samples {
            let dt = sample.0 - t_ref;
            let basis = [1.0, dt, 0.5 * dt * dt];
            for row in 0..3 {
                rhs[row] += basis[row] * value(sample);
                for column in 0..3 {
                    matrix[row][column] += basis[row] * basis[column];
                }
            }
        }
        return solve_linear(&mut matrix, &mut rhs, 3);
    }
    let mut matrix = [[0.0f64; 3]; 3];
    let mut rhs = [0.0f64; 3];
    for sample in samples {
        let dt = sample.0 - t_ref;
        matrix[0][0] += 1.0;
        matrix[0][1] += dt;
        matrix[1][0] += dt;
        matrix[1][1] += dt * dt;
        rhs[0] += value(sample);
        rhs[1] += dt * value(sample);
    }
    let solution = solve_linear(&mut matrix, &mut rhs, 2)?;
    Some([solution[0], solution[1], 0.0])
}

/// Pure: constant-velocity/acceleration least-squares fit over the last [`FIT_WINDOW`] samples,
/// each `(t_ms, x, y)`. Uses quadratic terms when at least three samples span time.
pub(crate) fn fit_motion(samples: &[(f64, f64, f64)]) -> Option<Motion> {
    let window = &samples[samples.len().saturating_sub(FIT_WINDOW)..];
    if window.len() < 2 || window.iter().any(|(t, x, y)| !t.is_finite() || !x.is_finite() || !y.is_finite()) {
        return None;
    }
    let t_ref = window.last()?.0;
    if window.first()?.0 - t_ref == 0.0 {
        return None;
    }
    let quadratic = window.len() >= 3;
    let (x, y) = match (
        fit_axis(window, t_ref, 0, quadratic),
        fit_axis(window, t_ref, 1, quadratic),
    ) {
        (Some(x), Some(y)) => (x, y),
        _ => (
            fit_axis(window, t_ref, 0, false)?,
            fit_axis(window, t_ref, 1, false)?,
        ),
    };
    Some(Motion {
        at_ms: t_ref,
        x: x[0],
        y: y[0],
        vx: x[1],
        vy: y[1],
        ax: x[2],
        ay: y[2],
        samples: window.len(),
    })
}

fn first_future_root(p: f64, v: f64, a: f64, target: f64) -> Option<f64> {
    let distance = p - target;
    if a.abs() < 1e-9 {
        if v.abs() < 1e-9 {
            return None;
        }
        let time = -distance / v;
        return (time >= 0.0).then_some(time);
    }
    // 0.5 a t^2 + v t + distance = 0
    let discriminant = v * v - 2.0 * a * distance;
    if discriminant < 0.0 {
        return None;
    }
    let root = discriminant.sqrt();
    let candidates = [(-v + root) / a, (-v - root) / a];
    candidates
        .into_iter()
        .filter(|time| time.is_finite() && *time >= 0.0)
        .fold(None, |best: Option<f64>, time| Some(best.map_or(time, |old| old.min(time))))
}

/// Pure: first future crossing of a vertical or horizontal line by the fitted path.
pub(crate) fn predict_line_crossing(motion: &Motion, line: Line) -> Option<Crossing> {
    if ![motion.at_ms, motion.x, motion.y, motion.vx, motion.vy, motion.ax, motion.ay].iter().all(|value| value.is_finite()) {
        return None;
    }
    let (eta_ms, point) = match line {
        Line::Vertical(line_x) => {
            let eta = first_future_root(motion.x, motion.vx, motion.ax, line_x)?;
            (eta, (line_x, motion.y + motion.vy * eta + 0.5 * motion.ay * eta * eta))
        }
        Line::Horizontal(line_y) => {
            let eta = first_future_root(motion.y, motion.vy, motion.ay, line_y)?;
            let point = (motion.x + motion.vx * eta + 0.5 * motion.ax * eta * eta, line_y);
            (eta, point)
        }
    };
    Some(Crossing { point, eta_ms })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32, blocks: &[(u32, u32)]) -> Vec<u8> {
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        for pixel in pixels.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
        for &(left, top) in blocks {
            for y in top..top + 2 {
                for x in left..left + 2 {
                    let index = ((y * width + x) * 4) as usize;
                    pixels[index] = 255;
                    pixels[index + 1] = 255;
                    pixels[index + 2] = 255;
                }
            }
        }
        pixels
    }

    #[test]
    fn moving_centroid_finds_the_changed_pixels_midpoint() {
        let before = frame(20, 10, &[(4, 4)]);
        let after = frame(20, 10, &[(14, 4)]);
        // Old block centre x=5.0, new block centre x=15.0; the changed-pixel centroid is their midpoint.
        let (cx, cy) = moving_centroid(&before, &after, 20, 10).expect("centroid");
        assert!((cx - 10.0).abs() < 1e-6, "{cx}");
        assert!((cy - 5.0).abs() < 1e-6, "{cy}");
    }

    #[test]
    fn moving_centroid_ignores_static_frames_flicker_and_bad_buffers() {
        let base = frame(20, 10, &[(4, 4)]);
        assert_eq!(moving_centroid(&base, &base, 20, 10), None);
        let mut flicker = base.clone();
        flicker[(4 * 20 + 4) * 4] = 10; // below the per-channel threshold
        assert_eq!(moving_centroid(&base, &flicker, 20, 10), None);
        let mut two_pixels = base.clone();
        for index in [0usize, 4] {
            two_pixels[index] = 255;
        }
        assert_eq!(moving_centroid(&base, &two_pixels, 20, 10), None, "too few changed pixels is noise");
        assert_eq!(moving_centroid(&[], &base, 20, 10), None);
        assert_eq!(moving_centroid(&base, &base, 0, 10), None);
    }

    #[test]
    fn linear_fit_recovers_constant_velocity() {
        let samples = [(0.0, 10.0, 20.0), (10.0, 20.0, 15.0), (20.0, 30.0, 10.0), (30.0, 40.0, 5.0)];
        let motion = fit_motion(&samples).expect("fit");
        assert_eq!(motion.at_ms, 30.0);
        assert!((motion.x - 40.0).abs() < 1e-6 && (motion.y - 5.0).abs() < 1e-6);
        assert!((motion.vx - 1.0).abs() < 1e-6 && (motion.vy + 0.5).abs() < 1e-6, "{motion:?}");
        assert!(motion.ax.abs() < 1e-6 && motion.ay.abs() < 1e-6);
        let (px, py) = motion.position_at(40.0);
        assert!((px - 50.0).abs() < 1e-6 && (py - 0.0).abs() < 1e-6);
    }

    #[test]
    fn quadratic_fit_recovers_constant_acceleration_over_recent_window() {
        let mut samples = Vec::new();
        for step in 0..20 {
            let t = step as f64 * 10.0;
            // x starts at 5, v=2, a=1; y starts at 100, v=-1, a=-2.
            let x = 5.0 + 2.0 * t + 0.5 * t * t;
            let y = 100.0 - t - 0.5 * 2.0 * t * t;
            samples.push((t, x, y));
        }
        let motion = fit_motion(&samples).expect("fit");
        assert_eq!(motion.samples, FIT_WINDOW, "only the last N samples are used");
        assert_eq!(motion.at_ms, 190.0);
        assert!((motion.vx - (2.0 + 190.0)).abs() < 1e-4, "{motion:?}");
        assert!((motion.ax - 1.0).abs() < 1e-4);
        assert!((motion.vy - (-1.0 - 2.0 * 190.0)).abs() < 1e-4);
        assert!((motion.ay + 2.0).abs() < 1e-4);
    }

    #[test]
    fn least_squares_averages_noisy_samples_instead_of_fitting_one_endpoint() {
        let samples = [(0.0, 0.0, 0.0), (10.0, 12.0, 0.0), (20.0, 18.0, 0.0), (30.0, 29.0, 0.0)];
        let motion = fit_motion(&samples).expect("fit");
        assert!((motion.x - 28.45).abs() < 1e-6, "least-squares value at t=30: {motion:?}");
        assert!((motion.vx - 0.855).abs() < 1e-6, "least-squares velocity at t=30: {motion:?}");
        assert!((motion.ax + 0.005).abs() < 1e-9, "{motion:?}");
    }

    #[test]
    fn fit_needs_two_distinct_samples() {
        assert!(fit_motion(&[(0.0, 1.0, 1.0)]).is_none());
        assert!(fit_motion(&[(5.0, 1.0, 1.0), (5.0, 2.0, 2.0)]).is_none());
        assert!(fit_motion(&[(0.0, f64::NAN, 1.0), (1.0, 1.0, 1.0)]).is_none());
    }

    #[test]
    fn line_crossing_predicts_point_and_time_for_velocity_and_acceleration() {
        let constant = Motion { at_ms: 100.0, x: 100.0, y: 50.0, vx: 0.2, vy: 0.1, ax: 0.0, ay: 0.0, samples: 4 };
        let vertical = predict_line_crossing(&constant, Line::Vertical(300.0)).expect("vertical crossing");
        assert!((vertical.eta_ms - 1000.0).abs() < 1e-6);
        assert!((vertical.point.0 - 300.0).abs() < 1e-6 && (vertical.point.1 - 150.0).abs() < 1e-6);
        let horizontal = predict_line_crossing(&constant, Line::Horizontal(100.0)).expect("horizontal crossing");
        assert!((horizontal.eta_ms - 500.0).abs() < 1e-6);
        assert!((horizontal.point.0 - 200.0).abs() < 1e-6 && (horizontal.point.1 - 100.0).abs() < 1e-6);

        let accelerating = Motion { at_ms: 0.0, x: 0.0, y: 10.0, vx: 0.1, vy: 0.0, ax: 0.001, ay: 0.0, samples: 5 };
        // x(t)=0.1t+0.0005t^2=600 at t=1000 ms; y=10.
        let crossing = predict_line_crossing(&accelerating, Line::Vertical(600.0)).expect("accel crossing");
        assert!((crossing.eta_ms - 1000.0).abs() < 1e-5, "{crossing:?}");
        assert!((crossing.point.1 - 10.0).abs() < 1e-6);
    }

    #[test]
    fn line_crossing_is_none_when_receding_or_static() {
        let receding = Motion { at_ms: 0.0, x: 100.0, y: 0.0, vx: 0.1, vy: 0.0, ax: 0.0, ay: 0.0, samples: 3 };
        assert_eq!(predict_line_crossing(&receding, Line::Vertical(50.0)), None);
        let still = Motion { at_ms: 0.0, x: 10.0, y: 20.0, vx: 0.0, vy: 0.0, ax: 0.0, ay: 0.0, samples: 3 };
        assert_eq!(predict_line_crossing(&still, Line::Vertical(100.0)), None);
        let diagonal = Motion { at_ms: 0.0, x: 0.0, y: 0.0, vx: 1.0, vy: 1.0, ax: 0.0, ay: 0.0, samples: 3 };
        // Moving away from y=-10; quadratic path along the same ray never reaches it in the future.
        assert_eq!(predict_line_crossing(&diagonal, Line::Horizontal(-10.0)), None);
    }

    #[test]
    fn motion_primitives_fail_closed_on_bad_buffers_and_non_finite_fits() {
        let mut base = frame(8, 8, &[]);
        base[0] = 100;
        let mut at_threshold = base.clone();
        at_threshold[0] = 124;
        assert_eq!(moving_centroid(&base, &at_threshold, 8, 8), None, "diff of 24 is not above threshold");
        let mut above = base.clone();
        above[0] = 125;
        assert_eq!(moving_centroid(&base, &above, 8, 8), None, "one pixel is still noise");
        let mut three = base.clone();
        three[4] = 200;
        three[8] = 200;
        three[12] = 200;
        let centroid = moving_centroid(&base, &three, 8, 8).expect("three changed pixels");
        assert!((centroid.0 - 2.5).abs() < 1e-9 && (centroid.1 - 0.5).abs() < 1e-9, "{centroid:?}");
        let mut alpha_only = base.clone();
        alpha_only[3] = 0;
        assert_eq!(moving_centroid(&base, &alpha_only, 8, 8), None, "alpha channel is ignored");
        assert_eq!(moving_centroid(&base, &base, u32::MAX, u32::MAX), None);
        assert_eq!(moving_centroid(&base, &base, 8, 0), None);
        assert_eq!(moving_centroid(&base[..base.len() - 1], &base, 8, 8), None);

        assert!(fit_motion(&[]).is_none());
        assert!(fit_motion(&[(0.0, 0.0, 0.0), (1.0, f64::INFINITY, 0.0)]).is_none());
        assert!(fit_motion(&[(0.0, 0.0, 0.0), (0.0, 0.0, 0.0)]).is_none());
        let samples: Vec<(f64, f64, f64)> = (0..40).map(|i| (i as f64, i as f64 * 2.0, 0.0)).collect();
        let fit = fit_motion(&samples).expect("constant velocity");
        assert_eq!(fit.samples, FIT_WINDOW);
        let (x, _) = fit.position_at(100.0);
        assert!((x - 200.0).abs() < 1e-6);

        let nan = Motion { at_ms: 0.0, x: f64::NAN, y: 0.0, vx: 1.0, vy: 0.0, ax: 0.0, ay: 0.0, samples: 2 };
        assert_eq!(predict_line_crossing(&nan, Line::Vertical(10.0)), None);
        let infinite = Motion { at_ms: 0.0, x: 0.0, y: 0.0, vx: f64::INFINITY, vy: 0.0, ax: 0.0, ay: 0.0, samples: 2 };
        assert_eq!(predict_line_crossing(&infinite, Line::Vertical(10.0)), None);
        let accelerating = Motion { at_ms: 0.0, x: 0.0, y: 0.0, vx: 0.0, vy: 0.0, ax: 2.0, ay: 0.0, samples: 3 };
        let crossing = predict_line_crossing(&accelerating, Line::Vertical(10.0)).expect("accelerating crossing");
        assert!((crossing.eta_ms - 10.0_f64.sqrt()).abs() < 1e-6, "{crossing:?}");
        assert_eq!(predict_line_crossing(&accelerating, Line::Vertical(-10.0)), None);
        assert!(fit_motion(&[(0.0, 0.0, 0.0), (f64::NAN, 1.0, 1.0)]).is_none());
    }
}
