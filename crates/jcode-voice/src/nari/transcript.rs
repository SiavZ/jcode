// Purpose: Track committed, revised and completed transcription items and map provider errors.
// Invariants: Retain item order, bound response size and require outstanding items to finish before finalization.
// Outbound module/file tree:
// crates/jcode-voice/src/nari/transcript.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari/prompt.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/nari/transcript.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/nari/tests.rs
// └── crates/jcode-voice/src/nari/tests/server.rs
use super::prompt::correct_transcript;
use crate::{MAX_RESPONSE_BYTES, VoiceError};
use serde_json::Value;
use std::collections::HashSet;
pub(super) const END: &str = "jcode_end";
pub(super) fn provider_error(event: &Value) -> VoiceError {
    match event["error"]["code"].as_str() {
        Some("UNAUTHORIZED" | "INVALID_API_KEY") => VoiceError::NariNotConfigured,
        Some("INSUFFICIENT_CREDITS") => VoiceError::NariCreditsExhausted,
        Some("RATE_LIMITED") => VoiceError::Http(429),
        _ => VoiceError::NariRejected,
    }
}
#[derive(Default)]
pub(super) struct TranscriptState {
    items: Vec<(String, String)>,
    pub(super) pending: HashSet<String>,
    completed: HashSet<String>,
    pub(super) end_ack: bool,
}
impl TranscriptState {
    pub(super) fn text(&self) -> String {
        correct_transcript(
            &self
                .items
                .iter()
                .map(|(_, text)| text.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
    pub(super) fn apply(&mut self, event: &Value, stopping: bool) -> Result<bool, VoiceError> {
        let kind = event["type"].as_str().ok_or(VoiceError::InvalidResponse)?;
        if kind == "error" {
            return Err(provider_error(event));
        }
        let id = event
            .get("item_id")
            .map_or(Some("default"), Value::as_str)
            .ok_or(VoiceError::InvalidResponse)?;
        if id.len() > 256 {
            return Err(VoiceError::InvalidResponse);
        }
        let transcript = matches!(kind, "transcript.partial" | "transcript.completed");
        if kind == "input_audio_buffer.committed" || transcript {
            if !self.items.iter().any(|(item, _)| item == id) {
                if self.items.len() >= 1024 {
                    return Err(VoiceError::ResponseTooLarge);
                }
                self.items.push((id.to_owned(), String::new()));
            }
            if !self.completed.contains(id) {
                self.pending.insert(id.to_owned());
            }
        }
        if transcript {
            let text = event["transcript"]
                .as_str()
                .ok_or(VoiceError::InvalidResponse)?;
            let total: usize = self
                .items
                .iter()
                .filter(|(item, _)| item != id)
                .map(|(_, t)| t.len() + 1)
                .sum();
            if total + text.len() > MAX_RESPONSE_BYTES {
                return Err(VoiceError::ResponseTooLarge);
            }
            // Late partials must not overwrite completed text.
            if kind == "transcript.completed" || !self.completed.contains(id) {
                self.items
                    .iter_mut()
                    .find(|(item, _)| item == id)
                    .ok_or(VoiceError::InvalidResponse)?
                    .1 = text.to_owned();
            }
            if kind == "transcript.completed" {
                self.pending.remove(id);
                self.completed.insert(id.to_owned());
            }
        }
        if matches!(
            kind,
            "input_audio_buffer.committed" | "input_audio_buffer.commit_empty"
        ) && event["client_event_id"] == END
        {
            if !stopping {
                return Err(VoiceError::InvalidResponse);
            }
            self.end_ack = true;
        }
        Ok(transcript)
    }
}
