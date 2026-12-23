// Purpose: Estimate the bytes held by prepared frames, copy targets and the render caches.
// Invariants: Diagnostic totals count each shared allocation once. Reading a profile never changes a cache.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_memory_estimates.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui/src/tui/ui/body_cache.rs
// ├── crates/jcode-tui/src/tui/ui/full_prep_cache.rs
// ├── crates/jcode-tui/src/tui/ui/visible_copy_targets.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates/diagnostic_tests.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates/payload_sizes.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/cache_memory.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/aux_memo.rs
// ├── external: ratatui [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use ratatui::text::{Line, Span};
use std::sync::Arc;

#[cfg(test)]
use super::TEST_VISIBLE_COPY_TARGETS;
#[cfg(not(test))]
use super::visible_copy_targets_state;
use super::{
    PreparedChatFrame, PreparedMessages, PreparedSection, VisibleCopyTarget, WrappedLineMap,
    body_cache, full_prep_cache, pinned_ui,
};

#[path = "ui_memory_estimates/payload_sizes.rs"]
mod payload_sizes;
pub(super) use payload_sizes::diagnostic_aux_profile;
use payload_sizes::{
    estimate_arc_string_vec_bytes, estimate_arc_usize_vec_bytes,
    estimate_arc_wrapped_line_map_bytes, estimate_copy_targets_bytes,
    estimate_edit_tool_ranges_bytes, estimate_image_regions_bytes, estimate_lines_bytes,
    estimate_string_vec_bytes, estimate_usize_vec_bytes,
};

pub(super) fn estimate_prepared_messages_bytes(prepared: &PreparedMessages) -> usize {
    estimate_lines_bytes(&prepared.wrapped_lines)
        + estimate_arc_string_vec_bytes(&prepared.wrapped_plain_lines)
        + estimate_arc_usize_vec_bytes(&prepared.wrapped_copy_offsets)
        + estimate_arc_string_vec_bytes(&prepared.raw_plain_lines)
        + estimate_arc_wrapped_line_map_bytes(&prepared.wrapped_line_map)
        + estimate_usize_vec_bytes(&prepared.wrapped_user_indices)
        + estimate_usize_vec_bytes(&prepared.wrapped_user_prompt_starts)
        + estimate_usize_vec_bytes(&prepared.wrapped_user_prompt_ends)
        + estimate_string_vec_bytes(&prepared.user_prompt_texts)
        + estimate_image_regions_bytes(&prepared.image_regions)
        + estimate_edit_tool_ranges_bytes(&prepared.edit_tool_ranges)
        + estimate_copy_targets_bytes(&prepared.copy_targets)
}

/// Sections share immutable `Arc<PreparedMessages>` bodies across frames.
/// Walking a large body (tens of thousands of lines) on every streaming frame
/// was ~10% of release-build client CPU, so remember the estimate per Arc.
/// `Weak` keeps the pointer from being reused for a different allocation.
fn estimate_shared_prepared_messages_bytes(prepared: &Arc<PreparedMessages>) -> usize {
    use std::cell::RefCell;
    use std::sync::Weak;
    const MEMO_CAP: usize = 8;
    thread_local! {
        static MEMO: RefCell<Vec<(Weak<PreparedMessages>, usize)>> = const { RefCell::new(Vec::new()) };
    }
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if let Some((_, bytes)) = memo
            .iter()
            .find(|(weak, _)| std::ptr::eq(weak.as_ptr(), Arc::as_ptr(prepared)))
        {
            return *bytes;
        }
        let bytes = estimate_prepared_messages_bytes(prepared);
        memo.retain(|(weak, _)| weak.strong_count() > 0);
        if memo.len() >= MEMO_CAP {
            memo.remove(0);
        }
        memo.push((Arc::downgrade(prepared), bytes));
        bytes
    })
}

pub(super) fn estimate_prepared_chat_frame_bytes(prepared: &PreparedChatFrame) -> usize {
    // Include each section's prepared content: the wrapped lines dominate a
    // frame's real memory footprint. Without this, multi-megabyte transcripts
    // estimate as a few hundred bytes, the oversized-entry path is dead code,
    // and the FULL_PREP_CACHE_MAX_BYTES budget cannot bound anything.
    prepared
        .sections
        .iter()
        .map(|section| estimate_shared_prepared_messages_bytes(&section.prepared))
        .sum::<usize>()
        + prepared.sections.capacity() * std::mem::size_of::<PreparedSection>()
        + estimate_usize_vec_bytes(&prepared.wrapped_user_indices)
        + estimate_usize_vec_bytes(&prepared.wrapped_user_prompt_starts)
        + estimate_usize_vec_bytes(&prepared.wrapped_user_prompt_ends)
        + estimate_string_vec_bytes(&prepared.user_prompt_texts)
        + estimate_image_regions_bytes(&prepared.image_regions)
        + estimate_edit_tool_ranges_bytes(&prepared.edit_tool_ranges)
        + estimate_copy_targets_bytes(&prepared.copy_targets)
}

fn estimate_visible_copy_targets_bytes(values: &Vec<VisibleCopyTarget>) -> usize {
    values
        .iter()
        .map(|target| {
            target.kind_label.capacity()
                + target.copied_notice.capacity()
                + target.content.capacity()
        })
        .sum::<usize>()
        + values.capacity() * std::mem::size_of::<VisibleCopyTarget>()
}

fn prepared_messages_breakdown(prepared: &PreparedMessages) -> serde_json::Value {
    let line_spans: usize = prepared
        .wrapped_lines
        .iter()
        .map(|line| line.spans.capacity() * std::mem::size_of::<Span<'static>>())
        .sum();
    let span_text: usize = prepared
        .wrapped_lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .map(|span| match &span.content {
            std::borrow::Cow::Owned(text) => text.capacity(),
            std::borrow::Cow::Borrowed(_) => 0,
        })
        .sum();
    let span_count: usize = prepared.wrapped_lines.iter().map(|l| l.spans.len()).sum();
    let span_capacity: usize = prepared
        .wrapped_lines
        .iter()
        .map(|l| l.spans.capacity())
        .sum();
    let max_spans_line = prepared
        .wrapped_lines
        .iter()
        .max_by_key(|l| l.spans.len())
        .map(|l| {
            l.spans
                .iter()
                .take(12)
                .map(|s| s.content.to_string())
                .collect::<Vec<_>>()
        });
    serde_json::json!({
        "accounting": "component capacities before Arc deduplication; not additive when plain-line vectors alias",
        "wrapped_lines_count": prepared.wrapped_lines.len(),
        "span_count": span_count,
        "span_capacity": span_capacity,
        "max_spans_line_sample": max_spans_line,
        "max_spans_line_len": prepared.wrapped_lines.iter().map(|l| l.spans.len()).max(),
        "line_headers_bytes": prepared.wrapped_lines.capacity() * std::mem::size_of::<Line<'static>>(),
        "span_structs_bytes": line_spans,
        "span_text_bytes": span_text,
        "wrapped_plain_lines_bytes": estimate_arc_string_vec_bytes(&prepared.wrapped_plain_lines),
        "raw_plain_lines_bytes": estimate_arc_string_vec_bytes(&prepared.raw_plain_lines),
        "wrapped_copy_offsets_bytes": estimate_arc_usize_vec_bytes(&prepared.wrapped_copy_offsets),
        "wrapped_line_map_bytes": estimate_arc_wrapped_line_map_bytes(&prepared.wrapped_line_map),
        "copy_targets_bytes": estimate_copy_targets_bytes(&prepared.copy_targets),
        "user_prompt_texts_bytes": estimate_string_vec_bytes(&prepared.user_prompt_texts),
        "wrapped_user_indices_bytes": estimate_usize_vec_bytes(&prepared.wrapped_user_indices),
        "wrapped_user_prompt_starts_bytes": estimate_usize_vec_bytes(&prepared.wrapped_user_prompt_starts),
        "wrapped_user_prompt_ends_bytes": estimate_usize_vec_bytes(&prepared.wrapped_user_prompt_ends),
        "image_regions_bytes": estimate_image_regions_bytes(&prepared.image_regions),
        "edit_tool_ranges_bytes": estimate_edit_tool_ranges_bytes(&prepared.edit_tool_ranges),
        "message_boundaries_bytes": prepared.message_boundaries.capacity() * std::mem::size_of::<super::MessageBoundary>(),
    })
}

// Diagnostic-only accounting. Do not use this walker for cache admission: those
// estimates deliberately have their own fast-path/memoization semantics.
#[derive(Default)]
struct DiagnosticAllocations {
    seen: std::collections::HashSet<usize>,
}

impl DiagnosticAllocations {
    fn arc<T>(&mut self, value: &Arc<T>, payload: impl FnOnce(&mut Self, &T) -> usize) -> usize {
        if !self.seen.insert(Arc::as_ptr(value) as usize) {
            return 0;
        }
        // Arc's two reference counters and inline value, excluding allocator
        // rounding/metadata. All other vector helpers count only heap buffers.
        2 * std::mem::size_of::<usize>() + std::mem::size_of::<T>() + payload(self, value)
    }

    fn messages(&mut self, value: &Arc<PreparedMessages>) -> usize {
        self.arc(value, |seen, p| {
            p.wrapped_lines.capacity() * std::mem::size_of::<Line<'static>>()
                + p.wrapped_lines
                    .iter()
                    .map(|line| {
                        line.spans.capacity() * std::mem::size_of::<Span<'static>>()
                            + line
                                .spans
                                .iter()
                                .map(|span| match &span.content {
                                    std::borrow::Cow::Owned(text) => text.capacity(),
                                    std::borrow::Cow::Borrowed(_) => 0,
                                })
                                .sum::<usize>()
                    })
                    .sum::<usize>()
                + seen.arc(&p.wrapped_plain_lines, |_, v| estimate_string_vec_bytes(v))
                + seen.arc(&p.raw_plain_lines, |_, v| estimate_string_vec_bytes(v))
                + seen.arc(&p.wrapped_copy_offsets, |_, v| estimate_usize_vec_bytes(v))
                + seen.arc(&p.wrapped_line_map, |_, v| {
                    v.capacity() * std::mem::size_of::<WrappedLineMap>()
                })
                + estimate_usize_vec_bytes(&p.wrapped_user_indices)
                + estimate_usize_vec_bytes(&p.wrapped_user_prompt_starts)
                + estimate_usize_vec_bytes(&p.wrapped_user_prompt_ends)
                + estimate_string_vec_bytes(&p.user_prompt_texts)
                + estimate_image_regions_bytes(&p.image_regions)
                + estimate_edit_tool_ranges_bytes(&p.edit_tool_ranges)
                + estimate_copy_targets_bytes(&p.copy_targets)
                + p.message_boundaries.capacity() * std::mem::size_of::<super::MessageBoundary>()
        })
    }

    fn frame(&mut self, value: &Arc<PreparedChatFrame>) -> usize {
        self.arc(value, |seen, p| {
            p.sections.capacity() * std::mem::size_of::<PreparedSection>()
                + p.sections
                    .iter()
                    .map(|section| seen.messages(&section.prepared))
                    .sum::<usize>()
                + estimate_usize_vec_bytes(&p.wrapped_user_indices)
                + estimate_usize_vec_bytes(&p.wrapped_user_prompt_starts)
                + estimate_usize_vec_bytes(&p.wrapped_user_prompt_ends)
                + estimate_string_vec_bytes(&p.user_prompt_texts)
                + estimate_image_regions_bytes(&p.image_regions)
                + estimate_edit_tool_ranges_bytes(&p.edit_tool_ranges)
                + estimate_copy_targets_bytes(&p.copy_targets)
        })
    }
}

pub(crate) fn debug_memory_profile() -> serde_json::Value {
    // Keep roots alive throughout the walk so pointer identities cannot be
    // recycled between the body and full-frame snapshots. Lock order matches
    // idle_render_caches_empty.
    let body = body_cache().lock().unwrap_or_else(|p| p.into_inner());
    let full = full_prep_cache().lock().unwrap_or_else(|p| p.into_inner());
    let mut profile = prepared_cache_profile(&body, &full);
    drop(full);
    drop(body);
    let aux = super::prepare::debug_assistant_aux_memory_profile();
    let aux_bytes = aux["unique_prepared_bytes"].as_u64().unwrap_or(0);
    let visible_bytes = {
        #[cfg(test)]
        {
            TEST_VISIBLE_COPY_TARGETS
                .with(|state| estimate_visible_copy_targets_bytes(&state.borrow()))
        }
        #[cfg(not(test))]
        {
            estimate_visible_copy_targets_bytes(
                &visible_copy_targets_state()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()),
            )
        }
    };
    let total = profile["total_estimate_bytes"].as_u64().unwrap_or(0);
    profile["assistant_aux_cache"] = aux;
    profile["visible_copy_targets"] = serde_json::json!({"estimate_bytes": visible_bytes});
    profile["total_estimate_bytes"] = serde_json::json!(total + aux_bytes + visible_bytes as u64);
    profile
}

fn prepared_cache_profile(
    body: &super::BodyCacheState,
    full: &super::FullPrepCacheState,
) -> serde_json::Value {
    let mut allocations = DiagnosticAllocations::default();

    let (body_entries_count, body_msg_count_sum, body_unique_prepared_bytes, body_breakdown) = {
        let cache = body;
        let breakdown = cache
            .entries
            .iter()
            .chain(cache.oversized_entries.iter())
            .max_by_key(|entry| entry.msg_count)
            .map(|entry| prepared_messages_breakdown(&entry.prepared));
        let mut unique_bytes = 0usize;
        let mut msg_count_sum = 0usize;
        for entry in cache.entries.iter().chain(cache.oversized_entries.iter()) {
            msg_count_sum += entry.msg_count;
            unique_bytes += allocations.messages(&entry.prepared);
        }
        (
            cache.entries.len() + cache.oversized_entries.len(),
            msg_count_sum,
            unique_bytes,
            breakdown,
        )
    };

    let (full_prep_entries_count, full_prep_unique_prepared_bytes) = {
        let cache = full;
        let mut unique_bytes = 0usize;
        for entry in cache.entries.iter().chain(cache.oversized_entries.iter()) {
            unique_bytes += allocations.frame(&entry.prepared);
        }
        (
            cache.entries.len() + cache.oversized_entries.len(),
            unique_bytes,
        )
    };

    serde_json::json!({
        "accounting": "unique reachable prepared allocations, shared Arcs attributed body then full prep; excludes allocator rounding, cache container storage and other UI roots",
        "body_cache": {
            "entries_count": body_entries_count,
            "regular_entries_count": body.entries.len(),
            "oversized_entries_count": body.oversized_entries.len(),
            "messages_count_sum": body_msg_count_sum,
            "unique_prepared_bytes": body_unique_prepared_bytes,
            "largest_entry_breakdown": body_breakdown,
        },
        "full_prep_cache": {
            "entries_count": full_prep_entries_count,
            "regular_entries_count": full.entries.len(),
            "oversized_entries_count": full.oversized_entries.len(),
            "unique_prepared_bytes": full_prep_unique_prepared_bytes,
        },
        "total_estimate_bytes": body_unique_prepared_bytes
            + full_prep_unique_prepared_bytes,
    })
}

pub(crate) fn debug_side_panel_memory_profile() -> serde_json::Value {
    pinned_ui::debug_memory_profile()
}

#[cfg(test)]
#[path = "ui_memory_estimates/diagnostic_tests.rs"]
mod diagnostic_tests;
