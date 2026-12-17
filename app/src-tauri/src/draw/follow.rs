//! Re-resolves item-anchored marks when their item moves or disappears; reads scroll shifts from scroll_follow.

use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::draw_ops::{self, RawDrawOp};
use crate::scroll_follow::{best_shift_refined, luma_grid};

const GRID_W: usize = 160;
const GRID_H: usize = 90;
const MAX_SHIFT_X: i32 = 16;
const MAX_SHIFT_Y: i32 = 48;

struct StoredGroup {
    monitor: (i32, i32, u32, u32),
    raw: Vec<RawDrawOp>,
    last: Value,
    known: HashMap<usize, (i32, i32, i32, i32)>,
    soft: HashSet<usize>,
    created: std::time::Instant,
}

static GROUPS: OnceLock<Mutex<HashMap<String, StoredGroup>>> = OnceLock::new();
static GRIDS: OnceLock<Mutex<HashMap<(i32, i32, u32, u32), Vec<u8>>>> = OnceLock::new();

fn groups() -> &'static Mutex<HashMap<String, StoredGroup>> {
    GROUPS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn grids() -> &'static Mutex<HashMap<(i32, i32, u32, u32), Vec<u8>>> {
    GRIDS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct FollowUpdate {
    pub updates: Vec<Value>,
    pub removed: Vec<String>,
}

/// Remembers a drawn group that has item-anchored ops so it can be re-placed when items move.
pub(crate) fn remember(group_id: &str, raw: &[RawDrawOp], monitor: (i32, i32, u32, u32), payload: &Value) {
    if !raw.iter().any(|op| op.id.is_some() || op.to_id.is_some()) {
        return;
    }
    let mut known = HashMap::new();
    let mut soft = HashSet::new();
    for op in raw {
        for id in [op.id, op.to_id].into_iter().flatten() {
            if let Some(rect) = crate::act::item_rect(id) {
                known.insert(id, rect);
            }
            if crate::act::item_soft(id) {
                soft.insert(id);
            }
        }
    }
    crate::lock_recovering(groups()).insert(group_id.to_string(), StoredGroup { monitor, raw: raw.to_vec(), last: payload.clone(), known, soft, created: std::time::Instant::now() });
}

pub(crate) fn clear() {
    crate::lock_recovering(groups()).clear();
    crate::lock_recovering(grids()).clear();
}

fn monitor_shift(monitor: (i32, i32, u32, u32)) -> (f64, f64) {
    let Ok(frame) = crate::platform::capture_dxgi::capture_monitor_bgra(Some(monitor)) else { return (0.0, 0.0) };
    let current = luma_grid(&frame.bgra, frame.width, frame.height, GRID_W as u32, GRID_H as u32);
    if current.len() != GRID_W * GRID_H {
        return (0.0, 0.0);
    }
    let mut cache = crate::lock_recovering(grids());
    let shift = match cache.get(&monitor) {
        Some(previous) if previous.len() == current.len() => best_shift_refined(previous, &current, GRID_W, GRID_H, MAX_SHIFT_X, MAX_SHIFT_Y)
            .map(|(dx, dy, _)| {
                let (_, _, mw, mh) = monitor;
                (dx * f64::from(mw) / GRID_W as f64, dy * f64::from(mh) / GRID_H as f64)
            })
            .unwrap_or((0.0, 0.0)),
        _ => (0.0, 0.0),
    };
    cache.insert(monitor, current);
    shift
}

enum Change {
    Unchanged,
    Updated(Value),
    Removed,
}

fn update_group(group_id: &str, group: &mut StoredGroup, resolve: &dyn Fn(usize) -> Option<(i32, i32, i32, i32)>, shift: (f64, f64)) -> Change {
    // Marks live at most 120 s; keeping their anchor state any longer only wastes captures and can resurrect expired groups.
    if group.created.elapsed() > std::time::Duration::from_secs(130) {
        return Change::Removed;
    }
    let ids: Vec<usize> = group.raw.iter().flat_map(|op| [op.id, op.to_id]).flatten().collect();
    let mut placed_rects = HashMap::new();
    for id in ids {
        if let Some(rect) = resolve(id) {
            group.known.insert(id, rect);
            placed_rects.insert(id, rect);
        } else if group.soft.contains(&id) {
            if let Some(old) = group.known.get(&id).copied() {
                let moved = (
                    (f64::from(old.0) + shift.0).round() as i32,
                    (f64::from(old.1) + shift.1).round() as i32,
                    (f64::from(old.2) + shift.0).round() as i32,
                    (f64::from(old.3) + shift.1).round() as i32,
                );
                group.known.insert(id, moved);
                placed_rects.insert(id, moved);
            }
        }
    }
    let mut fresh = group.raw.clone();
    draw_ops::place_on_items(&mut fresh, group.monitor, |id| placed_rects.get(&id).copied());
    let validated = draw_ops::validate_draw_ops_lenient(fresh);
    if validated.is_empty() {
        return Change::Removed;
    }
    let payload = draw_ops::build_draw_payload(&validated, group_id);
    if payload == group.last {
        Change::Unchanged
    } else {
        group.last = payload.clone();
        Change::Updated(payload)
    }
}

pub(crate) fn refresh_with(resolve: &dyn Fn(usize) -> Option<(i32, i32, i32, i32)>, shifts: &HashMap<(i32, i32, u32, u32), (f64, f64)>) -> FollowUpdate {
    let mut stored = crate::lock_recovering(groups());
    let mut update = FollowUpdate::default();
    let keys: Vec<String> = stored.keys().cloned().collect();
    for key in keys {
        let Some(group) = stored.get_mut(&key) else { continue };
        let shift = shifts.get(&group.monitor).copied().unwrap_or((0.0, 0.0));
        match update_group(&key, group, resolve, shift) {
            Change::Unchanged => {}
            Change::Updated(payload) => update.updates.push(payload),
            Change::Removed => update.removed.push(key),
        }
    }
    for key in &update.removed {
        stored.remove(key);
    }
    update
}

/// Re-resolves every followed group once; called from the overlay ticker.
pub(crate) fn refresh() -> FollowUpdate {
    if crate::lock_recovering(groups()).is_empty() {
        return FollowUpdate::default();
    }
    let monitors: HashSet<(i32, i32, u32, u32)> = crate::lock_recovering(groups()).values().map(|group| group.monitor).collect();
    let shifts: HashMap<_, _> = monitors.into_iter().map(|monitor| (monitor, monitor_shift(monitor))).collect();
    refresh_with(&crate::act::resolve_item_rect, &shifts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    fn raw_op(value: Value) -> RawDrawOp {
        serde_json::from_value(value).expect("raw op")
    }

    fn stored(ops: Vec<RawDrawOp>, monitor: (i32, i32, u32, u32), payload: Value) -> StoredGroup {
        StoredGroup { monitor, raw: ops, last: payload, known: HashMap::new(), soft: HashSet::new(), created: std::time::Instant::now() }
    }

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn a_mark_follows_its_item_rect_and_is_removed_when_the_item_disappears() {
        let _guard = crate::lock_recovering(&TEST_LOCK);
        clear();
        let monitor = (0, 0, 1920, 1080);
        let raw = vec![raw_op(json!({ "kind": "circle", "id": 1 }))];
        let initial = (100, 100, 300, 140);
        let mut placed = raw.clone();
        draw_ops::place_on_items(&mut placed, monitor, |id| (id == 1).then_some(initial));
        let payload = draw_ops::build_draw_payload(&draw_ops::validate_draw_ops(placed).unwrap(), "g");
        let mut group = stored(raw, monitor, payload.clone());
        group.known.insert(1, initial);
        crate::lock_recovering(groups()).insert("g".into(), group);
        let before = payload["ops"][0]["x"].as_f64().unwrap();
        let moved = (500, 300, 700, 340);
        let update = refresh_with(&|id| (id == 1).then_some(moved), &HashMap::new());
        assert_eq!(update.updates.len(), 1, "{update:?}");
        let after = update.updates[0]["ops"][0]["x"].as_f64().unwrap();
        assert_ne!(before, after, "mark moved with its item");
        assert_eq!(update.updates[0]["groupId"], "g");
        let removed = refresh_with(&|_| None, &HashMap::new());
        assert_eq!(removed.removed, vec!["g".to_string()]);
        assert!(removed.updates.is_empty());
        clear();
    }

    #[test]
    fn soft_text_items_follow_pixel_scroll_shifts() {
        let _guard = crate::lock_recovering(&TEST_LOCK);
        clear();
        let monitor = (0, 0, 1920, 1080);
        let raw = vec![raw_op(json!({ "kind": "underline", "id": 2 }))];
        let initial = (100, 100, 300, 130);
        let mut placed = raw.clone();
        draw_ops::place_on_items(&mut placed, monitor, |id| (id == 2).then_some(initial));
        let payload = draw_ops::build_draw_payload(&draw_ops::validate_draw_ops(placed).unwrap(), "g");
        let mut group = stored(raw, monitor, payload.clone());
        group.known.insert(2, initial);
        group.soft.insert(2);
        crate::lock_recovering(groups()).insert("g".into(), group);
        let mut shifts = HashMap::new();
        shifts.insert(monitor, (0.0, 75.0));
        let update = refresh_with(&|_| None, &shifts);
        assert_eq!(update.updates.len(), 1);
        let moved_y = update.updates[0]["ops"][0]["y"].as_f64().unwrap();
        let original = payload["ops"][0]["y"].as_f64().unwrap();
        assert!(moved_y > original, "soft text mark shifted down: {original} -> {moved_y}");
        clear();
    }

    #[test]
    fn a_malformed_companion_op_does_not_discard_a_followed_group() {
        let _guard = crate::lock_recovering(&TEST_LOCK);
        clear();
        let monitor = (0, 0, 1920, 1080);
        let raw = vec![raw_op(json!({ "kind": "circle", "id": 1 })), raw_op(json!({ "kind": "label", "id": 1 }))];
        let initial = (100, 100, 300, 140);
        let mut placed = raw.clone();
        draw_ops::place_on_items(&mut placed, monitor, |id| (id == 1).then_some(initial));
        let payload = draw_ops::build_draw_payload(&draw_ops::validate_draw_ops_lenient(placed), "g");
        let mut group = stored(raw, monitor, payload);
        group.known.insert(1, initial);
        crate::lock_recovering(groups()).insert("g".into(), group);
        let moved = (500, 300, 700, 340);
        let update = refresh_with(&|id| (id == 1).then_some(moved), &HashMap::new());
        assert_eq!(update.updates.len(), 1, "{update:?}");
        assert_eq!(update.updates[0]["ops"].as_array().map(Vec::len), Some(1));
        assert!(update.removed.is_empty());
        clear();
    }

    #[test]
    fn a_follow_group_expires_after_the_maximum_mark_ttl() {
        let _guard = crate::lock_recovering(&TEST_LOCK);
        clear();
        let mut group = stored(Vec::new(), (0, 0, 1920, 1080), Value::Null);
        group.created = std::time::Instant::now() - std::time::Duration::from_secs(131);
        crate::lock_recovering(groups()).insert("old".into(), group);
        let update = refresh_with(&|_| None, &HashMap::new());
        assert_eq!(update.removed, vec!["old".to_string()]);
        assert!(crate::lock_recovering(groups()).is_empty());
        clear();
    }
}
