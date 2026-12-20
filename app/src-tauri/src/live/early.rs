//! Shared sink type and transcript merging for the hands-free Gemini Live session.

use super::Ws;
use futures_util::stream::SplitSink;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

/// Every WebSocket write is bounded so a stalled socket ends the session and the supervisor reconnects.
pub(super) const SEND_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct SinkState {
    tx: Mutex<SplitSink<Ws, Message>>,
    failed: AtomicBool,
}

impl SinkState {
    pub(super) fn new(tx: SplitSink<Ws, Message>) -> Self {
        Self { tx: Mutex::new(tx), failed: AtomicBool::new(false) }
    }

    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub(super) fn mark_failed(&self) {
        self.failed.store(true, Ordering::Release);
    }

    pub(super) fn tx(&self) -> &Mutex<SplitSink<Ws, Message>> {
        &self.tx
    }
}

pub(super) type Sink = Arc<SinkState>;

fn merge_chunk(current: &mut String, chunk: &str) {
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
}

/// Merges delta or cumulative transcription chunks into one partial transcript.
pub(crate) fn append_chunk(current: &mut String, chunk: &str) {
    merge_chunk(current, chunk);
    let count = current.chars().count();
    if count > 600 {
        *current = current.chars().skip(count - 600).collect();
    }
}

/// Merges transcription chunks while keeping the beginning of the turn up to `max` characters.
pub(crate) fn append_chunk_capped(current: &mut String, chunk: &str, max: usize) {
    merge_chunk(current, chunk);
    let count = current.chars().count();
    if count > max {
        *current = current.chars().take(max).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websocket_send_timeout_is_five_seconds() {
        assert_eq!(SEND_TIMEOUT, Duration::from_secs(5));
        assert_eq!(super::super::continuous::SEND_TIMED_OUT, "Gemini Live send timed out.");
    }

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
