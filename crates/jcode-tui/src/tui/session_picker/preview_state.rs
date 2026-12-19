// Purpose: Define worker deliveries, generation-stamped extras, prepared frames, cache keys and retained preview storage.
// Invariants: Keep transcript identity separate from workspace delivery time and preserve message, image and prompt geometry together.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/preview_state.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/preview_state.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_composer_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
// ├── crates/jcode-tui/src/tui/session_picker_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/resume_canvas.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/scrolling.rs
use super::transcript_search::source::SourceBuckets;
use crate::tui::{DisplayMessage, info_widget::InfoWidgetData};
use jcode_tui_session_picker::PreviewMessage;
use ratatui::text::Line;

pub(super) struct PendingSessionPreviewLoad {
    pub(super) session_id: String,
    pub(super) receiver: std::sync::mpsc::Receiver<Option<LoadedSessionPreview>>,
}

/// Transcript-adjacent state the live chat renders around the messages: the
/// pinned todo band and the global prompt numbering offset. Loaded with the
/// preview so `/resume` shows the transcript exactly like the live chat.
#[derive(Clone, Default)]
pub(super) struct PreviewExtras {
    /// User prompts dropped from the head of the preview window.
    pub(super) hidden_prompts: usize,
    /// Pinned todo band payload (same JSON the live chat renders).
    pub(super) todos_payload: Option<String>,
    /// Durable selected-session widget facts, never the current App snapshot.
    pub(super) info_data: Option<InfoWidgetData>,
    /// Freshness of the selected-session facts, not the transcript render cache.
    pub(super) loaded_at: Option<std::time::Instant>,
}

pub(super) struct LoadedSessionPreview {
    pub(super) messages: Vec<PreviewMessage>,
    pub(super) extras: PreviewExtras,
    /// Source-classified search text for external transcripts, whose preview
    /// messages flatten tool blocks into the surrounding role.
    pub(super) search: Option<SourceBuckets>,
}

/// Fingerprint of every input that affects the *content* of the preview pane
/// (before scrolling). When this matches the cached value, scrolling can reuse
/// the already-wrapped lines instead of re-rendering markdown and re-wrapping
/// every frame, mirroring the main chat viewport's prepared-frame cache.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct PreviewCacheKey {
    /// Hash over the selected session id, its preview messages, and the
    /// header-affecting fields (status label, saved/selection/batch flags, …).
    pub(super) content_hash: u64,
    /// Inner geometry of the preview pane; width drives wrapping and height
    /// drives the scrollbar decision (which can narrow the content one column).
    pub(super) inner_width: u16,
    pub(super) inner_height: u16,
    pub(super) diff_mode: crate::config::DiffDisplayMode,
    /// Normalized (trimmed + lowercased) active search query. Included so the
    /// wrapped-line cache is rebuilt (and match highlighting reapplied) whenever
    /// the `/resume` search text changes.
    pub(super) search_query: String,
}

/// Cached, fully-wrapped preview content. Built on a cache miss (selection
/// change, resize, preview load, config change) and reused on every subsequent
/// frame - notably while scrolling, which then only clamps the offset and
/// materializes the visible window.
pub(super) struct PreviewRenderCache {
    pub(super) key: PreviewCacheKey,
    /// Transcript handed to the real chat renderer.
    pub(super) messages: Vec<DisplayMessage>,
    /// Wrapped lines at the final (post-scrollbar-decision) width.
    pub(super) wrapped_lines: Vec<Line<'static>>,
    pub(super) image_regions: Vec<jcode_tui_messages::ImageRegion>,
    /// (wrapped line index, display number, text) for every user prompt.
    pub(super) user_prompt_markers: Vec<(usize, usize, String)>,
    /// Whether the content overflows and a scrollbar column is reserved.
    pub(super) show_scrollbar: bool,
    /// First wrapped-line index that contains a highlighted search match, if
    /// any. Used to auto-scroll the preview to the first hit when searching.
    pub(super) first_match_line: Option<usize>,
}

#[derive(Default)]
pub(super) struct PreviewReuse {
    pub(super) parked: std::collections::VecDeque<(PreviewRenderCache, usize)>,
    pub(super) bytes: usize,
    pub(super) active_bytes: usize,
}

pub(super) struct PendingWorkspaceLoad {
    pub(super) session_id: String,
    pub(super) receiver: std::sync::mpsc::Receiver<(std::time::Instant, InfoWidgetData)>,
}
