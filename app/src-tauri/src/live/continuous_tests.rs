//! Tests for the hands-free Realtime session.

use super::*;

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
    assert_eq!(input["endOfSpeechSensitivity"], "END_SENSITIVITY_HIGH");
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
            let warm = open_warm(&key, &model, None, true).await.unwrap();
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
        session,
        stop: Arc::new(AtomicBool::new(false)),
        interrupt: Arc::new(AtomicBool::new(false)),
        ready: ready.clone(),
        paused: Arc::new(AtomicBool::new(false)),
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
    *crate::lock_recovering(handle_slot()) = None;
}

#[test]
fn frames_changed_enough_are_noticed_but_still_frames_are_ignored() {
    let before = vec![100u8; 16 * 9];
    let same = before.clone();
    let mut moved = before.clone();
    for value in moved.iter_mut().take(30) {
        *value = 190;
    }
    assert!(!crate::frame_diff::signature_changed(&before, &same));
    assert!(crate::frame_diff::signature_changed(&before, &moved));
}
