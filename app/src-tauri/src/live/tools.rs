//! Tool-call handling for the hands-free Live session: act and delegate responses.

use base64::Engine;
use super::continuous::{listen_state, send_out, SessionView, Sink, OWNER};
use super::guards::{delegate_result, goal_continue_message, goal_stuck_message, log_live, steps_request_screen, ActInFlight, Activity, GoalDecision, GoalGuard, GoalInterrupt, GoalStep, NoActionGuard, DELEGATE_UNAVAILABLE};
use super::screen::{request_screen, OwnerState};
use super::playback::Queue;
use super::{LiveOptions, ToolLedger};
use crate::brain::TurnInput;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tauri::AppHandle;

const MAX_REPORT_CHARS: usize = 9000;
/// How long an act result waits for Live to take its own next turn before the open list is pushed on.
const DEFERRED_GOAL_WAIT: std::time::Duration = std::time::Duration::from_millis(2000);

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
        && (num(a, "id") == num(b, "id") || field(a, "name").is_some())
        && num(a, "amount") == num(b, "amount")
        && num(a, "x") == num(b, "x")
        && num(a, "y") == num(b, "y")
        && ["w", "h", "color", "tolerance", "duration", "until", "steps", "then", "at", "on"]
            .iter()
            .all(|key| a.get(*key) == b.get(*key))
}

/// True when an `act` report stopped for a user stop or hard stop (mouse take-back, Esc/cancel,
/// "Your turn", password, CAPTCHA, card, UAC). Generic "Not done: stopped." or transient step
/// failures (e.g. target_lost or a superseded call) do not clear an open goal.
pub(super) fn report_stopped_goal(report: &str) -> bool {
    let lower = report.to_ascii_lowercase();
    [
        "your turn",
        "hard stop",
        "took over",
        "moved the mouse",
        "user cancelled",
        "user canceled",
        "pressed esc",
        "password",
        "captcha",
        "card",
        "payment",
        "administrator",
        "uac",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// Parsed command for the Live `goal` tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GoalCommand {
    Open { text: String, items: Vec<String> },
    Step(GoalStep),
    Met,
    Stop,
}

/// Most ordered parts one goal may carry; the pill lists them compactly.
pub(super) const MAX_GOAL_ITEMS: usize = 20;

/// Pure: validates the `goal` tool arguments (`state` in open/step/met/stop, non-empty `text` when
/// opening, item numbers 1-based when stepping).
pub(super) fn goal_args(args: &Value) -> Result<GoalCommand, String> {
    let state = args.get("state").and_then(Value::as_str).unwrap_or_default().trim().to_ascii_lowercase();
    let text = args.get("text").and_then(Value::as_str).unwrap_or_default().trim();
    match state.as_str() {
        "open" => {
            if text.is_empty() || text.chars().count() > 500 {
                return Err("Goal open needs text of 1 to 500 characters.".into());
            }
            let items: Vec<String> = args
                .get("items")
                .and_then(Value::as_array)
                .map(|array| array.iter().filter_map(Value::as_str).map(str::trim).filter(|item| !item.is_empty()).map(str::to_string).collect())
                .unwrap_or_default();
            if items.len() > MAX_GOAL_ITEMS {
                return Err(format!("Goal open takes at most {MAX_GOAL_ITEMS} items."));
            }
            if items.iter().any(|item| item.chars().count() > 200) {
                return Err("Each goal item is at most 200 characters.".into());
            }
            Ok(GoalCommand::Open { text: text.to_string(), items })
        }
        "step" => {
            let index = |field: &str| -> Result<Option<usize>, String> {
                match args.get(field).and_then(Value::as_u64) {
                    None => Ok(None),
                    Some(0) => Err(format!("Goal {field} item numbers start at 1.")),
                    Some(number) => Ok(Some(number as usize - 1)),
                }
            };
            let done = index("done")?;
            let current = index("current")?;
            if done.is_none() && current.is_none() {
                return Err("Goal step needs done or current.".into());
            }
            Ok(GoalCommand::Step(GoalStep { done, current }))
        }
        "met" => Ok(GoalCommand::Met),
        "stop" => Ok(GoalCommand::Stop),
        _ => Err("Goal state must be open, step, met or stop.".into()),
    }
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
    goal_guard: &Arc<StdMutex<GoalGuard>>,
    act_lock: &Arc<tokio::sync::Mutex<()>>,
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
                let send_photo = matches!(options.screen.as_str(), "on_ask" | "off");
                let hands = crate::act::Hands { monitor, generation, status, capture_photo: send_photo, priority: crate::act::ActingPriority::Interactive };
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
                let task_goal_guard = goal_guard.clone();
                let in_flight = ActInFlight::start(goal_guard);
                let task_act_lock = act_lock.clone();
                let task_goal = goal.to_string();
                let brain_ms = crate::lock_recovering(&task_stats)
                    .timing
                    .last_input_at
                    .map(crate::turns::elapsed_ms);
                let handle = tokio::spawn(async move {
                    // Serialize overlapping act calls so two calls never fight over the single acting lock
                    // and return a spurious "Not done: stopped." to the goal guard.
                    let in_flight = in_flight;
                    let _act_guard = task_act_lock.lock().await;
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
                    if !live() {
                        return;
                    }
                    let result = crate::act::call_with_goal(&steps, &task_goal, live, &hands).await;
                    if task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch || task_stop.load(Ordering::Acquire) {
                        if crate::lock_recovering(&task_goal_guard).clear() {
                            log_live("goal_stop", "interrupted");
                        }
                        return;
                    }
                    if result.first_action_at.is_some() {
                        crate::lock_recovering(&task_no_action).action_ran();
                        crate::lock_recovering(&task_goal_guard).record_act(&steps);
                    }
                    let crate::act::ActResult { report, photo, outcome, first_action_at, judge_ms, act_ms, verify_ms, step_ms, .. } = result;
                    if report_stopped_goal(&report) {
                        match crate::lock_recovering(&task_goal_guard).pause_or_clear() {
                            GoalInterrupt::Paused => log_live("goal_pause", "act_stopped"),
                            GoalInterrupt::Cleared => log_live("goal_stop", "act_stopped"),
                            GoalInterrupt::None => {}
                        }
                        super::guards::publish_goal(&task_goal_guard);
                    }
                    super::guards::log_act(&steps, &report, act_ms, brain_ms, &step_ms);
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
                    let _ = send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response.clone()] } })).await;
                    crate::lock_recovering(&task_stats).timing.last_input_at = Some(std::time::Instant::now());
                    // With periodic screen frames on, the upcoming tick already carries the changed screen; do not duplicate it per action.
                    if send_photo {
                        if let Some(jpeg) = photo {
                            let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                            let _ = send_out(&task_sink, json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": data } } })).await;
                        }
                    }
                    crate::lock_recovering(&task_ledger).remember(&task_id, response);
                    if crate::lock_recovering(&task_queue).len() == 0 && !task_stop.load(Ordering::Acquire) {
                        crate::notch::emit_state(&task_app, listen_state());
                    }
                    drop(_act_guard);
                    drop(in_flight);
                    // Live usually answers the act result with a new turn; if it stays quiet, the open list is pushed on from here.
                    tokio::time::sleep(DEFERRED_GOAL_WAIT).await;
                    if task_stop.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch {
                        return;
                    }
                    let decision = crate::lock_recovering(&task_goal_guard).judge_deferred(std::time::Instant::now());
                    match decision {
                        GoalDecision::None => return,
                        GoalDecision::Continue { text, count } => {
                            let _ = send_out(&task_sink, goal_continue_message(&text)).await;
                            log_live("goal_continue", &format!("round={count} after_act"));
                        }
                        GoalDecision::Cleared { reason } => log_live("goal_stop", reason),
                        GoalDecision::Stuck { text, reason } => {
                            let _ = send_out(&task_sink, goal_stuck_message(&text)).await;
                            log_live("goal_stuck", reason);
                        }
                    }
                    super::guards::publish_goal(&task_goal_guard);
                });
                super::continuous::push_task(tasks, handle);
            }
            "assist" | "system" => {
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
                        tauri::async_runtime::spawn_blocking(move || crate::system_tool::run(&task_args))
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
            "goal" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let response = match goal_args(&args) {
                    Err(error) => with_scheduling(
                        json!({ "id": id, "name": name, "response": { "result": error } }),
                        non_blocking.then_some("WHEN_IDLE"),
                    ),
                    Ok(GoalCommand::Open { text, items }) => {
                        let count = items.len();
                        crate::lock_recovering(goal_guard).open_with_items(&text, items, std::time::Instant::now());
                        super::guards::publish_goal(goal_guard);
                        log_live("goal_open", &format!("items={count}"));
                        with_scheduling(
                            json!({ "id": id, "name": name, "response": { "result": if count == 0 { "Goal open.".to_string() } else { format!("Goal open with {count} items.") } } }),
                            non_blocking.then_some("SILENT"),
                        )
                    }
                    Ok(GoalCommand::Step(step)) => {
                        let result = crate::lock_recovering(goal_guard).step(step);
                        super::guards::publish_goal(goal_guard);
                        match &result {
                            Ok(summary) => log_live("goal_step", summary),
                            Err(error) => log_live("goal_step", error),
                        }
                        // With every item crossed off, the pill shows the finished list for a moment, then hides it.
                        let guard = Arc::clone(goal_guard);
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                            if crate::lock_recovering(&guard).clear_if_finished() {
                                log_live("goal_met", "all_items_done");
                                super::guards::publish_goal(&guard);
                            }
                        });
                        with_scheduling(
                            json!({ "id": id, "name": name, "response": { "result": result.unwrap_or_else(|error| error) } }),
                            non_blocking.then_some("SILENT"),
                        )
                    }
                    Ok(GoalCommand::Met) => {
                        if crate::lock_recovering(goal_guard).clear() {
                            log_live("goal_met", "met");
                        }
                        super::guards::publish_goal(goal_guard);
                        with_scheduling(
                            json!({ "id": id, "name": name, "response": { "result": "Goal met." } }),
                            non_blocking.then_some("SILENT"),
                        )
                    }
                    Ok(GoalCommand::Stop) => {
                        if crate::lock_recovering(goal_guard).clear() {
                            log_live("goal_stop", "stop");
                        }
                        super::guards::publish_goal(goal_guard);
                        with_scheduling(
                            json!({ "id": id, "name": name, "response": { "result": "Goal stopped." } }),
                            non_blocking.then_some("SILENT"),
                        )
                    }
                };
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
                crate::notch::emit_state(app, listen_state());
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
        crate::lock_recovering(view).timing.last_input_at = Some(std::time::Instant::now());
    }
    for id in start_after_send {
        crate::jobs::start_delegate_job(app, &id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delegate_args_require_task_and_explicit_needs_screen() {
        assert_eq!(delegate_args(&json!({ "task": "Open the report", "needs_screen": true })).unwrap(), ("Open the report".into(), true));
        assert_eq!(delegate_args(&json!({ "task": "Research", "needs_screen": false })).unwrap(), ("Research".into(), false));
        assert!(delegate_args(&json!({ "task": "Research" })).is_err(), "needs_screen is required");
        assert!(delegate_args(&json!({ "task": "Research", "needs_screen": "yes" })).is_err(), "needs_screen must be boolean");
        assert!(delegate_args(&json!({ "task": " ", "needs_screen": true })).is_err());
    }

    #[test]
    fn goal_args_and_stopped_detection_validate_inputs() {
        assert_eq!(goal_args(&json!({ "state": "open", "text": "Play 2048" })).unwrap(), GoalCommand::Open { text: "Play 2048".into(), items: Vec::new() });
        assert_eq!(
            goal_args(&json!({ "state": "open", "text": "Mix", "items": ["open YouTube", " play the video ", ""] })).unwrap(),
            GoalCommand::Open { text: "Mix".into(), items: vec!["open YouTube".into(), "play the video".into()] }
        );
        assert_eq!(goal_args(&json!({ "state": "step", "done": 1 })).unwrap(), GoalCommand::Step(GoalStep { done: Some(0), current: None }));
        assert_eq!(goal_args(&json!({ "state": "step", "current": 2 })).unwrap(), GoalCommand::Step(GoalStep { done: None, current: Some(1) }));
        assert!(goal_args(&json!({ "state": "step" })).is_err(), "a step needs done or current");
        assert!(goal_args(&json!({ "state": "step", "done": 0 })).is_err(), "item numbers are 1-based");
        assert_eq!(goal_args(&json!({ "state": "met" })).unwrap(), GoalCommand::Met);
        assert_eq!(goal_args(&json!({ "state": "stop", "text": "" })).unwrap(), GoalCommand::Stop);
        assert!(goal_args(&json!({ "state": "open", "text": "  " })).is_err());
        assert!(goal_args(&json!({ "state": "pause", "text": "Play" })).is_err());
        let many: Vec<String> = (0..MAX_GOAL_ITEMS + 1).map(|i| format!("item {i}")).collect();
        assert!(goal_args(&json!({ "state": "open", "text": "Too many", "items": many })).is_err());
        let long = "x".repeat(201);
        assert!(goal_args(&json!({ "state": "open", "text": "Long", "items": [long] })).is_err());

        assert!(report_stopped_goal("Stopped before step 2: your turn."));
        assert!(report_stopped_goal("Hard stop — password field."));
        assert!(report_stopped_goal("Stopped because user took over."));
        assert!(report_stopped_goal("Stopped: you moved the mouse, so Charlie stopped."));
        assert!(report_stopped_goal("Stopped: user cancelled."));
        assert!(!report_stopped_goal("Not done: stopped."), "superseded or generic stop must not clear an open goal");
        assert!(!report_stopped_goal("Step 1 failed: target_lost"), "transient step failure must not clear an open goal");
        assert!(!report_stopped_goal("Step 1 pressed left [12 ms]."));
    }

    #[test]
    fn act_lock_serializes_overlapping_calls_without_dropping_either() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let lock = Arc::new(tokio::sync::Mutex::new(()));
            let active = Arc::new(AtomicU64::new(0));
            let max_active = Arc::new(AtomicU64::new(0));
            let mut handles = Vec::new();
            for _ in 0..4 {
                let lock = lock.clone();
                let active = active.clone();
                let max_active = max_active.clone();
                handles.push(tokio::spawn(async move {
                    let _guard = lock.lock().await;
                    let now = active.fetch_add(1, Ordering::AcqRel) + 1;
                    max_active.fetch_max(now, Ordering::AcqRel);
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    active.fetch_sub(1, Ordering::AcqRel);
                }));
            }
            for handle in handles {
                handle.await.unwrap();
            }
            assert_eq!(max_active.load(Ordering::Acquire), 1, "overlapping act calls must run one at a time");
        });
    }
}

/// What the model is told after an act result: a finished plan ends the request, except a goal the user set
/// (win, finish, complete), which goes on round by round without waiting for "continue".
fn act_directive(failed: bool) -> &'static str {
    if failed {
        "The plan stopped on a failure. Fix it with one new act call if you can, or tell the user briefly."
    } else {
        "Plan finished. If it was a step toward what the user asked (a question to answer from the new screen, or more parts of the request), carry on now: answer them, or send the next plan, without waiting for them to ask again. A goal the user set (win, finish, complete) keeps going the same way, without waiting for them to say continue. Once the request is fully done, do not call act again and stay silent unless there is an answer to give."
    }
}

#[cfg(test)]
mod act_directive_tests {
    #[test]
    fn a_finished_plan_ends_the_request_unless_the_user_set_a_goal() {
        let done = super::act_directive(false);
        assert!(done.contains("Once the request is fully done, do not call act again"), "a plain command ends after one plan");
        assert!(done.contains("a question to answer from the new screen"), "an act that was a step toward a question goes on to answer it");
        assert!(done.contains("without waiting for them to say continue"), "a goal the user set keeps going");
        assert!(super::act_directive(true).contains("failure"));
    }
}
