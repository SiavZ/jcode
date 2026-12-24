// Purpose: Count cache lookups, build times and layout values for the frame being drawn.
// Invariants: Counters reset at the start of each measured frame. Recording a value never changes the drawing.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui/full_prep_cache.rs
// ├── external: ratatui [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
use super::*;

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct FramePerfStats {
    pub full_prep_requests: usize,
    pub full_prep_hits: usize,
    pub full_prep_oversized_hits: usize,
    pub full_prep_misses: usize,
    pub full_prep_cache_lookup_ms: f64,
    pub full_prep_build_ms: f64,
    pub full_prep_header_ms: f64,
    pub full_prep_body_ms: f64,
    pub full_prep_batch_ms: f64,
    pub full_prep_streaming_ms: f64,
    pub full_prep_compose_ms: f64,
    pub full_prep_last_path: String,
    pub full_prep_last_prepared_bytes: usize,
    pub full_prep_last_total_wrapped_lines: usize,
    pub full_prep_last_section_count: usize,
    /// Wall time inside the `prepare_ms` span spent in `restage_requested_payloads`
    /// (image restaging), which runs before any cache lookup.
    pub prep_restage_ms: f64,
    /// Wall time computing the transcript mermaid aspect ratio, which probes
    /// terminal font geometry.
    pub prep_aspect_ms: f64,
    /// Total wall time in `prepare_at()` calls, including cache hits. The
    /// difference between this and `full_prep_build_ms` is cache-lookup and
    /// clone overhead.
    pub prep_prepare_at_ms: f64,
    /// Number of `prepare_at()` invocations this frame. Two means the
    /// scrollbar hysteresis had to wrap the transcript at both widths.
    pub prep_prepare_at_calls: usize,
    /// Wall time in `overflows()` checks between prepare calls.
    pub prep_overflow_ms: f64,
    pub body_requests: usize,
    pub body_hits: usize,
    pub body_oversized_hits: usize,
    pub body_misses: usize,
    pub body_incremental_reuses: usize,
    pub body_cache_lookup_ms: f64,
    pub body_build_ms: f64,
    pub body_incremental_build_ms: f64,
    pub body_last_path: String,
    pub body_last_incremental_base_messages: Option<usize>,
    pub body_last_prepared_bytes: usize,
    pub body_last_wrapped_lines: usize,
    pub body_last_copy_targets: usize,
    pub body_last_image_regions: usize,
    pub viewport_scroll: usize,
    pub viewport_visible_end: usize,
    pub viewport_visible_lines: usize,
    pub viewport_total_wrapped_lines: usize,
    pub viewport_prompt_preview_lines: u16,
    pub viewport_visible_user_prompts: usize,
    pub viewport_visible_copy_targets: usize,
    pub viewport_content_width: u16,
    pub viewport_stability_hash: u64,
    pub viewport_visible_streaming_hash: u64,
    pub viewport_visible_batch_progress_hash: u64,
    pub chat_area_width: u16,
    pub chat_area_height: u16,
    pub messages_area_width: u16,
    pub messages_area_height: u16,
    pub content_height: usize,
    pub initial_content_height: usize,
    pub chat_scrollbar_visible: bool,
    pub use_packed_layout: bool,
    pub has_side_panel_content: bool,
    pub has_file_diff_edits: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::tui::ui) struct FullPrepPhaseMetrics {
    pub header_ms: f64,
    pub body_ms: f64,
    pub batch_ms: f64,
    pub streaming_ms: f64,
    pub compose_ms: f64,
}

static FRAME_PERF_STATS: OnceLock<Mutex<FramePerfStats>> = OnceLock::new();

fn frame_perf_stats() -> &'static Mutex<FramePerfStats> {
    FRAME_PERF_STATS.get_or_init(|| Mutex::new(FramePerfStats::default()))
}

fn with_frame_perf_stats_mut(f: impl FnOnce(&mut FramePerfStats)) {
    let mut stats = frame_perf_stats()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut stats);
}

pub(in crate::tui::ui) fn reset_frame_perf_stats() {
    with_frame_perf_stats_mut(|stats| *stats = FramePerfStats::default());
    #[cfg(test)]
    TEST_PREPARE_AT_CALLS.set(0);
}

pub(in crate::tui::ui) fn frame_perf_stats_snapshot() -> FramePerfStats {
    frame_perf_stats()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

pub(in crate::tui::ui) fn note_full_prep_request() {
    with_frame_perf_stats_mut(|stats| stats.full_prep_requests += 1);
}

pub(in crate::tui::ui) fn note_full_prep_cache_lookup(elapsed: Duration) {
    with_frame_perf_stats_mut(|stats| stats.full_prep_cache_lookup_ms += duration_ms(elapsed));
}

pub(in crate::tui::ui) fn note_prep_restage(elapsed: Duration) {
    with_frame_perf_stats_mut(|stats| stats.prep_restage_ms += duration_ms(elapsed));
}

pub(in crate::tui::ui) fn note_prep_aspect(elapsed: Duration) {
    with_frame_perf_stats_mut(|stats| stats.prep_aspect_ms += duration_ms(elapsed));
}

pub(in crate::tui::ui) fn note_prep_prepare_at(elapsed: Duration) {
    with_frame_perf_stats_mut(|stats| {
        stats.prep_prepare_at_ms += duration_ms(elapsed);
        stats.prep_prepare_at_calls += 1;
    });
    #[cfg(test)]
    TEST_PREPARE_AT_CALLS.set(TEST_PREPARE_AT_CALLS.get() + 1);
}

pub(in crate::tui::ui) fn note_prep_overflow(elapsed: Duration) {
    with_frame_perf_stats_mut(|stats| stats.prep_overflow_ms += duration_ms(elapsed));
}

pub(in crate::tui::ui) fn note_full_prep_cache_hit(
    kind: CacheEntryKind,
    prepared: &PreparedChatFrame,
    prepared_bytes: usize,
) {
    with_frame_perf_stats_mut(|stats| {
        stats.full_prep_hits += 1;
        if matches!(kind, CacheEntryKind::Oversized) {
            stats.full_prep_oversized_hits += 1;
        }
        stats.full_prep_last_path = format!("cache_hit_{}", cache_kind_label(kind));
        stats.full_prep_last_prepared_bytes = prepared_bytes;
        stats.full_prep_last_total_wrapped_lines = prepared.total_wrapped_lines();
        stats.full_prep_last_section_count = prepared.sections.len();
    });
}

pub(in crate::tui::ui) fn note_full_prep_cache_miss() {
    with_frame_perf_stats_mut(|stats| {
        stats.full_prep_misses += 1;
        stats.full_prep_last_path = "cache_miss".to_string();
    });
}

pub(in crate::tui::ui) fn note_full_prep_built(
    prepared: &PreparedChatFrame,
    prepared_bytes: usize,
    elapsed: Duration,
) {
    with_frame_perf_stats_mut(|stats| {
        stats.full_prep_build_ms += duration_ms(elapsed);
        stats.full_prep_last_path = "built".to_string();
        stats.full_prep_last_prepared_bytes = prepared_bytes;
        stats.full_prep_last_total_wrapped_lines = prepared.total_wrapped_lines();
        stats.full_prep_last_section_count = prepared.sections.len();
    });
}

pub(in crate::tui::ui) fn note_full_prep_phase_metrics(metrics: FullPrepPhaseMetrics) {
    with_frame_perf_stats_mut(|stats| {
        stats.full_prep_header_ms += metrics.header_ms;
        stats.full_prep_body_ms += metrics.body_ms;
        stats.full_prep_batch_ms += metrics.batch_ms;
        stats.full_prep_streaming_ms += metrics.streaming_ms;
        stats.full_prep_compose_ms += metrics.compose_ms;
    });
}

pub(in crate::tui::ui) fn note_body_request() {
    with_frame_perf_stats_mut(|stats| stats.body_requests += 1);
}

pub(in crate::tui::ui) fn note_body_cache_lookup(elapsed: Duration) {
    with_frame_perf_stats_mut(|stats| stats.body_cache_lookup_ms += duration_ms(elapsed));
}

pub(in crate::tui::ui) fn note_body_cache_hit(
    kind: CacheEntryKind,
    prepared: &PreparedMessages,
    prepared_bytes: usize,
) {
    with_frame_perf_stats_mut(|stats| {
        stats.body_hits += 1;
        if matches!(kind, CacheEntryKind::Oversized) {
            stats.body_oversized_hits += 1;
        }
        stats.body_last_path = format!("cache_hit_{}", cache_kind_label(kind));
        stats.body_last_prepared_bytes = prepared_bytes;
        stats.body_last_wrapped_lines = prepared.wrapped_lines.len();
        stats.body_last_copy_targets = prepared.copy_targets.len();
        stats.body_last_image_regions = prepared.image_regions.len();
    });
}

pub(in crate::tui::ui) fn note_body_cache_miss() {
    with_frame_perf_stats_mut(|stats| {
        stats.body_misses += 1;
        stats.body_last_path = "cache_miss".to_string();
    });
}

pub(in crate::tui::ui) fn note_body_incremental_reuse(base_messages: usize) {
    note_test_body_last(None, Some(base_messages));
    with_frame_perf_stats_mut(|stats| {
        stats.body_incremental_reuses += 1;
        stats.body_last_incremental_base_messages = Some(base_messages);
    });
}

pub(in crate::tui::ui) fn note_body_built(
    prepared: &PreparedMessages,
    prepared_bytes: usize,
    elapsed: Duration,
    build_path: &'static str,
) {
    note_test_body_last(Some(build_path), None);
    with_frame_perf_stats_mut(|stats| {
        let elapsed_ms = duration_ms(elapsed);
        stats.body_build_ms += elapsed_ms;
        if matches!(build_path, "incremental" | "prefix_reuse" | "live_rows") {
            stats.body_incremental_build_ms += elapsed_ms;
        }
        stats.body_last_path = build_path.to_string();
        stats.body_last_prepared_bytes = prepared_bytes;
        stats.body_last_wrapped_lines = prepared.wrapped_lines.len();
        stats.body_last_copy_targets = prepared.copy_targets.len();
        stats.body_last_image_regions = prepared.image_regions.len();
    });
}

pub(in crate::tui::ui) struct ChatLayoutMetrics {
    pub chat_area: Rect,
    pub messages_area: Rect,
    pub initial_content_height: usize,
    pub content_height: usize,
    pub chat_scrollbar_visible: bool,
    pub use_packed_layout: bool,
    pub has_side_panel_content: bool,
    pub has_file_diff_edits: bool,
}

pub(in crate::tui::ui) fn note_chat_layout(metrics: ChatLayoutMetrics) {
    let ChatLayoutMetrics {
        chat_area,
        messages_area,
        initial_content_height,
        content_height,
        chat_scrollbar_visible,
        use_packed_layout,
        has_side_panel_content,
        has_file_diff_edits,
    } = metrics;
    with_frame_perf_stats_mut(|stats| {
        stats.chat_area_width = chat_area.width;
        stats.chat_area_height = chat_area.height;
        stats.messages_area_width = messages_area.width;
        stats.messages_area_height = messages_area.height;
        stats.initial_content_height = initial_content_height;
        stats.content_height = content_height;
        stats.chat_scrollbar_visible = chat_scrollbar_visible;
        stats.use_packed_layout = use_packed_layout;
        stats.has_side_panel_content = has_side_panel_content;
        stats.has_file_diff_edits = has_file_diff_edits;
    });
}

pub(in crate::tui::ui) struct ViewportMetrics {
    pub scroll: usize,
    pub visible_end: usize,
    pub visible_lines: usize,
    pub total_wrapped_lines: usize,
    pub prompt_preview_lines: u16,
    pub visible_user_prompts: usize,
    pub visible_copy_targets: usize,
    pub content_width: u16,
    pub stability_hash: u64,
    pub visible_streaming_hash: u64,
    pub visible_batch_progress_hash: u64,
}

pub(in crate::tui::ui) fn note_viewport_metrics(metrics: ViewportMetrics) {
    let ViewportMetrics {
        scroll,
        visible_end,
        visible_lines,
        total_wrapped_lines,
        prompt_preview_lines,
        visible_user_prompts,
        visible_copy_targets,
        content_width,
        stability_hash,
        visible_streaming_hash,
        visible_batch_progress_hash,
    } = metrics;
    with_frame_perf_stats_mut(|stats| {
        stats.viewport_scroll = scroll;
        stats.viewport_visible_end = visible_end;
        stats.viewport_visible_lines = visible_lines;
        stats.viewport_total_wrapped_lines = total_wrapped_lines;
        stats.viewport_prompt_preview_lines = prompt_preview_lines;
        stats.viewport_visible_user_prompts = visible_user_prompts;
        stats.viewport_visible_copy_targets = visible_copy_targets;
        stats.viewport_content_width = content_width;
        stats.viewport_stability_hash = stability_hash;
        stats.viewport_visible_streaming_hash = visible_streaming_hash;
        stats.viewport_visible_batch_progress_hash = visible_batch_progress_hash;
    });
}

pub(in crate::tui::ui) fn viewport_stability_hash(
    visible_lines: &[Line<'_>],
    visible_user_indices: &[usize],
    content_width: u16,
    prompt_preview_lines: u16,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    content_width.hash(&mut hasher);
    prompt_preview_lines.hash(&mut hasher);
    visible_lines.len().hash(&mut hasher);
    visible_user_indices.hash(&mut hasher);
    for line in visible_lines {
        line.alignment.hash(&mut hasher);
        // Hash the line's plain text without materializing it: writing each
        // span's bytes followed by the 0xff terminator matches `str::hash` of
        // the concatenated content exactly, so hash values are unchanged while
        // skipping a String allocation per visible line per frame.
        for span in &line.spans {
            hasher.write(span.content.as_bytes());
        }
        hasher.write_u8(0xff);
    }
    hasher.finish()
}

pub(super) fn duration_ms(elapsed: Duration) -> f64 {
    elapsed.as_secs_f64() * 1000.0
}

fn cache_kind_label(kind: CacheEntryKind) -> &'static str {
    match kind {
        CacheEntryKind::Regular => "regular",
        CacheEntryKind::Oversized => "oversized",
    }
}

#[cfg(test)]
#[cfg(test)]
thread_local! {
    // Per-thread copy of the last body path, so assertions are not clobbered by
    // tests drawing on other threads into the process-global stats.
    static TEST_BODY_LAST: std::cell::RefCell<(String, Option<usize>)> =
        const { std::cell::RefCell::new((String::new(), None)) };
}

#[cfg(test)]
thread_local! {
    // Per-thread count of prepare calls in the last frame, for the same reason.
    static TEST_PREPARE_AT_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn prepare_at_calls_for_tests() -> usize {
    TEST_PREPARE_AT_CALLS.get()
}

#[cfg(test)]
pub(crate) fn body_last_path_for_tests() -> (String, Option<usize>) {
    TEST_BODY_LAST.with(|last| last.borrow().clone())
}

#[cfg(test)]
fn note_test_body_last(path: Option<&str>, base: Option<usize>) {
    TEST_BODY_LAST.with(|last| {
        let mut last = last.borrow_mut();
        if let Some(path) = path {
            last.0 = path.to_string();
        }
        if base.is_some() {
            last.1 = base;
        }
    });
}

#[cfg(not(test))]
fn note_test_body_last(_path: Option<&str>, _base: Option<usize>) {}
