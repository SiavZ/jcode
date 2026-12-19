// Purpose: Convert failed optional preview operations to absent values with diagnostic context.
// Invariants: Return successful values unchanged and log the operation before returning None.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/preview_io.rs
// └── crates/jcode-logging/src/sink.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/preview_io.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_metadata.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search/warmup.rs
//! Read-only preview failures fall back to uncached/streaming paths.

pub(super) fn preview_result<T, E: std::fmt::Display>(
    result: Result<T, E>,
    operation: &str,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            crate::logging::debug(&format!("Session preview {operation} unavailable: {error}"));
            None
        }
    }
}
