//! Tool-call handling for the hands-free Talker session: work, assist, system and delegate responses.

use super::continuous::{send_out, SessionView, Sink, OWNER};
use super::early_lane::covers_all;
use super::guards::{delegate_result, log_live, Activity, GoalStep, DELEGATE_UNAVAILABLE};
use super::screen::OwnerState;
use super::worker::Shared;
use super::{LiveOptions, ToolLedger};
use crate::brain::TurnInput;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Instant;
use tauri::AppHandle;

pub(super) const MAX_REPORT_CHARS: usize = 9000;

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

/// Extracts the reason text from Charlie's own stop status lines (`Stopped before ...: <reason>`
/// or `Not done...`), ignoring screen control listings later in the report.
pub(super) fn stop_status_reason(report: &str) -> Option<&str> {
    for line in report.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Stopped before") || trimmed.starts_with("Not done") {
            let reason = trimmed.split_once(": ").map_or(trimmed, |(_, rest)| rest);
            if is_stop_reason(reason) {
                return Some(reason);
            }
        }
    }
    None
}

fn is_stop_reason(reason: &str) -> bool {
    let lower = reason.to_ascii_lowercase();
    [
        "password field",
        "human check",
        "that's a payment",
        "runs as administrator",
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
        crate::act::NO_YES,
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// True when an `act` report stopped for a user stop or hard stop (mouse take-back, Esc/cancel,
/// "Your turn", password, CAPTCHA, card, UAC). Generic "Not done: stopped.", transient step
/// failures, and page control labels do not stop an open job or goal.
pub(super) fn report_stopped_goal(report: &str) -> bool {
    stop_status_reason(report).is_some()
}

/// Parsed command for the Solo (push-to-talk) Live `goal` tool.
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

pub(super) fn with_scheduling(mut response: Value, scheduling: Option<&str>) -> Value {
    if let Some(scheduling) = scheduling {
        response["scheduling"] = json!(scheduling);
    }
    response
}

/// Runs a local, non-screen tool (`assist` or `system`) shared by talker and worker sessions.
pub(super) async fn run_local_tool(name: &str, args: Value) -> String {
    if name == "assist" {
        crate::assist::run(&args).await
    } else {
        let failure_name = name.to_string();
        tauri::async_runtime::spawn_blocking(move || crate::system_tool::run(&args))
            .await
            .unwrap_or_else(|error| format!("{failure_name} failed: {error}"))
    }
}

/// Early-lane progress passed from the talker into `work add`/`change`.
pub(super) struct EarlyContext<'a> {
    pub(super) user_text: &'a str,
    pub(super) clauses: &'a mut Vec<String>,
    pub(super) dispatched: &'a mut Vec<(String, Value)>,
    pub(super) failed: &'a AtomicBool,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_tool_calls(
    app: &AppHandle,
    sink: &Sink,
    calls: &[Value],
    ledger: &Arc<StdMutex<ToolLedger>>,
    view: &Arc<StdMutex<SessionView>>,
    owner: &Arc<StdMutex<OwnerState>>,
    stop: &Arc<AtomicBool>,
    interrupt: &Arc<AtomicBool>,
    cancel: &Arc<AtomicBool>,
    tool_epoch: &Arc<AtomicU64>,
    tasks: &Arc<StdMutex<Vec<tokio::task::JoinHandle<()>>>>,
    turn_active: &Arc<AtomicBool>,
    session: u64,
    non_blocking: bool,
    options: &LiveOptions,
    activity: &Arc<Activity>,
    shared: &Arc<Shared>,
    early: &mut EarlyContext<'_>,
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
            "work" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let action = args
                    .get("do")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                if matches!(action.as_str(), "yes" | "no") {
                    let reply = if crate::act::ask::answer_spoken(action == "yes") { "Passed on. Say nothing." } else { "Nothing is waiting for an answer." };
                    let response = json!({ "id": id, "name": name, "response": { "result": reply } });
                    crate::lock_recovering(ledger).remember(&id, response.clone());
                    responses.push(response);
                    continue;
                }
                let parts_count = args.get("parts").and_then(Value::as_array).map_or(0, Vec::len);
                let mut early_covered = action == "add"
                    && !early.failed.load(Ordering::Acquire)
                    && !early.dispatched.is_empty()
                    && covers_all(early.user_text, early.dispatched);
                if early_covered && shared.acts_running() {
                    *crate::lock_recovering(&shared.swallowed) = Some(args.clone());
                    // Re-check after storing so a failure racing right before the store is never lost.
                    if early.failed.load(Ordering::Acquire) {
                        let _ = crate::lock_recovering(&shared.swallowed).take();
                        early_covered = false;
                    }
                }
                let reply = if early_covered {
                    early.clauses.clear();
                    early.dispatched.clear();
                    "Already done.".to_string()
                } else {
                    let already = if matches!(action.as_str(), "add" | "change") {
                        early.dispatched.clear();
                        if early.failed.load(Ordering::Acquire) {
                            early.clauses.clear();
                            Vec::new()
                        } else {
                            std::mem::take(early.clauses)
                        }
                    } else {
                        Vec::new()
                    };
                    let (reply, events, restarted) = {
                        let mut board = crate::lock_recovering(&shared.board);
                        let (reply, events) = board.work(&args, already, Instant::now());
                        (reply, events, board.take_restarted())
                    };
                    match action.as_str() {
                        "add" if restarted => {
                            activity.supersede_acts();
                            shared.epoch.fetch_add(1, Ordering::AcqRel);
                            log_live("job_add", &format!("parts={parts_count}"));
                            log_live("job_start", &format!("parts={parts_count}"));
                        }
                        "add" if !events.is_empty() || reply.starts_with("Queued.") => {
                            log_live("job_add", &format!("parts={parts_count}"));
                            if events.iter().any(|e| matches!(e, super::worker::Event::Send(_))) {
                                log_live("job_start", &format!("parts={parts_count}"));
                            }
                        }
                        "change" if !events.is_empty() => {
                            // The running act ends at its next step, and the new epoch gives the worker a clean session.
                            activity.supersede_acts();
                            shared.epoch.fetch_add(1, Ordering::AcqRel);
                            log_live("job_change", &format!("parts={parts_count}"));
                            log_live("job_start", &format!("parts={parts_count}"));
                        }
                        "hint" if reply == "Passed on." => {
                            // End a long running act at its next step so the hint is delivered without restarting the worker session.
                            activity.supersede_acts();
                            let len = args.get("hint").and_then(Value::as_str).map_or(0, |s| s.trim().chars().count());
                            log_live("job_hint", &format!("len={len}"));
                        }
                        "stop" => {
                            if !events.is_empty() {
                                log_live("job_hold", "the user asked");
                            }
                            interrupt.store(true, Ordering::Release);
                        }
                        "resume" if !events.is_empty() => {
                            if restarted {
                                activity.supersede_acts();
                                shared.epoch.fetch_add(1, Ordering::AcqRel);
                            }
                            log_live("job_resume", "work_tool");
                        }
                        _ => {}
                    }
                    shared.apply(app, events);
                    reply
                };
                let response = with_scheduling(
                    json!({ "id": id, "name": name, "response": { "result": reply } }),
                    non_blocking.then_some("SILENT"),
                );
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "system" if crate::system_tool::talker_refusal(&args).is_some() => {
                let response = json!({ "id": id, "name": name, "response": { "result": crate::system_tool::talker_refusal(&args) } });
                crate::lock_recovering(ledger).remember(&id, response.clone());
                responses.push(response);
            }
            "assist" | "system" => {
                if !crate::lock_recovering(ledger).reserve(&id) {
                    continue;
                }
                let epoch = tool_epoch.load(Ordering::Acquire);
                let task_args = args.clone();
                let task_name = name.clone();
                let task_id = id.clone();
                let task_sink = sink.clone();
                let task_ledger = ledger.clone();
                let task_cancel = cancel.clone();
                let task_epoch = tool_epoch.clone();
                let handle = tokio::spawn(async move {
                    let result = run_local_tool(&task_name, task_args).await;
                    if task_cancel.load(Ordering::Acquire) || task_epoch.load(Ordering::Acquire) != epoch {
                        return;
                    }
                    let response = json!({ "id": task_id, "name": task_name, "response": { "result": result } });
                    crate::lock_recovering(&task_ledger).remember(&task_id, response.clone());
                    let _ = send_out(&task_sink, json!({ "toolResponse": { "functionResponses": [response] } })).await;
                });
                super::continuous::push_task(tasks, handle);
            }
            "delegate" if !options.delegate => {
                let response = json!({ "id": id, "name": name, "response": { "result": DELEGATE_UNAVAILABLE } });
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
                                match crate::hermes::run_task_with_cancel(&task, move || {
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
        crate::lock_recovering(view).timing.last_input_at = Some(Instant::now());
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
        assert!(report_stopped_goal("Stopped before step 2 (type): That's a password field, so it's your turn to type it."));
        assert!(report_stopped_goal("Stopped before step 1 (click): That's a human check, so it's your turn."));
        assert!(report_stopped_goal("Stopped before step 3 (type): That's a payment, so it's your turn to finish it."));
        assert!(report_stopped_goal("Stopped before step 1 (click): That window runs as administrator, so it's your turn."));
        assert!(report_stopped_goal("Stopped before step 2 (type): you moved the mouse, so Charlie stopped."));
        assert!(report_stopped_goal("Not done: user cancelled."));
        assert!(
            !report_stopped_goal("Step 1 ok\nScreen controls:\n#1 Gift card\n#2 Password\n#3 Payment methods"),
            "control labels later in the report must not stop a job"
        );
        assert!(
            !report_stopped_goal("Stopped before step 1 (click Gift card): target_lost"),
            "only the reason after ': ' is judged"
        );
        assert!(!report_stopped_goal("Not done: stopped."), "superseded or generic stop must not clear an open goal");
        assert!(!report_stopped_goal("Step 1 failed: target_lost"), "transient step failure must not clear an open goal");
        assert!(!report_stopped_goal("Step 1 pressed left [12 ms]."));
    }
}
