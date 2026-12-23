// Purpose: Check the memory profiles against fixtures with known capacities and shared allocations.
// Invariants: Oversized entries and frames shared between caches are counted once.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_memory_estimates/diagnostic_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates/payload_sizes.rs
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;
use std::mem::size_of;

#[test]
fn diagnostic_aux_known_capacities_and_aliases() {
    let mut lines = Vec::with_capacity(7);
    lines.push(String::with_capacity(16384));
    let value = Arc::new(lines);
    let profile = diagnostic_aux_profile(
        [&value, &value].into_iter().map(|v| {
            (
                Arc::as_ptr(v) as usize,
                size_of::<Vec<String>>() + size_of::<usize>(),
                v.as_ref(),
            )
        }),
        2,
    );
    assert_eq!(profile["entries_count"], 2);
    assert_eq!(profile["unique_values_count"], 1);
    assert_eq!(profile["order_entries_count"], 2);
    assert_eq!(
        profile["unique_prepared_bytes"],
        3 * size_of::<usize>() + size_of::<Vec<String>>() + 7 * size_of::<String>() + 16384
    );
    let empty = diagnostic_aux_profile(std::iter::empty(), 0);
    assert_eq!(empty["unique_prepared_bytes"], 0);
}

fn fixture() -> PreparedMessages {
    let mut text = String::with_capacity(8192);
    text.push_str("owned");
    let mut lines = Vec::with_capacity(7);
    lines.push(Line::from(vec![
        Span::raw(text),
        Span::raw("static borrowed"),
    ]));
    let mut strings = Vec::with_capacity(5);
    strings.push(String::with_capacity(4096));
    let strings = Arc::new(strings);
    PreparedMessages {
        wrapped_lines: lines,
        wrapped_plain_lines: strings.clone(),
        raw_plain_lines: strings,
        wrapped_copy_offsets: Arc::new(Vec::with_capacity(11)),
        wrapped_line_map: Arc::new(Vec::with_capacity(13)),
        wrapped_user_indices: Vec::new(),
        wrapped_user_prompt_starts: Vec::new(),
        wrapped_user_prompt_ends: Vec::new(),
        user_prompt_texts: Vec::new(),
        image_regions: Vec::new(),
        edit_tool_ranges: Vec::new(),
        copy_targets: Vec::new(),
        message_boundaries: Vec::with_capacity(17),
        mermaid_pending_epoch: None,
    }
}

#[test]
fn diagnostic_known_capacities_and_nested_arc_aliases() {
    let p = Arc::new(fixture());
    let counters = 2 * size_of::<usize>();
    let expected = counters
        + size_of::<PreparedMessages>()
        + 7 * size_of::<Line<'static>>()
        + 2 * size_of::<Span<'static>>()
        + 8192
        + counters
        + size_of::<Vec<String>>()
        + 5 * size_of::<String>()
        + 4096
        + counters
        + size_of::<Vec<usize>>()
        + 11 * size_of::<usize>()
        + counters
        + size_of::<Vec<WrappedLineMap>>()
        + 13 * size_of::<WrappedLineMap>()
        + 17 * size_of::<super::super::MessageBoundary>();
    let mut seen = DiagnosticAllocations::default();
    assert_eq!(seen.messages(&p), expected);
    assert_eq!(seen.messages(&p.clone()), 0);
    let cloned = Arc::new((*p).clone());
    let mut independent = DiagnosticAllocations::default();
    let independent_bytes = independent.messages(&cloned);
    let shared_bytes = counters
        + size_of::<Vec<String>>()
        + 5 * size_of::<String>()
        + 4096
        + counters
        + size_of::<Vec<usize>>()
        + 11 * size_of::<usize>()
        + counters
        + size_of::<Vec<WrappedLineMap>>()
        + 13 * size_of::<WrappedLineMap>();
    assert_eq!(seen.messages(&cloned), independent_bytes - shared_bytes);
}

#[test]
fn diagnostic_oversized_and_cross_cache_shared_frames() {
    use super::super::*;
    let p = Arc::new(fixture());
    let frame = Arc::new(PreparedChatFrame::from_single(p.clone()));
    let body_key = BodyCacheKey {
        width: 40,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 1,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        pin_images: true,
        inline_images_visible: true,
        images_signature: (0, 0),
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let full_key = FullPrepCacheKey {
        width: 40,
        height: 20,
        diff_mode: crate::config::DiffDisplayMode::Off,
        messages_version: 1,
        diagram_mode: crate::config::DiagramDisplayMode::Pinned,
        centered: false,
        compact_thinking: false,
        mermaid_aspect_bucket: None,
        is_processing: false,
        streaming_text_len: 0,
        streaming_text_hash: 0,
        batch_progress_hash: 0,
        inline_images_signature: (0, 0),
        inline_images_visible: true,
        expanded_images_version: 0,
        swarm_members_signature: 0,
        latex_rendering: crate::config::LatexRenderingMode::Image,
        show_link_urls: false,
        last_response_age_label: None,
    };
    let entry = BodyCacheEntry {
        key: body_key,
        prepared: p.clone(),
        prepared_bytes: 0,
        msg_count: 3,
        prompt_offset: 0,
        prompt_color_count: 0,
    };
    let mut body = BodyCacheState::default();
    body.entries.push_back(entry.clone());
    body.oversized_entries.push_back(entry);
    let entry = FullPrepCacheEntry {
        key: full_key,
        prepared: frame.clone(),
        prepared_bytes: 0,
    };
    let mut full = FullPrepCacheState::default();
    full.entries.push_back(entry.clone());
    full.oversized_entries.push_back(entry);
    let result = prepared_cache_profile(&body, &full);
    let mut seen = DiagnosticAllocations::default();
    let body_bytes = seen.messages(&p);
    let frame_bytes = seen.frame(&frame);
    assert_eq!(result["body_cache"]["entries_count"], 2);
    assert_eq!(result["body_cache"]["oversized_entries_count"], 1);
    assert_eq!(result["body_cache"]["messages_count_sum"], 6);
    assert_eq!(result["body_cache"]["unique_prepared_bytes"], body_bytes);
    assert_eq!(result["full_prep_cache"]["entries_count"], 2);
    assert_eq!(result["full_prep_cache"]["oversized_entries_count"], 1);
    assert_eq!(
        result["full_prep_cache"]["unique_prepared_bytes"],
        frame_bytes
    );
    assert_eq!(result["total_estimate_bytes"], body_bytes + frame_bytes);
    body.entries.clear();
    full.entries.clear();
    let oversized_only = prepared_cache_profile(&body, &full);
    assert_eq!(
        oversized_only["total_estimate_bytes"],
        body_bytes + frame_bytes
    );
    assert_eq!(oversized_only["body_cache"]["messages_count_sum"], 3);
}
