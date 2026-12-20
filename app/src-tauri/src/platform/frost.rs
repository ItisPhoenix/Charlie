//! Native frosted glass for notch-shaped windows: acrylic blur behind, clipped by a window region cut to each `Shape`.

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)] #[serde(rename_all = "camelCase")]
pub struct Shape {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub top_r: f64,
    pub bottom_r: f64,
    pub shoulder_w: f64,
    pub shoulder_h: f64,
}

fn valid(shape: &Shape) -> bool {
    let finite = [shape.x, shape.y, shape.w, shape.h, shape.top_r, shape.bottom_r, shape.shoulder_w, shape.shoulder_h].iter().all(|v| v.is_finite());
    finite && shape.w >= 1.0 && shape.h >= 1.0 && shape.w <= 8000.0 && shape.h <= 8000.0
}

/// Pure: the shape's outline (physical px: body, corner radii, concave shoulders) as a clockwise polygon from the top-left.
pub(crate) fn outline(shape: &Shape) -> Vec<(i32, i32)> {
    let Shape { x, y, w, h, .. } = *shape;
    let half = (w / 2.0).min(h / 2.0).max(0.0);
    let top_r = shape.top_r.clamp(0.0, half);
    let bottom_r = shape.bottom_r.clamp(0.0, half);
    let (sw, sh) = (shape.shoulder_w.max(0.0), shape.shoulder_h.clamp(0.0, h));
    let shoulders = sw > 0.0 && sh > 0.0;
    let mut points: Vec<(f64, f64)> = Vec::new();
    if shoulders {
        points.push((x - sw, y));
        points.push((x + w + sw, y));
        quad(&mut points, (x + w + sw, y), (x + w, y), (x + w, y + sh));
    } else {
        arc(&mut points, (x + top_r, y + top_r), top_r, 180.0, 270.0);
        arc(&mut points, (x + w - top_r, y + top_r), top_r, 270.0, 360.0);
    }
    arc(&mut points, (x + w - bottom_r, y + h - bottom_r), bottom_r, 0.0, 90.0);
    arc(&mut points, (x + bottom_r, y + h - bottom_r), bottom_r, 90.0, 180.0);
    if shoulders {
        points.push((x, y + sh));
        quad(&mut points, (x, y + sh), (x, y), (x - sw, y));
    }
    let mut out: Vec<(i32, i32)> = Vec::with_capacity(points.len());
    for (px, py) in points {
        let point = (px.round() as i32, py.round() as i32);
        if out.last() != Some(&point) {
            out.push(point);
        }
    }
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

fn steps(size: f64) -> usize {
    ((size / 2.0).ceil() as usize).clamp(4, 24)
}

/// A quarter arc in screen coordinates (y down): 0° points right, 90° down.
fn arc(points: &mut Vec<(f64, f64)>, centre: (f64, f64), radius: f64, from: f64, to: f64) {
    if radius <= 0.0 {
        points.push(centre);
        return;
    }
    let n = steps(radius);
    for i in 0..=n {
        let angle = (from + (to - from) * i as f64 / n as f64).to_radians();
        points.push((centre.0 + radius * angle.cos(), centre.1 + radius * angle.sin()));
    }
}

/// The shoulder's quadratic curve, matching the CSS mask path `M0 0 Q10 0 10 10`.
fn quad(points: &mut Vec<(f64, f64)>, start: (f64, f64), control: (f64, f64), end: (f64, f64)) {
    let n = steps((end.0 - start.0).abs().max((end.1 - start.1).abs()));
    for i in 0..=n {
        let t = i as f64 / n as f64;
        let u = 1.0 - t;
        points.push((u * u * start.0 + 2.0 * u * t * control.0 + t * t * end.0, u * u * start.1 + 2.0 * u * t * control.1 + t * t * end.1));
    }
}

#[cfg(windows)]
pub(crate) fn apply(window: &tauri::WebviewWindow, shapes: &[Shape]) {
    // Clips the window to the shapes and turns acrylic on; no shapes clears both, so nothing is ever cut off.
    use std::sync::atomic::{AtomicIsize, Ordering};
    use tauri::utils::config::WindowEffectsConfig;
    use tauri::window::Effect;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{CombineRgn, CreatePolygonRgn, DeleteObject, SetWindowRgn, RGN_OR, WINDING};
    static ON: [AtomicIsize; 2] = [AtomicIsize::new(0), AtomicIsize::new(0)];

    let Ok(hwnd) = window.hwnd() else { return };
    let handle = hwnd.0 as isize;
    let shapes: Vec<&Shape> = shapes.iter().filter(|shape| valid(shape)).collect();
    let was_on = ON.iter().any(|slot| slot.load(Ordering::Acquire) == handle);
    if shapes.is_empty() {
        unsafe { SetWindowRgn(hwnd.0 as _, std::ptr::null_mut(), 1) };
        if was_on {
            let _ = window.set_effects(None::<WindowEffectsConfig>);
            for slot in &ON {
                let _ = slot.compare_exchange(handle, 0, Ordering::AcqRel, Ordering::Acquire);
            }
        }
        return;
    }
    let mut region: windows_sys::Win32::Graphics::Gdi::HRGN = std::ptr::null_mut();
    for shape in shapes {
        let points: Vec<POINT> = outline(shape).into_iter().map(|(x, y)| POINT { x, y }).collect();
        if points.len() < 3 {
            continue;
        }
        let part = unsafe { CreatePolygonRgn(points.as_ptr(), points.len() as i32, WINDING) };
        if part.is_null() {
            continue;
        }
        if region.is_null() {
            region = part;
        } else {
            unsafe {
                CombineRgn(region, region, part, RGN_OR);
                DeleteObject(part);
            }
        }
    }
    if region.is_null() {
        return;
    }
    // On success the system owns the region; on failure it is ours to free.
    if unsafe { SetWindowRgn(hwnd.0 as _, region, 1) } == 0 {
        unsafe { DeleteObject(region) };
    }
    if !was_on {
        let effects = WindowEffectsConfig { effects: vec![Effect::Acrylic], ..Default::default() };
        if window.set_effects(Some(effects)).is_ok() {
            for slot in &ON {
                if slot.compare_exchange(0, handle, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                    break;
                }
            }
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn apply(_window: &tauri::WebviewWindow, _shapes: &[Shape]) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(top_r: f64, bottom_r: f64, shoulder: f64) -> Shape {
        Shape { x: 10.0, y: 0.0, w: 300.0, h: 36.0, top_r, bottom_r, shoulder_w: shoulder, shoulder_h: shoulder }
    }

    #[test]
    fn a_shouldered_island_spans_its_shoulders_on_top_and_its_body_below() {
        let points = outline(&shape(0.0, 14.0, 10.0));
        assert_eq!(points[0], (0, 0), "starts at the left shoulder's tip on the screen edge");
        assert!(points.contains(&(320, 0)), "the right shoulder's tip");
        assert!(points.iter().all(|&(x, y)| (0..=320).contains(&x) && (0..=36).contains(&y)));
        assert!(points.iter().filter(|&&(_, y)| y > 10).all(|&(x, _)| (10..=310).contains(&x)), "below the shoulders only the body");
        assert!(points.contains(&(24, 36)) && points.contains(&(296, 36)), "bottom corners rounded by 14");
        assert!(!points.contains(&(10, 36)), "no square bottom corner");
    }

    #[test]
    fn a_pill_rounds_all_four_corners_and_skips_shoulders() {
        let pill = Shape { x: 0.0, y: 0.0, w: 200.0, h: 40.0, top_r: 20.0, bottom_r: 20.0, shoulder_w: 0.0, shoulder_h: 0.0 };
        let points = outline(&pill);
        for corner in [(0, 0), (200, 0), (200, 40), (0, 40)] {
            assert!(!points.contains(&corner), "{corner:?} is rounded off");
        }
        assert!(points.contains(&(0, 20)) && points.contains(&(200, 20)) && points.contains(&(20, 0)));
        assert!(points.iter().all(|&(x, y)| (0..=200).contains(&x) && (0..=40).contains(&y)));
    }

    #[test]
    fn radii_are_clamped_and_bad_shapes_are_refused() {
        let points = outline(&Shape { x: 0.0, y: 0.0, w: 20.0, h: 10.0, top_r: 99.0, bottom_r: 99.0, shoulder_w: 0.0, shoulder_h: 0.0 });
        assert!(points.iter().all(|&(x, y)| (0..=20).contains(&x) && (0..=10).contains(&y)));
        assert!(!valid(&Shape { w: f64::NAN, ..shape(0.0, 0.0, 0.0) }));
        assert!(!valid(&Shape { w: 0.0, ..shape(0.0, 0.0, 0.0) }));
        assert!(valid(&shape(0.0, 14.0, 10.0)));
    }
}
