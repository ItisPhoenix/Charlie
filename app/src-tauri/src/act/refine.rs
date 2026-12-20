//! Precise highlight refinement: an item whose rectangle is a whole block or page is shrunk to the
//! named UIA descendant, Windows OCR phrase box or icon inside it before a mark is placed.

use std::sync::Mutex;
use std::time::Duration;

use crate::draw::draw_ops::{self, DrawOpKind, RawDrawOp};
use crate::platform::ocr::{self, OcrWord};

type Rect = (i32, i32, i32, i32);

const MATCH_THRESHOLD: f32 = 0.85;
const DEFAULT_LINE_HEIGHT: i64 = 22;
/// Conservative lower bound used only to skip expensive refinement gathers.
const MIN_LINE_HEIGHT: i64 = 12;
const MIN_CANDIDATE_SIDE: i32 = 4;
const CONTAINER_ROLES: &[&str] = &[
    "document", "pane", "group", "window", "application", "list", "table", "tree", "custom", "client",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UiDescendant {
    pub role: String,
    pub name: String,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IconCandidate {
    pub name: String,
    pub rect: Rect,
}

pub(crate) struct HighlightInput<'a> {
    pub target: Rect,
    pub role: &'a str,
    pub query: &'a str,
    pub descendants: &'a [UiDescendant],
    pub words: &'a [OcrWord],
    pub icons: &'a [IconCandidate],
}

fn area(rect: Rect) -> i64 {
    let width = i64::from((rect.2 - rect.0).max(0));
    let height = i64::from((rect.3 - rect.1).max(0));
    width * height
}

fn center_inside(rect: Rect, outer: Rect) -> bool {
    let cx = i64::from(rect.0) + i64::from(rect.2);
    let cy = i64::from(rect.1) + i64::from(rect.3);
    cx >= i64::from(outer.0) * 2
        && cx <= i64::from(outer.2) * 2
        && cy >= i64::from(outer.1) * 2
        && cy <= i64::from(outer.3) * 2
}

fn box_inside(inner: Rect, outer: Rect) -> bool {
    area(inner) > 0
        && inner.0 >= outer.0
        && inner.1 >= outer.1
        && inner.2 <= outer.2
        && inner.3 <= outer.3
}

fn overlap_area(a: Rect, b: Rect) -> i64 {
    let width = i64::from(a.2.min(b.2) - a.0.max(b.0)).max(0);
    let height = i64::from(a.3.min(b.3) - a.1.max(b.1)).max(0);
    width * height
}

fn union(rects: &[Rect]) -> Rect {
    let mut out = rects[0];
    for rect in &rects[1..] {
        out = (out.0.min(rect.0), out.1.min(rect.1), out.2.max(rect.2), out.3.max(rect.3));
    }
    out
}

fn normalize(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn match_score(query: &str, candidate: &str) -> f32 {
    let query = normalize(query);
    let candidate = normalize(candidate);
    if query.is_empty() || candidate.is_empty() {
        return 0.0;
    }
    if query == candidate {
        return 1.0;
    }
    if format!(" {candidate} ").contains(&format!(" {query} ")) {
        return 0.9;
    }
    let query_tokens: Vec<&str> = query.split(' ').collect();
    let candidate_tokens: Vec<&str> = candidate.split(' ').collect();
    if query_tokens.iter().all(|token| candidate_tokens.contains(token)) {
        return 0.85;
    }
    0.0
}

fn container_role(role: &str) -> bool {
    let role = role.trim().to_ascii_lowercase();
    CONTAINER_ROLES.contains(&role.as_str())
}

fn word_in_target(word: &OcrWord, target: Rect) -> bool {
    area(word.rect) > 0 && center_inside(word.rect, target)
}

fn line_reference_area(target: Rect, words: &[OcrWord]) -> i64 {
    let inside: Vec<OcrWord> = words
        .iter()
        .filter(|word| word_in_target(word, target))
        .cloned()
        .collect();
    let lines = ocr::lines(inside);
    let mut heights: Vec<i64> = lines.iter().map(|line| i64::from((line.rect.3 - line.rect.1).max(1))).collect();
    let height = if heights.is_empty() {
        DEFAULT_LINE_HEIGHT
    } else {
        heights.sort_unstable();
        heights[heights.len() / 2].max(1)
    };
    i64::from((target.2 - target.0).max(1)) * height
}

fn oversized(input: &HighlightInput<'_>) -> bool {
    let target_area = area(input.target);
    if target_area <= 0 {
        return false;
    }
    container_role(input.role) || target_area > 4 * line_reference_area(input.target, input.words)
}

/// Cheap pre-check before capturing a frame or reading UIA descendants.
pub(crate) fn might_refine(rect: Rect, role: &str) -> bool {
    let width = rect.2 - rect.0;
    let height = rect.3 - rect.1;
    width > 0 && height > 0 && (container_role(role) || i64::from(height) > 4 * MIN_LINE_HEIGHT)
}

fn same_row_adjacent(left: Rect, right: Rect) -> bool {
    let left_height = left.3 - left.1;
    let right_height = right.3 - right.1;
    if left_height <= 0 || right_height <= 0 {
        return false;
    }
    let overlap = left.3.min(right.3) - left.1.max(right.1);
    if overlap * 2 <= left_height.min(right_height) {
        return false;
    }
    let height = left_height.max(right_height);
    let gap = right.0 - left.2;
    gap >= -(height / 2) && gap <= height * 3
}

fn phrase_boxes(words: &[OcrWord], query_tokens: &[&str], target: Rect) -> Vec<(f32, Rect)> {
    let inside: Vec<&OcrWord> = words.iter().filter(|word| word_in_target(word, target)).collect();
    let mut out = Vec::new();
    for start in 0..inside.len() {
        let mut query_index = 0usize;
        let mut boxes: Vec<Rect> = Vec::new();
        let mut previous: Option<Rect> = None;
        for word in &inside[start..] {
            let tokens: Vec<String> = normalize(&word.text)
                .split(' ')
                .filter(|token| !token.is_empty())
                .map(str::to_string)
                .collect();
            if tokens.is_empty() {
                continue;
            }
            if previous.is_some_and(|last| !same_row_adjacent(last, word.rect)) {
                break;
            }
            if query_index + tokens.len() > query_tokens.len() {
                break;
            }
            let matched = tokens
                .iter()
                .enumerate()
                .all(|(offset, token)| query_tokens[query_index + offset] == token);
            if !matched {
                break;
            }
            query_index += tokens.len();
            boxes.push(word.rect);
            previous = Some(word.rect);
            if query_index == query_tokens.len() {
                out.push((1.0, union(&boxes)));
                break;
            }
        }
    }
    out
}

fn choose_smallest(candidates: Vec<(f32, Rect)>, target: Rect) -> Option<Rect> {
    let target_area = area(target);
    candidates
        .into_iter()
        .filter(|(score, rect)| {
            let candidate_area = area(*rect);
            *score >= MATCH_THRESHOLD
                && candidate_area > 0
                && (rect.2 - rect.0) >= MIN_CANDIDATE_SIDE
                && (rect.3 - rect.1) >= MIN_CANDIDATE_SIDE
                && *rect != target
                && candidate_area * 4 <= target_area * 3
        })
        .min_by_key(|(score, rect)| {
            let score_rank = -(*score * 1000.0).round() as i32;
            (area(*rect), score_rank, rect.0, rect.1, rect.2, rect.3)
        })
        .map(|(_, rect)| rect)
}

/// Pure: refine an oversized highlight target to the smallest confident box inside it.
/// Returns `None` when the target is small enough or no confident descendant, OCR phrase or icon fits.
pub(crate) fn refine_highlight(input: &HighlightInput<'_>) -> Option<Rect> {
    if !oversized(input) {
        return None;
    }
    let query = normalize(input.query);
    if query.is_empty() {
        return None;
    }
    let query_tokens: Vec<&str> = query.split(' ').collect();
    let target_area = area(input.target);
    let mut candidates: Vec<(f32, Rect)> = Vec::new();

    for descendant in input.descendants {
        if container_role(&descendant.role) || !box_inside(descendant.rect, input.target) {
            continue;
        }
        let candidate_area = area(descendant.rect);
        if candidate_area <= 0 || candidate_area >= target_area * 3 / 4 {
            continue;
        }
        let score = match_score(&query, &descendant.name);
        if score >= MATCH_THRESHOLD {
            candidates.push((score, descendant.rect));
        }
    }

    let phrases = phrase_boxes(input.words, &query_tokens, input.target);
    for phrase in &phrases {
        candidates.push(*phrase);
    }

    for icon in input.icons {
        if !box_inside(icon.rect, input.target) {
            continue;
        }
        let icon_area = area(icon.rect);
        if icon_area <= 0 || icon_area >= target_area * 3 / 4 {
            continue;
        }
        let score = match_score(&query, &icon.name);
        if score >= MATCH_THRESHOLD {
            candidates.push((score, icon.rect));
            continue;
        }
        let overlaps_phrase = phrases.iter().any(|(_, phrase)| {
            let phrase_area = area(*phrase);
            let overlap = overlap_area(*phrase, icon.rect);
            phrase_area > 0 && overlap * 2 >= phrase_area.min(icon_area)
        });
        if overlaps_phrase {
            candidates.push((0.9, icon.rect));
        }
    }

    choose_smallest(candidates, input.target)
}

/// Short label for a refined highlight: strips the icon position prefix and clips to 40 chars.
pub(crate) fn short_label(name: &str) -> String {
    let trimmed = name.trim();
    let without_prefix = strip_icon_prefix(trimmed);
    let clean = without_prefix.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= 40 {
        return clean;
    }
    format!("{}…", clean.chars().take(39).collect::<String>())
}

fn strip_icon_prefix(name: &str) -> &str {
    for prefix in ["right of #", "left of #", "below #", "above #"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 {
                return rest[digits..].trim_start();
            }
        }
    }
    name
}

#[derive(Debug, Clone, PartialEq)]
struct RefineCacheEntry {
    raw: Rect,
    refined: Rect,
}

#[derive(Debug, Clone, PartialEq)]
struct RefineCache {
    generation: u64,
    entries: std::collections::HashMap<usize, RefineCacheEntry>,
}

static REFINE_CACHE: Mutex<Option<RefineCache>> = Mutex::new(None);

fn cached_refine(generation: u64, id: usize, raw: Rect, compute: impl FnOnce() -> Rect) -> Rect {
    {
        let guard = crate::lock_recovering(&REFINE_CACHE);
        if let Some(cache) = guard.as_ref().filter(|cache| cache.generation == generation) {
            if let Some(entry) = cache.entries.get(&id) {
                if entry.raw == raw {
                    return entry.refined;
                }
            }
        }
    }
    let refined = compute();
    let mut guard = crate::lock_recovering(&REFINE_CACHE);
    let cache = guard.get_or_insert_with(|| RefineCache { generation, entries: std::collections::HashMap::new() });
    if cache.generation != generation {
        cache.generation = generation;
        cache.entries.clear();
    }
    cache.entries.insert(id, RefineCacheEntry { raw, refined });
    refined
}

fn nearest_label(icons: &[crate::icon_detect::IconBox], descendants: &[UiDescendant], words: &[OcrWord]) -> Vec<IconCandidate> {
    let labels: Vec<(&str, i64, i64)> = descendants
        .iter()
        .filter(|descendant| !descendant.name.trim().is_empty() && !container_role(&descendant.role))
        .map(|descendant| {
            let (cx, cy) = ((i64::from(descendant.rect.0) + i64::from(descendant.rect.2)) / 2, (i64::from(descendant.rect.1) + i64::from(descendant.rect.3)) / 2);
            (descendant.name.as_str(), cx, cy)
        })
        .chain(words.iter().filter(|word| !word.text.trim().is_empty()).map(|word| {
            let (cx, cy) = ((i64::from(word.rect.0) + i64::from(word.rect.2)) / 2, (i64::from(word.rect.1) + i64::from(word.rect.3)) / 2);
            (word.text.as_str(), cx, cy)
        }))
        .collect();
    icons
        .iter()
        .map(|icon| {
            let (cx, cy) = ((i64::from(icon.rect.0) + i64::from(icon.rect.2)) / 2, (i64::from(icon.rect.1) + i64::from(icon.rect.3)) / 2);
            let nearest = labels
                .iter()
                .min_by_key(|(_, lx, ly)| {
                    let dx = cx - lx;
                    let dy = cy - ly;
                    dx * dx + dy * dy
                })
                .filter(|(_, lx, ly)| {
                    let dx = cx - lx;
                    let dy = cy - ly;
                    dx * dx + dy * dy <= 140 * 140
                });
            IconCandidate {
                name: nearest.map_or(String::new(), |(name, _, _)| (*name).to_string()),
                rect: icon.rect,
            }
        })
        .collect()
}

fn monitor_for_rect(rect: Rect) -> (i32, i32, u32, u32) {
    let cx = (i64::from(rect.0) + i64::from(rect.2)) / 2;
    let cy = (i64::from(rect.1) + i64::from(rect.3)) / 2;
    crate::companion::overlay_rects()
        .into_iter()
        .map(|(_, monitor)| monitor)
        .find(|(mx, my, mw, mh)| {
            cx >= i64::from(*mx)
                && cx < i64::from(*mx) + i64::from(*mw)
                && cy >= i64::from(*my)
                && cy < i64::from(*my) + i64::from(*mh)
        })
        .or_else(crate::platform::monitors::active_monitor_rect)
        .unwrap_or((0, 0, 1920, 1080))
}

fn compute_refined(target: &crate::act::desktop::ItemTarget, raw: Rect, monitor: (i32, i32, u32, u32)) -> Rect {
    if !might_refine(raw, target.role) {
        return raw;
    }
    let descendants: Vec<UiDescendant> = crate::act::desktop::window_controls(target.window)
        .into_iter()
        .map(|(role, name, rect)| UiDescendant { role: role.to_string(), name, rect })
        .collect();
    let (words, icons) = match crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor)) {
        Ok(frame) => {
            let words = crate::platform::ocr::recognize_frame(&frame).unwrap_or_default();
            let icons = if crate::icon_detect::available() {
                crate::icon_detect::detect_frame(&frame).unwrap_or_default()
            } else {
                Vec::new()
            };
            let candidates = nearest_label(&icons, &descendants, &words);
            (words, candidates)
        }
        Err(_) => (Vec::new(), Vec::new()),
    };
    let input = HighlightInput {
        target: raw,
        role: target.role,
        query: &target.name,
        descendants: &descendants,
        words: &words,
        icons: &icons,
    };
    refine_highlight(&input).unwrap_or(raw)
}

/// Refined rectangle for item `id` on `monitor`; brings a background target window forward first and caches per snapshot.
pub(crate) fn refined_item_rect(id: usize, monitor: (i32, i32, u32, u32)) -> Option<Rect> {
    let target = crate::act::desktop::item_target(id)?;
    if target.source == crate::act::desktop::ItemSource::Ground {
        return Some(target.rect);
    }
    let focused = crate::act::desktop::focus_highlight_window(target.window);
    if focused {
        std::thread::sleep(Duration::from_millis(80));
    }
    let raw = if focused {
        crate::act::desktop::resolve_item_rect(id).unwrap_or(target.rect)
    } else {
        target.rect
    };
    Some(cached_refine(target.generation, id, raw, || compute_refined(&target, raw, monitor)))
}

/// Follow refresh resolver: fresh raw box from the window, then the cached refinement.
pub(crate) fn resolve_highlight_rect(id: usize) -> Option<Rect> {
    let target = crate::act::desktop::item_target(id)?;
    let raw = crate::act::desktop::resolve_item_rect(id)?;
    if target.source == crate::act::desktop::ItemSource::Ground {
        return Some(raw);
    }
    let monitor = monitor_for_rect(raw);
    Some(cached_refine(target.generation, id, raw, || compute_refined(&target, raw, monitor)))
}

fn prepare_labels(ops: &mut [RawDrawOp]) {
    for op in ops.iter_mut() {
        if op.text.is_some() || !matches!(op.kind, DrawOpKind::Target | DrawOpKind::Frame | DrawOpKind::Circle | DrawOpKind::Point) {
            continue;
        }
        let Some(id) = op.id else { continue };
        let Some(target) = crate::act::desktop::item_target(id) else { continue };
        let label = short_label(&target.name);
        if !label.is_empty() {
            op.text = Some(label);
        }
    }
}

/// Places highlight marks on refined item boxes, with a small label when the model gave none.
pub(crate) fn place_highlight_ops(ops: &mut Vec<RawDrawOp>, monitor: (i32, i32, u32, u32)) {
    prepare_labels(ops);
    draw_ops::place_on_items(ops, monitor, |id| refined_item_rect(id, monitor));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, rect: Rect) -> OcrWord {
        OcrWord { text: text.into(), rect }
    }

    fn ui(role: &str, name: &str, rect: Rect) -> UiDescendant {
        UiDescendant { role: role.into(), name: name.into(), rect }
    }

    fn icon(name: &str, rect: Rect) -> IconCandidate {
        IconCandidate { name: name.into(), rect }
    }

    fn input<'a>(
        target: Rect,
        role: &'a str,
        query: &'a str,
        descendants: &'a [UiDescendant],
        words: &'a [OcrWord],
        icons: &'a [IconCandidate],
    ) -> HighlightInput<'a> {
        HighlightInput { target, role, query, descendants, words, icons }
    }

    #[test]
    fn small_targets_are_not_refined() {
        let target = (100, 100, 260, 130);
        let descendants = [ui("button", "Save", (100, 100, 140, 130))];
        let words = [word("Save", (100, 102, 135, 128))];
        assert_eq!(refine_highlight(&input(target, "button", "Save", &descendants, &words, &[])), None);
        assert!(!might_refine(target, "button"));
    }

    #[test]
    fn container_refines_to_matching_uia_descendant_smallest_box() {
        // Whole-page document (800x600) with a named small Save button and a larger Save toolbar button.
        let target = (0, 0, 800, 600);
        let descendants = [
            ui("button", "Save", (100, 100, 180, 130)),
            ui("button", "Save", (20, 20, 260, 70)),
            ui("button", "Cancel", (200, 100, 280, 130)),
            ui("group", "Save", (0, 0, 800, 600)),
        ];
        assert_eq!(
            refine_highlight(&input(target, "document", "Save", &descendants, &[], &[])),
            Some((100, 100, 180, 130))
        );
        assert!(might_refine(target, "document"));
    }

    #[test]
    fn oversized_ocr_text_block_refines_to_merged_phrase_box() {
        let target = (100, 100, 900, 500);
        let descendants = [];
        let words = [
            word("File", (120, 140, 160, 164)),
            word("Save", (200, 200, 250, 224)),
            word("as", (256, 201, 282, 224)),
            word("later", (290, 200, 340, 224)),
            word("Cancel", (200, 260, 260, 284)),
        ];
        let refined = refine_highlight(&input(target, "text", "Save as", &descendants, &words, &[]));
        assert_eq!(refined, Some((200, 200, 282, 224)), "consecutive words merge into one phrase box");
    }

    #[test]
    fn phrase_words_on_different_rows_do_not_merge() {
        let target = (0, 0, 900, 600);
        let words = [word("Save", (100, 100, 140, 124)), word("as", (100, 200, 126, 224))];
        assert_eq!(refine_highlight(&input(target, "document", "Save as", &[], &words, &[])), None);
        assert_eq!(
            refine_highlight(&input(target, "document", "Save", &[], &words, &[])),
            Some((100, 100, 140, 124))
        );
    }

    #[test]
    fn ocr_words_outside_the_target_are_ignored() {
        let target = (100, 100, 500, 400);
        let words = [word("Save", (600, 600, 650, 624))];
        assert_eq!(refine_highlight(&input(target, "group", "Save", &[], &words, &[])), None);
    }

    #[test]
    fn oversized_target_above_four_lines_refines_without_container_role() {
        let target = (0, 0, 600, 400);
        let words = [
            word("Alpha", (20, 20, 80, 44)),
            word("Beta", (20, 60, 80, 84)),
            word("Gamma", (20, 100, 80, 124)),
            word("Save", (200, 200, 250, 224)),
            word("Cancel", (200, 260, 260, 284)),
        ];
        assert_eq!(
            refine_highlight(&input(target, "text", "Save", &[], &words, &[])),
            Some((200, 200, 250, 224))
        );
    }

    #[test]
    fn icon_match_wins_when_it_is_the_smallest_confident_box() {
        let target = (0, 0, 900, 600);
        let descendants = [ui("text", "Save as", (100, 100, 300, 130))];
        let words = [word("Save", (100, 180, 140, 204)), word("as", (146, 180, 170, 204))];
        let icons = [icon("Save", (340, 180, 364, 204))];
        assert_eq!(
            refine_highlight(&input(target, "document", "Save", &descendants, &words, &icons)),
            Some((340, 180, 364, 204))
        );
    }

    #[test]
    fn icon_without_name_matches_phrase_it_overlaps() {
        let target = (0, 0, 900, 600);
        let words = [word("Save", (100, 100, 140, 124))];
        let icons = [icon("", (104, 100, 132, 124))];
        assert_eq!(
            refine_highlight(&input(target, "pane", "Save", &[], &words, &icons)),
            Some((104, 100, 132, 124))
        );
    }

    #[test]
    fn background_targets_are_brought_forward_before_marking() {
        use crate::act::desktop::highlight_needs_foreground;
        assert!(highlight_needs_foreground(20, 10, false));
        assert!(!highlight_needs_foreground(10, 10, false));
        assert!(!highlight_needs_foreground(20, 10, true));
        assert!(!highlight_needs_foreground(0, 10, false));
    }

    #[test]
    fn wrong_names_and_boxes_outside_target_are_not_confident() {
        let target = (0, 0, 800, 600);
        let descendants = [
            ui("button", "Savings", (10, 10, 90, 40)),
            ui("button", "Save", (850, 10, 930, 40)),
        ];
        let words = [word("Save", (10, 100, 50, 124))];
        assert_eq!(
            refine_highlight(&input(target, "document", "Completely different", &descendants, &words, &[])),
            None
        );
        let words = [word("Different", (10, 100, 50, 124))];
        assert_eq!(refine_highlight(&input(target, "document", "Save", &descendants, &words, &[])), None);
    }

    #[test]
    fn short_labels_strip_icon_position_prefixes_and_clip() {
        assert_eq!(short_label("  right of #12 Save  "), "Save");
        assert_eq!(short_label("left of #3 Gear Settings"), "Gear Settings");
        assert_eq!(short_label("Normal button"), "Normal button");
        let long = "a".repeat(60);
        assert_eq!(short_label(&long).chars().count(), 40);
        assert_eq!(short_label("  Save \n  As  "), "Save As");
        assert_eq!(short_label("right of #abc Keep"), "right of #abc Keep");
        assert_eq!(short_label(""), "");
        let unicode = "é".repeat(45);
        let clipped = short_label(&unicode);
        assert_eq!(clipped.chars().count(), 40);
        assert!(clipped.ends_with('…'));
    }

    #[test]
    fn refinement_preconditions_reject_empty_queries_tiny_boxes_and_non_finite_values() {
        assert!(!might_refine((0, 0, 0, 100), "document"));
        assert!(!might_refine((0, 0, 100, -5), "document"));
        assert!(!might_refine((0, 0, 100, (4 * MIN_LINE_HEIGHT) as i32), "button"), "48 px is not above four 12 px lines");
        assert!(might_refine((0, 0, 100, (4 * MIN_LINE_HEIGHT + 1) as i32), "button"));
        assert!(might_refine((0, 0, 10, 10), " DOCUMENT "));
        let target = (0, 0, 800, 600);
        let descendants = [ui("button", "Save", (10, 10, 90, 40))];
        for query in ["", "   ", "!!!", "---"] {
            assert_eq!(refine_highlight(&input(target, "document", query, &descendants, &[], &[])), None, "{query:?}");
        }
        let huge = [ui("button", "Save", (0, 0, 790, 590))];
        assert_eq!(refine_highlight(&input(target, "document", "Save", &huge, &[], &[])), None, "a box covering 75% or more is not smaller");
        let tiny = [ui("button", "Save", (10, 10, 12, 12))];
        assert_eq!(refine_highlight(&input(target, "document", "Save", &tiny, &[], &[])), None, "a 2 px box is noise");
        let target = (100, 100, 260, 130);
        assert_eq!(refine_highlight(&input(target, "button", "Save", &descendants, &[], &[])), None, "small targets skip refinement");
        let zero = [ui("button", "Save", (10, 10, 10, 40))];
        assert_eq!(refine_highlight(&input((0, 0, 800, 600), "document", "Save", &zero, &[], &[])), None);
    }

    #[test]
    fn match_scoring_normalizes_unicode_punctuation_and_prefers_smaller_matches() {
        assert_eq!(match_score("  Save ", "Save!"), 1.0);
        assert_eq!(match_score("café", "Café"), 1.0);
        assert_eq!(match_score("save as", "Save As…"), 1.0);
        assert_eq!(match_score("save", "Save as"), 0.9);
        assert_eq!(match_score("save as", "Save file as"), 0.85);
        assert_eq!(match_score("save", "cafe"), 0.0);
        assert_eq!(match_score("!!!", "Save"), 0.0);
        let target = (0, 0, 800, 600);
        let descendants = [
            ui("button", "Save As", (50, 50, 300, 90)),
            ui("button", "Save", (100, 100, 180, 132)),
            ui("group", "Save", (0, 0, 800, 600)),
        ];
        assert_eq!(
            refine_highlight(&input(target, "document", "save", &descendants, &[], &[])),
            Some((100, 100, 180, 132)),
            "smallest confident rectangle wins"
        );
    }

    #[test]
    fn phrase_boxes_require_adjacent_words_and_handle_multi_token_words() {
        let target = (0, 0, 900, 600);
        let words = [
            word("Save", (100, 100, 140, 124)),
            word("As", (150, 100, 174, 124)),
            word("Elsewhere", (600, 100, 700, 124)),
        ];
        assert_eq!(refine_highlight(&input(target, "document", "Save As", &[], &words, &[])), Some((100, 100, 174, 124)));
        let split = [word("Save", (100, 100, 140, 124)), word("As", (260, 100, 284, 124))];
        assert_eq!(refine_highlight(&input(target, "document", "Save As", &[], &split, &[])), None);
        let combined = [word("Save As", (100, 100, 190, 124))];
        assert_eq!(refine_highlight(&input(target, "document", "save as", &[], &combined, &[])), Some((100, 100, 190, 124)));
        let unicode = [word("Café", (100, 100, 150, 124))];
        assert_eq!(refine_highlight(&input(target, "document", "café", &[], &unicode, &[])), Some((100, 100, 150, 124)));
        let newline = [word("Save", (100, 100, 140, 124)), word("As", (100, 300, 124, 324))];
        assert_eq!(refine_highlight(&input(target, "document", "Save As", &[], &newline, &[])), None);
    }

    #[test]
    fn nearest_labels_use_icons_inside_140px_of_a_word_or_descendant() {
        let icons = [
            crate::icon_detect::IconBox { rect: (80, 80, 100, 100), confidence: 0.9 },
            crate::icon_detect::IconBox { rect: (800, 500, 820, 520), confidence: 0.9 },
        ];
        let descendants = [ui("button", "Gear", (60, 60, 90, 90))];
        let words = [word("Play", (250, 250, 280, 270))];
        let labels = nearest_label(&icons, &descendants, &words);
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0].name, "Gear");
        assert_eq!(labels[1].name, "");
        let none = nearest_label(&[], &descendants, &words);
        assert!(none.is_empty());
    }

    #[test]
    fn refine_cache_keys_on_generation_id_and_raw_rect() {
        let generation = 9_000_000 + u64::from(std::process::id() % 1000);
        let calls = std::cell::Cell::new(0usize);
        let compute = |result: Rect| {
            calls.set(calls.get() + 1);
            result
        };
        let raw = (0, 0, 10, 10);
        assert_eq!(cached_refine(generation, 1, raw, || compute(raw)), raw);
        assert_eq!(calls.get(), 1);
        assert_eq!(cached_refine(generation, 1, raw, || compute((1, 1, 2, 2))), raw, "cache hit skips compute");
        assert_eq!(calls.get(), 1);
        assert_eq!(cached_refine(generation, 1, (0, 0, 11, 11), || compute((2, 2, 3, 3))), (2, 2, 3, 3));
        assert_eq!(calls.get(), 2);
        assert_eq!(cached_refine(generation, 2, raw, || compute((4, 4, 5, 5))), (4, 4, 5, 5));
        assert_eq!(calls.get(), 3);
        assert_eq!(cached_refine(generation + 1, 1, raw, || compute((6, 6, 7, 7))), (6, 6, 7, 7));
        assert_eq!(calls.get(), 4);
        assert_eq!(cached_refine(generation + 1, 1, raw, || compute((8, 8, 9, 9))), (6, 6, 7, 7), "new generation cached");
        assert_eq!(calls.get(), 4);
    }
}
