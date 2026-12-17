//! Built-in WinRT OCR for the local fast lane and icon/canvas fallback.

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OcrWord {
    pub text: String,
    /// Physical screen pixels `(left, top, right, bottom)`.
    pub rect: (i32, i32, i32, i32),
}

fn ocr_pixels_valid(bgra: &[u8], width: u32, height: u32) -> bool {
    width > 0
        && height > 0
        && (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .is_some_and(|needed| bgra.len() >= needed)
}

/// Longest-side cap: never upscale, keep aspect ratio, floor to >= 1px.
fn capped_dims(width: u32, height: u32, max_dim: u32) -> (u32, u32) {
    if width <= max_dim && height <= max_dim {
        return (width, height);
    }
    let longest = u64::from(width.max(height));
    let cap = |side: u32| (((u64::from(side) * u64::from(max_dim)) / longest) as u32).max(1);
    (cap(width), cap(height))
}

/// Area-average downscale keeping BGRA channel order (unlike the RGBA photo
/// path in `screen_capture`), alpha forced opaque like `recognize_bgra`.
fn downscale_bgra_area_average(
    bgra: &[u8],
    width: u32,
    height: u32,
    out_width: u32,
    out_height: u32,
) -> Option<Vec<u8>> {
    if out_width == 0
        || out_height == 0
        || out_width > width
        || out_height > height
        || !ocr_pixels_valid(bgra, width, height)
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
    let mut out = vec![0u8; (out_width as usize) * (out_height as usize) * 4];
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
            let o = ((y * out_width + x) * 4) as usize;
            out[o] = (sum[0] / count) as u8;
            out[o + 1] = (sum[1] / count) as u8;
            out[o + 2] = (sum[2] / count) as u8;
            out[o + 3] = 255;
        }
    }
    Some(out)
}

fn rect_to_original(
    rect: (i32, i32, i32, i32),
    width: u32,
    height: u32,
    scaled_width: u32,
    scaled_height: u32,
) -> (i32, i32, i32, i32) {
    let sx = width as f64 / scaled_width.max(1) as f64;
    let sy = height as f64 / scaled_height.max(1) as f64;
    let map_x = |value: i32| ((value as f64 * sx).round() as i32).clamp(0, width as i32);
    let map_y = |value: i32| ((value as f64 * sy).round() as i32).clamp(0, height as i32);
    (
        map_x(rect.0),
        map_y(rect.1),
        map_x(rect.2),
        map_y(rect.3),
    )
}

/// Like [`recognize_bgra`], but area-average downscales BGRA first when the
/// longest side exceeds `max_dim` (WinRT OCR rejects oversized bitmaps) and
/// maps word rects back into the original pixel coordinates.
pub(crate) fn recognize_bgra_capped(
    bgra: &[u8],
    width: u32,
    height: u32,
    max_dim: u32,
) -> Result<Vec<OcrWord>, String> {
    if max_dim == 0 || !ocr_pixels_valid(bgra, width, height) {
        return Err("OCR source pixels invalid".into());
    }
    let (scaled_width, scaled_height) = capped_dims(width, height, max_dim);
    if scaled_width == width && scaled_height == height {
        return recognize_bgra(bgra, width, height);
    }
    let scaled = downscale_bgra_area_average(bgra, width, height, scaled_width, scaled_height)
        .ok_or("OCR source pixels invalid")?;
    let words = recognize_bgra(&scaled, scaled_width, scaled_height)?;
    Ok(words
        .into_iter()
        .map(|word| OcrWord {
            text: word.text,
            rect: rect_to_original(word.rect, width, height, scaled_width, scaled_height),
        })
        .collect())
}

/// Words on a captured monitor frame, in desktop pixels.
pub(crate) fn recognize_frame(frame: &crate::platform::capture_dxgi::CapturedFrame) -> Result<Vec<OcrWord>, String> {
    let words = recognize_bgra_capped(&frame.bgra, frame.width, frame.height, max_dimension())?;
    let (mx, my, mw, mh) = frame.monitor;
    let sx = if frame.width > 0 { mw as f64 / frame.width as f64 } else { 1.0 };
    let sy = if frame.height > 0 { mh as f64 / frame.height as f64 } else { 1.0 };
    Ok(words
        .into_iter()
        .map(|word| OcrWord {
            text: word.text,
            rect: (
                mx + (word.rect.0 as f64 * sx).round() as i32,
                my + (word.rect.1 as f64 * sy).round() as i32,
                mx + (word.rect.2 as f64 * sx).round() as i32,
                my + (word.rect.3 as f64 * sy).round() as i32,
            ),
        })
        .collect())
}

/// Capture the active monitor once and recognize its words in desktop pixels.
pub(crate) fn recognize_active_monitor() -> Result<Vec<OcrWord>, String> {
    let monitor = crate::platform::monitors::active_monitor_rect().ok_or("no active monitor")?;
    let frame = crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor))?;
    recognize_frame(&frame)
}

#[cfg(windows)]
fn max_dimension() -> u32 {
    windows::Media::Ocr::OcrEngine::MaxImageDimension().unwrap_or(2600)
}

#[cfg(not(windows))]
fn max_dimension() -> u32 {
    2600
}

/// Joins words into lines: a word continues the line when it shares the row (vertical overlap over half the shorter
/// height) and starts within 1.5 heights of the previous word's end.
pub(crate) fn lines(words: Vec<OcrWord>) -> Vec<OcrWord> {
    let mut out: Vec<OcrWord> = Vec::new();
    for word in words {
        if let Some(line) = out.last_mut() {
            let (l, w) = (line.rect, word.rect);
            let shorter = (l.3 - l.1).min(w.3 - w.1).max(1);
            let overlap = l.3.min(w.3) - l.1.max(w.1);
            let gap = w.0 - l.2;
            if overlap * 2 > shorter && gap >= -shorter && gap * 2 <= shorter * 3 {
                line.text.push(' ');
                line.text.push_str(&word.text);
                line.rect = (l.0.min(w.0), l.1.min(w.1), l.2.max(w.2), l.3.max(w.3));
                continue;
            }
        }
        out.push(word);
    }
    out
}

#[cfg(windows)]
pub(crate) fn recognize_bgra(
    bgra: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<OcrWord>, String> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    if !ocr_pixels_valid(bgra, width, height) {
        return Err("OCR source pixels invalid".into());
    }
    let mut pixels = bgra[..(width as usize) * (height as usize) * 4].to_vec();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    let writer = DataWriter::new().map_err(|e| format!("OCR buffer failed: {e}"))?;
    writer
        .WriteBytes(&pixels)
        .map_err(|e| format!("OCR buffer write failed: {e}"))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|e| format!("OCR buffer detach failed: {e}"))?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
    )
    .map_err(|e| format!("OCR bitmap failed: {e}"))?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|e| format!("OCR engine unavailable: {e}"))?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("OCR recognize failed: {e}"))?
        .get()
        .map_err(|e| format!("OCR result failed: {e}"))?;
    let lines = result
        .Lines()
        .map_err(|e| format!("OCR lines failed: {e}"))?;
    let mut words = Vec::new();
    for line in lines {
        let words_view = match line.Words() {
            Ok(view) => view,
            Err(_) => continue,
        };
        for word in words_view {
            let Ok(text) = word.Text() else { continue };
            let text = text.to_string();
            if text.trim().is_empty() {
                continue;
            }
            let Ok(rect) = word.BoundingRect() else { continue };
            words.push(OcrWord {
                text,
                rect: (
                    rect.X.round() as i32,
                    rect.Y.round() as i32,
                    (rect.X + rect.Width).round() as i32,
                    (rect.Y + rect.Height).round() as i32,
                ),
            });
        }
    }
    Ok(words)
}

#[cfg(not(windows))]
pub(crate) fn recognize_bgra(
    _bgra: &[u8],
    _width: u32,
    _height: u32,
) -> Result<Vec<OcrWord>, String> {
    Err("WinRT OCR is only available on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_on_one_row_join_and_far_or_lower_words_do_not() {
        let word = |text: &str, rect| OcrWord { text: text.into(), rect };
        let joined = lines(vec![
            word("Save", (100, 10, 140, 30)),
            word("as", (148, 12, 165, 30)),
            word("Cancel", (400, 10, 460, 30)),
            word("Next", (100, 60, 140, 80)),
        ]);
        let texts: Vec<_> = joined.iter().map(|w| (w.text.as_str(), w.rect)).collect();
        assert_eq!(texts, vec![("Save as", (100, 10, 165, 30)), ("Cancel", (400, 10, 460, 30)), ("Next", (100, 60, 140, 80))]);
    }

    #[test]
    fn rejects_invalid_pixels() {
        assert!(recognize_bgra(&[], 0, 10).is_err());
        assert!(recognize_bgra(&[0; 4], 2, 2).is_err());
        assert!(recognize_bgra_capped(&[], 0, 10, 1600).is_err());
        assert!(recognize_bgra_capped(&[0; 4], 2, 2, 1600).is_err());
        assert!(recognize_bgra_capped(&[0; 16], 2, 2, 0).is_err());
    }

    #[test]
    fn capped_dims_never_upscale_and_preserve_aspect() {
        assert_eq!(capped_dims(3200, 1800, 1600), (1600, 900));
        assert_eq!(capped_dims(800, 600, 1600), (800, 600));
        assert_eq!(capped_dims(1601, 10, 1600), (1600, 9));
        assert_eq!(capped_dims(10, 1601, 1600), (9, 1600));
    }

    #[test]
    fn area_average_downscale_keeps_bgra_order_and_opaque_alpha() {
        // 2x2 BGRA -> 1x1: channel means are B=15, G=30, R=45 (order kept).
        let bgra = [0, 0, 0, 0, 10, 20, 30, 128, 20, 40, 60, 255, 30, 60, 90, 255];
        assert_eq!(
            downscale_bgra_area_average(&bgra, 2, 2, 1, 1),
            Some(vec![15, 30, 45, 255])
        );
        assert_eq!(downscale_bgra_area_average(&bgra, 2, 2, 3, 1), None);
        assert_eq!(downscale_bgra_area_average(&[0; 4], 2, 2, 1, 1), None);
    }

    #[test]
    fn scaled_word_rects_map_back_to_original_pixels() {
        assert_eq!(
            rect_to_original((160, 90, 320, 180), 3200, 1800, 1600, 900),
            (320, 180, 640, 360)
        );
        assert_eq!(
            rect_to_original((-5, -5, 2000, 1200), 3200, 1800, 1600, 900),
            (0, 0, 3200, 1800)
        );
    }

    #[test]
    #[ignore = "reads the live desktop through DXGI"]
    fn probe_live_ocr() {
        let monitor = crate::platform::monitors::active_monitor_rect().expect("monitor");
        let (_, _, frame) = crate::platform::screen_capture::capture_question(monitor).expect("capture");
        let frame = frame.expect("DXGI frame");
        let lit = frame.bgra.chunks_exact(4).filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 30).count();
        println!("frame {}x{} monitor {:?}, lit pixels {lit}", frame.width, frame.height, frame.monitor);
        let words = recognize_frame(&frame).expect("OCR");
        println!("{} words: {:?}", words.len(), words.iter().take(8).collect::<Vec<_>>());
    }
}
