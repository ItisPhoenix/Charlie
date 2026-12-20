//! Frame gating: tells Live and Classic whether a screen frame and item list need sending at all.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::act::{ItemSnapshot, ScreenSummary};

pub(crate) const GRID_W: usize = 32;
pub(crate) const GRID_H: usize = 18;
pub(crate) const DEFAULT_THRESHOLD: f32 = 2.0;
/// Text brains receive the full item list on every fifth detected screen change.
pub(crate) const FULL_LIST_EVERY: u32 = 5;

/// Average luma (0..255) of each grid cell of one frame, with the frame dimensions it came from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PixelSignature {
    pub width: u32,
    pub height: u32,
    pub cells: Vec<f32>,
}

/// Bounding box of changed cells in frame pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChangedBox {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

fn cell_bounds(gx: usize, gy: usize, width: u32, height: u32) -> (u32, u32, u32, u32) {
    let w = width as usize;
    let h = height as usize;
    (
        (gx * w / GRID_W) as u32,
        (gy * h / GRID_H) as u32,
        ((gx + 1) * w / GRID_W) as u32,
        ((gy + 1) * h / GRID_H) as u32,
    )
}

/// Average luma per cell on a 32x18 grid; empty or short input never panics.
pub(crate) fn pixel_signature(bgra: &[u8], width: u32, height: u32) -> PixelSignature {
    let mut cells = vec![0.0f32; GRID_W * GRID_H];
    if width == 0 || height == 0 || bgra.is_empty() {
        return PixelSignature { width, height, cells };
    }
    let w = width as usize;
    let expected = w.saturating_mul(height as usize);
    let available = (bgra.len() / 4).min(expected);
    for gy in 0..GRID_H {
        for gx in 0..GRID_W {
            let (x0, y0, x1, y1) = cell_bounds(gx, gy, width, height);
            let mut sum = 0.0f64;
            let mut count = 0u32;
            for y in y0 as usize..y1 as usize {
                for x in x0 as usize..x1 as usize {
                    let pixel = y * w + x;
                    if pixel >= available {
                        continue;
                    }
                    let offset = pixel * 4;
                    let blue = f64::from(bgra[offset]);
                    let green = f64::from(bgra[offset + 1]);
                    let red = f64::from(bgra[offset + 2]);
                    sum += 0.114 * blue + 0.587 * green + 0.299 * red;
                    count += 1;
                }
            }
            if count > 0 {
                cells[gy * GRID_W + gx] = (sum / f64::from(count)) as f32;
            }
        }
    }
    PixelSignature { width, height, cells }
}

/// The bounding box of cells whose average moved past `threshold`, or None when the frame is effectively unchanged.
pub(crate) fn pixel_changes(before: &PixelSignature, after: &PixelSignature, threshold: f32) -> Option<ChangedBox> {
    let whole = ChangedBox { left: 0, top: 0, right: after.width as i32, bottom: after.height as i32 };
    if before.width == 0
        || before.height == 0
        || before.width != after.width
        || before.height != after.height
        || before.cells.len() != GRID_W * GRID_H
        || before.cells.len() != after.cells.len()
    {
        return Some(whole);
    }
    let mut changed: Option<ChangedBox> = None;
    for gy in 0..GRID_H {
        for gx in 0..GRID_W {
            let index = gy * GRID_W + gx;
            if (after.cells[index] - before.cells[index]).abs() <= threshold {
                continue;
            }
            let (x0, y0, x1, y1) = cell_bounds(gx, gy, after.width, after.height);
            let cell = ChangedBox { left: x0 as i32, top: y0 as i32, right: x1 as i32, bottom: y1 as i32 };
            changed = Some(match changed {
                Some(bound) => ChangedBox {
                    left: bound.left.min(cell.left),
                    top: bound.top.min(cell.top),
                    right: bound.right.max(cell.right),
                    bottom: bound.bottom.max(cell.bottom),
                },
                None => cell,
            });
        }
    }
    changed
}

struct Fnv1a(u64);

impl Fnv1a {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn number(&mut self, value: i64) {
        self.write(&value.to_le_bytes());
    }

    fn text(&mut self, value: &str) {
        self.number(value.len() as i64);
        self.write(value.as_bytes());
    }
}

fn round8(value: i32) -> i32 {
    (f64::from(value) / 8.0).round() as i32
}

fn rounded_rect(rect: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    (round8(rect.0), round8(rect.1), round8(rect.2), round8(rect.3))
}

/// Deterministic FNV-1a hash of the item list (role, name, value, 8px-rounded box), focus and foreground window.
pub(crate) fn item_signature(items: &[ItemSnapshot], focused: &str, foreground: isize) -> u64 {
    let mut hash = Fnv1a::new();
    hash.number(items.len() as i64);
    for item in items {
        hash.text(item.source);
        hash.text(item.role);
        hash.text(&item.name);
        hash.text(&item.value);
        let (left, top, right, bottom) = rounded_rect(item.rect);
        for value in [left, top, right, bottom] {
            hash.number(i64::from(value));
        }
    }
    hash.text(focused);
    hash.number(foreground as i64);
    hash.0
}

/// What changed between two item lists, by id, plus a compact line naming each change.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ItemDiff {
    pub added: Vec<usize>,
    pub removed: Vec<usize>,
    pub changed: Vec<usize>,
    pub text: String,
}

fn item_label(item: &ItemSnapshot) -> String {
    format!("#{} {} \"{}\"", item.id, item.role, item.name)
}

/// Compares item lists as a multiset keyed by (source, role, name); a matched item with a new value or 8px-rounded box is changed.
pub(crate) fn item_diff(before: &[ItemSnapshot], after: &[ItemSnapshot]) -> ItemDiff {
    let mut matched = vec![false; before.len()];
    let mut added = Vec::new();
    let mut added_labels = Vec::new();
    let mut changed = Vec::new();
    let mut changed_labels = Vec::new();
    for item in after {
        let found = before.iter().enumerate().position(|(index, old)| !matched[index] && old.source == item.source && old.role == item.role && old.name == item.name);
        let Some(index) = found else {
            added.push(item.id);
            added_labels.push(item_label(item));
            continue;
        };
        matched[index] = true;
        let old = &before[index];
        if old.value != item.value || rounded_rect(old.rect) != rounded_rect(item.rect) {
            changed.push(item.id);
            changed_labels.push(item_label(item));
        }
    }
    let mut removed = Vec::new();
    let mut removed_labels = Vec::new();
    for (index, old) in before.iter().enumerate() {
        if !matched[index] {
            removed.push(old.id);
            removed_labels.push(item_label(old));
        }
    }
    let mut segments = Vec::new();
    if !added_labels.is_empty() {
        segments.push(format!("added {}", added_labels.join(", ")));
    }
    if !removed_labels.is_empty() {
        segments.push(format!("removed {}", removed_labels.join(", ")));
    }
    if !changed_labels.is_empty() {
        segments.push(format!("changed {}", changed_labels.join(", ")));
    }
    let text = if segments.is_empty() { String::new() } else { format!("Screen items changed: {}", segments.join("; ")) };
    ItemDiff { added, removed, changed, text }
}

/// Numbered item list as text for a text brain's refreshed context.
pub(crate) fn screen_list(items: &[ItemSnapshot]) -> String {
    if items.is_empty() {
        return "(no listed items)".to_string();
    }
    items
        .iter()
        .map(|item| {
            let mut line = format!("[{}] {} \"{}\"", item.id, item.role, item.name);
            if !item.value.is_empty() {
                line.push_str(&format!(" = \"{}\"", item.value));
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GateMode {
    Live,
    Text,
}

impl GateMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Text => "text",
        }
    }
}

/// One gate decision, testable without sending anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GateStep {
    pub send_image: bool,
    pub full_list: bool,
    pub note: Option<String>,
    pub pixels_changed: bool,
    pub items_changed: bool,
    pub changed_box: Option<ChangedBox>,
    pub forced: bool,
    pub reason: &'static str,
}

/// JSON line appended for every frame-gate decision; counts only, never image data or screen text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct FrameLogEntry {
    pub considered: bool,
    pub sent: bool,
    pub skipped: bool,
    pub bytes_sent: u64,
    pub bytes_not_sent: u64,
    pub generation: u64,
    pub reason: String,
    pub pixels_changed: bool,
    pub items_changed: bool,
    pub forced: bool,
    pub mode: String,
    pub at_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FrameStats {
    pub considered: u64,
    pub sent: u64,
    pub skipped: u64,
    pub bytes_not_sent: u64,
    pub skipped_share: f64,
}

fn frames_path() -> PathBuf {
    crate::downloads::app_data_dir().join("frames.jsonl")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub(crate) fn log_decision_to(path: &Path, entry: &FrameLogEntry) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let line = serde_json::to_string(entry).map_err(|error| error.to_string())?;
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|error| error.to_string())?;
    writeln!(file, "{line}").map_err(|error| error.to_string())
}

pub(crate) fn log_decision(entry: &FrameLogEntry) {
    let _ = log_decision_to(&frames_path(), entry);
}

pub(crate) fn read_stats(path: &Path) -> FrameStats {
    let Ok(text) = std::fs::read_to_string(path) else {
        return FrameStats::default();
    };
    let mut stats = FrameStats::default();
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<FrameLogEntry>(line) else {
            continue;
        };
        if !entry.considered {
            continue;
        }
        stats.considered += 1;
        if entry.sent {
            stats.sent += 1;
        }
        if entry.skipped {
            stats.skipped += 1;
        }
        stats.bytes_not_sent = stats.bytes_not_sent.saturating_add(entry.bytes_not_sent);
    }
    stats.skipped_share = if stats.considered > 0 { stats.skipped as f64 / stats.considered as f64 } else { 0.0 };
    stats
}

/// Tauri command for Settings > Diagnostics.
#[tauri::command]
pub fn frames_stats() -> FrameStats {
    read_stats(&frames_path())
}

/// Stateful screen-change gate shared by Live's screen loop and a Classic turn's act rounds.
pub(crate) struct FrameGate {
    threshold: f32,
    last_pixel: Option<PixelSignature>,
    last_item_sig: Option<u64>,
    last_items: Vec<ItemSnapshot>,
    changes: u32,
    generation: u64,
    last_bytes: u64,
    log_path: Option<PathBuf>,
}

impl FrameGate {
    pub(crate) fn new(threshold: f32) -> Self {
        Self::with_optional_log_path(threshold, None)
    }

    #[cfg(test)]
    pub(crate) fn with_log_path(threshold: f32, log_path: PathBuf) -> Self {
        Self::with_optional_log_path(threshold, Some(log_path))
    }

    fn with_optional_log_path(threshold: f32, log_path: Option<PathBuf>) -> Self {
        Self {
            threshold,
            last_pixel: None,
            last_item_sig: None,
            last_items: Vec::new(),
            changes: 0,
            generation: 0,
            last_bytes: 0,
            log_path,
        }
    }

    /// Records an already-logged look (such as a turn's first forced screenshot) without logging it again.
    pub(crate) fn seed(&mut self, pixels: Option<&PixelSignature>, screen: Option<&ScreenSummary>) {
        if let Some(pixels) = pixels {
            self.last_pixel = Some(pixels.clone());
        }
        if let Some(screen) = screen {
            self.last_item_sig = Some(item_signature(&screen.items, &screen.focused, screen.foreground));
            self.last_items = screen.items.clone();
            self.generation = screen.generation;
        }
    }

    /// True when this frame matches the last observed one, so Live can skip UIA, OCR and JPEG work.
    pub(crate) fn pixels_unchanged(&self, after: &PixelSignature) -> bool {
        self.last_pixel.as_ref().is_some_and(|before| pixel_changes(before, after, self.threshold).is_none())
    }

    fn compare_pixels(&self, pixels: Option<&PixelSignature>) -> (bool, Option<ChangedBox>) {
        match pixels {
            Some(after) => match &self.last_pixel {
                Some(before) => match pixel_changes(before, after, self.threshold) {
                    Some(bound) => (true, Some(bound)),
                    None => (false, None),
                },
                None => (true, Some(ChangedBox { left: 0, top: 0, right: after.width as i32, bottom: after.height as i32 })),
            },
            None => (false, None),
        }
    }

    /// Live decision from the candidate frame without changing baselines or logging; call `commit_live_send` only after the upload succeeds.
    pub(crate) fn preview_live(&self, pixels: Option<&PixelSignature>, screen: Option<&ScreenSummary>, forced: bool) -> GateStep {
        let forced = forced || (self.last_pixel.is_none() && self.last_item_sig.is_none());
        let (pixels_changed, changed_box) = self.compare_pixels(pixels);
        let item_sig = screen.map(|summary| item_signature(&summary.items, &summary.focused, summary.foreground));
        let items_changed = match (item_sig, self.last_item_sig) {
            (Some(current), Some(previous)) => current != previous,
            (Some(_), None) => true,
            (None, _) => false,
        };
        let send_image = forced || pixels_changed || items_changed;
        let reason = if !send_image {
            "unchanged"
        } else if forced {
            "forced"
        } else if pixels_changed && items_changed {
            "pixels+items"
        } else if pixels_changed {
            "pixels"
        } else {
            "items"
        };
        GateStep { send_image, full_list: false, note: None, pixels_changed, items_changed, changed_box, forced, reason }
    }

    /// Records a Live upload that succeeded: baselines and the log only see frames actually sent, with their real byte count.
    pub(crate) fn commit_live_send(&mut self, pixels: Option<&PixelSignature>, screen: Option<&ScreenSummary>, step: &GateStep, bytes_sent: usize) {
        if let Some(summary) = screen {
            self.generation = summary.generation;
        }
        if step.pixels_changed && self.last_pixel.is_some() {
            crate::act::note_frame_change();
        }
        if (step.forced || step.pixels_changed) && pixels.is_some() {
            self.last_pixel = pixels.cloned();
        }
        let item_sig = screen.map(|summary| item_signature(&summary.items, &summary.focused, summary.foreground));
        if (step.forced || step.items_changed) && item_sig.is_some() {
            self.last_item_sig = item_sig;
            if let Some(summary) = screen {
                self.last_items = summary.items.clone();
            }
        }
        self.last_bytes = bytes_sent as u64;
        let entry = FrameLogEntry {
            considered: true,
            sent: true,
            skipped: false,
            bytes_sent: bytes_sent as u64,
            bytes_not_sent: 0,
            generation: self.generation,
            reason: step.reason.to_string(),
            pixels_changed: step.pixels_changed,
            items_changed: step.items_changed,
            forced: step.forced,
            mode: "live".to_string(),
            at_ms: now_ms(),
        };
        match &self.log_path {
            Some(path) => {
                let _ = log_decision_to(path, &entry);
            }
            None => log_decision(&entry),
        }
    }

    /// Decides whether this observation sends an image, a full list or a diff, then logs the decision.
    pub(crate) fn observe(
        &mut self,
        mode: GateMode,
        pixels: Option<&PixelSignature>,
        screen: Option<&ScreenSummary>,
        forced: bool,
        image_bytes: usize,
    ) -> GateStep {
        let forced = forced || (self.last_pixel.is_none() && self.last_item_sig.is_none());
        let (pixels_changed, changed_box) = self.compare_pixels(pixels);
        let item_sig = screen.map(|summary| item_signature(&summary.items, &summary.focused, summary.foreground));
        let items_changed = match (item_sig, self.last_item_sig) {
            (Some(current), Some(previous)) => current != previous,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if let Some(summary) = screen {
            self.generation = summary.generation;
        }
        let mut step = GateStep {
            send_image: false,
            full_list: false,
            note: None,
            pixels_changed,
            items_changed,
            changed_box,
            forced,
            reason: "unchanged",
        };
        let reason = match mode {
            GateMode::Live => {
                let changed = forced || pixels_changed || items_changed;
                step.send_image = changed;
                if changed {
                    if forced {
                        "forced"
                    } else if pixels_changed && items_changed {
                        "pixels+items"
                    } else if pixels_changed {
                        "pixels"
                    } else {
                        "items"
                    }
                } else {
                    "unchanged"
                }
            }
            GateMode::Text => {
                if forced {
                    step.send_image = true;
                    step.full_list = true;
                    "forced"
                } else if pixels_changed || items_changed {
                    self.changes = self.changes.saturating_add(1);
                    let full_list = self.changes % FULL_LIST_EVERY == 0;
                    step.send_image = pixels_changed;
                    step.full_list = full_list;
                    if !full_list && items_changed {
                        let diff = screen.map(|summary| item_diff(&self.last_items, &summary.items)).unwrap_or_default();
                        step.note = Some(if diff.text.is_empty() { "Screen items changed.".to_string() } else { diff.text });
                    }
                    match (pixels_changed, items_changed) {
                        (true, true) => "pixels+items",
                        (true, false) => "pixels",
                        (false, true) => "items",
                        (false, false) => "unchanged",
                    }
                } else {
                    step.note = Some(format!("Screen unchanged since your last look (generation {})", self.generation));
                    "unchanged"
                }
            }
        };
        step.reason = reason;
        if pixels_changed && self.last_pixel.is_some() {
            crate::act::note_frame_change();
        }
        if (forced || pixels_changed) && pixels.is_some() {
            self.last_pixel = pixels.cloned();
        }
        if (forced || items_changed) && item_sig.is_some() {
            self.last_item_sig = item_sig;
            if let Some(summary) = screen {
                self.last_items = summary.items.clone();
            }
        }
        let bytes = if image_bytes > 0 { image_bytes as u64 } else { self.last_bytes };
        self.last_bytes = bytes;
        let (bytes_sent, bytes_not_sent) = if step.send_image { (bytes, 0) } else { (0, bytes) };
        let entry = FrameLogEntry {
            considered: true,
            sent: step.send_image,
            skipped: !step.send_image,
            bytes_sent,
            bytes_not_sent,
            generation: self.generation,
            reason: reason.to_string(),
            pixels_changed,
            items_changed,
            forced,
            mode: mode.as_str().to_string(),
            at_ms: now_ms(),
        };
        match &self.log_path {
            Some(path) => {
                let _ = log_decision_to(path, &entry);
            }
            None => log_decision(&entry),
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_log() -> PathBuf {
        std::env::temp_dir().join(format!("charlie-frames-{}.jsonl", uuid::Uuid::new_v4()))
    }

    fn item(id: usize, role: &'static str, name: &str, value: &str, rect: (i32, i32, i32, i32)) -> ItemSnapshot {
        ItemSnapshot { id, source: "uia", role, name: name.to_string(), value: value.to_string(), rect }
    }

    fn summary(generation: u64, items: Vec<ItemSnapshot>) -> ScreenSummary {
        ScreenSummary { generation, items, focused: String::new(), foreground: 1 }
    }

    fn bgra_frame(width: u32, height: u32, value: u8) -> Vec<u8> {
        vec![value; (width as usize) * (height as usize) * 4]
    }

    #[test]
    fn pixels_unchanged_uses_the_observed_gate_baseline() {
        let width = 1920u32;
        let height = 1080u32;
        let still = bgra_frame(width, height, 80);
        let mut moved = still.clone();
        for pixel in moved[..400].chunks_exact_mut(4) {
            pixel[0] = 240;
            pixel[1] = 240;
            pixel[2] = 240;
        }
        let baseline = pixel_signature(&still, width, height);
        let after = pixel_signature(&moved, width, height);
        let log = temp_log();
        let mut gate = FrameGate::with_log_path(2.0, log.clone());
        assert!(!gate.pixels_unchanged(&baseline), "nothing observed yet");
        let summary = summary(1, vec![item(1, "button", "Save", "", (0, 0, 100, 40))]);
        let step = gate.observe(GateMode::Live, Some(&baseline), Some(&summary), true, 100);
        assert!(step.send_image);
        assert!(gate.pixels_unchanged(&baseline), "same frame skips work");
        assert!(!gate.pixels_unchanged(&after), "a changed frame still runs the full capture");
        let _ = std::fs::remove_file(log);
    }

    #[test]
    fn one_cell_change_is_detected() {
        let (width, height) = (1920u32, 1080u32);
        let still = bgra_frame(width, height, 80);
        let baseline = pixel_signature(&still, width, height);
        let same = pixel_signature(&still, width, height);
        assert_eq!(pixel_changes(&baseline, &same, 2.0), None);

        let mut moved = still.clone();
        for y in 320..340 {
            for x in 620..640 {
                let offset = (y * width as usize + x) * 4;
                moved[offset..offset + 4].fill(255);
            }
        }
        let changed = pixel_signature(&moved, width, height);
        assert_eq!(pixel_changes(&baseline, &changed, 2.0), Some(ChangedBox { left: 600, top: 300, right: 660, bottom: 360 }));

        let mut noisy = still.clone();
        for y in 320..340 {
            for x in 620..640 {
                let offset = (y * width as usize + x) * 4;
                noisy[offset..offset + 4].fill(85);
            }
        }
        let noise = pixel_signature(&noisy, width, height);
        assert_eq!(pixel_changes(&baseline, &noise, 2.0), None);

        assert!(pixel_changes(&pixel_signature(&[], 0, 0), &changed, 2.0).is_some());
        assert!(pixel_changes(&baseline, &pixel_signature(&bgra_frame(64, 36, 80), 64, 36), 2.0).is_some());
        assert!(pixel_signature(&[1, 2, 3], 4, 4).cells.iter().all(|cell| *cell == 0.0));
    }

    #[test]
    fn still_screen_sends_no_frame() {
        let path = temp_log();
        let mut gate = FrameGate::with_log_path(2.0, path.clone());
        let pixels = pixel_signature(&bgra_frame(64, 36, 90), 64, 36);
        let screen = summary(3, vec![item(1, "button", "Save", "", (0, 0, 80, 32))]);
        let first = gate.observe(GateMode::Live, Some(&pixels), Some(&screen), true, 1200);
        assert!(first.send_image && first.forced);
        for _ in 0..3 {
            let next = gate.observe(GateMode::Live, Some(&pixels), Some(&screen), false, 1200);
            assert!(!next.send_image, "identical tick must not resend the frame");
            assert!(!next.pixels_changed && !next.items_changed);
        }
        let lines: Vec<FrameLogEntry> = std::fs::read_to_string(&path).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].sent && !lines[0].skipped && lines[0].bytes_sent == 1200);
        for line in &lines[1..] {
            assert!(line.considered && line.skipped && !line.sent);
            assert_eq!(line.bytes_not_sent, 1200);
            assert_eq!(line.mode, "live");
        }
        let stats = read_stats(&path);
        assert_eq!((stats.considered, stats.sent, stats.skipped, stats.bytes_not_sent), (4, 1, 3, 3600));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn live_upload_commits_baseline_and_log_only_after_a_real_send() {
        let path = temp_log();
        let mut gate = FrameGate::with_log_path(2.0, path.clone());
        let width = 64u32;
        let height = 36u32;
        let first_pixels = pixel_signature(&bgra_frame(width, height, 80), width, height);
        let screen = summary(1, vec![item(1, "button", "Save", "", (0, 0, 80, 32))]);
        let first = gate.preview_live(Some(&first_pixels), Some(&screen), true);
        assert!(first.send_image && first.forced);
        assert!(!gate.pixels_unchanged(&first_pixels), "preview must not move the baseline");
        gate.commit_live_send(Some(&first_pixels), Some(&screen), &first, 1000);
        assert!(gate.pixels_unchanged(&first_pixels));
        let repeat = gate.preview_live(Some(&first_pixels), Some(&screen), false);
        assert!(!repeat.send_image, "unchanged after a commit sends nothing");
        let mut moved = bgra_frame(width, height, 80);
        for pixel in moved[..400].chunks_exact_mut(4) {
            pixel[0] = 255;
            pixel[1] = 255;
            pixel[2] = 255;
        }
        let changed = pixel_signature(&moved, width, height);
        let pending = gate.preview_live(Some(&changed), Some(&screen), false);
        assert!(pending.send_image && pending.pixels_changed && !pending.forced);
        let again = gate.preview_live(Some(&changed), Some(&screen), false);
        assert!(again.send_image, "a throttled change that was not sent must still look changed next tick");
        gate.commit_live_send(Some(&changed), Some(&screen), &pending, 800);
        let lines: Vec<FrameLogEntry> = std::fs::read_to_string(&path).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines.len(), 2, "previews do not log decisions");
        assert!(lines.iter().all(|line| line.sent && !line.skipped && line.bytes_not_sent == 0));
        assert_eq!((lines[0].bytes_sent, lines[1].bytes_sent), (1000, 800));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn forced_live_look_previews_and_sends_even_without_change() {
        let path = temp_log();
        let mut gate = FrameGate::with_log_path(2.0, path.clone());
        let pixels = pixel_signature(&bgra_frame(64, 36, 80), 64, 36);
        let screen = summary(1, vec![item(1, "button", "Save", "", (0, 0, 80, 32))]);
        let first = gate.preview_live(Some(&pixels), Some(&screen), true);
        gate.commit_live_send(Some(&pixels), Some(&screen), &first, 500);
        let forced = gate.preview_live(Some(&pixels), Some(&screen), true);
        assert!(forced.send_image && forced.forced && forced.reason == "forced");
        gate.commit_live_send(Some(&pixels), Some(&screen), &forced, 520);
        let lines: Vec<FrameLogEntry> = std::fs::read_to_string(&path).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[1].forced, lines[1].bytes_sent), (true, 520));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn item_change_without_pixel_change_sends_diff() {
        let path = temp_log();
        let pixels = pixel_signature(&bgra_frame(64, 36, 90), 64, 36);
        let old = vec![
            item(1, "button", "Old", "", (0, 0, 80, 32)),
            item(2, "edit", "Search", "", (0, 40, 160, 80)),
            item(3, "button", "Save", "", (0, 90, 80, 122)),
        ];
        let new = vec![
            item(4, "text", "Hi", "", (300, 10, 340, 30)),
            item(2, "edit", "Search", "abc", (0, 40, 160, 80)),
            item(3, "button", "Save", "", (0, 90, 80, 122)),
        ];
        let mut gate = FrameGate::with_log_path(2.0, path.clone());
        gate.seed(Some(&pixels), Some(&summary(1, old.clone())));
        let step = gate.observe(GateMode::Text, Some(&pixels), Some(&summary(2, new.clone())), false, 500);
        assert!(!step.send_image, "an item-only change must not resend the image");
        assert!(!step.full_list);
        assert!(step.items_changed && !step.pixels_changed);
        let note = step.note.expect("diff note");
        assert!(note.contains("added #4 text \"Hi\""), "{note}");
        assert!(note.contains("removed #1 button \"Old\""), "{note}");
        assert!(note.contains("changed #2 edit \"Search\""), "{note}");
        assert!(!note.contains("Save"), "{note}");
        let diff = item_diff(&old, &new);
        assert_eq!((diff.added, diff.removed, diff.changed), (vec![4], vec![1], vec![2]));
        assert!(diff.text.starts_with("Screen items changed: "));
        let entry: FrameLogEntry = serde_json::from_str(std::fs::read_to_string(&path).unwrap().lines().last().unwrap()).unwrap();
        assert!(entry.skipped && entry.items_changed && !entry.pixels_changed && entry.mode == "text");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn frame_gate_logs_decision() {
        let path = temp_log();
        let entry = FrameLogEntry {
            considered: true,
            sent: false,
            skipped: true,
            bytes_sent: 0,
            bytes_not_sent: 2500,
            generation: 9,
            reason: "unchanged".into(),
            pixels_changed: false,
            items_changed: false,
            forced: false,
            mode: "live".into(),
            at_ms: 123,
        };
        log_decision_to(&path, &entry).unwrap();
        let line = std::fs::read_to_string(&path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(parsed["considered"], true);
        assert_eq!(parsed["sent"], false);
        assert_eq!(parsed["skipped"], true);
        assert_eq!(parsed["bytes_not_sent"], 2500);
        assert_eq!(parsed["generation"], 9);
        for forbidden in ["image", "jpeg", "base64", "data:", "items\":"] {
            assert!(!line.contains(forbidden), "log line must not carry image or screen content: {line}");
        }
        let stats = read_stats(&path);
        assert_eq!(stats.considered, 1);
        assert_eq!(stats.sent, 0);
        assert_eq!(stats.skipped, 1);
        assert_eq!(stats.bytes_not_sent, 2500);
        assert_eq!(stats.skipped_share, 1.0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn every_fifth_text_change_requests_the_full_list() {
        let path = temp_log();
        let mut gate = FrameGate::with_log_path(2.0, path.clone());
        let pixels = pixel_signature(&bgra_frame(64, 36, 90), 64, 36);
        let screen = summary(1, vec![item(1, "button", "Save", "", (0, 0, 80, 32))]);
        gate.seed(Some(&pixels), Some(&screen));
        for change in 1..=10u32 {
            let changed_pixels = pixel_signature(&bgra_frame(64, 36, 90 + change as u8 * 10), 64, 36);
            gate.seed(Some(&pixels), Some(&screen));
            let step = gate.observe(GateMode::Text, Some(&changed_pixels), Some(&screen), false, 400);
            assert_eq!(step.full_list, change % 5 == 0, "change {change}");
            assert!(step.send_image);
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn item_signature_is_deterministic_and_tracks_names_boxes_focus_and_foreground() {
        let items = vec![item(1, "button", "Save", "", (0, 0, 80, 32))];
        let base = item_signature(&items, "", 7);
        assert_eq!(base, item_signature(&items, "", 7));
        assert_ne!(base, item_signature(&items, "edit", 7));
        assert_ne!(base, item_signature(&items, "", 8));
        let shifted = vec![item(1, "button", "Save", "", (3, 0, 80, 32))];
        assert_eq!(base, item_signature(&shifted, "", 7), "sub-8px jitter rounds away");
        let moved = vec![item(1, "button", "Save", "", (20, 0, 80, 32))];
        assert_ne!(base, item_signature(&moved, "", 7));
    }
}
