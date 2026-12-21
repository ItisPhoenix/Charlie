//! Tests for the hands-free Realtime session.

use super::*;
use crate::live::early_lane::{fast_spoken_steps, fast_spoken_steps_for};
use crate::live::guards::delegate_result;
use crate::tts_text::SpeechGuard;

#[test]
fn hands_free_graphics_payloads_carry_marks_for_the_overlay() {
    let mark = Line {
        say: String::new(),
        draw: vec![serde_json::from_value(json!({"kind": "circle", "x": 640, "y": 360, "w": 80, "h": 80, "ttl_ms": 20000})).unwrap()],
        act: Vec::new(),
        next: Vec::new(),
        task: None,
    };
    let draw = crate::brain::draw_payload(mark.draw.clone(), "live-7-0").expect("valid mark payload");
    let payload = line_payload(7, &mark, Some(draw));
    assert_eq!(payload["voiced"], true);
    assert_eq!(payload["hands_free"], true);
    assert_eq!(payload["draw"]["canvasWidth"], 1280.0);
    assert_eq!(payload["draw"]["canvasHeight"], 720.0);
    assert_eq!(payload["draw"]["ops"][0]["kind"], "circle");
}

#[test]
fn hands_free_setup_enables_server_voice_detection() {
    let live = setup("gemini-4-live", None, true);
    let input = &live["setup"]["realtimeInputConfig"]["automaticActivityDetection"];
    assert_eq!(input["disabled"], false);
    assert_eq!(input["startOfSpeechSensitivity"], "START_SENSITIVITY_HIGH", "barge-in needs a quick start of speech");
    assert_eq!(input["endOfSpeechSensitivity"], "END_SENSITIVITY_LOW");
    assert_eq!(input["silenceDurationMs"], 700);
    assert_eq!(live["setup"]["realtimeInputConfig"]["activityHandling"], "START_OF_ACTIVITY_INTERRUPTS");
    assert!(live["setup"]["inputAudioTranscription"].is_object());
    let push = setup("gemini-4-live", None, false);
    assert_eq!(push["setup"]["realtimeInputConfig"]["automaticActivityDetection"]["disabled"], true);
    assert!(push["setup"]["inputAudioTranscription"].is_null());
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

static SLOT_TEST: StdMutex<()> = StdMutex::new(());

#[test]
fn live_task_panic_clears_handle() {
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
fn stop_marks_the_live_handle_and_clears_it() {
    let _serial = crate::lock_recovering(&SLOT_TEST);
    let session = SESSION_ID.fetch_add(1, Ordering::AcqRel) + 1;
    let stop = Arc::new(AtomicBool::new(false));
    let ready = Arc::new(AtomicBool::new(true));
    let (focus, _) = tokio::sync::broadcast::channel(1);
    let (note, _) = tokio::sync::broadcast::channel(1);
    *crate::lock_recovering(handle_slot()) = Some(Handle {
        key: String::new(),
        model: String::new(),
        options: LiveOptions::default(),
        style: ListenStyle::Always,
        session,
        stop: stop.clone(),
        interrupt: Arc::new(AtomicBool::new(false)),
        ready: ready.clone(),
        paused: Arc::new(AtomicBool::new(false)),
        activity: Arc::new(Activity::default()),
        focus,
        note,
    });
    assert!(stop_handle(), "the live session handle is removed");
    assert!(stop.load(Ordering::Acquire), "the live session receives the stop signal");
    assert!(!crate::lock_recovering(handle_slot()).is_some(), "no stale handle remains");
    assert!(!continuous_active());
    let _ = crate::lock_recovering(handle_slot()).take();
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
    let connecting = connecting_status("Speakers");
    assert_eq!(connecting["kind"], "status");
    assert_eq!(connecting["caption"], "Gemini Live: connecting");
    assert_eq!(connecting["connecting"], true);
    assert_eq!(connecting["from"], "live");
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
fn live_log_records_kind_reason_and_time_without_text() {
    let path = std::env::temp_dir().join(format!("charlie-live-log-{}.jsonl", uuid::Uuid::new_v4()));
    crate::live::guards::log_live_to(&path, "nudge_no_action", "unprompted").unwrap();
    let line = std::fs::read_to_string(&path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(parsed["kind"], "nudge_no_action");
    assert_eq!(parsed["reason"], "unprompted");
    assert!(parsed["at_ms"].as_u64().is_some());
    assert!(parsed.get("text").is_none() && parsed.get("jpeg").is_none());
    let _ = std::fs::remove_file(path);
}

#[test]
fn near_duplicate_sentence_dropped() {
    let t0 = Instant::now();
    let mut guard = SpeechGuard::default();
    assert!(guard.accepts("The Save button is top left.", t0));
    assert!(!guard.accepts("the save button is top left!", t0 + Duration::from_secs(1)), "case and punctuation are ignored");
    assert!(!guard.accepts("The Save button is at top left.", t0 + Duration::from_secs(2)), "six of seven words shared reaches 0.8");
    assert!(guard.accepts("Open Notepad from the Start menu.", t0 + Duration::from_secs(3)));
    assert!(guard.accepts("The Save button is top left.", t0 + Duration::from_secs(21)), "the 20 s window expired");
    let words = crate::tts_text::normalized_words("The Save button is top left.");
    let close = crate::tts_text::normalized_words("The Save button is at top left.");
    assert!(crate::tts_text::word_overlap(&words, &close) >= 0.8);
}

#[test]
fn spoken_commands_stay_silent_while_conversation_is_spoken() {
    assert!(is_command_like("open notepad and write something about yourself"));
    assert!(is_command_like("Can you click the save button?"), "polite command stays silent");
    assert!(!is_command_like("Tell me a joke"), "conversation is spoken");
}

#[test]
fn finishing_an_action_requests_a_fresh_screen() {
    let activity = Arc::new(Activity::default());
    let acting = activity.start_acting();
    super::screen::take_screen_request();
    drop(acting);
    assert!(super::screen::take_screen_request(), "the frame after an action must be sent at once");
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
    assert_eq!(fast_spoken_steps("scroll down", true), vec![json!({ "action": "scroll", "direction": "down", "amount": 5 })]);
    assert_eq!(fast_spoken_steps("scroll down a bit", true), vec![json!({ "action": "scroll", "direction": "down", "amount": 5 })]);
    assert_eq!(fast_spoken_steps("scroll down more", true), vec![json!({ "action": "scroll", "direction": "down", "amount": 5 })]);
    assert_eq!(fast_spoken_steps("scroll up a bit", true), vec![json!({ "action": "scroll", "direction": "up", "amount": 5 })]);
    assert_eq!(fast_spoken_steps("scroll up more", true), vec![json!({ "action": "scroll", "direction": "up", "amount": 5 })]);
    assert_eq!(
        fast_spoken_steps("scroll down then copy", true),
        vec![json!({ "action": "scroll", "direction": "down", "amount": 5 }), json!({ "action": "key", "keys": ["ctrl", "c"] })]
    );
    assert_eq!(fast_spoken_steps("volume up", true), vec![json!({ "action": "key", "keys": ["volumeup"] })]);
    assert_eq!(fast_spoken_steps("turn it up", true), vec![json!({ "action": "key", "keys": ["volumeup"] })]);
    assert_eq!(fast_spoken_steps("louder", true), vec![json!({ "action": "key", "keys": ["volumeup"] })]);
    assert_eq!(fast_spoken_steps("volume down", true), vec![json!({ "action": "key", "keys": ["volumedown"] })]);
    assert_eq!(fast_spoken_steps("turn it down", true), vec![json!({ "action": "key", "keys": ["volumedown"] })]);
    assert_eq!(fast_spoken_steps("quieter", true), vec![json!({ "action": "key", "keys": ["volumedown"] })]);
    assert_eq!(fast_spoken_steps("mute", true), vec![json!({ "action": "key", "keys": ["volumemute"] })]);
    assert_eq!(fast_spoken_steps("unmute", true), vec![json!({ "action": "key", "keys": ["volumemute"] })]);
    assert_eq!(fast_spoken_steps("press volumeup", true), vec![json!({ "action": "key", "keys": ["volumeup"] })]);
    assert!(fast_spoken_steps("volume up", false).is_empty(), "partial volume waits until settled");
    assert!(fast_spoken_steps("mute", false).is_empty(), "partial mute waits until settled");
    assert_eq!(crate::act::input::global_hotkey_vks(&["volumeup".into()]), Ok(vec![0xAF]));
    assert_eq!(crate::act::input::global_hotkey_vks(&["volumedown".into()]), Ok(vec![0xAE]));
    assert_eq!(crate::act::input::global_hotkey_vks(&["volumemute".into()]), Ok(vec![0xAD]));
    assert!(crate::confirm::blocked("key", None, None, &["volumeup".into()], "Notes", "notepad.exe").is_none());
    assert!(crate::confirm::blocked("key", None, None, &["volumedown".into()], "Notes", "notepad.exe").is_none());
    assert!(crate::confirm::blocked("key", None, None, &["volumemute".into()], "Notes", "notepad.exe").is_none());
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
    assert!(fast_spoken_steps("type hello", false).is_empty(), "partial type waits until settled");
    assert!(fast_spoken_steps("save", false).is_empty(), "partial shortcut waits until settled");
    assert!(is_browser_process("brave.exe"));
    assert!(is_browser_process("msedge.exe"));
    assert!(!is_browser_process("Code.exe"));
    assert!(fast_spoken_steps_for("reload this page", true, false, &[]).is_empty(), "ctrl+r must not fire outside a browser");
    assert_eq!(fast_spoken_steps_for("reload this page", true, true, &[]), vec![json!({ "action": "key", "keys": ["ctrl", "r"] })]);
    assert_eq!(fast_spoken_steps_for("next tab", true, true, &[]), vec![json!({ "action": "key", "keys": ["ctrl", "tab"] })]);
    assert_eq!(fast_spoken_steps_for("snap left", true, false, &[]), vec![json!({ "action": "snap", "state": "left" })]);
    assert_eq!(fast_spoken_steps_for("maximize", true, false, &[]), vec![json!({ "action": "snap", "state": "maximize" })]);
    let mut cache = BrowserFrontCache::default();
    let mut lookups = 0;
    assert!(cached_browser_front(&mut cache, 42, || {
        lookups += 1;
        "chrome.exe".into()
    }));
    assert!(cached_browser_front(&mut cache, 42, || {
        lookups += 1;
        "notepad.exe".into()
    }), "same foreground window reuses the cached answer");
    assert_eq!(lookups, 1);
    assert!(!cached_browser_front(&mut cache, 43, || {
        lookups += 1;
        "notepad.exe".into()
    }), "a focus change looks the process up again");
    assert_eq!(lookups, 2);
}

#[test]
fn speech_allowed_keeps_warnings_and_conversational_turns_audible() {
    assert!(speech_allowed("", false), "do not drop audio before transcription arrives");
    assert!(speech_allowed("make me a joke", false));
    assert!(speech_allowed("characters in this file?", false));
    assert!(speech_allowed("open notepad", true), "hard stops and failures must still speak");
    assert!(speech_allowed("click Save, is it ready?", false));
    assert!(!speech_allowed("open notepad", false));
    assert!(!speech_allowed("click Save", false));
}

#[test]
fn live_tools_report_failed_and_same_step_match_correctly() {
    assert!(tools::report_failed("Step 1 failed: target_lost"));
    assert!(tools::report_failed("Press Alt+F4 was not done: closing or quitting apps by keyboard is blocked."));
    assert!(tools::report_failed("Stopped for password — your turn."));
    assert!(!tools::report_failed("Opened Notepad."));
    assert!(tools::same_step(
        &json!({ "action": "open", "app": "Notepad" }),
        &json!({ "action": "open", "app": "notepad" })
    ));
    assert!(!tools::same_step(
        &json!({ "action": "click", "name": "Save" }),
        &json!({ "action": "click", "name": "Cancel" })
    ));
    assert!(
        tools::same_step(&json!({ "action": "click", "id": 3, "name": "Save" }), &json!({ "action": "click", "name": "Save" })),
        "a name-only repeat of the early lane's id+name click is the same step"
    );
    assert!(should_suppress_post_tool(
        &[json!({ "name": "act", "args": { "steps": [{ "action": "snap", "window": "Brave", "state": "right" }] } })],
        "snap brave to the right",
        false
    ));
    assert!(!should_suppress_post_tool(
        &[json!({ "name": "act", "args": { "steps": [{ "action": "look" }] } })],
        "what is on screen",
        false
    ));
    assert!(!should_suppress_post_tool(
        &[json!({ "name": "act", "args": { "steps": [{ "action": "click", "name": "Save" }] } })],
        "click save",
        true
    ));
    assert!(!should_suppress_post_tool(
        &[json!({ "name": "act", "args": { "steps": [{ "action": "snap", "state": "left" }] } })],
        "did that snap?",
        false
    ));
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
fn live_never_offers_a_self_graded_check_tool() {
    // The model filled `check` with its own before/after/evidence text, and the judge marked that done.
    for value in [setup_with("gemini-4-live", None, true, &SetupOptions::default()), setup("gemini-4-live", None, true)] {
        let tools = value["setup"]["tools"][0]["functionDeclarations"].as_array().expect("tools array");
        assert!(tools.iter().all(|tool| tool["name"] != "check"));
        let acts = tools.iter().find(|tool| tool["name"] == "act").expect("act tool");
        assert_eq!(acts["parameters"]["required"][0], "steps");
    }
}

#[test]
fn failure_backoff_clears_when_live_config_changes() {
    let mut state = FailureState::default();
    let base = (1, "gemini-4-live".to_string(), LiveOptions::default(), ListenStyle::Always);
    assert_eq!(state.backoff_remaining(&base), None);
    assert_eq!(state.record(base.clone(), false, "Gemini Live did not answer.".into()), 1);
    assert!(state.backoff_remaining(&base).is_some(), "same config keeps backing off");
    let updated_revision = (2, "gemini-4-live".to_string(), LiveOptions::default(), ListenStyle::Always);
    assert_eq!(state.backoff_remaining(&updated_revision), None, "changed settings revision retries immediately");
    assert_eq!(state.count, 0);
}

#[test]
fn close_frame_includes_code_and_redacts_secret() {
    use tokio_tungstenite::tungstenite::protocol::{frame::coding::CloseCode, CloseFrame};
    let secret = "AIzaSyA1234567890abcdefghijklmnopqrstuv";
    let with_reason = Message::Close(Some(CloseFrame { code: CloseCode::Invalid, reason: format!("bad key {secret}").into() }));
    let err = frame_of(with_reason).unwrap_err();
    assert!(err.contains("1007") || err.contains("Invalid"), "{err}");
    assert!(err.contains("•••"), "secret must be redacted: {err}");
    assert!(!err.contains(secret));
    let empty_reason = Message::Close(Some(CloseFrame { code: CloseCode::Policy, reason: "".into() }));
    let err = frame_of(empty_reason).unwrap_err();
    assert!(err.contains("1008") || err.contains("Policy"), "{err}");
}

#[test]
fn status_update_is_silent_client_content_and_skips_unchanged_text() {
    let block = "What Charlie can use right now:\n- Memory: local memory only (Hindsight not connected) - use assist recall.";
    let mut last = None;
    let update = changed_status(&mut last, block).expect("first status update");
    assert_eq!(update["clientContent"]["turnComplete"], false);
    assert_eq!(update["clientContent"]["turns"][0]["role"], "user");
    let text = update["clientContent"]["turns"][0]["parts"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("[Charlie status update - context only, do not reply] "), "{text}");
    assert!(text.contains("What Charlie can use right now:"), "{text}");
    assert!(update.get("realtimeInput").is_none(), "status updates are silent context, not a request");
    assert!(changed_status(&mut last, block).is_none(), "unchanged text is skipped");
    assert!(changed_status(&mut last, &format!("{block}\n")).is_none(), "trimming keeps identical blocks deduped");
    let changed = changed_status(&mut last, "What Charlie can use right now:\n- Hermes: connected").expect("changed text sends");
    assert!(changed["clientContent"]["turns"][0]["parts"][0]["text"].as_str().unwrap().contains("Hermes: connected"));
    assert_eq!(STATUS_DEBOUNCE, Duration::from_secs(1));
}

#[test]
fn failed_fast_steps_are_given_back_and_others_stay_taken() {
    let open = json!({ "action": "open", "app": "Notepad" });
    let save = json!({ "action": "key", "keys": ["ctrl", "s"] });
    let mut done = vec![open.clone(), save.clone()];
    forget_steps(&mut done, &[save]);
    assert_eq!(done, vec![open]);
}

#[test]
fn act_log_keeps_typed_text_out() {
    let entry = super::guards::act_log_entry(&json!([{ "action": "type", "text": "my secret note" }, { "action": "click", "name": "Save" }]), "Typed.", 42, None, &[]);
    let line = entry.to_string();
    assert!(!line.contains("secret"), "{line}");
    assert!(line.contains("<14 chars>") && line.contains("Save") && line.contains("\"act_ms\":42"), "{line}");
    let nested = super::guards::act_log_entry(
        &json!([
            { "action": "assist", "args": { "action": "remember", "text": "my password is hunter2" } },
            { "action": "system", "args": { "op": "file_write", "content": "sk-abcdef1234567890abcdef", "path": "~/notes.txt" } },
            { "action": "wait", "until": { "text": "Sign in" } }
        ]),
        "my password is hunter2",
        7,
        None,
        &[],
    );
    let line = nested.to_string();
    assert!(!line.contains("hunter2") && !line.contains("sk-abcdef"), "{line}");
    assert!(line.contains("<22 chars>") && line.contains("<sensitive report>"), "{line}");
    assert!(line.contains("~/notes.txt"), "non-secret metadata stays for tracing: {line}");
}

#[test]
fn act_log_includes_brain_and_step_stage_timings() {
    let stages = [crate::act::stages::StageMs {
        see: 12,
        read: 18,
        resolve: 3,
        pointer_ms: 0,
        act: 45,
        check: 21,
        settle: 40,
        total: 139,
    }];
    let entry = super::guards::act_log_entry(&json!([{ "action": "click", "name": "OK" }]), "Clicked.", 150, Some(310), &stages);
    assert_eq!(entry["act_ms"], 150);
    assert_eq!(entry["brain_ms"], 310);
    assert_eq!(
        entry["step_ms"],
        json!([{ "see": 12, "read": 18, "resolve": 3, "pointer_ms": 0, "act": 45, "check": 21, "settle": 40, "total": 139 }])
    );
}


#[test]
fn typing_a_reference_is_left_to_gemini() {
    for spoken in ["type it", "type it?", "type that in", "type the answer", "type this there"] {
        assert!(fast_spoken_steps(spoken, true).is_empty(), "{spoken}");
    }
    assert_eq!(fast_spoken_steps("type hello world", true), vec![json!({ "action": "type", "text": "hello world" })]);
    assert!(!refers_back("itinerary"));
}

#[test]
fn quota_refusals_wait_ten_minutes() {
    assert!(super::is_quota_error("Gemini Live refused (1011): You exceeded your current quota, please check your plan"));
    assert!(!super::is_quota_error("Gemini Live refused (1011): This model is currently experiencing high demand"));
}

#[test]
fn turn_ask_uses_transcript_chunks_trimmed_capped_and_placeholder_only_when_empty() {
    assert_eq!(turn_ask("   "), "Hands-free request");
    let mut ask = String::new();
    append_ask_chunk(&mut ask, "  open ");
    append_ask_chunk(&mut ask, "notepad  ");
    assert_eq!(turn_ask(&ask), "open notepad");
    assert_eq!(turn_ask("  what is on my screen  "), "what is on my screen");
    let long = "é".repeat(MAX_TURN_ASK_CHARS + 50);
    let capped = turn_ask(&long);
    assert_eq!(capped.chars().count(), MAX_TURN_ASK_CHARS);
    let mut accumulated = String::new();
    append_ask_chunk(&mut accumulated, &long);
    assert_eq!(accumulated.chars().count(), MAX_TURN_ASK_CHARS, "accumulation is capped while keeping the beginning");
    assert_eq!(turn_ask(&accumulated).chars().count(), MAX_TURN_ASK_CHARS);
    let mut cumulative = String::new();
    append_ask_chunk(&mut cumulative, "hello");
    append_ask_chunk(&mut cumulative, "hello world");
    assert_eq!(turn_ask(&cumulative), "hello world", "cumulative transcription snapshots replace the partial");
    assert!(crate::memory::looks_sensitive(&turn_ask("my password is hunter2")), "the stored ask keeps words the sensitive filter checks");
}

#[test]
fn a_forgotten_resumption_handle_opens_fresh() {
    assert!(crate::live::stale_resumption("Gemini Live refused (1008): Requested entity was not found."));
    assert!(crate::live::stale_resumption("Gemini Live refused (1008): REQUESTED ENTITY WAS NOT FOUND"));
    assert!(crate::live::stale_resumption("setup error: (1008) session handle not found"));
    assert!(!crate::live::stale_resumption("Gemini Live refused (1011): You exceeded your current quota"));
    assert!(!crate::live::stale_resumption("Gemini Live refused (1008): policy violation"), "1008 without not-found is not stale");
    assert!(!crate::live::stale_resumption("Gemini Live refused (1007): entity was not found"), "another code is not stale");
    assert!(!crate::live::stale_resumption("Gemini Live refused 1008: missing"));
    assert!(!crate::live::stale_resumption(""));
}

#[test]
fn a_stale_close_after_a_resumed_socket_reconnects_fresh_without_failing() {
    let stale = Err("Gemini Live refused (1008): Requested entity was not found.".to_string());
    assert_eq!(super::next_session(stale, true), super::SessionNext::Fresh);
    assert_eq!(
        super::next_session(Err("Gemini Live closed (1008): policy violation".into()), true),
        super::SessionNext::Failed("Gemini Live closed (1008): policy violation".into()),
        "a non-stale close still fails and surfaces"
    );
    assert_eq!(
        super::next_session(Err("Gemini Live refused (1008): Requested entity was not found.".into()), false),
        super::SessionNext::Failed("Gemini Live refused (1008): Requested entity was not found.".into()),
        "without a resumption handle the refusal is a real setup error"
    );
    assert_eq!(
        super::next_session(Ok(super::ConnectionEnd::Rotate(Some("h-new".into()))), false),
        super::SessionNext::Rotate(Some("h-new".into()))
    );
    assert_eq!(super::next_session(Ok(super::ConnectionEnd::Stopped), true), super::SessionNext::Stopped);
}

#[test]
fn failure_state_keeps_error_caption_after_three_consecutive_failures() {
    let mut state = super::FailureState::default();
    let cfg = (1, "gemini-live".into(), LiveOptions::default(), ListenStyle::Always);
    assert_eq!(state.record(cfg.clone(), false, "Gemini Live did not answer.".into()), 1);
    assert_eq!(state.sticky_error(), None);
    assert_eq!(state.record(cfg.clone(), false, "Gemini Live did not answer.".into()), 2);
    assert_eq!(state.sticky_error(), None);
    assert_eq!(state.record(cfg, false, "Gemini Live did not answer.".into()), 3);
    assert_eq!(state.sticky_error(), Some("Gemini Live did not answer."));
    state.reset();
    assert_eq!(state.sticky_error(), None);
}
