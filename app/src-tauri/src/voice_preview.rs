//! Short voice previews for Settings: plays one phrase with a named downloaded voice model.

use std::sync::Mutex;

use crate::speech::SpeechPlayer;

/// Phrase played by Play a sample.
pub(crate) const SAMPLE_TEXT: &str = "Hi, I'm Charlie. This is how I sound.";

static PREVIEW_PLAYER: Mutex<Option<std::sync::Arc<SpeechPlayer>>> = Mutex::new(None);

/// Synthesizes and plays one short sample, stopping any sample already playing.
pub(crate) fn play(model_id: &str, voice: Option<&str>) -> Result<(), String> {
    let speech = crate::tts::synthesize_preview_for(model_id, voice, SAMPLE_TEXT, "en")?;
    let mut slot = crate::lock_recovering(&PREVIEW_PLAYER);
    if slot.is_none() {
        let (tx, _rx) = std::sync::mpsc::channel();
        *slot = Some(SpeechPlayer::open(tx)?);
    }
    let player = slot.as_ref().ok_or("The sample player did not open.")?;
    let generation = player.new_turn();
    player.submit_exact(speech.rate, speech.units.into_iter().map(|unit| (unit.pcm, unit.caption)).collect(), generation)
}

/// Settings → Voice: play a short sample of a downloaded voice model.
#[tauri::command]
pub async fn voice_preview(window: tauri::WebviewWindow, model_id: String, voice: Option<String>) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    tauri::async_runtime::spawn_blocking(move || play(&model_id, voice.as_deref())).await.map_err(|error| error.to_string())?
}

const GEMINI_MODELS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1000";
/// Gemini Live speaks in this voice when none is chosen.
const GEMINI_DEFAULT_VOICE: &str = "Puck";

/// Pure: a Gemini speech model from the model list (Live shares its prebuilt voices), preferring flash.
fn pick_tts_model(list: &serde_json::Value) -> Option<String> {
    let mut names: Vec<String> = list["models"]
        .as_array()?
        .iter()
        .filter(|m| m["supportedGenerationMethods"].as_array().is_some_and(|methods| methods.iter().any(|x| x == "generateContent")))
        .filter_map(|m| m["name"].as_str())
        .filter(|name| name.contains("tts"))
        .map(|name| name.trim_start_matches("models/").to_string())
        .collect();
    names.sort_by_key(|name| (!name.contains("flash"), name.clone()));
    names.into_iter().next()
}

/// Pure: 16-bit little-endian PCM from a Gemini audio part, with its sample rate (24 kHz when unstated).
fn pcm_from_inline(mime: &str, data: &str) -> Result<(usize, Vec<f32>), String> {
    use base64::Engine;
    let rate = mime.split(';').find_map(|part| part.trim().strip_prefix("rate=")?.parse().ok()).unwrap_or(24_000);
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).map_err(|error| error.to_string())?;
    let pcm: Vec<f32> = bytes.chunks_exact(2).map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0).collect();
    if pcm.is_empty() {
        return Err("Gemini sent no audio.".into());
    }
    Ok((rate, pcm))
}

/// Settings → Brain → Live: play the sample phrase in a Gemini voice, using the saved or typed Gemini key.
#[tauri::command]
pub async fn live_voice_preview(app: tauri::AppHandle, window: tauri::WebviewWindow, voice: String, key: Option<String>) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    let key = crate::brain::google_live_key_for(&app, None, key.as_deref())?;
    let list = crate::brain::get_json(GEMINI_MODELS_URL, ("x-goog-api-key", key.clone())).await?;
    let model = pick_tts_model(&list).ok_or("This Gemini key has no speech model for previews.")?;
    let voice = if voice.trim().is_empty() { GEMINI_DEFAULT_VOICE.to_string() } else { voice.trim().to_string() };
    let body = serde_json::json!({
        "contents": [{ "parts": [{ "text": SAMPLE_TEXT }] }],
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": { "voiceConfig": { "prebuiltVoiceConfig": { "voiceName": voice } } }
        }
    });
    let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent");
    let reply = crate::brain::post_json(&url, ("x-goog-api-key", key), &body).await?;
    let part = &reply["candidates"][0]["content"]["parts"][0]["inlineData"];
    let (rate, pcm) = pcm_from_inline(part["mimeType"].as_str().unwrap_or(""), part["data"].as_str().ok_or("Gemini sent no audio.")?)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut slot = crate::lock_recovering(&PREVIEW_PLAYER);
        if slot.is_none() {
            let (tx, _rx) = std::sync::mpsc::channel();
            *slot = Some(SpeechPlayer::open(tx)?);
        }
        let player = slot.as_ref().ok_or("The sample player did not open.")?;
        let generation = player.new_turn();
        player.submit_exact(rate, vec![(pcm, SAMPLE_TEXT.to_string())], generation)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_preview_picks_a_speech_model_and_decodes_its_pcm() {
        let list = serde_json::json!({ "models": [
            { "name": "models/gemini-live", "supportedGenerationMethods": ["bidiGenerateContent"] },
            { "name": "models/gemini-pro-preview-tts", "supportedGenerationMethods": ["generateContent"] },
            { "name": "models/gemini-flash-preview-tts", "supportedGenerationMethods": ["generateContent"] }
        ]});
        assert_eq!(pick_tts_model(&list).as_deref(), Some("gemini-flash-preview-tts"));
        assert_eq!(pick_tts_model(&serde_json::json!({ "models": [] })), None);
        // Two samples: 0 and 16384 (half scale), little-endian, base64 "AAAAQA==".
        let (rate, pcm) = pcm_from_inline("audio/L16;codec=pcm;rate=24000", "AAAAQA==").unwrap();
        assert_eq!((rate, pcm), (24_000, vec![0.0, 0.5]));
        assert!(pcm_from_inline("audio/L16", "").is_err(), "empty audio is an error, not silence");
    }

    #[test]
    fn preview_phrase_is_short() {
        assert!(!SAMPLE_TEXT.trim().is_empty());
        assert!(SAMPLE_TEXT.split_whitespace().count() <= 12, "{SAMPLE_TEXT}");
    }

    #[test]
    fn unknown_preview_model_is_refused_before_audio_opens() {
        let error = play("not-a-real-voice-model", None).unwrap_err();
        assert!(error.contains("not downloaded"), "{error}");
        assert!(crate::lock_recovering(&PREVIEW_PLAYER).is_none(), "a refused preview must not open the audio device");
    }
}
