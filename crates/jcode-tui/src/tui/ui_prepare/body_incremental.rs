// Purpose: Extend or shorten a cached body when only its last messages changed.
// Invariants: Reused lines keep their positions. A changed prompt offset or live row ends the reusable part.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/body_incremental.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/anchored_items.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_notification.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/mermaid_pending.rs
// ├── crates/jcode-tui/src/tui/ui_prepare_message_rendering.rs
// └── external: std [runtime]
use super::*;

pub(in crate::tui::ui) fn prepare_body_incremental(
    app: &dyn TuiState,
    width: u16,
    mut prev: Arc<PreparedMessages>,
    prev_msg_count: usize,
) -> Arc<PreparedMessages> {
    let messages = app.display_messages();
    let new_messages = &messages[prev_msg_count..];
    if new_messages.is_empty() {
        return prev;
    }

    // Read before rendering the tail: a background diagram render completing
    // mid-build must leave the stamp already-stale.
    let mermaid_epoch_before = crate::tui::mermaid::deferred_render_epoch();
    let centered = app.centered_mode();
    markdown::set_center_code_blocks(centered);

    // Images anchored to transcript messages render inline right after the
    // message that produced them. An incremental base is only reused when the
    // image set is unchanged (cache key includes the image signature), so any
    // anchored image matching a *new* message must be injected here; its anchor
    // target did not exist when the base was built.
    let anchored_images = super::inline_image_ui::resolve_anchored_items_cached(app);

    // The number of user prompts already rendered equals the number of cached
    // user prompt texts. Re-counting `messages[..prev_msg_count]` here on every
    // incremental append rescans the whole prior transcript, making a session
    // that grows one message at a time O(n^2). `prev.user_prompt_texts` is
    // extended in lockstep with each rendered user message, so its length is the
    // exact prior prompt count.
    let prev_prompt_count = prev.user_prompt_texts.len();
    // 0-based ordinal of the next rendered user prompt, excluding synthetic
    // attached-image label messages, mirroring the session renderer's count.
    let anchor_prompt_ordinal = if anchored_images.by_prompt.is_empty() {
        0
    } else {
        prev.user_prompt_texts
            .iter()
            .filter(|text| !crate::session::is_attached_image_label_text(text))
            .count()
    };

    let ctx = BodyRenderCtx {
        app: Some(app),
        diff_mode: app.diff_mode(),
        width,
        centered,
        prompt_number_offset: app.compacted_hidden_user_prompts(),
        total_prompts: app.display_user_message_count(),
        pending_count: input_ui::pending_prompt_count(app),
        anchored_images,
        inline_images_visible: app.inline_images_visible(),
        messages,
        swarm_members: app.swarm_members_for_transcript(),
    };

    let mut acc = BodyAcc {
        prompt_num: prev_prompt_count,
        anchor_prompt_ordinal,
        body_has_content: !prev.wrapped_lines.is_empty(),
        ..BodyAcc::default()
    };

    for (new_msg_offset, msg) in new_messages.iter().enumerate() {
        render_message_into(&ctx, &mut acc, msg, prev_msg_count + new_msg_offset);
    }

    let new_wrapped = acc.wrap(width);

    let prepared = Arc::make_mut(&mut prev);
    let new_tail_pending = new_wrapped
        .wrapped_lines
        .iter()
        .any(markdown::line_is_mermaid_pending_placeholder);
    prepared.mermaid_pending_epoch = merge_mermaid_pending(
        prepared.mermaid_pending_epoch,
        new_tail_pending,
        mermaid_epoch_before,
    );
    let prev_len = prepared.wrapped_lines.len();
    let prev_raw_len = prepared.raw_plain_lines.len();
    let prev_prompt_len = prepared.user_prompt_texts.len();
    let edit_index_base = prepared.edit_tool_ranges.len();

    prepared.wrapped_lines.extend(new_wrapped.wrapped_lines);
    Arc::make_mut(&mut prepared.wrapped_plain_lines)
        .extend(new_wrapped.wrapped_plain_lines.iter().cloned());
    Arc::make_mut(&mut prepared.wrapped_copy_offsets)
        .extend(new_wrapped.wrapped_copy_offsets.iter().copied());
    Arc::make_mut(&mut prepared.raw_plain_lines)
        .extend(new_wrapped.raw_plain_lines.iter().cloned());

    {
        let wrapped_line_map = Arc::make_mut(&mut prepared.wrapped_line_map);
        for map in new_wrapped.wrapped_line_map.iter().copied() {
            wrapped_line_map.push(WrappedLineMap {
                raw_line: map.raw_line + prev_raw_len,
                ..map
            });
        }
    }

    prepared.wrapped_user_indices.extend(
        new_wrapped
            .wrapped_user_indices
            .into_iter()
            .map(|idx| idx + prev_len),
    );
    prepared.wrapped_user_prompt_starts.extend(
        new_wrapped
            .wrapped_user_prompt_starts
            .into_iter()
            .map(|idx| idx + prev_len),
    );
    prepared.wrapped_user_prompt_ends.extend(
        new_wrapped
            .wrapped_user_prompt_ends
            .into_iter()
            .map(|idx| idx + prev_len),
    );
    prepared
        .user_prompt_texts
        .extend(new_wrapped.user_prompt_texts);
    prepared
        .image_regions
        .extend(
            new_wrapped
                .image_regions
                .into_iter()
                .map(|region| ImageRegion {
                    abs_line_idx: region.abs_line_idx + prev_len,
                    end_line: region.end_line + prev_len,
                    ..region
                }),
        );
    prepared
        .edit_tool_ranges
        .extend(
            new_wrapped
                .edit_tool_ranges
                .into_iter()
                .map(|r| EditToolRange {
                    edit_index: edit_index_base + r.edit_index,
                    msg_index: r.msg_index,
                    file_path: r.file_path,
                    start_line: r.start_line + prev_len,
                    end_line: r.end_line + prev_len,
                    expandable: r.expandable,
                }),
        );
    prepared.copy_targets.extend(
        new_wrapped
            .copy_targets
            .into_iter()
            .map(|target| CopyTarget {
                start_line: target.start_line + prev_len,
                end_line: target.end_line + prev_len,
                badge_line: target.badge_line + prev_len,
                ..target
            }),
    );
    prepared
        .message_boundaries
        .extend(
            new_wrapped
                .message_boundaries
                .into_iter()
                .map(|b| MessageBoundary {
                    msg_hash: b.msg_hash,
                    wrapped_len: b.wrapped_len + prev_len,
                    raw_len: b.raw_len + prev_raw_len,
                    user_prompt_len: b.user_prompt_len + prev_prompt_len,
                }),
        );

    prev
}

/// Truncate a prepared body so it contains exactly the first `keep_msgs`
/// messages, in place on the (uniquely owned) `prepared`. Used by prefix reuse:
/// when an incoming rebuild shares a hash prefix of length `keep_msgs` with a
/// cached body, the body is truncated here and the changed tail is re-appended
/// via `prepare_body_incremental`. The cut always lands on a message boundary,
/// so every wrapped-indexed entry belongs entirely to either the kept prefix or
/// the dropped tail; filtering by `start < wrapped_len` is exact.
///
/// Requires message-contiguous raws (guaranteed by the shared body renderer),
/// which lets the raw array be truncated too rather than leaked.
pub(in crate::tui::ui) fn truncate_prepared_to_boundary(
    prepared: &mut PreparedMessages,
    keep_msgs: usize,
) {
    if keep_msgs >= prepared.message_boundaries.len() {
        return;
    }
    let (wrapped_len, raw_len, user_prompt_len) = if keep_msgs == 0 {
        (0, 0, 0)
    } else {
        let b = prepared.message_boundaries[keep_msgs - 1];
        (b.wrapped_len, b.raw_len, b.user_prompt_len)
    };

    prepared.wrapped_lines.truncate(wrapped_len);
    Arc::make_mut(&mut prepared.wrapped_plain_lines).truncate(wrapped_len);
    Arc::make_mut(&mut prepared.wrapped_copy_offsets).truncate(wrapped_len);
    Arc::make_mut(&mut prepared.wrapped_line_map).truncate(wrapped_len);
    Arc::make_mut(&mut prepared.raw_plain_lines).truncate(raw_len);
    prepared.user_prompt_texts.truncate(user_prompt_len);
    prepared.message_boundaries.truncate(keep_msgs);

    prepared.wrapped_user_indices.retain(|&i| i < wrapped_len);
    // The prompt start/end arrays are parallel; drop any prompt that begins at
    // or after the cut. A prompt cannot straddle the cut because the cut is a
    // message boundary and a prompt belongs to exactly one message.
    {
        let starts = &mut prepared.wrapped_user_prompt_starts;
        let ends = &mut prepared.wrapped_user_prompt_ends;
        let keep = starts.iter().take_while(|&&s| s < wrapped_len).count();
        starts.truncate(keep);
        ends.truncate(keep);
    }
    prepared
        .image_regions
        .retain(|r| r.abs_line_idx < wrapped_len);
    prepared
        .edit_tool_ranges
        .retain(|r| r.start_line < wrapped_len);
    prepared.copy_targets.retain(|t| t.start_line < wrapped_len);

    // The pending-mermaid placeholder may have lived in the dropped tail;
    // recompute so a stale-positive stamp cannot force rebuilds forever.
    if prepared.mermaid_pending_epoch.is_some()
        && !prepared
            .wrapped_lines
            .iter()
            .any(markdown::line_is_mermaid_pending_placeholder)
    {
        prepared.mermaid_pending_epoch = None;
    }
}

/// Longest message prefix length `k` such that `base.message_boundaries[..k]`
/// hashes match the first `k` messages of `messages`. Returns `0` when nothing
/// matches (caller then does a full rebuild). Bounded by the shorter of the two
/// lengths.
pub(in crate::tui::ui) fn matching_prefix_len(
    base: &PreparedMessages,
    messages: &[DisplayMessage],
) -> usize {
    let limit = base.message_boundaries.len().min(messages.len());
    let mut k = 0;
    while k < limit && base.message_boundaries[k].msg_hash == messages[k].stable_cache_hash() {
        k += 1;
    }
    // A DM row depends on its entire adjacent run, including newly appended
    // messages. Rebuild from the start of that run rather than reuse stale text.
    while k > 0 && super::messages::is_collapsed_agent_dm(&messages[k - 1]) {
        k -= 1;
    }
    k
}

/// Longest message suffix length `s` such that the last `s` boundaries of
/// `base` hash-match the last `s` entries of `messages`. Used to detect a
/// prepend (older compacted history loaded above an unchanged tail).
pub(in crate::tui::ui) fn matching_suffix_len(
    base: &PreparedMessages,
    messages: &[DisplayMessage],
) -> usize {
    let base_n = base.message_boundaries.len();
    let msg_n = messages.len();
    let limit = base_n.min(msg_n);
    let mut s = 0;
    while s < limit
        && base.message_boundaries[base_n - 1 - s].msg_hash
            == messages[msg_n - 1 - s].stable_cache_hash()
    {
        s += 1;
    }
    // Never splice into the middle of a row shared by multiple messages.
    while s > 0 && super::messages::is_collapsed_agent_dm(&messages[msg_n - s]) {
        s -= 1;
    }
    s
}

/// Whether a cached body whose message suffix matches the current transcript
/// can be reused verbatim below a freshly rendered head. The reused lines bake
/// in per-prompt state, so this verifies that state is invariant under the
/// prepend:
///
/// - Displayed prompt numbers: the base rendered `local_num + base_offset`; a
///   full rebuild renders `new_local_num + current_offset`. They agree exactly
///   when `dropped_prompts + base_offset == head_prompts + current_offset`
///   (loading compacted history reveals prompts, decreasing the hidden-prompt
///   offset by the same amount, so this holds in the real flow).
/// - Prompt-anchored inline images embed window-relative prompt ordinals that
///   all shift under a prepend, so any `by_prompt` anchors force a rebuild.
///
/// Rainbow prompt-number colors and todo "what changed" deltas may be slightly
/// stale in the reused suffix (they can depend on messages outside it). Both
/// are cosmetic, match the existing staleness of the append/prefix-reuse path,
/// and self-correct on any full rebuild (e.g. a width change).
pub(in crate::tui::ui) fn suffix_reuse_compatible(
    app: &dyn TuiState,
    messages: &[DisplayMessage],
    head_count: usize,
    base: &PreparedMessages,
    drop_msgs: usize,
    base_prompt_offset: usize,
) -> bool {
    if messages
        .get(head_count)
        .is_some_and(super::messages::is_collapsed_agent_dm)
    {
        return false;
    }
    if drop_msgs == 0 || drop_msgs >= base.message_boundaries.len() {
        return false;
    }
    let anchored = super::inline_image_ui::resolve_anchored_items_cached(app);
    if !anchored.by_prompt.is_empty() {
        return false;
    }
    let dropped_prompts = base.message_boundaries[drop_msgs - 1].user_prompt_len;
    let head_prompts = messages[..head_count.min(messages.len())]
        .iter()
        .filter(|msg| msg.effective_role() == "user")
        .count();
    dropped_prompts + base_prompt_offset == head_prompts + app.compacted_hidden_user_prompts()
}
