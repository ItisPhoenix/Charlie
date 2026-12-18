//! Shared sink type and transcript merging for the hands-free Gemini Live session.

use super::Ws;
use futures_util::stream::SplitSink;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

pub(super) type Sink = Arc<Mutex<SplitSink<Ws, Message>>>;

/// Merges delta or cumulative transcription chunks into one partial transcript.
pub(crate) fn append_chunk(current: &mut String, chunk: &str) {
    let chunk = chunk.trim();
    if chunk.is_empty() {
        return;
    }
    let current_trim = current.trim_end();
    if !current_trim.is_empty() && chunk.starts_with(current_trim) {
        *current = chunk.to_string();
    } else if chunk == current_trim {
        return;
    } else if current.is_empty() {
        *current = chunk.to_string();
    } else {
        if !current.ends_with(char::is_whitespace) && !chunk.starts_with(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '!' | '?' | ';')) {
            current.push(' ');
        }
        current.push_str(chunk);
    }
    let count = current.chars().count();
    if count > 600 {
        *current = current.chars().skip(count - 600).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcription_chunks_merge_deltas_and_cumulative_updates() {
        let mut text = String::new();
        for chunk in ["click", " Save"] {
            append_chunk(&mut text, chunk);
        }
        assert_eq!(text, "click Save");
        append_chunk(&mut text, "click Save as");
        assert_eq!(text, "click Save as", "a cumulative snapshot replaces the partial");
        let mut delta = String::new();
        for chunk in ["please ", "open ", "Notepad"] {
            append_chunk(&mut delta, chunk);
        }
        assert_eq!(delta, "please open Notepad");
    }
}
