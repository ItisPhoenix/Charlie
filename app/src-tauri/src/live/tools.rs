//! Tool-call handling for the hands-free Live session: draw, draw3d, act and delegate responses.

use base64::Engine;
use super::continuous::{emit_line, listen_state, send_out, SessionView, Sink, OWNER, TURN_ID};
use super::guards::{delegate_result, steps_request_screen, Activity, NoActionGuard, DELEGATE_UNAVAILABLE};
use super::screen::{request_screen, OwnerState};
use super::playback::Queue;
use super::{marks, LiveOptions, ToolLedger};
use crate::brain::{Line, TurnInput};
use crate::draw::draw_ops::{validate_scene_3d, RawScene3d};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tauri::{AppHandle, Emitter};

const MAX_REPORT_CHARS: usize = 9000;

/// True when an `act` report stopped on a failure, a blocked action, a hard stop or a timeout.
pub(super) fn report_failed(report: &str) -> bool {
    report.lines().any(|line| {
        (line.starts_with("Step ") && line.contains("failed"))
            || line.starts_with("Stopped before")
            || line.starts_with("Not done")
            || line.contains("timed out")
            || line.contains("is blocked")
            || line.contains("your turn")
            || line.contains("password")
    })
}

/// Normalized step comparison so casing differences (e.g. "Notepad" vs "notepad") do not double-run.
pub(super) fn same_step(a: &Value, b: &Value) -> bool {
    let field = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(|s| s.trim().to_ascii_lowercase());
    let num = |value: &Value, key: &str| value.get(key).and_then(Value::as_f64);
    let keys = |value: &Value| {
        value
            .get("keys")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|k| k.as_str().map(|s| s.trim().to_ascii_lowercase())).collect::<Vec<_>>())
    };
    let action_a = field(a, "action");
    if action_a.is_none() || action_a != field(b, "action") {
        return false;
    }
    if a == b {
        return true;
    }
    field(a, "app") == field(b, "app")
        && field(a, "name") == field(b, "name")
        && field(a, "role") == field(b, "role")
        && field(a, "text") == field(b, "text")
        && field(a, "window") == field(b, "window")
        && field(a, "state") == field(b, "state")
        && field(a, "direction") == field(b, "direction")
        && keys(a) == keys(b)
        && num(a, "id") == num(b, "id")
        && num(a, "amount") == num(b, "amount")
        && num(a, "x") == num(b, "x")
        && num(a, "y") == num(b, "y")
        && ["w", "h", "color", "tolerance", "duration", "until", "steps", "then", "at", "on"]
            .iter()
            .all(|key| a.get(*key) == b.get(*key))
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

/// Pure: `delegate` carries a non-empty task and an explicit boolean deciding whether it needs this PC's screen.
pub(super) fn delegate_args(args: &Value) -> Result<(String, bool), String> {
    let task = args.get("task").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    if task.is_empty() || task.chars().count() > 4000 {
        return Err("Delegate needs a task of 1 to 4000 characters.".into());
    }
    let needs_screen = args
        .get("needs_screen")
        .and_then(Value::as_bool)
        .ok_or_else(|| "Delegate needs needs_screen true or false.".to_string())?;
    Ok((task, needs_screen))
}

fn with_scheduling(mut response: Value, scheduling: Option<&str>) -> Value {
    if let Some(scheduling) = scheduling {
        response["scheduling"] = json!(scheduling);
    }
    response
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
    session: u64,
    non_blocking: bool,
    options: &LiveOptions,
    activity: &Arc<Activity>,
    stream_done: &Arc<StdMutex<Vec<Value>>>,
    force_speech: &Arc<AtomicBool>,
    no_action: &Arc<StdMutex<NoActionGuard>>,
    goal: &str,
) {
    let mut responses = Vec::new();
    let mut start_after_send = Vec::new();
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
                    let line = Line { say: String::new(), draw: valid, act: Vec::new(), scene: Vec::new(), ui: Vec::new(), next: Vec::new(), task: None };
                    let mut index = 0;
                    if emit_line(app, &overlay, monitor, turn, &mut index, &line).is_empty() {
                        "That draw call had no valid marks.".to_string()
                    } else {
                        "shown".to_string()
                    }
                };
                let response = with_scheduling(
                    json!({ "id": id, "name": name, "response": { "result": result } }),
                    non_blocking.then_some("SILENT"),
                );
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
                    let line = Line { say: String::new(), draw: Vec::new(), act: Vec::new(), scene: vec![scene], ui: Vec::new(), next: Vec::new(), task: None };
                    let mut index = 0;
                    emit_line(app, &overlay, monitor, turn, &mut index, &line);
                    "shown".to_string()
                } else {
                    "That 3D figure recipe was not valid.".to_string()
                };
                let response = with_scheduling(
                    json!({ "id": id, "name": name, "response": { "result": result } }),
                    non_blocking.then_some("SILENT"),
                );
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "ui" => {
                let stopped = stop.load(Ordering::Acquire) || cancel.load(Ordering::Acquire);
                let ops: Vec<crate::draw::ui_kit::ValidatedUiOp> = args["ops"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|value| serde_json::from_value::<crate::draw::ui_kit::RawUiOp>(value.clone()).ok())
                    .filter_map(|raw| crate::draw::ui_kit::validate_ui_op(raw).ok())
                    .take(crate::draw::ui_kit::MAX_UI_OPS)
                    .collect();
                let result = if stopped {
                    "Stopped.".to_string()
                } else if ops.is_empty() {
                    "That UI kit call had no valid ops.".to_string()
                } else {
                    let (overlay, _) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                    let _ = app.emit_to(&overlay, "companion://ui", crate::draw::ui_kit::build_ui_payload(&ops));
                    "shown".to_string()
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
                        array.retain(|step| !done.iter().any(|finished| same_step(step, finished)));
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
                let hands = crate::act::Hands { monitor, generation, status, capture_photo: true, priority: crate::act::ActingPriority::Interactive };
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
                let task_force_speech = force_speech.clone();
                let task_no_action = no_action.clone();
                let task_goal = goal.to_string();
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
                    let result = crate::act::call_with_goal(&steps, &task_goal, live, &hands).await;
                    if task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch || task_stop.load(Ordering::Acquire) {
                        return;
                    }
                    if result.first_action_at.is_some() {
                        crate::lock_recovering(&task_no_action).action_ran();
                    }
                    let crate::act::ActResult { report, photo, outcome, first_action_at, judge_ms, act_ms, verify_ms, .. } = result;
                    super::guards::log_act(&steps, &report, act_ms);
                    let report = format!("{report}\n{}", crate::act::desktop_map());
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
                    let failed = report_failed(&report);
                    if failed {
                        task_force_speech.store(true, Ordering::Release);
                    }
                    let directive = act_directive(failed);
                    let bounded = if report.chars().count() > MAX_REPORT_CHARS {
                        report.chars().take(MAX_REPORT_CHARS).collect::<String>()
                    } else {
                        report.clone()
                    };
                    let body = format!("{bounded}\n\n{directive}");
                    let response = json!({ "id": task_id, "name": task_name, "response": { "result": body } });
                    // The screen after the action goes first: the model plans its next step as soon as the result lands,
                    // and the periodic frame tick (up to 1 s away) would leave it reasoning on the screen from before.
                    if let Some(jpeg) = photo {
                        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                        let _ = send_out(&task_sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await;
                    }
                    let _ = send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response.clone()] } })).await;
                    crate::lock_recovering(&task_ledger).remember(&task_id, response);
                    if crate::lock_recovering(&task_queue).len() == 0 && !task_stop.load(Ordering::Acquire) {
                        crate::notch::emit_state(&task_app, listen_state());
                    }
                });
                super::continuous::push_task(tasks, handle);
            }
            "check" | "assist" | "system" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let epoch = tool_epoch.load(Ordering::Acquire);
                let task_args = args.clone();
                let task_name = name.clone();
                let task_name_key = name.clone();
                let failure_name = name.clone();
                let task_id = id.clone();
                let task_sink = sink.clone();
                let task_ledger = ledger.clone();
                let task_cancel = cancel.clone();
                let task_epoch = tool_epoch.clone();
                let handle = tokio::spawn(async move {
                    let result = if task_name_key == "assist" {
                        crate::assist::run(&task_args).await
                    } else {
                        tauri::async_runtime::spawn_blocking(move || match task_name_key.as_str() {
                            "check" => check_tool_result(&task_args),
                            _ => crate::system_tool::run(&task_args),
                        })
                        .await
                        .unwrap_or_else(|error| format!("{failure_name} failed: {error}"))
                    };
                    if task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch {
                        return;
                    }
                    let response = json!({ "id": task_id, "name": task_name, "response": { "result": result } });
                    crate::lock_recovering(&task_ledger).remember(&task_id, response.clone());
                    let _ = super::continuous::send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response] } })).await;
                });
                super::continuous::push_task(tasks, handle);
            }
            "delegate" if !options.delegate => {
                let response = json!({ "id": id, "name": name, "response": { "result": DELEGATE_UNAVAILABLE } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "task" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let response = match crate::executor::TaskSpec::parse(&args) {
                    Err(error) => with_scheduling(
                        json!({ "id": id, "name": name, "response": { "result": error } }),
                        non_blocking.then_some("WHEN_IDLE"),
                    ),
                    Ok(spec) => match crate::jobs::enqueue_local_task(app, spec, Some(session), &id, &name) {
                        Ok(job) => {
                            start_after_send.push(job.id.clone());
                            with_scheduling(
                                json!({ "id": id, "name": name, "response": { "started": job.id } }),
                                non_blocking.then_some("SILENT"),
                            )
                        }
                        Err(error) => with_scheduling(
                            json!({ "id": id, "name": name, "response": { "result": error } }),
                            non_blocking.then_some("WHEN_IDLE"),
                        ),
                    },
                };
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "delegate_reply" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let job_id = args.get("job_id").and_then(Value::as_str).unwrap_or_default();
                let answer = args.get("answer").and_then(Value::as_str).unwrap_or_default();
                let result = crate::hermes::reply_pending(job_id, answer)
                    .or_else(|error| if error.contains("No Hermes question") { crate::jobs::answer_task(job_id, answer) } else { Err(error) })
                    .unwrap_or_else(|error| error);
                let response = json!({ "id": id, "name": name, "response": { "result": result } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "delegate" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                if non_blocking {
                    let response = match delegate_args(&args) {
                        Err(error) => with_scheduling(
                            json!({ "id": id, "name": name, "response": { "result": error } }),
                            Some("WHEN_IDLE"),
                        ),
                        Ok((task, needs_screen)) => match crate::jobs::enqueue_delegate(app, &task, needs_screen, session, &id, &name) {
                            Ok(job) => {
                                start_after_send.push(job.id.clone());
                                json!({ "id": id, "name": name, "response": { "started": job.id }, "scheduling": "SILENT" })
                            }
                            Err(error) => with_scheduling(
                                json!({ "id": id, "name": name, "response": { "result": error } }),
                                Some("WHEN_IDLE"),
                            ),
                        },
                    };
                    crate::lock_recovering(ledger).remember(&id, response.clone());
                    responses.push(response);
                } else {
                    let (task, needs_screen) = match delegate_args(&args) {
                        Ok(parsed) => parsed,
                        Err(error) => {
                            let response = json!({ "id": id, "name": name, "response": { "result": error } });
                            crate::lock_recovering(ledger).remember(&id, response.clone());
                            responses.push(response);
                            continue;
                        }
                    };
                    let (overlay, monitor) = crate::lock_recovering(owner).target_for_tool(turn_active.load(Ordering::Acquire));
                    let (jpeg, items) = {
                        let v = crate::lock_recovering(view);
                        (v.jpeg.clone(), v.items.clone())
                    };
                    let status = crate::companion::status_reporter(app.clone(), OWNER, Some(overlay), Some(monitor));
                    let generation = crate::companion::current_generation();
                    let hands = crate::act::Hands { monitor, generation, status, capture_photo: true, priority: crate::act::ActingPriority::Interactive };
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
                        let settings = crate::brain::load_settings(&task_app);
                        let hermes_ready = settings.delegate_hermes && crate::hermes::configured();
                        let backup_ready = crate::brain::adapter::configured_backup(&settings).is_some();
                        let report = match crate::jobs::delegate_route(needs_screen, hermes_ready, backup_ready) {
                            None => {
                                if needs_screen {
                                    "Tasks that need this PC's screen need a backup brain: choose one in Settings, Brain, Long tasks and backup.".to_string()
                                } else {
                                    "Long tasks need a main model: choose one in Settings, Brain, Long tasks and backup.".to_string()
                                }
                            }
                            Some(crate::jobs::DelegateRoute::Hermes) => {
                                let cancel_stop = task_stop.clone();
                                let cancel_flag = task_cancel.clone();
                                let cancel_epoch = task_epoch.clone();
                                match crate::hermes::run_task_with_cancel(&task, None, None, |_| {}, move || {
                                    cancel_stop.load(Ordering::Acquire) || cancel_flag.load(Ordering::Acquire) || cancel_epoch.load(Ordering::Acquire) != epoch
                                })
                                .await
                                {
                                    Ok(_) if stopped() => return,
                                    Ok(output) => delegate_result(&[output.trim().to_string()], Ok(())),
                                    Err(_) if stopped() => return,
                                    Err(error) => delegate_result(&[], Err(error)),
                                }
                            }
                            Some(crate::jobs::DelegateRoute::Backup) => {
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
                                let input = TurnInput { history: Vec::new(), text: Some(task), wav: None, jpeg, circled: None, items, pixel_signature, screen, streamed: false, read_only: false, notices: Vec::new() };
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
                            }
                        };
                        let response = json!({ "id": task_id, "name": task_name, "response": { "result": report } });
                        crate::lock_recovering(&task_ledger).remember(&task_id, response.clone());
                        let _ = send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response] } })).await;
                    });
                    super::continuous::push_task(tasks, handle);
                }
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
    for id in start_after_send {
        crate::jobs::start_delegate_job(app, &id);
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
    fn delegate_args_require_task_and_explicit_needs_screen() {
        assert_eq!(delegate_args(&json!({ "task": "Open the report", "needs_screen": true })).unwrap(), ("Open the report".into(), true));
        assert_eq!(delegate_args(&json!({ "task": "Research", "needs_screen": false })).unwrap(), ("Research".into(), false));
        assert!(delegate_args(&json!({ "task": "Research" })).is_err(), "needs_screen is required");
        assert!(delegate_args(&json!({ "task": "Research", "needs_screen": "yes" })).is_err(), "needs_screen must be boolean");
        assert!(delegate_args(&json!({ "task": " ", "needs_screen": true })).is_err());
    }
}

/// What the model is told after an act result. A finished plan is not a finished task: games, challenges and other
/// multi-step work go on from the new screen without waiting for the user to say "continue".
fn act_directive(failed: bool) -> &'static str {
    if failed {
        "The plan stopped on a failure. Fix it with one new act call if you can, or tell the user briefly."
    } else {
        "Plan finished. Look at the screen now: if the user's task is not done yet (a game, a challenge, more steps), call act again at once with the next plan and keep going until it is done; never wait for the user to say continue. Do not repeat steps that already worked. When the task is done, stay silent unless the user asked a question."
    }
}

#[cfg(test)]
mod act_directive_tests {
    #[test]
    fn a_finished_plan_keeps_going_until_the_task_is_done() {
        let done = super::act_directive(false);
        assert!(done.contains("call act again at once"));
        assert!(done.contains("never wait for the user to say continue"));
        assert!(!done.contains("Do not call act again"));
        assert!(super::act_directive(true).contains("failure"));
    }
}
