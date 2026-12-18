//! Gemini Live setup payload: tools, control-mode text, voice/language and delegate visibility.

use super::PROMPT;
use crate::behavior::ControlMode;
use crate::brain::BrainSettings;
use serde_json::{json, Value};

pub(super) const DEFAULT_LIVE_SILENCE_MS: u32 = 700;
pub(super) const DEFAULT_LIVE_SENSITIVITY: &str = "low";

/// Settings threaded into every Live socket setup and tool decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveOptions {
    pub(crate) voice: String,
    pub(crate) language: String,
    pub(crate) delegate_hermes: bool,
    pub(crate) control_mode: ControlMode,
    pub(crate) silence_ms: u32,
    pub(crate) sensitivity: String,
    pub(crate) screen: String,
}

impl Default for LiveOptions {
    fn default() -> Self {
        Self {
            voice: String::new(),
            language: String::new(),
            delegate_hermes: false,
            control_mode: ControlMode::default(),
            silence_ms: DEFAULT_LIVE_SILENCE_MS,
            sensitivity: DEFAULT_LIVE_SENSITIVITY.to_string(),
            screen: "frames".to_string(),
        }
    }
}

impl LiveOptions {
    pub(crate) fn from_settings(settings: &BrainSettings) -> Self {
        Self {
            voice: settings.live_voice.trim().to_string(),
            language: settings.live_language.trim().to_string(),
            delegate_hermes: settings.delegate_hermes,
            control_mode: crate::behavior::load().mode,
            silence_ms: settings.live_silence_ms.min(350),
            sensitivity: settings.live_sensitivity.clone(),
            screen: settings.live_screen.clone(),
        }
    }
}

pub(super) struct SetupOptions<'a> {
    pub(super) voice: &'a str,
    pub(super) language: &'a str,
    pub(super) delegate_hermes: bool,
    pub(super) control_mode: ControlMode,
    pub(super) silence_ms: u32,
    pub(super) sensitivity: &'a str,
}

impl Default for SetupOptions<'_> {
    fn default() -> Self {
        Self {
            voice: "",
            language: "",
            delegate_hermes: true,
            control_mode: ControlMode::default(),
            silence_ms: DEFAULT_LIVE_SILENCE_MS,
            sensitivity: DEFAULT_LIVE_SENSITIVITY,
        }
    }
}

impl<'a> SetupOptions<'a> {
    pub(super) fn from_live(options: &'a LiveOptions) -> Self {
        Self {
            voice: &options.voice,
            language: &options.language,
            delegate_hermes: options.delegate_hermes,
            control_mode: options.control_mode,
            silence_ms: options.silence_ms,
            sensitivity: &options.sensitivity,
        }
    }
}

/// Tool text follows the active Control mode instead of always claiming real mouse control.
fn act_description(mode: ControlMode) -> &'static str {
    match mode {
        ControlMode::Drive => "Operates the PC with the real mouse and keyboard, step by step, and reports what happened with the fresh screen controls afterwards. A click or type target can be an exact visible name, an id from the last list, or x,y from 0 to 1000 across the screenshot.",
        ControlMode::Background => "Operates the PC with UI Automation controls without moving the user's mouse (clicks only), step by step, and reports what happened with the fresh screen controls afterwards.",
        ControlMode::DryRun => "Reports only what would be done; touches nothing.",
        ControlMode::Guide => "Tells the user what to do, step by step, without touching the mouse or keyboard.",
    }
}

fn speech_config(voice: &str, language: &str) -> Option<Value> {
    let voice = voice.trim();
    let language = language.trim();
    if voice.is_empty() && language.is_empty() {
        return None;
    }
    let mut config = json!({});
    if !voice.is_empty() {
        config["voiceConfig"] = json!({ "prebuiltVoiceConfig": { "voiceName": voice } });
    }
    if !language.is_empty() {
        config["languageCode"] = json!(language);
    }
    Some(config)
}

/// Test helper matching the former defaults; production builds `SetupOptions` from `LiveOptions`.
pub(super) fn setup(model: &str, resumption: Option<&str>, continuous: bool) -> Value {
    setup_with(model, resumption, continuous, &SetupOptions::default())
}

pub(super) fn setup_with(model: &str, resumption: Option<&str>, continuous: bool, options: &SetupOptions<'_>) -> Value {
    let number = json!({ "type": "NUMBER" });
    let mark = json!({
        "type": "OBJECT",
        "properties": {
            "kind": { "type": "STRING", "enum": ["circle", "arrow", "underline", "frame", "label", "target", "point", "check", "cross", "path", "connect", "write", "clear"] },
            "id": { "type": "INTEGER" }, "to_id": { "type": "INTEGER" }, "monitor": { "type": "INTEGER" },
            "x": number, "y": number, "w": number, "h": number, "to_x": number, "to_y": number,
            "text": { "type": "STRING" },
            "color": { "type": "STRING" },
            "points": { "type": "ARRAY", "items": { "type": "ARRAY", "items": { "type": "NUMBER" } } },
            "element": { "type": "STRING" }, "to_element": { "type": "STRING" },
            "ttl_ms": { "type": "INTEGER" }, "delay_ms": { "type": "INTEGER" },
            "line_width": { "type": "NUMBER" }, "closed": { "type": "BOOLEAN" },
        },
        "required": ["kind"],
    });
    let text = json!({ "type": "STRING" });
    let step = json!({
        "type": "OBJECT",
        "properties": {
            "action": { "type": "STRING", "enum": ["look", "photo", "open", "focus", "click", "double_click", "right_click", "type", "key", "scroll", "drag", "wait", "learn"] },
            "id": { "type": "INTEGER" }, "to_id": { "type": "INTEGER" }, "amount": { "type": "INTEGER" },
            "name": text, "role": text, "text": text, "app": text, "window": text,
            "direction": { "type": "STRING", "enum": ["up", "down", "left", "right"] },
            "keys": { "type": "ARRAY", "items": text },
            "x": number, "y": number, "to_x": number, "to_y": number,
        },
        "required": ["action"],
    });
    let mut session_resumption = json!({});
    if let Some(handle) = resumption {
        session_resumption["handle"] = json!(handle);
    }
    // Hands-free uses the server's voice activity detection so one warm session listens and acts while the user keeps talking.
    let activity = if continuous {
        let sensitivity = if options.sensitivity == "high" { "END_SENSITIVITY_HIGH" } else { "END_SENSITIVITY_LOW" };
        json!({
            "automaticActivityDetection": { "disabled": false, "endOfSpeechSensitivity": sensitivity, "silenceDurationMs": options.silence_ms },
            "activityHandling": "START_OF_ACTIVITY_INTERRUPTS"
        })
    } else {
        json!({ "automaticActivityDetection": { "disabled": true }, "activityHandling": "START_OF_ACTIVITY_INTERRUPTS" })
    };
    let mut tools = vec![
        json!({
            "name": "draw",
            "description": "Shows marks on the user's screen while you talk about them.",
            "parameters": { "type": "OBJECT", "properties": { "marks": { "type": "ARRAY", "items": mark } }, "required": ["marks"] },
        }),
        json!({
            "name": "draw3d",
            "description": "Shows a labelled 3D figure on the user's screen while you talk about it.",
            "parameters": { "type": "OBJECT", "properties": { "scene": { "type": "OBJECT", "properties": {
                "parts": { "type": "ARRAY", "items": { "type": "OBJECT", "properties": {
                    "shape": { "type": "STRING", "enum": ["cylinder", "cone", "box", "sphere", "torus", "lathe", "extrude", "tube"] },
                    "pos": { "type": "ARRAY", "items": { "type": "NUMBER" } },
                    "rot": { "type": "ARRAY", "items": { "type": "NUMBER" } },
                    "scale": { "type": "ARRAY", "items": { "type": "NUMBER" } },
                    "color": { "type": "STRING" }, "outline": { "type": "BOOLEAN" },
                    "profile": { "type": "ARRAY", "items": { "type": "ARRAY", "items": { "type": "NUMBER" } } },
                    "path": { "type": "ARRAY", "items": { "type": "ARRAY", "items": { "type": "NUMBER" } } }
                }, "required": ["shape"] } },
                "labels": { "type": "ARRAY", "items": { "type": "OBJECT", "properties": { "pos": { "type": "ARRAY", "items": { "type": "NUMBER" } }, "text": { "type": "STRING" } } } },
                "title": { "type": "STRING" }, "mode": { "type": "STRING", "enum": ["studio", "davinci"] },
                "x": { "type": "NUMBER" }, "y": { "type": "NUMBER" }, "w": { "type": "NUMBER" }, "h": { "type": "NUMBER" },
                "anchor": { "type": "OBJECT", "properties": { "id": { "type": "INTEGER" }, "x": number, "y": number, "w": number, "h": number } },
                "spin_y": { "type": "NUMBER" }, "ttl_ms": { "type": "INTEGER" }, "clear": { "type": "BOOLEAN" }
            }, "required": ["parts"] } }, "required": ["scene"] },
        }),
        json!({
            "name": "act",
            "description": act_description(options.control_mode),
            "parameters": { "type": "OBJECT", "properties": { "steps": { "type": "ARRAY", "items": step } }, "required": ["steps"] },
        }),
        json!({
            "name": "check",
            "description": "Checks locally whether an action is done and whether a plan is stale before acting again.",
            "parameters": {
                "type": "OBJECT",
                "properties": {
                    "goal": text,
                    "step": text,
                    "before": text,
                    "after": text,
                    "evidence": text,
                    "plan": text,
                },
                "required": ["goal", "step", "before", "after", "evidence", "plan"],
            },
        }),
    ];
    if options.delegate_hermes {
        tools.push(json!({
            "name": "delegate",
            "description": "Hands a long or multi-step task to Charlie's Brain, which can look at the screen, use the mouse and keyboard in verified rounds, and report back.",
            "parameters": { "type": "OBJECT", "properties": { "task": { "type": "STRING", "description": "The task to finish, in the user's words." } }, "required": ["task"] },
        }));
    }
    let mut generation = json!({ "responseModalities": ["AUDIO"] });
    // Live models think by default; disable thinking for every Live model so output tokens and delay stay low.
    generation["thinkingConfig"] = json!({ "thinkingBudget": 0 });
    if let Some(speech) = speech_config(options.voice, options.language) {
        generation["speechConfig"] = speech;
    }
    let mut body = json!({ "setup": {
        "model": format!("models/{model}"),
        "generationConfig": generation,
        "systemInstruction": { "parts": [{ "text": PROMPT }] },
        "tools": [{ "functionDeclarations": tools }],
        "outputAudioTranscription": {},
        "realtimeInputConfig": activity,
        "contextWindowCompression": { "slidingWindow": {} },
        "sessionResumption": session_resumption,
    } });
    if continuous {
        // Hands-free input transcription lets the local early lane act on a settled explicit command while the user is still talking.
        body["setup"]["inputAudioTranscription"] = json!({});
    }
    body
}
