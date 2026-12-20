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

#[cfg(test)]
mod tests {
    use super::*;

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
