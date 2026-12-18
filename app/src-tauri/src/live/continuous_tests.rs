//! Tests for the hands-free Realtime session.

use super::*;
use crate::live::guards::{act_result, delegate_result, SpeechGuard, TurnGuard};

#[test]
fn hands_free_graphics_payloads_carry_marks_and_3d_for_the_overlay() {
    let mark = Line {
        say: String::new(),
        draw: vec![serde_json::from_value(json!({"kind": "circle", "x": 640, "y": 360, "w": 80, "h": 80, "ttl_ms": 20000})).unwrap()],
        act: Vec::new(),
        scene: Vec::new(),
        next: Vec::new(),
    };
    let draw = crate::brain::draw_payload(mark.draw.clone(), "live-7-0").expect("valid mark payload");
    let payload = line_payload(7, &mark, Some(draw), Vec::new());
    assert_eq!(payload["voiced"], true);
    assert_eq!(payload["hands_free"], true);
    assert_eq!(payload["draw"]["canvasWidth"], 1280.0);
    assert_eq!(payload["draw"]["canvasHeight"], 720.0);
    assert_eq!(payload["draw"]["ops"][0]["kind"], "circle");
    assert!(payload["scene"].as_array().is_some_and(|scenes| scenes.is_empty()));

    // Same validation path as the draw3d tool call handler in handle_tool_calls.
    let args = json!({"scene": {"parts": [{"shape": "box", "color": "cyan"}], "labels": [{"pos": [0, 1, 0], "text": "Box"}], "title": "Demo", "ttl_ms": 30000}});
    let recipe = args.get("scene").cloned().unwrap_or_else(|| args.clone());
    let validated = serde_json::from_value::<RawScene3d>(recipe).ok().and_then(|raw| validate_scene_3d(raw).ok()).expect("valid scene");
    let built = build_draw3d_payload(&validated, "live-7-0-3d-0");
    let scene_line = Line { say: String::new(), draw: Vec::new(), act: Vec::new(), scene: vec![validated], next: Vec::new() };
    let payload = line_payload(7, &scene_line, None, vec![built]);
    assert_eq!(payload["scene"][0]["canvasWidth"], 1280.0);
    assert_eq!(payload["scene"][0]["scene"]["parts"][0]["shape"], "box");
    assert_eq!(payload["scene"][0]["scene"]["title"], "Demo");
    assert_eq!(payload["scene"][0]["scene"]["ttl_ms"], 30000);
    assert!(validate_scene_3d(serde_json::from_value(json!({"parts": []})).unwrap()).is_err());
    assert!(serde_json::from_value::<RawScene3d>(json!({"parts": [{"shape": "lathe", "profile": [[0, 0]]}]})).ok().and_then(|raw| validate_scene_3d(raw).ok()).is_none());
}

#[test]
fn hands_free_setup_enables_server_voice_detection() {
    let live = setup("gemini-4-live", None, true);
    let input = &live["setup"]["realtimeInputConfig"]["automaticActivityDetection"];
    assert_eq!(input["disabled"], false);
    assert_eq!(input["endOfSpeechSensitivity"], "END_SENSITIVITY_LOW");
    assert_eq!(input["silenceDurationMs"], 700);
    assert_eq!(live["setup"]["realtimeInputConfig"]["activityHandling"], "START_OF_ACTIVITY_INTERRUPTS");
    assert!(live["setup"]["inputAudioTranscription"].is_object());
    let push = setup("gemini-4-live", None, false);
    assert_eq!(push["setup"]["realtimeInputConfig"]["automaticActivityDetection"]["disabled"], true);
    assert!(push["setup"]["inputAudioTranscription"].is_null());
}

#[test]
fn item_id_connects_survive_the_mark_gate_but_malformed_marks_do_not() {
    let args = json!({ "marks": [{ "kind": "connect", "to_id": 2 }, { "kind": "label" }, { "kind": "path", "points": [[1, 1]] }, { "kind": "circle", "id": 1 }] });
    let valid = marks(&args);
    assert_eq!(valid.len(), 2);
    assert!(valid.iter().any(|op| op.kind == crate::draw::draw_ops::DrawOpKind::Connect && op.to_id == Some(2)));
}

#[test]
fn interrupt_keeps_a_fresh_push_to_talk_pin_but_release_clears_it() {
    let mut owner = OwnerState::default();
    owner.pin("overlay-2".into(), (-1920, 0, 1920, 1080));
    owner.current = Some(("overlay-1".into(), (0, 0, 1920, 1080)));
    owner.interrupt();
    assert_eq!(owner.current, None);
    assert!(owner.fresh);
    assert_eq!(owner.target(), ("overlay-2".into(), (-1920, 0, 1920, 1080)));
    owner.release();
    assert_eq!(owner.screen_monitor(), None);
}

#[test]
fn an_early_tool_target_is_kept_when_the_reply_starts() {
    let mut owner = OwnerState::default();
    owner.current = Some(("overlay-7".into(), (10, 20, 300, 200)));
    let picked = owner.target();
    assert_eq!(picked, ("overlay-7".into(), (10, 20, 300, 200)));
    owner.release();
    assert_eq!(owner.screen_monitor(), None);
}

#[test]
fn owner_target_uses_the_fresh_push_to_talk_pin_first() {
    let mut owner = OwnerState::default();
    owner.pin("overlay-1".into(), (-1920, 0, 1920, 1080));
    let (label, monitor) = owner.target();
    assert_eq!(label, "overlay-1");
    assert_eq!(monitor.0, -1920);
    assert!(!owner.fresh);
    // Tool calls inside that reply stay on the same overlay and monitor.
    assert_eq!(owner.target_for_tool(true), ("overlay-1".into(), (-1920, 0, 1920, 1080)));
}

/// Streams a SAPI WAV into a hands-free Live session with server voice detection and logs time from end of speech to first audio.
#[test]
#[ignore = "talks to Gemini Live hands-free with the saved key; set CHARLIE_LIVE_WAV"]
fn continuous_smoke() {
    use futures_util::{SinkExt, StreamExt};
    let dir = std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app");
    let sealed = std::fs::read(dir.join("brain.key")).unwrap();
    let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let model = std::env::var("CHARLIE_LIVE_MODEL").unwrap_or_else(|_| "gemini-4-live".into());
    let wav = std::fs::read(std::env::var("CHARLIE_LIVE_WAV").expect("CHARLIE_LIVE_WAV")).unwrap();
    let at = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    let pcm = wav[at..].to_vec();
    let runs: usize = std::env::var("CHARLIE_LIVE_RUNS").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    runtime.block_on(async {
        for run in 1..=runs {
            let warm = open_warm(&key, &model, None, true, &LiveOptions::default()).await.unwrap();
            let Warm { ws, speaker, .. } = warm;
            let queue = speaker.queue.clone();
            let (mut sink, mut stream) = ws.split();
            let speech_end = Arc::new(StdMutex::new(None::<Instant>));
            let end_flag = speech_end.clone();
            let payload = pcm.clone();
            let sender = tokio::spawn(async move {
                let chunks: Vec<&[u8]> = payload.chunks(1280).collect();
                let loud = chunks
                    .iter()
                    .rposition(|chunk| chunk.chunks_exact(2).any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 300))
                    .unwrap_or(0);
                for (index, chunk) in chunks.iter().enumerate() {
                    let data = base64::engine::general_purpose::STANDARD.encode(chunk);
                    let message = json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": data } } });
                    if sink.send(Message::Text(message.to_string().into())).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    if index == loud {
                        *crate::lock_recovering(&end_flag) = Some(Instant::now());
                    }
                }
                let silence = base64::engine::general_purpose::STANDARD.encode([0u8; 1280]);
                for _ in 0..150 {
                    let message = json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": silence } } });
                    if sink.send(Message::Text(message.to_string().into())).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
            });
            let started = Instant::now();
            let deadline = started + Duration::from_secs(25);
            let mut first_audio: Option<Duration> = None;
            let mut transcript = String::new();
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let message = match tokio::time::timeout(remaining.min(Duration::from_millis(200)), stream.next()).await {
                    Err(_) => continue,
                    Ok(None) => break,
                    Ok(Some(Err(error))) => panic!("Gemini Live broke off: {error}"),
                    Ok(Some(Ok(message))) => message,
                };
                let Some(frame) = frame_of(message).unwrap() else { continue };
                if let Some(error) = frame.get("error") {
                    panic!("continuous error frame: {error}");
                }
                let content = &frame["serverContent"];
                if let Some(parts) = content["modelTurn"]["parts"].as_array() {
                    for part in parts {
                        if let Some(data) = part["inlineData"]["data"].as_str() {
                            let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default();
                            if !bytes.is_empty() {
                                if first_audio.is_none() {
                                    let now = Instant::now();
                                    let end = *crate::lock_recovering(&speech_end);
                                    first_audio = Some(end.map_or(Duration::ZERO, |end| now.saturating_duration_since(end)));
                                }
                                crate::lock_recovering(&queue).push_pcm(&bytes);
                            }
                        }
                    }
                }
                if let Some(text) = content["outputTranscription"]["text"].as_str() {
                    transcript.push_str(text);
                }
                if content["turnComplete"] == true && first_audio.is_some() {
                    break;
                }
            }
            sender.abort();
            drop(speaker);
            let delay = first_audio.expect("hands-free voice answer");
            println!("continuous run {run}: first audio {} ms after end of speech (session {} ms), transcript {} chars", delay.as_millis(), started.elapsed().as_millis(), transcript.chars().count());
            assert!(delay <= Duration::from_millis(2500), "hands-free first audio took {delay:?}");
        }
    });
}

#[test]
fn live_task_panic_clears_handle() {
    static SLOT_TEST: StdMutex<()> = StdMutex::new(());
    let _serial = crate::lock_recovering(&SLOT_TEST);
    let session = SESSION_ID.fetch_add(1, Ordering::AcqRel) + 1;
    let ready = Arc::new(AtomicBool::new(true));
    let (focus, _) = tokio::sync::broadcast::channel(1);
    let (note, _) = tokio::sync::broadcast::channel(1);
    *crate::lock_recovering(handle_slot()) = Some(Handle {
        key: String::new(),
        model: String::new(),
        options: LiveOptions::default(),
        style: ListenStyle::Always,
        session,
        stop: Arc::new(AtomicBool::new(false)),
        interrupt: Arc::new(AtomicBool::new(false)),
        ready: ready.clone(),
        paused: Arc::new(AtomicBool::new(false)),
        activity: Arc::new(Activity::default()),
        focus,
        note,
    });
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _end = SessionEnd { session, ready: ready.clone(), app: None };
        panic!("simulated live task panic");
    }))
    .is_err();
    assert!(panicked, "the session task must have panicked");
    assert!(!ready.load(Ordering::Acquire), "ready must be cleared");
    let slot = crate::lock_recovering(handle_slot());
    assert!(slot.as_ref().is_none_or(|handle| handle.session != session), "the slot must not keep the ended session");
    drop(slot);
    assert!(!continuous_active());
    assert!(!live_ready(), "live_ready is false after the session task fails");
    *crate::lock_recovering(handle_slot()) = None;
}

#[test]
fn frames_changed_enough_are_noticed_but_still_frames_are_ignored() {
    let (width, height) = (64u32, 36u32);
    let still = vec![100u8; (width * height * 4) as usize];
    let baseline = crate::frame_gate::pixel_signature(&still, width, height);
    let same = crate::frame_gate::pixel_signature(&still, width, height);
    assert_eq!(crate::frame_gate::pixel_changes(&baseline, &same, 2.0), None);
    let mut moved = still.clone();
    for y in 6..8 {
        for x in 10..12 {
            let offset = (y * width as usize + x) * 4;
            moved[offset..offset + 4].fill(190);
        }
    }
    let changed = crate::frame_gate::pixel_signature(&moved, width, height);
    assert!(crate::frame_gate::pixel_changes(&baseline, &changed, 2.0).is_some());
}

#[test]
fn live_has_no_timed_frame() {
    let source = include_str!("continuous.rs");
    assert!(!source.contains("ITEMS_EVERY"));
    assert!(!source.contains("last_items_at"));
    let path = std::env::temp_dir().join(format!("charlie-live-frames-{}.jsonl", uuid::Uuid::new_v4()));
    let frame = vec![90u8; 64 * 36 * 4];
    let pixels = crate::frame_gate::pixel_signature(&frame, 64, 36);
    let screen = crate::act::ScreenSummary {
        generation: 1,
        items: vec![crate::act::ItemSnapshot { id: 1, source: "uia", role: "button", name: "Save".into(), value: String::new(), rect: (0, 0, 80, 32) }],
        focused: String::new(),
        foreground: 1,
    };
    let mut gate = crate::frame_gate::FrameGate::with_log_path(2.0, path.clone());
    let first = gate.observe(crate::frame_gate::GateMode::Live, Some(&pixels), Some(&screen), true, 900);
    assert!(first.send_image);
    std::thread::sleep(Duration::from_millis(550));
    let second = gate.observe(crate::frame_gate::GateMode::Live, Some(&pixels), Some(&screen), false, 900);
    assert!(!second.send_image, "a still screen must not be resent just because time passed");
    let stats = crate::frame_gate::read_stats(&path);
    assert_eq!((stats.considered, stats.sent, stats.skipped), (2, 1, 1));
    assert_eq!(stats.bytes_not_sent, 900);
    let _ = std::fs::remove_file(path);
}

#[test]
fn notch_shows_live_error() {
    let secret = "AIzaSyA1234567890abcdefghijklmnopqrstuv";
    let status = failure_status(&format!("Gemini Live setup error: {secret} invalid"), backoff(1), "Speakers");
    assert_eq!(status["kind"], "status");
    assert_eq!(status["from"], "live");
    assert_eq!(status["error"], true);
    assert_eq!(status["retry_in_s"], 2);
    let caption = status["caption"].as_str().unwrap();
    assert!(caption.starts_with("Gemini Live: "), "{caption}");
    assert!(caption.contains("•••"), "secret must be redacted: {caption}");
    assert!(!caption.contains(secret));
    assert!(caption.contains("invalid"));
    let retry = reconnecting_status(Duration::from_millis(1500), "Earphones");
    assert_eq!(retry["kind"], "status");
    assert_eq!(retry["caption"], "Gemini Live: reconnecting in 2 s");
    assert_eq!(retry["output"], "Earphones");
    assert_eq!(crate::live::guards::status_message(Some("bad key"), None), "Gemini Live: bad key");
    assert!(crate::live::guards::status_message(None, Some(Duration::from_secs(5))).contains("reconnecting in 5 s"));
    assert_ne!(status["kind"], "idle");
}

#[test]
fn supervisor_reads_key_once() {
    let mut cache = LiveKeyCache::default();
    let mut reads = 0;
    let tick = |cache: &mut LiveKeyCache, revision: u64, model: &str, reads: &mut usize| {
        cache.get(revision, model, || {
            *reads += 1;
            Some(format!("key-{model}"))
        })
    };
    let revision = 1;
    for _ in 0..5 {
        assert_eq!(tick(&mut cache, revision, "gemini-4-live", &mut reads).as_deref(), Some("key-gemini-4-live"));
    }
    assert_eq!(reads, 1, "unchanged ticks must reuse the key");
    assert_eq!(tick(&mut cache, 2, "gemini-4-live", &mut reads).as_deref(), Some("key-gemini-4-live"));
    assert_eq!(reads, 2, "a settings change re-reads the key");
    assert_eq!(tick(&mut cache, 2, "gemini-3-live", &mut reads).as_deref(), Some("key-gemini-3-live"));
    assert_eq!(reads, 3, "a model change re-reads the key");
    cache.end_session();
    assert_eq!(tick(&mut cache, 2, "gemini-3-live", &mut reads).as_deref(), Some("key-gemini-3-live"));
    assert_eq!(reads, 4, "a new session re-reads the key");
    for _ in 0..3 {
        tick(&mut cache, 2, "gemini-3-live", &mut reads);
    }
    assert_eq!(reads, 4);
}

#[test]
fn speakers_with_aec_keep_mic_closed_during_playback() {
    let t0 = Instant::now();
    let mut gate = EchoGate::new(OutputKind::Speakers, 600, true);
    gate.model_audio(t0);
    assert!(!gate.check(t0, 1000), "speakers close the mic while Charlie speaks so Live never hears itself");
    gate.set_output(OutputKind::Speakers, 600, false);
    assert!(!gate.check(t0, 1000), "without AEC the speakers echo gate also stays closed");
}

#[test]
fn mic_stays_closed_until_drained_plus_tail() {
    let t0 = Instant::now();
    let mut gate = EchoGate::new(OutputKind::Speakers, 600, false);
    assert!(gate.check(t0, 0));
    gate.model_audio(t0);
    assert!(!gate.check(t0, 1000), "mic closes on the first model audio");
    gate.turn_complete();
    assert!(!gate.check(t0, 1000), "still playing");
    assert!(!gate.check(t0 + Duration::from_millis(100), 0), "queue drained starts the echo tail");
    assert!(!gate.check(t0 + Duration::from_millis(699), 0), "tail not passed yet");
    assert!(gate.check(t0 + Duration::from_millis(700), 0), "tail passed 600 ms after draining");
    let mut earphones = EchoGate::new(OutputKind::Earphones, 0, false);
    earphones.model_audio(t0);
    assert!(earphones.check(t0, 1000), "earphones keep mic open for voice barge-in");
}

#[test]
fn underrun_does_not_reopen_mic() {
    let t0 = Instant::now();
    let mut gate = EchoGate::new(OutputKind::Speakers, 600, false);
    gate.model_audio(t0);
    assert!(!gate.check(t0, 1000));
    assert!(!gate.check(t0 + Duration::from_secs(2), 0), "a mid-reply queue underrun stays closed");
    assert!(!gate.check(t0 + Duration::from_secs(30), 0), "even a long network gap stays closed");
    gate.model_audio(t0 + Duration::from_secs(31));
    assert!(!gate.check(t0 + Duration::from_secs(31), 500));
    gate.turn_complete();
    assert!(!gate.check(t0 + Duration::from_secs(32), 0));
    assert!(gate.check(t0 + Duration::from_secs(32) + Duration::from_millis(600), 0));
}

#[test]
fn delegate_result_not_restated() {
    let said = vec!["I opened Notepad and typed the whole long answer.".to_string()];
    assert_eq!(delegate_result(&said, Ok(())), "Done.");
    assert!(!delegate_result(&said, Ok(())).contains("Notepad"));
    assert_eq!(delegate_result(&said, Err("offline".into())), "Not done: offline.");
    assert!(!delegate_result(&said, Err("offline".into())).contains("Notepad"));
}

#[test]
fn act_success_requests_silence() {
    let done = "Done; do not speak unless it failed or the user asked a question";
    assert_eq!(act_result("Clicked Save."), done);
    assert_eq!(act_result("Clicked Save.\n[1] button \"Save\""), done);
    assert_eq!(act_result("Not done: input blocked."), "Not done: input blocked.");
    assert_eq!(act_result("Step 1 (click) failed: target lost. Later steps were not run."), "Step 1 (click) failed: target lost. Later steps were not run.");
    assert_eq!(act_result("Stopped before step 2 (type): refused"), "Stopped before step 2 (type): refused");
    assert_eq!(act_result("Dry run, nothing touched: would click Save."), "Dry run, nothing touched: would click Save.");
}

#[test]
fn unprompted_turn_is_muted() {
    let mut guard = TurnGuard::new();
    assert!(!guard.begin_model_turn(), "a turn with no user request is muted");
    guard.turn_complete();
    guard.user_spoke();
    assert!(guard.begin_model_turn(), "a voiced request is allowed");
    guard.turn_complete();
    assert!(!guard.begin_model_turn(), "the next unprompted turn is muted again");
    guard.interrupt();
    guard.note_sent();
    assert!(guard.begin_model_turn());
    guard.turn_complete();
    guard.tool_result();
    assert!(guard.begin_model_turn());
    let path = std::env::temp_dir().join(format!("charlie-live-log-{}.jsonl", uuid::Uuid::new_v4()));
    crate::live::guards::log_live_to(&path, "turn_muted", "unprompted").unwrap();
    let line = std::fs::read_to_string(&path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(parsed["kind"], "turn_muted");
    assert_eq!(parsed["reason"], "unprompted");
    assert!(parsed["at_ms"].as_u64().is_some());
    assert!(parsed.get("text").is_none() && parsed.get("jpeg").is_none());
    let _ = std::fs::remove_file(path);
}

#[test]
fn near_duplicate_sentence_dropped() {
    let t0 = Instant::now();
    let mut guard = SpeechGuard::new();
    assert!(guard.accepts("The Save button is top left.", t0));
    assert!(!guard.accepts("the save button is top left!", t0 + Duration::from_secs(1)), "case and punctuation are ignored");
    assert!(!guard.accepts("The Save button is at top left.", t0 + Duration::from_secs(2)), "six of seven words shared reaches 0.8");
    assert!(guard.accepts("Open Notepad from the Start menu.", t0 + Duration::from_secs(3)));
    assert!(guard.accepts("The Save button is top left.", t0 + Duration::from_secs(21)), "the 20 s window expired");
    let words = crate::live::guards::normalized_words("The Save button is top left.");
    let close = crate::live::guards::normalized_words("The Save button is at top left.");
    assert!(crate::live::guards::word_overlap(&words, &close) >= 0.8);
}

#[test]
fn spoken_commands_stay_silent_while_conversation_is_spoken() {
    assert!(is_command_like("open notepad and write something about yourself"));
    assert!(is_command_like("Can you click the save button?"), "polite command stays silent");
    assert!(!is_command_like("Tell me a joke"), "conversation is spoken");
}

#[test]
fn frames_paused_while_speaking() {
    let activity = Arc::new(Activity::default());
    assert!(!activity.paused_for_screen());
    activity.set_speaking(true);
    assert!(activity.paused_for_screen());
    activity.set_speaking(false);
    {
        let _acting = activity.start_acting();
        assert!(activity.paused_for_screen());
    }
    assert!(!activity.paused_for_screen());
}

#[test]
fn screen_on_ask_sends_no_periodic_frames() {
    use crate::live::guards::{ScreenRequests, ScreenShare};
    let mode = ScreenShare::OnAsk;
    let mut requests = ScreenRequests::default();
    for _ in 0..4 {
        let requested = requests.take();
        assert!(!mode.sends(requested), "an on_ask tick without a request sends nothing");
    }
    requests.request();
    let requested = requests.take();
    assert!(mode.sends(requested), "a request sends a frame");
    assert!(!mode.sends(requests.take()), "the request is consumed once");
    assert!(mode.request_sends());
    assert!(!ScreenShare::Off.sends(true), "off never sends a frame");
    assert!(!ScreenShare::Off.request_sends());
    assert!(ScreenShare::Frames.sends(false), "frames keep the change gate");
}

#[test]
fn wake_style_streams_only_after_wake_gate_opens() {
    let mut gate = WakeGate::new();
    assert!(!crate::live::guards::mic_chunk_allowed(ListenStyle::Wake, gate.allows_audio()));
    assert!(crate::live::guards::mic_chunk_allowed(ListenStyle::Always, gate.allows_audio()));
    assert!(!crate::live::guards::mic_chunk_allowed(ListenStyle::Hold, gate.allows_audio()));
    gate.on_wake();
    assert!(crate::live::guards::mic_chunk_allowed(ListenStyle::Wake, gate.allows_audio()));
    gate.end_turn();
    assert!(!crate::live::guards::mic_chunk_allowed(ListenStyle::Wake, gate.allows_audio()));
}

#[test]
fn tool_look_or_photo_requests_screen() {
    assert!(crate::live::guards::steps_request_screen(&json!([{ "action": "look" }])));
    assert!(crate::live::guards::steps_request_screen(&json!([{ "action": "click", "name": "Save" }, { "action": "photo" }])));
    assert!(!crate::live::guards::steps_request_screen(&json!([{ "action": "click", "name": "Save" }])));
}

#[test]
fn voice_stop_dismisses_the_prompt_so_no_reply_is_spoken() {
    let mut guard = TurnGuard::new();
    guard.user_spoke();
    guard.dismiss();
    assert!(!guard.begin_model_turn(), "a stopped spoken command must not prompt a model reply");
    guard.turn_complete();
    assert!(!guard.begin_model_turn(), "the prompt does not come back after the turn");
}

#[test]
fn spoken_steps_run_clear_commands_quickly() {
    assert_eq!(
        fast_spoken_steps("Open Notepad and write something about yourself", false),
        vec![json!({ "action": "open", "app": "Notepad" })],
        "a complete clause before 'and' runs while the user is still speaking"
    );
    assert!(fast_spoken_steps("click the sa", false).is_empty(), "partial words never click");
    assert_eq!(fast_spoken_steps("click on the Save button", true), vec![json!({ "action": "click", "name": "Save" })]);
    assert!(fast_spoken_steps("click on the button", true).is_empty());
    assert_eq!(fast_spoken_steps("click the Save button", true), vec![json!({ "action": "click", "name": "Save" })]);
    assert_eq!(fast_spoken_steps("press ctrl+s", true), vec![json!({ "action": "key", "keys": ["ctrl", "s"] })]);
    assert_eq!(fast_spoken_steps("scroll up", true), vec![json!({ "action": "scroll", "direction": "up", "amount": 5 })]);
    assert_eq!(fast_spoken_steps("save", true), vec![json!({ "action": "key", "keys": ["ctrl", "s"] })]);
    assert_eq!(fast_spoken_steps("select all", true), vec![json!({ "action": "key", "keys": ["ctrl", "a"] })]);
    assert_eq!(fast_spoken_steps("copy that", true), vec![json!({ "action": "key", "keys": ["ctrl", "c"] })]);
    assert_eq!(
        fast_spoken_steps("open notepad and type hello", false),
        vec![json!({ "action": "open", "app": "notepad" })]
    );
    assert_eq!(
        fast_spoken_steps("open notepad and type hello", true),
        vec![json!({ "action": "open", "app": "notepad" }), json!({ "action": "type", "text": "hello" })]
    );
    assert!(fast_spoken_steps("what is on my screen", true).is_empty());
    assert!(fast_spoken_steps("write something about yourself", true).is_empty(), "generation is left to the live model");
}

#[test]
fn live_transcript_voice_commands_parse_before_the_model() {
    let mut partial = String::new();
    for chunk in ["please ", "stop."] {
        crate::live::early::append_chunk(&mut partial, chunk);
    }
    assert_eq!(crate::listen::parse_voice_command(&partial), Some(VoiceCommand::Stop));
    partial.clear();
    for chunk in ["Go ", "on."] {
        crate::live::early::append_chunk(&mut partial, chunk);
    }
    assert_eq!(crate::listen::parse_voice_command(&partial), Some(VoiceCommand::GoOn));
    let mut other = String::new();
    crate::live::early::append_chunk(&mut other, "stop the download");
    assert_eq!(crate::listen::parse_voice_command(&other), None);
}

#[test]
fn listen_state_carries_style_cloud_audio_and_screen_pause() {
    let state = listen_state();
    assert_eq!(state["kind"], "listen");
    assert_eq!(state["cloud_audio"], true);
    assert!(matches!(state["style"].as_str(), Some("hold" | "wake" | "always")));
    assert!(state["screen_paused"].is_boolean());
}

#[test]
fn live_check_tool_schema_valid() {
    let value = setup_with("gemini-4-live", None, true, &SetupOptions::default());
    let tools = value["setup"]["tools"][0]["functionDeclarations"].as_array().expect("tools array");
    let check = tools
        .iter()
        .find(|tool| tool["name"] == "check")
        .expect("check tool declared");
    assert!(check["description"].as_str().is_some_and(|description| !description.trim().is_empty()));
    let parameters = &check["parameters"];
    assert_eq!(parameters["type"], "OBJECT");
    let properties = parameters["properties"].as_object().expect("check properties");
    let required: Vec<&str> = parameters["required"]
        .as_array()
        .expect("check required")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for field in ["goal", "step", "before", "after", "evidence", "plan"] {
        assert_eq!(properties.get(field).expect(field)["type"], "STRING", "{field} schema");
        assert!(required.contains(&field), "{field} must be required");
    }
    assert_eq!(required.len(), 6);
    let acts = tools.iter().find(|tool| tool["name"] == "act").expect("act tool");
    assert_eq!(acts["parameters"]["required"][0], "steps");
    assert!(tools.iter().any(|tool| tool["name"] == "draw"));
    let continuous = setup("gemini-4-live", None, true);
    let continuous_tools = continuous["setup"]["tools"][0]["functionDeclarations"].as_array().expect("tools array");
    assert!(continuous_tools.iter().any(|tool| tool["name"] == "check"));
}
