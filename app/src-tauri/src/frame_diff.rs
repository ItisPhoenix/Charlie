//! Coarse 16×9 luma signatures for change-gated screen frames (used by hands-free Live).

const GRID_W: usize = 16;
const GRID_H: usize = 9;
const CHANGE_THRESHOLD: f32 = 6.0;

fn gray_grid(bgra: &[u8], width: u32, height: u32, grid_w: usize, grid_h: usize) -> Vec<u8> {
    if width == 0 || height == 0 || grid_w == 0 || grid_h == 0 {
        return Vec::new();
    }
    let mut out = vec![0u8; grid_w * grid_h];
    let stride = (width as usize) * 4;
    if bgra.len() < stride * height as usize {
        return Vec::new();
    }
    for gy in 0..grid_h {
        let y = ((gy as u32 * height) / grid_h as u32).min(height - 1);
        for gx in 0..grid_w {
            let x = ((gx as u32 * width) / grid_w as u32).min(width - 1);
            let index = y as usize * stride + x as usize * 4;
            let blue = f32::from(bgra[index]);
            let green = f32::from(bgra[index + 1]);
            let red = f32::from(bgra[index + 2]);
            out[gy * grid_w + gx] = (0.114 * blue + 0.587 * green + 0.299 * red).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn grid_change(a: &[u8], b: &[u8]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return f32::INFINITY;
    }
    let sum: u64 = a.iter().zip(b).map(|(x, y)| u64::from(x.abs_diff(*y))).sum();
    sum as f32 / a.len() as f32
}

/// Coarse 16×9 brightness grid used to tell whether a screen frame changed enough to send again.
pub(crate) fn frame_signature(bgra: &[u8], width: u32, height: u32) -> Vec<u8> {
    gray_grid(bgra, width, height, GRID_W, GRID_H)
}

/// True when the signature differs from the last sent frame by at least the threshold.
pub(crate) fn signature_changed(before: &[u8], after: &[u8]) -> bool {
    !before.is_empty() && grid_change(before, after) >= CHANGE_THRESHOLD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_detection_sees_a_new_dialog_and_ignores_a_still_screen() {
        let still = vec![100u8; GRID_W * GRID_H];
        assert_eq!(grid_change(&still, &still), 0.0);
        let mut changed = still.clone();
        for value in changed.iter_mut().take(40) {
            *value = 180;
        }
        assert!(grid_change(&still, &changed) >= CHANGE_THRESHOLD);
        assert!(grid_change(&[], &still).is_infinite());
    }

    #[test]
    fn gray_grid_reads_brightness_from_bgra() {
        let pixels = [0u8, 0, 255, 255].repeat(4);
        let grid = gray_grid(&pixels, 2, 2, 2, 2);
        assert_eq!(grid.len(), 4);
        assert!(grid.iter().all(|value| *value >= 75 && *value <= 77));
        assert!(gray_grid(&[], 0, 0, 2, 2).is_empty());
    }
}
