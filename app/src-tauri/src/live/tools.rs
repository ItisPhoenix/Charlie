//! Tool-call handling for the hands-free Live session: draw, draw3d, act and delegate responses.

use base64::Engine;
use super::continuous::{emit_line, listen_state, send_out, SessionView, Sink, OWNER, TURN_ID};
use super::guards::{delegate_result, steps_request_screen, Activity, DELEGATE_UNAVAILABLE};
use super::screen::{request_screen, OwnerState};
use super::playback::Queue;
use super::{marks, LiveOptions, ToolLedger};
use crate::brain::{Line, TurnInput};
use crate::draw::draw_ops::{validate_scene_3d, RawScene3d};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// One short step result for Live: one line, bounded so the model can react to each step.
pub(super) fn compact_step_result(report: &str) -> String {
    let line = report.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= 220 {
        line
    } else {
        format!("{}…", line.chars().take(219).collect::<String>())
    }
}

/// The fresh numbered list part of an act report, or empty when there is none.
pub(super) fn screen_list_part(report: &str) -> String {
    let lines: Vec<&str> = report
        .lines()
        .filter(|line| {
            line.starts_with("Front window:")
                || line.starts_with('[')
                || line.starts_with("Desktop windows")
                || line.starts_with("- \"")
                || line.starts_with("Lesson from before:")
                || line.starts_with("(")
                || line.starts_with("items (")
                || line.starts_with("primary")
        })
        .collect();
    lines.join("\n").chars().take(9000).collect()
}

fn current_candidates() -> Vec<crate::brain::judge::Candidate> {
    crate::act::current_summary()
        .map(|summary| {
            summary
                .items
                .into_iter()
                .map(|item| crate::brain::judge::Candidate::new(item.id, item.role, &item.name, &item.value, item.rect))
                .collect()
        })
        .unwrap_or_default()
}

/// Pure-injectable check: judge done over the supplied facts and stale over the supplied current items.
pub(super) fn check_result_with(
    args: &Value,
    done: impl FnOnce(&str, &str, &str, &str, &str) -> crate::brain::judge::DoneResult,
    stale: impl FnOnce(&str, &[crate::brain::judge::Candidate]) -> bool,
    items: &[crate::brain::judge::Candidate],
) -> String {
    let field = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let (goal, step, before, after, evidence, plan) = (
        field("goal"),
        field("step"),
        field("before"),
        field("after"),
        field("evidence"),
        field("plan"),
    );
    let done = done(&goal, &step, &before, &after, &evidence);
    let stale = if plan.is_empty() { false } else { stale(&plan, items) };
    json!({ "done": done.done, "confidence": done.confidence, "stale": stale }).to_string()
}

/// Local judge check tool: done (from the supplied before/after/evidence) plus stale against the current screen list.
pub(super) fn check_tool_result(args: &Value) -> String {
    let items = current_candidates();
    check_result_with(
        args,
        |goal, step, before, after, evidence| crate::brain::judge::done(goal, step, before, after, evidence),
        |plan, items| crate::brain::judge::stale(plan, items),
        &items,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_tool_calls(
    app: &AppHandle,
    sink: &Sink,
    calls: &[Value],
    ledger: &Arc<StdMutex<ToolLedger>>,
    queue: &Arc<StdMutex<Queue>>,
    view: &Arc<StdMutex<SessionView>>,
    owner: &Arc<StdMutex<OwnerState>>,
    stop: &Arc<AtomicBool>,
    cancel: &Arc<AtomicBool>,
    tool_epoch: &Arc<AtomicU64>,
    tasks: &Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>,
    turn_active: &Arc<AtomicBool>,
    options: &LiveOptions,
    activity: &Arc<Activity>,
    stream_done: &Arc<StdMutex<Vec<Value>>>,
) {
    let mut responses = Vec::new();
    let epoch = tool_epoch.load(Ordering::Acquire);
    for call in calls {
        let id = call["id"].as_str().unwrap_or_default().to_string();
        let name = call["name"].as_str().unwrap_or_default().to_string();
        let args = call["args"].clone();
        if let Some(cached) = crate::lock_recovering(ledger).get(&id) {
            responses.push(cached);
            continue;
        }
        match name.as_str() {
            "draw" => {
                let stopped = stop.load(Ordering::Acquire) || cancel.load(Ordering::Acquire);
                let valid = marks(&args);
                let result = if stopped {
                    "Stopped.".to_string()
                } else if valid.is_empty() {
                    "That draw call had no valid marks.".to_string()
                } else {
                    let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                    let turn = TURN_ID.fetch_add(1, Ordering::AcqRel);
                    let line = Line { say: String::new(), draw: valid, act: Vec::new(), scene: Vec::new(), next: Vec::new() };
                    let mut index = 0;
                    if emit_line(app, &overlay, monitor, turn, &mut index, &line).is_empty() {
                        "That draw call had no valid marks.".to_string()
                    } else {
                        "shown".to_string()
                    }
                };
                let response = json!({ "id": id, "name": name, "response": { "result": result } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "draw3d" => {
                let stopped = stop.load(Ordering::Acquire) || cancel.load(Ordering::Acquire);
                let recipe = args.get("scene").cloned().unwrap_or_else(|| args.clone());
                let validated = serde_json::from_value::<RawScene3d>(recipe).ok().and_then(|raw| validate_scene_3d(raw).ok());
                let result = if stopped {
                    "Stopped.".to_string()
                } else if let Some(scene) = validated {
                    let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                    let turn = TURN_ID.fetch_add(1, Ordering::AcqRel);
                    let line = Line { say: String::new(), draw: Vec::new(), act: Vec::new(), scene: vec![scene], next: Vec::new() };
                    let mut index = 0;
                    emit_line(app, &overlay, monitor, turn, &mut index, &line);
                    "shown".to_string()
                } else {
                    "That 3D figure recipe was not valid.".to_string()
                };
                let response = json!({ "id": id, "name": name, "response": { "result": result } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "act" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let mut steps = args["steps"].clone();
                let empty = {
                    let done = crate::lock_recovering(stream_done);
                    if let Some(array) = steps.as_array_mut() {
                        array.retain(|step| !done.contains(step));
                    }
                    steps.as_array().is_none_or(|array| array.is_empty())
                };
                if empty {
                    let response = json!({ "id": id, "name": name, "response": { "result": "Those steps were already done while the user was speaking. Stay silent unless the user asked a question." } });
                    crate::lock_recovering(ledger).remember(&id, response.clone());
                    responses.push(response);
                    continue;
                }
                if steps_request_screen(&steps) {
                    request_screen();
                }
                let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                let status = crate::companion::status_reporter(app.clone(), OWNER, Some(overlay.clone()), Some(monitor));
                let generation = crate::companion::current_generation();
                let hands = crate::act::Hands { monitor, generation, status };
                let task_stats = view.clone();
                let task_sink = sink.clone();
                let task_ledger = ledger.clone();
                let task_stop = stop.clone();
                let task_cancel = cancel.clone();
                let task_epoch = tool_epoch.clone();
                let task_queue = queue.clone();
                let task_app = app.clone();
                let task_id = id.clone();
                let task_name = name.clone();
                let task_activity = activity.clone();
                let handle = tokio::spawn(async move {
                    let _acting = task_activity.start_acting();
                    let flag = task_stop.clone();
                    let cancel_flag = task_cancel.clone();
                    let epoch_flag = task_epoch.clone();
                    let live = move || {
                        !flag.load(Ordering::Acquire)
                            && !cancel_flag.load(Ordering::Acquire)
                            && epoch_flag.load(Ordering::Acquire) == epoch
                            && crate::companion::current_generation() == generation
                    };
                    let result = crate::act::call(&steps, live, &hands).await;
                    if task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch {
                        return;
                    }
                    let crate::act::ActResult { report, photo, outcome, first_action_at, judge_ms, act_ms, verify_ms, .. } = result;
                    {
                        let mut state = crate::lock_recovering(&task_stats);
                        let timing = &mut state.timing;
                        timing.calls += 1;
                        if let Some(at) = first_action_at {
                            timing.first_action_at = Some(timing.first_action_at.map_or(at, |old| old.min(at)));
                        }
                        timing.judge_ms += judge_ms;
                        timing.act_ms += act_ms;
                        timing.verify_ms += verify_ms;
                        if outcome.is_some() {
                            timing.outcome = outcome;
                        }
                    }
                    let failed = report.lines().any(|line| {
                        line.starts_with("Step ") && line.contains("failed")
                            || line.starts_with("Stopped before")
                            || line.starts_with("Not done")
                            || line.contains("timed out")
                    });
                    let directive = if failed {
                        "The plan stopped on a failure. Fix it with one new act call if you can, or tell the user briefly."
                    } else {
                        "Plan finished. Do not call act again for this request; stay silent unless the user asked a question."
                    };
                    let body = format!("{report}\n\n{directive}");
                    let response = json!({ "id": task_id, "name": task_name, "response": { "result": body } });
                    let _ = send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response.clone()] } })).await;
                    if let Some(jpeg) = photo {
                        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                        let _ = send_out(&task_sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await;
                    }
                    crate::lock_recovering(&task_ledger).remember(&task_id, response);
                    if crate::lock_recovering(&task_queue).len() == 0 && !task_stop.load(Ordering::Acquire) {
                        let _ = task_app.emit_to("island", "notch://state", listen_state());
                    }
                });
                crate::lock_recovering(tasks).push(handle);
            }
            "check" => {
                let args = args.clone();
                let result = tauri::async_runtime::spawn_blocking(move || check_tool_result(&args))
                    .await
                    .unwrap_or_else(|error| format!("Check failed: {error}"));
                let response = json!({ "id": id, "name": name, "response": { "result": result } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "delegate" if !options.delegate_hermes => {
                let response = json!({ "id": id, "name": name, "response": { "result": DELEGATE_UNAVAILABLE } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "delegate" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let task = args["task"].as_str().unwrap_or_default().trim().to_string();
                let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                let (jpeg, items) = {
                    let v = crate::lock_recovering(view);
                    (v.jpeg.clone(), v.items.clone())
                };
                let status = crate::companion::status_reporter(app.clone(), OWNER, Some(overlay), Some(monitor));
                let generation = crate::companion::current_generation();
                let hands = crate::act::Hands { monitor, generation, status };
                let task_sink = sink.clone();
                let task_ledger = ledger.clone();
                let task_stop = stop.clone();
                let task_cancel = cancel.clone();
                let task_epoch = tool_epoch.clone();
                let task_app = app.clone();
                let task_id = id.clone();
                let task_name = name.clone();
                let task_activity = activity.clone();
                let handle = tokio::spawn(async move {
                    let _acting = task_activity.start_acting();
                    let flag = task_stop.clone();
                    let cancel_flag = task_cancel.clone();
                    let epoch_flag = task_epoch.clone();
                    let live = move || {
                        !flag.load(Ordering::Acquire)
                            && !cancel_flag.load(Ordering::Acquire)
                            && epoch_flag.load(Ordering::Acquire) == epoch
                            && crate::companion::current_generation() == generation
                    };
                    let stopped = || task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch || task_stop.load(Ordering::Acquire);
                    let report = if task.is_empty() {
                        "Delegate needs a task.".to_string()
                    } else if crate::hermes::configured() {
                        match crate::hermes::run_task(&task).await {
                            Ok(_) if stopped() => return,
                            Ok(output) => delegate_result(&[output.trim().to_string()], Ok(())),
                            Err(_) if stopped() => return,
                            Err(error) => delegate_result(&[], Err(error)),
                        }
                    } else if crate::brain::load_settings(&task_app).model.trim().is_empty() {
                        "Long tasks need a Classic model or Hermes. Choose a Classic model in Settings → Brain, or connect Hermes.".to_string()
                    } else {
                        // Take one fresh list and screenshot for this task, and make exactly that snapshot the one ids resolve against.
                        let fresh = tauri::async_runtime::spawn_blocking(move || {
                            let shot = crate::platform::screen_capture::capture_question(monitor).ok().filter(|(_, mime, _)| *mime == "image/jpeg");
                            let (jpeg, frame) = shot.map_or((None, None), |(bytes, _, frame)| (Some(bytes), frame));
                            let pixel_signature = frame.as_ref().map(|frame| crate::frame_gate::pixel_signature(&frame.bgra, frame.width, frame.height));
                            let (new_items, screen) = crate::act::use_items_with_summary(Some(crate::act::screen_items(monitor, frame.as_ref(), &crate::act::Focus::default())));
                            (jpeg, new_items, pixel_signature, screen)
                        })
                        .await;
                        let (jpeg, items, pixel_signature, screen) = match fresh {
                            Ok((new_jpeg, new_items, new_pixels, new_screen)) => (new_jpeg.or(jpeg), new_items.or(items), new_pixels, new_screen),
                            Err(_) => (jpeg, items, None, None),
                        };
                        let input = TurnInput { history: Vec::new(), text: Some(task), wav: None, jpeg, circled: None, items, pixel_signature, screen, streamed: false, read_only: false };
                        let mut said = Vec::new();
                        match crate::brain::turn(&task_app, input, live, hands, |line| {
                            if !line.say.is_empty() {
                                said.push(line.say);
                            }
                        })
                        .await
                        {
                            Ok(()) if stopped() => return,
                            Ok(()) => delegate_result(&said, Ok(())),
                            Err(_) if stopped() => return,
                            Err(error) => delegate_result(&said, Err(error)),
                        }
                    };
                    let response = json!({ "id": task_id, "name": task_name, "response": { "result": report } });
                    crate::lock_recovering(&task_ledger).remember(&task_id, response.clone());
                    let _ = send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response] } })).await;
                });
                crate::lock_recovering(tasks).push(handle);
            }
            _ => {
                let response = json!({ "id": id, "name": name, "response": { "result": "That tool is not available here." } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
        }
    }
    if !responses.is_empty() {
        let _ = send_out(sink, json!({ "toolResponse": { "functionResponses": responses } })).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::judge::{Candidate, DoneResult};

    #[test]
    fn check_reports_done_and_stale_from_judge() {
        let args = json!({
            "goal": "Save the file",
            "step": "click Save",
            "before": "dialog open",
            "after": "dialog closed",
            "evidence": "frame_region_changed",
            "plan": "click Save then close",
        });
        let items = vec![Candidate::new(1, "button", "Cancel", "", (0, 0, 40, 20))];
        let mut saw_done = false;
        let result = check_result_with(
            &args,
            |goal, step, before, after, evidence| {
                saw_done = goal == "Save the file" && step == "click Save" && before == "dialog open" && after == "dialog closed" && evidence == "frame_region_changed";
                DoneResult { done: true, confidence: 0.92 }
            },
            |plan, candidates| {
                assert_eq!(plan, "click Save then close");
                assert_eq!(candidates.len(), 1);
                true
            },
            &items,
        );
        assert!(saw_done);
        let parsed: Value = serde_json::from_str(&result).expect("check json");
        assert_eq!(parsed["done"], true);
        assert_eq!(parsed["stale"], true);
        assert!((parsed["confidence"].as_f64().unwrap_or_default() - 0.92).abs() < 0.001);
        let no_plan = check_result_with(
            &json!({ "goal": "g", "step": "s", "before": "b", "after": "a", "evidence": "e" }),
            |_, _, _, _, _| DoneResult { done: false, confidence: 0.1 },
            |_, _| panic!("empty plan must not call stale"),
            &[],
        );
        let parsed: Value = serde_json::from_str(&no_plan).unwrap();
        assert_eq!(parsed["done"], false);
        assert_eq!(parsed["stale"], false);
    }

    #[test]
    fn compact_step_result_is_one_bounded_line() {
        let compact = compact_step_result("Clicked \"Save\".\n[1] button \"Save\"\nFront window: \"App\"");
        assert!(!compact.contains('\n'));
        assert!(compact.contains("Clicked \"Save\"."));
        assert!(compact.chars().count() <= 220);
        let long = compact_step_result(&"word ".repeat(200));
        assert!(long.chars().count() <= 220);
        let list = screen_list_part("Clicked \"Save\".\nFront window: \"App\" (app.exe). Items:\n[1] button \"Save\"\nDesktop windows:\n- \"App\" (app.exe)");
        assert!(list.contains("Front window: \"App\""));
        assert!(list.contains("[1] button \"Save\""));
        assert!(!list.contains("Clicked"));
    }
}
