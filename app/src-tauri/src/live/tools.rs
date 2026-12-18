//! Tool-call handling for the hands-free Live session: draw, draw3d, act and delegate responses.

use base64::Engine;
use super::continuous::{emit_line, listen_state, send_out, SessionView, Sink, OWNER, TURN_ID};
use super::early::EarlyWatch;
use super::guards::{act_result, delegate_result, steps_request_screen, Activity, TurnGuard, DELEGATE_UNAVAILABLE};
use super::screen::{request_screen, OwnerState};
use super::playback::Queue;
use super::{marks, LiveOptions, ToolLedger};
use crate::brain::{Line, TurnInput};
use crate::draw::draw_ops::{validate_scene_3d, RawScene3d};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter};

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
    early: &EarlyWatch,
    options: &LiveOptions,
    guard: &Arc<StdMutex<TurnGuard>>,
    activity: &Arc<Activity>,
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
                let steps = args["steps"].clone();
                if steps_request_screen(&steps) {
                    request_screen();
                }
                if early.already_done(&steps, Instant::now()) {
                    let response = json!({ "id": id, "name": name, "response": { "result": "That was already done; do not repeat it." } });
                    crate::lock_recovering(ledger).remember(&id, response.clone());
                    responses.push(response);
                    continue;
                }
                let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                let status = crate::companion::status_reporter(app.clone(), OWNER, Some(overlay.clone()), Some(monitor));
                let generation = crate::companion::current_generation();
                let hands = crate::act::Hands { monitor, generation, status };
                let task_sink = sink.clone();
                let task_ledger = ledger.clone();
                let task_stop = stop.clone();
                let task_cancel = cancel.clone();
                let task_epoch = tool_epoch.clone();
                let task_queue = queue.clone();
                let task_app = app.clone();
                let task_id = id.clone();
                let task_name = name.clone();
                let task_guard = guard.clone();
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
                    let crate::act::ActResult { report, photo, .. } = crate::act::call(&steps, live, &hands).await;
                    if task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch {
                        return;
                    }
                    if let Some(jpeg) = photo {
                        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                        let _ = send_out(&task_sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await;
                    }
                    let response = json!({ "id": task_id, "name": task_name, "response": { "result": act_result(&report) } });
                    crate::lock_recovering(&task_ledger).remember(&task_id, response.clone());
                    crate::lock_recovering(&task_guard).tool_result();
                    let _ = send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response] } })).await;
                    if crate::lock_recovering(&task_queue).len() == 0 && !task_stop.load(Ordering::Acquire) {
                        let _ = task_app.emit_to("island", "notch://state", listen_state());
                    }
                });
                crate::lock_recovering(tasks).push(handle);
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
                let task_guard = guard.clone();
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
                    crate::lock_recovering(&task_guard).tool_result();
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
        crate::lock_recovering(guard).tool_result();
        let _ = send_out(sink, json!({ "toolResponse": { "functionResponses": responses } })).await;
    }
}
