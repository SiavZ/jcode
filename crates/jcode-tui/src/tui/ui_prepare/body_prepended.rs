// Purpose: Join newly loaded older messages to a cached body.
// Invariants: Cached lines move by the prepended height, and prompt numbers must continue across the join.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/body_prepended.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare_message_rendering.rs
// └── external: std [runtime]
use super::*;

/// Rebuild a body as `freshly rendered head + reused suffix of a cached base`,
/// in place on `prev`. This is the prepend analogue of
/// [`prepare_body_incremental`]: when older compacted history is loaded above
/// an unchanged tail, only the new head (marker + revealed messages) is
/// rendered and wrapped; the prepared suffix is kept and its line/raw indices
/// are shifted. Returns `Err(prev)` untouched when the stitch would not be
/// sound so the caller can fall back to the prefix/full paths.
pub(in crate::tui::ui) fn prepare_body_prepended(
    app: &dyn TuiState,
    width: u16,
    mut prev: Arc<PreparedMessages>,
    drop_msgs: usize,
    head_count: usize,
) -> Result<Arc<PreparedMessages>, Arc<PreparedMessages>> {
    let messages = app.display_messages();
    if drop_msgs == 0
        || drop_msgs >= prev.message_boundaries.len()
        || head_count == 0
        || head_count > messages.len()
    {
        return Err(prev);
    }

    let (cut_wrapped, cut_raw, cut_prompt) = {
        let b = prev.message_boundaries[drop_msgs - 1];
        (b.wrapped_len, b.raw_len, b.user_prompt_len)
    };
    // The cut must land inside every parallel array, and the suffix's wrapped
    // lines must map to raws at or after the raw cut (message-contiguous raws
    // are guaranteed by the shared body renderer, but a synthetic/legacy base
    // could violate it; bail instead of stitching garbage).
    if cut_wrapped > prev.wrapped_lines.len()
        || cut_wrapped > prev.wrapped_plain_lines.len()
        || cut_wrapped > prev.wrapped_copy_offsets.len()
        || cut_wrapped > prev.wrapped_line_map.len()
        || cut_raw > prev.raw_plain_lines.len()
        || cut_prompt > prev.user_prompt_texts.len()
    {
        return Err(prev);
    }
    if prev.wrapped_line_map[cut_wrapped..]
        .iter()
        .any(|map| map.raw_line < cut_raw)
    {
        return Err(prev);
    }

    let centered = app.centered_mode();
    markdown::set_center_code_blocks(centered);

    let ctx = BodyRenderCtx::live(app, width);

    // The head sits at the very top of the transcript, so it starts with the
    // same blank-separator state as a full rebuild (no content above it).
    let mut acc = BodyAcc::default();
    for (idx, msg) in messages[..head_count].iter().enumerate() {
        render_message_into(&ctx, &mut acc, msg, idx);
    }

    let head = acc.wrap(width);

    // Blank-separator continuity at the seam: the suffix's first message baked
    // a leading blank iff the dropped prefix rendered content; a full rebuild
    // gives it one iff the head renders content. Both sides are non-empty in
    // the real compacted flow; bail on the degenerate mismatch.
    if (cut_wrapped > 0) == head.wrapped_lines.is_empty() {
        return Err(prev);
    }

    let head_pending_epoch = head.mermaid_pending_epoch;
    let head_wrapped_len = head.wrapped_lines.len();
    let head_raw_len = head.raw_plain_lines.len();
    let head_prompt_len = head.user_prompt_texts.len();
    let msg_index_delta = head_count as isize - drop_msgs as isize;
    let shift_wrapped = |idx: usize| idx - cut_wrapped + head_wrapped_len;

    let prepared = Arc::make_mut(&mut prev);

    prepared
        .wrapped_lines
        .splice(0..cut_wrapped, head.wrapped_lines);
    Arc::make_mut(&mut prepared.wrapped_plain_lines).splice(
        0..cut_wrapped,
        Arc::try_unwrap(head.wrapped_plain_lines).unwrap_or_else(|arc| (*arc).clone()),
    );
    Arc::make_mut(&mut prepared.wrapped_copy_offsets).splice(
        0..cut_wrapped,
        Arc::try_unwrap(head.wrapped_copy_offsets).unwrap_or_else(|arc| (*arc).clone()),
    );
    Arc::make_mut(&mut prepared.raw_plain_lines).splice(
        0..cut_raw,
        Arc::try_unwrap(head.raw_plain_lines).unwrap_or_else(|arc| (*arc).clone()),
    );

    {
        let map = Arc::make_mut(&mut prepared.wrapped_line_map);
        for entry in map[cut_wrapped..].iter_mut() {
            entry.raw_line = entry.raw_line - cut_raw + head_raw_len;
        }
        map.splice(
            0..cut_wrapped,
            Arc::try_unwrap(head.wrapped_line_map).unwrap_or_else(|arc| (*arc).clone()),
        );
    }

    {
        let keep_from = prepared
            .wrapped_user_indices
            .partition_point(|&idx| idx < cut_wrapped);
        let mut indices = head.wrapped_user_indices;
        indices.extend(
            prepared.wrapped_user_indices[keep_from..]
                .iter()
                .map(|&idx| shift_wrapped(idx)),
        );
        prepared.wrapped_user_indices = indices;
    }
    {
        // Starts/ends are parallel; a prompt cannot straddle the cut because the
        // cut is a message boundary.
        let keep_from = prepared
            .wrapped_user_prompt_starts
            .partition_point(|&idx| idx < cut_wrapped);
        let mut starts = head.wrapped_user_prompt_starts;
        starts.extend(
            prepared.wrapped_user_prompt_starts[keep_from..]
                .iter()
                .map(|&idx| shift_wrapped(idx)),
        );
        let mut ends = head.wrapped_user_prompt_ends;
        ends.extend(
            prepared.wrapped_user_prompt_ends[keep_from..]
                .iter()
                .map(|&idx| shift_wrapped(idx)),
        );
        prepared.wrapped_user_prompt_starts = starts;
        prepared.wrapped_user_prompt_ends = ends;
    }

    prepared
        .user_prompt_texts
        .splice(0..cut_prompt, head.user_prompt_texts);

    {
        let mut regions = head.image_regions;
        regions.extend(
            prepared
                .image_regions
                .iter()
                .filter(|region| region.abs_line_idx >= cut_wrapped)
                .map(|region| ImageRegion {
                    abs_line_idx: shift_wrapped(region.abs_line_idx),
                    end_line: shift_wrapped(region.end_line),
                    ..*region
                }),
        );
        prepared.image_regions = regions;
    }

    {
        let mut ranges = head.edit_tool_ranges;
        let head_edit_count = ranges.len();
        ranges.extend(
            prepared
                .edit_tool_ranges
                .iter()
                .filter(|range| range.start_line >= cut_wrapped)
                .enumerate()
                .map(|(seq, range)| EditToolRange {
                    edit_index: head_edit_count + seq,
                    msg_index: (range.msg_index as isize + msg_index_delta).max(0) as usize,
                    file_path: range.file_path.clone(),
                    start_line: shift_wrapped(range.start_line),
                    end_line: shift_wrapped(range.end_line),
                    expandable: range.expandable,
                }),
        );
        prepared.edit_tool_ranges = ranges;
    }

    {
        let mut targets = head.copy_targets;
        targets.extend(
            prepared
                .copy_targets
                .iter()
                .filter(|target| target.start_line >= cut_wrapped)
                .map(|target| CopyTarget {
                    kind: target.kind.clone(),
                    content: target.content.clone(),
                    start_line: shift_wrapped(target.start_line),
                    end_line: shift_wrapped(target.end_line),
                    badge_line: shift_wrapped(target.badge_line),
                }),
        );
        prepared.copy_targets = targets;
    }

    {
        let mut boundaries = head.message_boundaries;
        boundaries.extend(prepared.message_boundaries[drop_msgs..].iter().map(|b| {
            MessageBoundary {
                msg_hash: b.msg_hash,
                wrapped_len: shift_wrapped(b.wrapped_len),
                raw_len: b.raw_len - cut_raw + head_raw_len,
                user_prompt_len: b.user_prompt_len - cut_prompt + head_prompt_len,
            }
        }));
        prepared.message_boundaries = boundaries;
    }

    prepared.mermaid_pending_epoch = match (prepared.mermaid_pending_epoch, head_pending_epoch) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };

    Ok(prev)
}
