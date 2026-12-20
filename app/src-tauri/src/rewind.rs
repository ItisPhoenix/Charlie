//! Rewind: the last answers, kept on this PC when the setting is on, so the notch can step back through them, redraw their marks and reopen one as a chat.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::draw::draw_ops::RawDrawOp;

const FILE: &str = "rewind.json";
/// Two overlays finishing together would otherwise each write the history without the other's answer.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// How many answers Rewind keeps.
pub(crate) const KEEP: usize = 50;

/// One spoken sentence and the marks drawn with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Said {
    pub say: String,
    pub draw: Vec<RawDrawOp>,
}

/// A finished answer and the overlay (monitor) it was drawn on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Answer {
    pub at_ms: u64,
    pub overlay: String,
    pub ask: String,
    pub lines: Vec<Said>,
}

/// What the notch shows for one answer; marks stay in Rust.
#[derive(Debug, Serialize)]
pub struct Entry {
    ask: String,
    reply: String,
    at_ms: u64,
}

fn reply(answer: &Answer) -> String {
    answer.lines.iter().map(|line| line.say.as_str()).collect::<Vec<_>>().join(" ")
}

fn path(app: &AppHandle) -> Option<std::path::PathBuf> {
    crate::brain::data_dir(app).ok().map(|dir| dir.join(FILE))
}

/// Newest first; a missing or unreadable file is an empty history.
fn load(app: &AppHandle) -> Vec<Answer> {
    path(app).and_then(|p| std::fs::read(p).ok()).and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// The history with `answer` added on top, the oldest dropped past `KEEP`.
fn kept(mut answers: Vec<Answer>, answer: Answer) -> Vec<Answer> {
    answers.insert(0, answer);
    answers.truncate(KEEP);
    answers
}

/// Keeps a finished answer when the user allows it; one that said nothing is not worth stepping back to.
pub(crate) fn remember(app: &AppHandle, answer: Answer) {
    if answer.lines.is_empty() || !crate::notch::load_prefs(app).rewind {
        return;
    }
    let Some(path) = path(app) else { return };
    let _writing = crate::lock_recovering(&WRITING);
    let answers = kept(load(app), answer);
    match serde_json::to_vec(&answers) {
        Ok(bytes) => {
            if let Err(error) = crate::platform::keystore::atomic_write(&path, &bytes) {
                eprintln!("charlie rewind: {error:?}");
            }
        }
        Err(error) => eprintln!("charlie rewind: {error}"),
    }
}

/// Turning Rewind off forgets what it kept.
pub(crate) fn forget(app: &AppHandle) {
    if let Some(path) = path(app) {
        let _ = std::fs::remove_file(path);
    }
}

#[tauri::command]
pub fn rewind_list(app: AppHandle, window: tauri::WebviewWindow) -> Result<Vec<Entry>, String> {
    crate::require_window(&window, &["island"])?;
    Ok(load(&app).iter().map(|a| Entry { ask: a.ask.clone(), reply: reply(a), at_ms: a.at_ms }).collect())
}

/// Redraws the marks of the answer kept at `at_ms` on the monitor they were drawn on, clearing every other overlay; none clears them all.
#[tauri::command]
pub fn rewind_show(app: AppHandle, window: tauri::WebviewWindow, at_ms: Option<u64>) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    let answers = load(&app);
    let answer = at_ms.and_then(|at| answers.iter().find(|a| a.at_ms == at));
    // Marks read back from disk pass the same validation as fresh ones before anything is drawn.
    let marks: Vec<Value> = answer
        .map(|a| a.lines.iter().enumerate().filter_map(|(i, line)| crate::brain::draw_payload(line.draw.clone(), &format!("rewind-{i}"))).collect())
        .unwrap_or_default();
    for (label, _) in app.webview_windows().into_iter().filter(|(label, _)| label.starts_with("overlay-")) {
        let mine = answer.is_some_and(|a| a.overlay == label);
        let _ = app.emit_to(&label, "companion://replay", if mine { marks.as_slice() } else { &[] });
    }
    Ok(())
}

/// Opens the answer kept at `at_ms` as a chat at the cursor, ready for a follow-up.
#[tauri::command]
pub fn rewind_reopen(app: AppHandle, window: tauri::WebviewWindow, at_ms: u64) -> Result<(), String> {
    crate::require_window(&window, &["island"])?;
    let answer = load(&app).into_iter().find(|a| a.at_ms == at_ms).ok_or("That answer is gone.")?;
    crate::companion::reopen_chat(&app, &answer.ask, &reply(&answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(n: u64) -> Answer {
        Answer { at_ms: n, overlay: "overlay-0".into(), ask: format!("q{n}"), lines: vec![Said { say: "Here.".into(), draw: Vec::new() }] }
    }

    #[test]
    fn keeps_the_newest_fifty_newest_first() {
        let answers = (0..KEEP as u64 + 5).fold(Vec::new(), |list, n| kept(list, answer(n)));
        assert_eq!(answers.len(), KEEP);
        assert_eq!(answers[0].at_ms, KEEP as u64 + 4);
        assert_eq!(answers[KEEP - 1].at_ms, 5);
    }

    #[test]
    fn a_reply_reads_as_its_sentences_joined() {
        let mut a = answer(1);
        a.lines.push(Said { say: "Then save.".into(), draw: Vec::new() });
        assert_eq!(reply(&a), "Here. Then save.");
    }

    #[test]
    fn a_damaged_history_file_reads_as_empty() {
        assert!(serde_json::from_slice::<Vec<Answer>>(b"{not json").is_err());
    }
}
