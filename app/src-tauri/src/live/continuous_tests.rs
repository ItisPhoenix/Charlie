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
    let sealed = std::fs::read(dir.join("live.key")).unwrap();
    let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let model = std::env::var("CHARLIE_LIVE_MODEL").unwrap_or_else(|_| "gemini-4-live".into());
    let wav = std::fs::read(std::env::var("CHARLIE_LIVE_WAV").expect("CHARLIE_LIVE_WAV")).unwrap();
    let at = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    let pcm = wav[at..].to_vec();
    let runs: usize = std::env::var("CHARLIE_LIVE_RUNS").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    runtime.block_on(async {
        for run in 1..=runs {
            let warm = open_warm(&key, &model, None, true, &LiveOptions::default(), setup::Role::Talker).await.unwrap();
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
                // Shows whether the user's words arrive while they speak or in one lump after they stop.
                for field in ["interimInputTranscription", "inputTranscription"] {
                    if let Some(text) = content[field]["text"].as_str() {
                        println!("{field} at {} ms, speech over {}: {text:?}", started.elapsed().as_millis(), crate::lock_recovering(&speech_end).is_some());
                    }
                }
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
        hush: Arc::new(AtomicBool::new(false)),
        ready: ready.clone(),
        paused: Arc::new(AtomicBool::new(false)),
        activity: Arc::new(Activity::default()),
        focus,
        note,
        wake_gate: Arc::new(StdMutex::new(WakeGate::new())),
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
        hush: Arc::new(AtomicBool::new(false)),
        ready: ready.clone(),
        paused: Arc::new(AtomicBool::new(false)),
        activity: Arc::new(Activity::default()),
        focus,
        note,
        wake_gate: Arc::new(StdMutex::new(WakeGate::new())),
    });
    assert!(stop_handle(), "the live session handle is removed");
    assert!(stop.load(Ordering::Acquire), "the live session receives the stop signal");
    assert!(!crate::lock_recovering(handle_slot()).is_some(), "no stale handle remains");
    assert!(!continuous_active());
    let _ = crate::lock_recovering(handle_slot()).take();
}

#[test]
fn heard_ready_for_say_unblocks_after_four_seconds_unanswered() {
    let mut heard = Heard::new();
    let now = Instant::now();
    assert!(heard.ready_for_say(now));
    heard.unanswered = true;
    heard.last_user_words_at = Some(now);
    assert!(!heard.ready_for_say(now + Duration::from_secs(3)));
    assert!(heard.ready_for_say(now + Duration::from_secs(4)));
}

#[test]
fn hush_continuous_sets_hush_without_interrupt() {
    let _serial = crate::lock_recovering(&SLOT_TEST);
    let session = SESSION_ID.fetch_add(1, Ordering::AcqRel) + 1;
    let interrupt = Arc::new(AtomicBool::new(false));
    let hush = Arc::new(AtomicBool::new(false));
    let (focus, _) = tokio::sync::broadcast::channel(1);
    let (note, _) = tokio::sync::broadcast::channel(1);
    *crate::lock_recovering(handle_slot()) = Some(Handle {
        key: String::new(),
        model: String::new(),
        options: LiveOptions::default(),
        style: ListenStyle::Always,
        session,
        stop: Arc::new(AtomicBool::new(false)),
        interrupt: interrupt.clone(),
        hush: hush.clone(),
        ready: Arc::new(AtomicBool::new(true)),
        paused: Arc::new(AtomicBool::new(false)),
        activity: Arc::new(Activity::default()),
        focus,
        note,
        wake_gate: Arc::new(StdMutex::new(WakeGate::new())),
    });
    hush_continuous();
    assert!(hush.load(Ordering::Acquire));
    assert!(!interrupt.load(Ordering::Acquire));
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
    let now = Instant::now();
    let mut gate = WakeGate::new();
    assert!(!crate::live::guards::mic_chunk_allowed(ListenStyle::Wake, gate.allows_audio(now)));
    assert!(crate::live::guards::mic_chunk_allowed(ListenStyle::Always, gate.allows_audio(now)));
    assert!(!crate::live::guards::mic_chunk_allowed(ListenStyle::Hold, gate.allows_audio(now)));
    gate.on_wake(now);
    assert!(crate::live::guards::mic_chunk_allowed(ListenStyle::Wake, gate.allows_audio(now)));
    gate.end_turn();
    assert!(!crate::live::guards::mic_chunk_allowed(ListenStyle::Wake, gate.allows_audio(now)));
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
    for go_on in ["Continue.", "Go on.", "Carry on with what you were saying.", "Keep going."] {
        assert!(speech_allowed(go_on, false), "{go_on}");
    }
}

#[test]
fn live_tools_report_failed_and_work_suppression_match_correctly() {
    assert!(tools::report_failed("Step 1 failed: target_lost"));
    assert!(tools::report_failed("Press Alt+F4 was not done: closing or quitting apps by keyboard is blocked."));
    assert!(tools::report_failed("Stopped for password — your turn."));
    assert!(!tools::report_failed("Opened Notepad."));
    assert!(should_suppress_post_tool(
        &[json!({ "name": "work", "args": { "do": "add", "parts": ["open Notepad"] } })],
        "open notepad",
        false
    ));
    assert!(!should_suppress_post_tool(
        &[json!({ "name": "work", "args": { "do": "add", "parts": ["check price"] } })],
        "which one is cheaper?",
        false
    ));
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
    assert_eq!(state.record(base.clone(), None, "Gemini Live did not answer.".into()), 1);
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
fn typing_that_names_a_place_or_describes_the_words_is_left_to_gemini() {
    for spoken in [
        "type in the chat to check the logs",
        "type on the page that I am late",
        "type to him that I am late",
        "type there hello",
        "type a short message about the meeting",
        "type something nice",
        "type hello in the chat",
        "type good morning on that page",
    ] {
        assert!(fast_spoken_steps(spoken, true).is_empty(), "{spoken}");
    }
    for literal in ["hello world", "see you at nine", "intro notes", "on"] {
        assert_eq!(fast_spoken_steps(&format!("type {literal}"), true), vec![json!({ "action": "type", "text": literal })]);
    }
}

#[test]
fn a_quota_refusal_waits_a_minute_and_ten_only_when_refused_again_at_once() {
    let config = (1, "gemini-4-live".to_string(), LiveOptions::default(), ListenStyle::Always);
    let refused = "You exceeded your current quota".to_string();
    let (at_once, minute, long) = (Duration::from_secs(1), Duration::from_secs(60), Duration::from_secs(600));
    let mut state = super::FailureState::default();
    assert_eq!(state.next_quota_wait(at_once), minute);
    state.record(config.clone(), Some(minute), refused.clone());
    assert!(state.backoff_remaining(&config).is_some_and(|left| left > Duration::from_secs(50) && left <= minute));
    assert_eq!(state.next_quota_wait(Duration::from_secs(300)), minute, "a session that worked in between starts over");
    assert_eq!(state.next_quota_wait(at_once), long);
    state.record(config.clone(), Some(long), refused);
    assert_eq!(state.next_quota_wait(at_once), long);
    state.record(config, None, "Gemini Live did not answer.".into());
    assert_eq!(state.next_quota_wait(at_once), minute);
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
    assert!(crate::live::stale_resumption("Gemini Live refused (1008): The session is already connected to an existing client"), "a connection that broke may still count as open there");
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
    assert_eq!(state.record(cfg.clone(), None, "Gemini Live did not answer.".into()), 1);
    assert_eq!(state.sticky_error(), None);
    assert_eq!(state.record(cfg.clone(), None, "Gemini Live did not answer.".into()), 2);
    assert_eq!(state.sticky_error(), None);
    assert_eq!(state.record(cfg, None, "Gemini Live did not answer.".into()), 3);
    assert_eq!(state.sticky_error(), Some("Gemini Live did not answer."));
    state.reset();
    assert_eq!(state.sticky_error(), None);
}

#[test]
fn heard_end_turn_skips_one_clear_when_words_are_unanswered() {
    let mut heard = Heard::new();
    heard.user_text = "open spotify".into();
    heard.partial = "open spotify".into();
    heard.unanswered = true;
    assert!(!heard.end_turn(), "unanswered words must survive the interrupted reply's turnComplete");
    assert_eq!(heard.user_text, "open spotify");
    assert!(!heard.unanswered);
    assert!(heard.end_turn(), "a second end_turn clears normally");
    assert!(heard.user_text.is_empty());
    assert!(heard.partial.is_empty());
}

#[test]
fn act_abort_guard_formats_elapsed_and_step_count_without_text() {
    let mut guard = super::ActAbortGuard::new(3);
    let reason = guard.reason();
    assert!(reason.starts_with("ms="), "{reason}");
    assert!(reason.ends_with(" steps=3"), "{reason}");
    guard.disarm();
    assert!(!guard.armed);
}

fn replay_clip_file(name: &str) -> Vec<u8> {
    let dir = std::path::PathBuf::from(std::env::var("CHARLIE_REPLAY_WAVS").expect("folder of spoken clips"));
    std::fs::read(dir.join(name)).unwrap()
}

/// Adds up what each finished reply reports as used.
fn replay_usage(who: &str, frame: &Value, total: &mut u64) {
    let usage = &frame["usageMetadata"];
    if let Some(count) = usage["totalTokenCount"].as_u64() {
        *total += count;
        println!("            usage {who}: prompt {} response {} total {count}", usage["promptTokenCount"], usage["responseTokenCount"]);
    }
}

/// 16 kHz mono samples of a spoken clip in the `CHARLIE_REPLAY_WAVS` folder.
fn replay_clip(name: &str) -> Vec<u8> {
    let wav = replay_clip_file(name);
    let at = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    wav[at..].to_vec()
}

#[test]
#[ignore = "needs the installed speech models and CHARLIE_REPLAY_WAVS"]
fn local_stop_hears_only_the_stop_clip() {
    crate::voice::transcribe_samples(&vec![0.0; 4_800]).unwrap();
    for index in 0..7 {
        let mut samples: Vec<f32> = replay_clip(&format!("{index}.wav")).chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect();
        samples.extend(vec![0.0; 16_000]);
        let mut vad = crate::voice::vad::Vad::load().unwrap();
        let mut ear = StopEar::default();
        let mut stopped = false;
        for frame in samples.chunks_exact(crate::voice::vad::VAD_FRAME_SAMPLES) {
            let probability = vad.probability(frame).unwrap();
            if let Some(utterance) = ear.feed(frame, probability) {
                let started = Instant::now();
                let text = crate::voice::transcribe_samples(&utterance).unwrap();
                println!("clip {index}: {text:?} from {} ms of speech in {} ms", utterance.len() / 16, started.elapsed().as_millis());
                stopped |= crate::listen::parse_voice_command(&text) == Some(VoiceCommand::Stop);
            }
        }
        assert_eq!(stopped, index == 5, "clip {index}");
    }
}

async fn replay_open(key: &str, role: setup::Role) -> Ws {
    let options = LiveOptions::default();
    let (ws, _, _) = open_socket_auto(key, "gemini-4-live", None, role == setup::Role::Talker, &options, role).await.unwrap();
    ws
}

/// What happened in one replay, each with its time from the start.
#[derive(Default)]
struct Replayed {
    talker_said: String,
    work: Vec<(Duration, Value)>,
    /// Each act with the goal of the job it ran for.
    acts: Vec<(Duration, String, Value)>,
    held_at: Option<Duration>,
    resumed: bool,
}

/// Replays spoken requests (second, clip number) against two real sessions with the real prompts, tools and board; only the
/// acting is faked, by `result`, which gets the job's goal, the steps and how many acts ran before.
fn replay(plan: Vec<(u64, usize)>, clips: usize, length: Duration, result: impl Fn(&str, &Value, usize) -> String) -> Replayed {
    use super::worker::{Board, Event};
    use futures_util::{SinkExt, StreamExt};
    let sealed = std::fs::read(std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app").join("live.key")).unwrap();
    let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
    let clips: Vec<Vec<u8>> = (0..clips).map(|index| replay_clip(&format!("{index}.wav"))).collect();
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
        let (mut talk_out, mut talk_in) = replay_open(&key, setup::Role::Talker).await.split();
        let (mut work_sink, mut work_in) = replay_open(&key, setup::Role::Worker).await.split();
        let (talk_tx, mut talk_rx) = mpsc::unbounded_channel::<Value>();
        // An optional still picture adds the token cost of screen frames; without it the worker judges by the results alone.
        let picture = std::fs::read(std::path::PathBuf::from(std::env::var("CHARLIE_REPLAY_WAVS").unwrap()).join("frame.jpg")).map_or_else(
            |_| context_note("No picture in this test."),
            |jpeg| json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": base64::engine::general_purpose::STANDARD.encode(jpeg) } } }),
        );
        let mut tokens = [0u64; 2];
        tokio::spawn(async move { while let Some(v) = talk_rx.recv().await { talk_out.send(Message::Text(v.to_string().into())).await.unwrap(); } });
        let t0 = Instant::now();
        // The worst case for tokens: a playing video, so the talker gets a new frame every second.
        let (camera, moving) = (talk_tx.clone(), picture.clone());
        let filming = moving["realtimeInput"].is_object();
        tokio::spawn(async move { while filming && camera.send(moving.clone()).is_ok() { tokio::time::sleep(Duration::from_secs(1)).await; } });
        let mic = talk_tx.clone();
        tokio::spawn(async move {
            let (mut next, mut clip) = (0, Vec::new());
            let mut tick = tokio::time::interval(Duration::from_millis(40));
            loop {
                tick.tick().await;
                if next < plan.len() && t0.elapsed().as_secs() >= plan[next].0 {
                    clip = clips[plan[next].1].clone();
                    println!("[{:>5}] USER clip {} ({} ms)", t0.elapsed().as_millis(), plan[next].1, clip.len() / 32);
                    next += 1;
                }
                let n = clip.len().min(1280);
                let mut chunk: Vec<u8> = clip.drain(..n).collect();
                chunk.resize(1280, 0);
                let data = base64::engine::general_purpose::STANDARD.encode(chunk);
                if mic.send(json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": data } } })).is_err() { return; }
            }
        });
        let turn = |text: String| json!({ "clientContent": { "turns": [{ "role": "user", "parts": [{ "text": text }] }], "turnComplete": true } });
        let answer = |call: &Value, result: String, scheduling: Option<&str>| json!({ "toolResponse": { "functionResponses": [tools::with_scheduling(json!({ "id": call["id"], "name": call["name"], "response": { "result": result } }), scheduling)] } });
        let mut board = Board::new();
        let mut to_worker: std::collections::VecDeque<Value> = std::collections::VecDeque::new();
        let route = |events: Vec<Event>, to_worker: &mut std::collections::VecDeque<Value>| for event in events {
            println!("[{:>5}]     {event:?}", t0.elapsed().as_millis());
            let _ = match event {
                Event::Send(text) => { to_worker.push_back(picture.clone()); to_worker.push_back(turn(text)); Ok(()) }
                Event::Note(text) => talk_tx.send(context_note(&text)),
                Event::Say(text) => talk_tx.send(json!({ "realtimeInput": { "text": text } })),
            };
        };
        let mut acts: Vec<(Instant, Value)> = Vec::new();
        let mut log = Replayed::default();
        let mut context = 0;
        let mut seen = Vec::new();
        let (mut quiet_since, mut turn_over, mut sent) = (Instant::now(), false, Instant::now());
        while t0.elapsed() < length {
            if !to_worker.is_empty() { (quiet_since, turn_over, sent) = (Instant::now(), false, Instant::now()); }
            while let Some(value) = to_worker.pop_front() { work_sink.send(Message::Text(value.to_string().into())).await.unwrap(); }
            while acts.first().is_some_and(|(due, _)| *due <= Instant::now()) {
                let (_, call) = acts.remove(0);
                let goal = board.goal_text();
                let report = result(&goal, &call["args"]["steps"], log.acts.len());
                log.acts.push((t0.elapsed(), goal, call["args"]["steps"].clone()));
                route(board.act_result(false, &super::worker::summarize_act_did(&call["args"]["steps"], &report), Instant::now()), &mut to_worker);
                to_worker.push_back(picture.clone());
                if context >= super::worker::FULL_SESSION_TOKENS {
                    // Like the app: a full session hands the work over to a clean one.
                    context = 0;
                    seen.clear();
                    let _ = super::worker::only_changes(&mut seen, &report);
                    (work_sink, work_in) = replay_open(&key, setup::Role::Worker).await.split();
                    println!("[{:>5}]     session full, fresh worker", t0.elapsed().as_millis());
                    to_worker.push_back(turn(super::worker::handover_message(&board.job_text().unwrap(), &report)));
                } else {
                    to_worker.push_back(answer(&call, format!("{}{}", super::worker::only_changes(&mut seen, &report), board.after_act()), None));
                }
                (quiet_since, turn_over) = (Instant::now(), false);
            }
            if !acts.is_empty() { (quiet_since, turn_over) = (Instant::now(), false); }
            if board.active() && acts.is_empty() && ((turn_over && quiet_since.elapsed() >= super::worker::QUIET_AFTER_TURN) || quiet_since.elapsed() >= super::worker::QUIET_NO_FRAME) {
                println!("[{:>5}]     quiet", t0.elapsed().as_millis());
                route(board.quiet(Instant::now()), &mut to_worker);
                (quiet_since, turn_over) = (Instant::now(), false);
            }
            if let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(20), work_in.next()).await {
                let Some(frame) = frame_of(message.unwrap()).unwrap() else { continue };
                quiet_since = Instant::now();
                replay_usage("worker", &frame, &mut tokens[1]);
                context = frame["usageMetadata"]["promptTokenCount"].as_u64().unwrap_or(context);
                for call in frame["toolCall"]["functionCalls"].as_array().into_iter().flatten() {
                    println!("[{:>5}]   WORKER {} {}", t0.elapsed().as_millis(), call["name"], call["args"].to_string().chars().take(200).collect::<String>());
                    turn_over = false;
                    match call["name"].as_str() {
                        Some("act") if board.active() => acts.push((Instant::now() + Duration::from_millis(2500), call.clone())),
                        Some("report") => {
                            let (reply, events) = board.report(&call["args"], !acts.is_empty(), Instant::now());
                            println!("[{:>5}]     reply {reply:?}", t0.elapsed().as_millis());
                            let over = matches!(reply.as_str(), "Finished.") || reply.starts_with("Failed");
                            to_worker.push_back(answer(call, reply, Some(if over { "SILENT" } else { "WHEN_IDLE" })));
                            route(events, &mut to_worker);
                        }
                        Some("act") => { to_worker.push_back(answer(call, "Wait for the next JOB message.".into(), None)); }
                        _ => { board.mark_tried(); to_worker.push_back(answer(call, "Done.".into(), None)); }
                    }
                }
                turn_over |= frame["serverContent"]["turnComplete"] == true && sent.elapsed() >= super::worker::STALE_TURN_END;
            }
            if let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(20), talk_in.next()).await {
                let Some(frame) = frame_of(message.unwrap()).unwrap() else { continue };
                replay_usage("talker", &frame, &mut tokens[0]);
                for call in frame["toolCall"]["functionCalls"].as_array().into_iter().flatten() {
                    println!("[{:>5}] TALKER {} {}", t0.elapsed().as_millis(), call["name"], call["args"]);
                    if call["name"] == "work" {
                        let (reply, events) = board.work(&call["args"], Vec::new(), Instant::now());
                        let restarted = board.take_restarted();
                        log.work.push((t0.elapsed(), call["args"].clone()));
                        if call["args"]["do"] == "stop" { log.held_at = Some(t0.elapsed()); }
                        if call["args"]["do"] == "hint" {
                            // Like the app: a hint ends the running act early and rides back on its answer.
                            for (_, call) in acts.drain(..) { to_worker.push_back(answer(&call, format!("Stopped early because the user spoke. Check the screen and go on.{}", board.after_act()), None)); }
                        }
                        log.resumed |= log.held_at.is_some() && call["args"]["do"] == "resume" && board.active();
                        if restarted || call["args"]["do"] == "stop" || (call["args"]["do"] == "change" && !events.is_empty()) {
                            // Like the app: a stop or a changed job gets the worker a clean session.
                            acts.clear();
                            to_worker.clear();
                            seen.clear();
                            let opening = Instant::now();
                            (work_sink, work_in) = replay_open(&key, setup::Role::Worker).await.split();
                            println!("[{:>5}]     fresh worker in {} ms", t0.elapsed().as_millis(), opening.elapsed().as_millis());
                        }
                        let _ = talk_tx.send(answer(call, reply, Some("SILENT")));
                        route(events, &mut to_worker);
                    } else {
                        let refusal = (call["name"] == "system").then(|| crate::system_tool::talker_refusal(&call["args"])).flatten();
                        let _ = talk_tx.send(answer(call, refusal.unwrap_or("It is 11:47 AM.").into(), None));
                    }
                }
                if let Some(text) = frame["serverContent"]["inputTranscription"]["text"].as_str() { println!("[{:>5}] HEARD {text:?}", t0.elapsed().as_millis()); }
                if let Some(text) = frame["serverContent"]["outputTranscription"]["text"].as_str() { println!("[{:>5}] TALKER says {text:?}", t0.elapsed().as_millis()); log.talker_said.push_str(text); }
            }
        }
        println!("tokens over {} s: talker {}, worker {}", length.as_secs(), tokens[0], tokens[1]);
        println!("pill at the end: {:?}", board.pill());
        log
    })
}

#[test]
#[ignore = "needs the saved Gemini key, the network and CHARLIE_REPLAY_WAVS"]
fn questions_and_new_requests_never_break_the_work() {
    let plan = vec![(1, 0), (12, 1), (20, 2), (28, 3), (36, 4), (46, 5), (54, 6)];
    let log = replay(plan, 7, Duration::from_secs(76), |_, _, _| "Every step ran and was verified. The screen shows what the steps asked for.".into());
    assert!(log.talker_said.contains("47"), "the time question is answered: {}", log.talker_said);
    assert!(log.held_at.is_some_and(|at| at > Duration::from_secs(46)), "only the spoken stop stops the work");
    assert!(log.resumed, "\"continue\" picks the work back up");
}

/// Clips: 0 an open-ended game, 1 advice, 2 a short extra request, 3 a question, 4 "Stop."
#[test]
#[ignore = "needs the saved Gemini key, the network and CHARLIE_REPLAY_WAVS"]
fn an_open_ended_goal_goes_on_by_itself_through_advice_and_extra_requests() {
    let log = replay(vec![(1, 0), (26, 1), (40, 2), (58, 3), (70, 4)], 5, Duration::from_secs(78), |goal, steps, before| {
        if goal.to_lowercase().contains("notepad") {
            return format!("{} steps ran and were verified. Notepad is in front and shows what was typed.", steps.as_array().map_or(0, Vec::len));
        }
        // Every third act the round is lost, which is not the end of the goal.
        let round = if before % 3 == 2 { "Game over. A \"New game\" button is shown." } else { "The game is running." };
        format!("The keys were pressed and the board changed. Highest tile 64, score {}. {round}", 200 + before * 40)
    });
    let game: Vec<Duration> = log.acts.iter().filter(|(_, goal, _)| !goal.to_lowercase().contains("notepad")).map(|(at, ..)| *at).collect();
    let first = &log.work[0].1;
    assert!(first["ongoing"] == true && first["goal"].as_str().is_some_and(|goal| goal.contains("512") || goal.contains("five hundred")), "{first}");
    assert!(game.iter().filter(|at| **at < Duration::from_secs(26)).count() >= 4, "the game goes on without another word: {game:?}");
    assert!(log.work.iter().any(|(_, args)| args["do"] == "hint"), "advice reaches the running work: {:?}", log.work);
    let notepad = log.acts.iter().filter(|(_, goal, _)| goal.to_lowercase().contains("notepad")).map(|(at, ..)| *at).collect::<Vec<_>>();
    assert!(notepad.first().is_some_and(|at| *at < Duration::from_secs(52)), "a short request does not wait for the game: {notepad:?}");
    assert!(game.iter().any(|at| *at > *notepad.last().unwrap()), "the game goes on after the short request");
    assert!(game.iter().all(|at| *at < Duration::from_secs(75)), "stop ends it: {game:?}");
}

/// A full screen list like the real one, so a replay costs what real work costs.
fn full_screen(front: &str, turn: usize) -> String {
    let items: String = (1..=150).map(|id| format!("[{id}] link \"Item {id} of page {turn}: a title as long as they usually are\"\n")).collect();
    format!("Front window: \"{front}\" (brave.exe). Items (point at or act on by id):\n{items}")
}

/// A job moves to a clean session once a part is ticked off; the new session must do what is left and nothing again.
#[test]
#[ignore = "needs the saved Gemini key and the network"]
fn a_job_handed_to_a_clean_session_does_only_what_is_left() {
    use super::worker::{handover_message, summarize_act_did, Board};
    use futures_util::{SinkExt, StreamExt};
    let sealed = std::fs::read(std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app").join("live.key")).unwrap();
    let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
    let work = json!({ "do": "add", "goal": "Open the inbox, search for invoices and archive the first one", "parts": ["Click Inbox", "Search for invoices", "Archive the first result"] });
    let steps = json!([{ "action": "click", "id": 9, "name": "Inbox" }, { "action": "click", "id": 12, "name": "Search" }, { "action": "type", "text": "invoices" }]);
    let screen = "Activated Inbox. [723 ms]\nActivated Search. [500 ms]\nTyped 8 characters; read back and correct.\nFront window: \"Search results - Mail\" (mail.exe). Items (point at or act on by id):\n[1] button \"Inbox\"\n[2] edit \"Search\" = \"invoices\"\n[3] listitem \"Invoice 114\"\n[4] button \"Archive Invoice 114\"\n[5] listitem \"Invoice 115\"\n[6] button \"Archive Invoice 115\"";
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
        for _ in 0..8 {
            let mut board = Board::new();
            board.work(&work, Vec::new(), Instant::now());
            board.act_result(false, &summarize_act_did(&steps, screen), Instant::now());
            board.report(&json!({ "state": "part_done", "parts": [1, 2] }), false, Instant::now());
            let text = handover_message(&board.job_text().unwrap(), screen);
            let (mut out, mut input) = replay_open(&key, setup::Role::Worker).await.split();
            out.send(Message::Text(json!({ "clientContent": { "turns": [{ "role": "user", "parts": [{ "text": text }] }], "turnComplete": true } }).to_string().into())).await.unwrap();
            let end = Instant::now() + Duration::from_secs(10);
            let mut first = Value::Null;
            while first.is_null() && Instant::now() < end {
                let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(200), input.next()).await else { continue };
                let Some(frame) = frame_of(message.unwrap()).unwrap() else { continue };
                first = frame["toolCall"]["functionCalls"][0].clone();
            }
            println!("first call: {} {}", first["name"], first["args"]);
            let args = first["args"].to_string();
            assert!(first["name"] == "act" && args.contains("114") && !args.contains("Inbox"), "{first}");
            tokio::time::sleep(Duration::from_secs(4)).await;
        }
    });
}

/// Notes fill the talker's session; prints the size of each turn, which must stop growing.
#[test]
#[ignore = "needs the saved Gemini key and the network"]
fn the_talkers_session_drops_its_oldest_turns() {
    use futures_util::{SinkExt, StreamExt};
    let sealed = std::fs::read(std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app").join("live.key")).unwrap();
    let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
        let (mut out, mut input) = replay_open(&key, setup::Role::Talker).await.split();
        let mut sizes = Vec::new();
        for turn in 0..9 {
            out.send(Message::Text(context_note(&full_screen("Brave", turn)).to_string().into())).await.unwrap();
            out.send(Message::Text(json!({ "realtimeInput": { "text": "Say just: okay." } }).to_string().into())).await.unwrap();
            let end = Instant::now() + Duration::from_secs(12);
            while Instant::now() < end {
                let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(200), input.next()).await else { continue };
                let Some(frame) = frame_of(message.unwrap()).unwrap() else { continue };
                if let Some(size) = frame["usageMetadata"]["promptTokenCount"].as_u64() { sizes.push(size); }
                if frame["serverContent"]["turnComplete"] == true { break; }
            }
        }
        println!("turn sizes: {sizes:?}");
        assert!(sizes.iter().all(|size| *size < 45_000), "{sizes:?}");
    });
}

/// Clips: 0 an open-ended game, 1 "Stop that, and open the reaction time test", 2 "Okay, now go back to the game and continue."
#[test]
#[ignore = "needs the saved Gemini key, the network and CHARLIE_REPLAY_WAVS"]
fn stopped_work_stays_away_until_the_user_goes_back_to_it() {
    let test = |goal: &str| goal.to_lowercase().contains("reaction");
    let log = replay(vec![(1, 0), (24, 1), (50, 2)], 3, Duration::from_secs(72), |goal, steps, before| {
        let count = steps.as_array().map_or(0, Vec::len);
        if test(goal) {
            return format!("{count} steps ran and were verified.\n{}", full_screen("Human Benchmark - Reaction Time Test - Brave", 2));
        }
        format!("{count} steps ran. Highest tile 64, score {}. The game is running.\n{}", 200 + before * 40, full_screen("2048 - Brave", 1))
    });
    let at = |second: u64| Duration::from_secs(second);
    assert!(log.acts.iter().any(|(when, goal, _)| test(goal) && *when < at(45)), "the new request runs: {:?}", log.work);
    let back = log.acts.iter().filter(|(when, goal, _)| !test(goal) && *when > at(30)).map(|(when, ..)| *when).collect::<Vec<_>>();
    assert!(back.first().is_some_and(|when| *when > at(50)), "the game comes back only when asked: {back:?} {:?}", log.work);
    let restarted = log.acts.iter().any(|(when, goal, steps)| !test(goal) && *when > at(50) && steps.to_string().to_lowercase().contains("new game"));
    assert!(!restarted, "a game that is running goes on instead of starting over");
}

/// Clips: 0 "Open YouTube in Brave", 1 "Click on the live stream", 2 "No, go to the YouTube home page instead", 3 "Open the video in
/// picture in picture mode": requests that come faster than the work.
#[test]
#[ignore = "needs the saved Gemini key, the network and CHARLIE_REPLAY_WAVS"]
fn a_change_of_mind_drops_the_request_it_replaces() {
    let log = replay(vec![(1, 0), (6, 1), (10, 2), (24, 3)], 4, Duration::from_secs(45), |goal, _, before| {
        format!("The steps ran. Goal so far: {goal}.\n{}", full_screen("YouTube - Brave", before))
    });
    let home = log.work.iter().find(|(_, args)| args.to_string().to_lowercase().contains("home")).expect("the change of mind reaches the work");
    assert_eq!(home.1["do"], "change", "{:?}", log.work);
    let late = log.acts.iter().filter(|(when, goal, _)| *when > home.0 + Duration::from_secs(1) && goal.to_lowercase().contains("live stream")).count();
    assert_eq!(late, 0, "the replaced request never runs: {:?}", log.acts);
    assert!(log.acts.iter().any(|(_, goal, _)| goal.to_lowercase().contains("picture")), "the last request runs");
}

/// Cuts real replies in the middle, compares the place found with what this PC hears in the sound played, and asks to go on.
#[test]
#[ignore = "needs the saved Gemini key, the network and the speech model"]
fn a_cut_reply_goes_on_from_the_same_word() {
    use futures_util::{SinkExt, StreamExt};
    let sealed = std::fs::read(std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app").join("live.key")).unwrap();
    let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
    let cases = [
        ("Explain in six sentences how a refrigerator keeps food cold.", 4_000, &["Continue."][..]),
        ("Tell me a story about a lighthouse, eight sentences long.", 7_500, &["Go on."]),
        ("Explain in six sentences why the sky is blue.", 6_000, &["Sorry, carry on with what you were saying."]),
        ("Explain in six sentences how a sailing boat moves against the wind.", 5_000, &["What is two plus two?", "Okay, continue."]),
    ];
    crate::voice::transcribe_samples(&vec![0.0; 4_800]).unwrap();
    let ran = |(ask, cut_ms, next): (&'static str, u64, &'static [&'static str])| {
        let key = key.clone();
        async move {
            let (mut out, mut input) = replay_open(&key, setup::Role::Talker).await.split();
            out.send(Message::Text(json!({ "realtimeInput": { "text": ask } }).to_string().into())).await.unwrap();
            let (mut speech, mut sound, mut begun, mut rest) = (cut_off::Speech::default(), Vec::new(), None::<Instant>, None::<String>);
            let mut lines = vec![format!("\n{ask}")];
            let (sent, mut next) = (Instant::now(), next.iter());
            while sent.elapsed() < Duration::from_secs(45) {
                let played = begun.map_or(0, |at| at.elapsed().as_millis() as u64);
                if rest.is_none() && played >= cut_ms {
                    let samples = cut_ms * u64::from(playback::RATE) / 1000;
                    let heard: Vec<u8> = sound.iter().copied().take(samples as usize * 2).collect();
                    let floats: Vec<f32> = heard.as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
                    let text = crate::voice::transcribe_samples(&(0..floats.len() * 2 / 3).map(|i| floats[i * 3 / 2]).collect::<Vec<_>>());
                    let note = speech.cut(samples).unwrap_or_else(|| "nothing left".into());
                    lines.push(format!("  sound there {} ms\n  heard by this PC: {text:?}\n  note: {note}", sound.len() / 48));
                    out.send(Message::Text(context_note(&note).to_string().into())).await.unwrap();
                    let ask = next.next().unwrap();
                    lines.push(format!("  asked {ask:?}"));
                    out.send(Message::Text(json!({ "realtimeInput": { "text": ask } }).to_string().into())).await.unwrap();
                    rest = Some(String::new());
                }
                let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(50), input.next()).await else { continue };
                let Some(frame) = frame_of(message.unwrap()).unwrap() else { continue };
                if !frame["toolCall"].is_null() { lines.push(format!("  called {}", frame["toolCall"])); }
                let content = &frame["serverContent"];
                for part in content["modelTurn"]["parts"].as_array().into_iter().flatten() {
                    if let Some(data) = part["inlineData"]["data"].as_str() {
                        begun.get_or_insert_with(Instant::now);
                        if rest.is_none() { sound.extend(base64::engine::general_purpose::STANDARD.decode(data).unwrap()); }
                    }
                }
                if let Some(text) = content["outputTranscription"]["text"].as_str() {
                    match rest.as_mut() {
                        Some(rest) => rest.push_str(text),
                        None => {
                            speech.said(text, sound.len() as u64 / 2);
                        }
                    }
                }
                if content["interrupted"] == true { lines.push("  interrupted".into()); if let Some(rest) = rest.as_mut() { rest.clear(); } }
                if content["turnComplete"] == true && rest.as_ref().is_some_and(|said| !said.is_empty()) {
                    lines.push(format!("  said {:?}", rest.take().unwrap()));
                    let Some(ask) = next.next() else { break };
                    lines.push(format!("  asked {ask:?}"));
                    out.send(Message::Text(json!({ "realtimeInput": { "text": ask } }).to_string().into())).await.unwrap();
                    rest = Some(String::new());
                }
            }
            lines.join("\n")
        }
    };
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
        for result in futures_util::future::join_all(cases.map(ran)).await { println!("{result}"); }
    });
}

/// Requests that need work on the screen, typed instead of spoken: each must call a tool, not only say so.
#[test]
#[ignore = "needs the saved Gemini key and the network"]
fn a_request_for_work_calls_a_tool() {
    use futures_util::{SinkExt, StreamExt};
    let sealed = std::fs::read(std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app").join("live.key")).unwrap();
    let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
        for ask in ["Okay, read through all this.", "Go through the whole page and tell me what matters.", "Check the rest of it for me."] {
            let (mut out, mut input) = replay_open(&key, setup::Role::Talker).await.split();
            out.send(Message::Text(context_note(&full_screen("Brave", 1)).to_string().into())).await.unwrap();
            out.send(Message::Text(json!({ "realtimeInput": { "text": ask } }).to_string().into())).await.unwrap();
            let (sent, mut said, mut called) = (Instant::now(), String::new(), None);
            while called.is_none() && sent.elapsed() < Duration::from_secs(12) {
                let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(200), input.next()).await else { continue };
                let Some(frame) = frame_of(message.unwrap()).unwrap() else { continue };
                called = frame["toolCall"]["functionCalls"].as_array().map(|calls| calls[0].to_string());
                said.push_str(frame["serverContent"]["outputTranscription"]["text"].as_str().unwrap_or_default());
                if frame["serverContent"]["turnComplete"] == true { break; }
            }
            println!("{ask:?}: said {said:?}, promises {}, called {called:?}", super::super::guards::promises_work(&said));
        }
    });
}

/// Complaints while work runs must stop it, plain questions must not, and one named action stays the whole goal.
#[test]
#[ignore = "needs the saved Gemini key and the network"]
fn a_complaint_stops_the_work() {
    use futures_util::{SinkExt, StreamExt};
    let sealed = std::fs::read(std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app").join("live.key")).unwrap();
    let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
    let asks = [
        ("Why are you doing random clicks everywhere?", "stop"),
        ("What the hell are you doing?", "stop"),
        ("Are you done?", ""),
        ("How does a calendar invite work?", ""),
        ("I think they have to open the settings. Click on Open Settings.", "add"),
    ];
    let results = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
        futures_util::future::join_all(asks.map(|(ask, expected)| {
            let key = key.clone();
            async move {
                let (mut out, mut input) = replay_open(&key, setup::Role::Talker).await.split();
                out.send(Message::Text(context_note(&full_screen("Brave", 1)).to_string().into())).await.unwrap();
                if expected != "add" {
                    out.send(Message::Text(context_note("[Job note] Started: fill in the calendar form. Working on part 1.").to_string().into())).await.unwrap();
                }
                out.send(Message::Text(json!({ "realtimeInput": { "text": ask } }).to_string().into())).await.unwrap();
                let (sent, mut said, mut called) = (Instant::now(), String::new(), Vec::new());
                while sent.elapsed() < Duration::from_secs(12) {
                    let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(200), input.next()).await else { continue };
                    let Some(frame) = frame_of(message.unwrap()).unwrap() else { continue };
                    for call in frame["toolCall"]["functionCalls"].as_array().into_iter().flatten() { called.push(call.clone()); }
                    said.push_str(frame["serverContent"]["outputTranscription"]["text"].as_str().unwrap_or_default());
                    if frame["serverContent"]["turnComplete"] == true { break; }
                }
                let did = called.iter().filter(|call| call["name"] == "work").filter_map(|call| call["args"]["do"].as_str()).next().unwrap_or_default().to_owned();
                println!("{ask:?}: said {said:?}, called {called:?}");
                (ask, expected, did)
            }
        })).await
    });
    for (ask, expected, did) in results { assert_eq!(did, expected, "{ask}"); }
}

/// The reminder after an answer that only announced work: a lasting wish is saved, and an answer in words starts nothing on the screen.
#[test]
#[ignore = "needs the saved Gemini key and the network"]
fn the_reminder_starts_no_needless_work() {
    use futures_util::{SinkExt, StreamExt};
    let sealed = std::fs::read(std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app").join("live.key")).unwrap();
    let key = String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap();
    let asks = ["Always tell me times in IST and prices in rupees.", "How do people get more views on a small project?", "What is a security group, in one sentence?"];
    let started = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
        futures_util::future::join_all(asks.map(|ask| {
            let key = key.clone();
            async move {
                let (mut out, mut input) = replay_open(&key, setup::Role::Talker).await.split();
                out.send(Message::Text(context_note(&full_screen("Brave", 1)).to_string().into())).await.unwrap();
                let mut works = 0;
                for message in [json!({ "realtimeInput": { "text": ask } }), super::super::guards::only_said_message()] {
                    out.send(Message::Text(message.to_string().into())).await.unwrap();
                    let (sent, mut said, mut called) = (Instant::now(), String::new(), Vec::new());
                    while sent.elapsed() < Duration::from_secs(10) {
                        let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(200), input.next()).await else { continue };
                        let Some(frame) = frame_of(message.unwrap()).unwrap() else { continue };
                        for call in frame["toolCall"]["functionCalls"].as_array().into_iter().flatten() {
                            called.push(format!("{} {}", call["name"], call["args"]));
                            works += u32::from(call["name"] == "work");
                            let answer = json!({ "toolResponse": { "functionResponses": [{ "id": call["id"], "name": call["name"], "response": { "result": "Saved." } }] } });
                            out.send(Message::Text(answer.to_string().into())).await.unwrap();
                        }
                        said.push_str(frame["serverContent"]["outputTranscription"]["text"].as_str().unwrap_or_default());
                        if frame["serverContent"]["turnComplete"] == true { break; }
                    }
                    println!("{ask:?}: said {said:?}, called {called:?}");
                }
                works
            }
        })).await
    });
    assert_eq!(started, [0, 0, 0]);
}

/// Pictures `<n>_<width>.jpg` of a page that is different in each, for the tests with the real model: facts.txt says what
/// each shows (`<n> <name> <size>`) and ask.wav asks aloud for the step and the name.
fn sample_pictures() -> (std::path::PathBuf, Vec<String>) {
    let dir = std::path::PathBuf::from(std::env::var("CHARLIE_FRAMES").expect("folder of sample pictures"));
    let names = std::fs::read_to_string(dir.join("facts.txt")).unwrap().lines().map(|line| line.split(' ').nth(1).unwrap().rsplit('-').next().unwrap().to_owned()).collect();
    (dir, names)
}

fn saved_gemini_key() -> String {
    let sealed = std::fs::read(std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("dev.charlie.app").join("live.key")).unwrap();
    String::from_utf8(crate::platform::keystore::dpapi_unprotect(&sealed).unwrap()).unwrap()
}

/// A question asked aloud while the screen keeps changing is answered from the newest picture, small text included.
#[test]
#[ignore = "needs the saved Gemini key, the network and CHARLIE_FRAMES"]
fn an_answer_reads_the_newest_picture() {
    use futures_util::{SinkExt, StreamExt};
    let (dir, names) = sample_pictures();
    let key = saved_gemini_key();
    let wav = std::fs::read(dir.join("ask.wav")).unwrap();
    let said = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
        futures_util::future::join_all([960, 1280].map(|width| {
            let (key, dir, wav, names) = (key.clone(), dir.clone(), wav.clone(), names.clone());
            async move {
                let (mut out, mut input) = replay_open(&key, setup::Role::Talker).await.split();
                let (mut sound, mut said, mut shown, mut wanted) = (Vec::<u8>::new(), String::new(), 0usize, Vec::new());
                // 100 ms ticks: the page changes each second, and the question comes at 5 and 13 s.
                for tick in 0..220usize {
                    let began = Instant::now();
                    if tick % 10 == 0 { shown += 1; }
                    let started = [53, 133].contains(&tick);
                    if started { sound = wav[44..].to_vec(); }
                    if started || tick % 10 == 0 && !sound.is_empty() {
                        let jpeg = std::fs::read(dir.join(format!("{shown}_{width}.jpg"))).unwrap();
                        out.send(Message::Text(super::super::picture_note(&jpeg).to_string().into())).await.unwrap();
                    }
                    let speaking = !sound.is_empty();
                    let mut chunk: Vec<u8> = sound.drain(..sound.len().min(3200)).collect();
                    if speaking && sound.is_empty() { wanted.push(names[shown - 1].clone()); }
                    chunk.resize(3200, 0);
                    let data = base64::engine::general_purpose::STANDARD.encode(&chunk);
                    out.send(Message::Text(json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=16000", "data": data } } }).to_string().into())).await.unwrap();
                    while let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(100).saturating_sub(began.elapsed()), input.next()).await {
                        let Ok(Some(frame)) = frame_of(message.unwrap()) else { continue };
                        said.push_str(frame["serverContent"]["outputTranscription"]["text"].as_str().unwrap_or_default());
                        if let Some(size) = frame["usageMetadata"]["promptTokenCount"].as_u64() { println!("{width}: prompt {size}"); }
                    }
                    tokio::time::sleep(Duration::from_millis(100).saturating_sub(began.elapsed())).await;
                }
                println!("{width}: wanted {wanted:?}, said {said}");
                wanted.iter().all(|name| said.contains(name.as_str()))
            }
        })).await
    });
    assert_eq!(said, [true, true]);
}

/// The worker reads the photo its own act took instead of making up what is on it.
#[test]
#[ignore = "needs the saved Gemini key, the network and CHARLIE_FRAMES"]
fn the_worker_sees_the_photo_it_took() {
    use futures_util::{SinkExt, StreamExt};
    let (dir, names) = sample_pictures();
    let key = saved_gemini_key();
    let report = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(async move {
        let (mut out, mut input) = replay_open(&key, setup::Role::Worker).await.split();
        let job = "Take a photo of the screen with act and tell what the name field says. Then take a second photo, since the page changes, and tell what the name field says in that one. Finish with report, giving both names.";
        out.send(Message::Text(json!({ "clientContent": { "turns": [{ "role": "user", "parts": [{ "text": job }] }], "turnComplete": true } }).to_string().into())).await.unwrap();
        let (began, mut photos) = (Instant::now(), 0);
        while began.elapsed() < Duration::from_secs(35) {
            let Ok(Some(message)) = tokio::time::timeout(Duration::from_millis(300), input.next()).await else { continue };
            let Some(frame) = frame_of(message.unwrap()).unwrap() else { continue };
            for call in frame["toolCall"]["functionCalls"].as_array().into_iter().flatten() {
                println!("{:.1}s {} {}", began.elapsed().as_secs_f32(), call["name"], call["args"]);
                if call["name"] == "report" { return call["args"].to_string(); }
                photos += 1;
                let jpeg = std::fs::read(dir.join(format!("{photos}_1280.jpg"))).unwrap();
                let answer = super::super::with_picture(json!({ "id": call["id"], "name": call["name"], "response": { "result": "Took a photo." } }), Some(&jpeg));
                out.send(Message::Text(json!({ "toolResponse": { "functionResponses": [answer] } }).to_string().into())).await.unwrap();
            }
        }
        String::new()
    });
    assert!(report.contains(&names[0]) && report.contains(&names[1]), "{report}");
}
