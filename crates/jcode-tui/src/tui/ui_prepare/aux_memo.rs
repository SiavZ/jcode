// Purpose: Keep the copy and link data computed for assistant messages.
// Invariants: The cache holds a bounded number of entries and drops the oldest first.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/aux_memo.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates/payload_sizes.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

/// Auxiliary render data for an assistant message that is otherwise recomputed
/// by re-parsing markdown on every body rebuild. Building the body misses its
/// cache whenever `display_messages_version` changes (e.g. an in-place edit to
/// the last assistant/tool message or a streaming finalize), and each miss used
/// to re-render the same markdown two or three additional times just to derive
/// the raw-line/logical-line map used for text selection. Memoizing it keeps the
/// common edit-in-place and finalize paths cheap on long transcripts.
#[derive(Clone)]
pub(super) struct AssistantAuxData {
    /// Number of leading `cached` lines that correspond to rendered markdown
    /// content (excludes appended tool-call summary lines).
    pub(super) content_line_count: usize,
    /// Plain logical lines used to build the wrapped->raw line map.
    pub(super) logical_plain_lines: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct AssistantAuxKey {
    pub(super) message_hash: u64,
    pub(super) content_len: usize,
    pub(super) content_width: u16,
    pub(super) centered: bool,
    pub(super) diff_mode: crate::config::DiffDisplayMode,
    pub(super) cached_len: usize,
}

pub(super) const ASSISTANT_AUX_CACHE_LIMIT: usize = 2048;

#[derive(Default)]
pub(super) struct AssistantAuxCacheState {
    pub(super) entries:
        std::collections::HashMap<AssistantAuxKey, std::sync::Arc<AssistantAuxData>>,
    pub(super) order: std::collections::VecDeque<AssistantAuxKey>,
}

pub(super) fn assistant_aux_cache() -> &'static std::sync::Mutex<AssistantAuxCacheState> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<AssistantAuxCacheState>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(AssistantAuxCacheState::default()))
}

/// Diagnostic-only snapshot of unique auxiliary payload allocations.
pub(in crate::tui::ui) fn debug_assistant_aux_memory_profile() -> serde_json::Value {
    let cache = assistant_aux_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    super::memory_estimates::diagnostic_aux_profile(
        cache.entries.values().map(|value| {
            (
                Arc::as_ptr(value) as usize,
                std::mem::size_of::<AssistantAuxData>(),
                &value.logical_plain_lines,
            )
        }),
        cache.order.len(),
    )
}
