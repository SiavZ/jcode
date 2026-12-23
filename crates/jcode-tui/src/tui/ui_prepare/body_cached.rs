// Purpose: Return the cached body, or build it from the closest cached base.
// Invariants: A base is used only when width and display settings match. Otherwise the body is built in full.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/body_cached.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/render_profile.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/body_cache.rs
// ├── crates/jcode-tui/src/tui/ui/idle_caches.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// ├── crates/jcode-tui/src/tui/ui_input_status_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_incremental.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_prepended.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/live_rows.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/mermaid_pending.rs
// └── external: std [runtime]
use super::*;

pub(super) fn prepare_body_cached(app: &dyn TuiState, width: u16) -> Arc<PreparedMessages> {
    if prep_cache_bypassed() {
        return Arc::new(prepare_body(app, width, false));
    }

    super::frame_metrics::note_body_request();

    let key = BodyCacheKey {
        compact_thinking: crate::config::config().display.compact_thinking,
        width,
        diff_mode: app.diff_mode(),
        // Pinning changes which tool messages participate in the transcript.
        messages_version: app
            .display_messages_version()
            .wrapping_mul(2)
            .wrapping_add(u64::from(crate::config::config().display.pin_todos)),
        diagram_mode: app.diagram_mode(),
        centered: app.centered_mode(),
        mermaid_aspect_bucket: crate::tui::mermaid::current_preferred_aspect_ratio_bucket(),
        pin_images: app.pin_images(),
        inline_images_visible: app.inline_images_visible(),
        images_signature: app.side_pane_images_signature(),
        expanded_images_version: app.expanded_images_version(),
        swarm_members_signature: swarm_members_signature(&app.swarm_members_for_transcript()),
        latex_rendering: crate::config::config().display.latex_rendering,
        show_link_urls: crate::config::config().display.show_link_urls,
        last_response_age_label: super::input_ui::last_response_age_for_footer(app),
    };
    let msg_count = app.display_messages().len();
    let cache_lookup_start = Instant::now();

    let cache = match body_cache().lock() {
        Ok(c) => c,
        Err(poisoned) => {
            let mut c = poisoned.into_inner();
            c.entries.clear();
            c
        }
    };

    let mut cache = cache;
    if let Some((prepared, kind, prepared_bytes)) = cache.get_exact_with_kind(&key) {
        // A deferred mermaid render completing does not bump
        // `messages_version`, so an exact hit can still be stale: it bakes in
        // a "rendering..." placeholder whose background render has since
        // finished. Fall through to the rebuild path, which truncates the
        // base at the pending message and re-renders the tail.
        let stale = prepared
            .mermaid_pending_epoch
            .is_some_and(|stamp| crate::tui::mermaid::deferred_render_epoch() != stamp);
        if !stale {
            super::frame_metrics::note_body_cache_lookup(cache_lookup_start.elapsed());
            super::frame_metrics::note_body_cache_hit(kind, prepared.as_ref(), prepared_bytes);
            return prepared;
        }
    }

    super::frame_metrics::note_body_cache_lookup(cache_lookup_start.elapsed());
    super::frame_metrics::note_body_cache_miss();

    let incremental_base = cache.take_best_incremental_base(&key);

    drop(cache);

    if let Some(base) = incremental_base.as_ref() {
        super::release_frame_refs_to_body(&base.prepared);
    }

    let build_start = Instant::now();
    let (prepared, build_path) = match incremental_base {
        Some(base) if key.live_rows_changed(&base.key) => live_rows::refresh(app, &key, base),
        Some(base) => build_body_from_base(
            app,
            width,
            base.prepared,
            base.msg_count,
            base.prompt_offset,
            msg_count,
        ),
        None => (Arc::new(prepare_body(app, width, false)), "full"),
    };

    let build_elapsed = build_start.elapsed();
    let prepared_bytes = super::estimate_prepared_messages_bytes(&prepared);
    super::frame_metrics::note_body_built(
        prepared.as_ref(),
        prepared_bytes,
        build_elapsed,
        build_path,
    );

    let mut cache = match body_cache().lock() {
        Ok(c) => c,
        Err(poisoned) => poisoned.into_inner(),
    };
    cache.insert_with_bytes(
        key,
        prepared.clone(),
        prepared_bytes,
        msg_count,
        app.compacted_hidden_user_prompts(),
        app.display_user_message_count() + input_ui::pending_prompt_count(app),
    );
    prepared
}

/// Rebuild the body reusing as much of a cached base as possible. Tries, in
/// order: exact reuse (identical messages), suffix reuse (older history was
/// prepended above an otherwise unchanged transcript - the "scroll to top of a
/// compacted session" path), and prefix reuse (append / tail edit). Falls back
/// to re-rendering whatever cannot be reused.
pub(in crate::tui::ui) fn build_body_from_base(
    app: &dyn TuiState,
    width: u16,
    mut prev: Arc<PreparedMessages>,
    mut prev_count: usize,
    prev_prompt_offset: usize,
    msg_count: usize,
) -> (Arc<PreparedMessages>, &'static str) {
    let messages = app.display_messages();
    // A stale deferred-mermaid base (its background render finished after the
    // base was built) must not be reused verbatim: cut it at the message that
    // owns the first pending placeholder so that message and everything after
    // it re-render and pick up the completed diagram.
    if let Some(stamp) = prev.mermaid_pending_epoch
        && crate::tui::mermaid::deferred_render_epoch() != stamp
    {
        match first_mermaid_pending_message(prev.as_ref()) {
            Some(keep) if !prev.message_boundaries.is_empty() => {
                let prepared = Arc::make_mut(&mut prev);
                truncate_prepared_to_boundary(prepared, keep);
                prepared.mermaid_pending_epoch = None;
                prev_count = prepared.message_boundaries.len();
            }
            Some(_) => {
                // No boundary tracking: cannot cut at the pending message.
                return (Arc::new(prepare_body(app, width, false)), "full");
            }
            None => {
                // Stamp outlived its placeholder (e.g. the pending tail was
                // truncated away); clear it and reuse normally.
                Arc::make_mut(&mut prev).mermaid_pending_epoch = None;
            }
        }
    }
    // The selected base shares this key's width/mode/image signature. Find the
    // longest message prefix whose hashes still match the current transcript.
    let k = matching_prefix_len(prev.as_ref(), messages);
    if k == prev_count && prev_count == msg_count {
        // Exact same messages (the body differs only by something not in the
        // cache key, e.g. a width-independent flag); reuse as-is.
        return (prev, "prefix_exact");
    }

    // Prepend (suffix) reuse: when older compacted history is loaded in, the
    // new transcript is `new head + unchanged old messages`, so the prefix
    // match above collapses (the compacted-history marker at index 0 changes
    // every load) even though almost everything is reusable. Re-rendering the
    // whole transcript per 64-message chunk made "scroll to the start of a
    // long session" O(total transcript) per chunk - the issue #344 hang.
    // Instead, when a message suffix still matches, render only the new head
    // and stitch the prepared suffix below it.
    let base_msgs = prev.message_boundaries.len();
    let s = matching_suffix_len(prev.as_ref(), messages)
        .min(base_msgs.saturating_sub(1))
        .min(msg_count.saturating_sub(1));
    if s > k {
        let drop_msgs = base_msgs - s;
        let head_count = msg_count - s;
        if suffix_reuse_compatible(
            app,
            messages,
            head_count,
            prev.as_ref(),
            drop_msgs,
            prev_prompt_offset,
        ) {
            match prepare_body_prepended(app, width, prev, drop_msgs, head_count) {
                Ok(stitched) => {
                    super::frame_metrics::note_body_incremental_reuse(s);
                    return (stitched, "suffix_reuse");
                }
                Err(returned) => prev = returned,
            }
        }
    }

    // Prefix reuse: if the whole base matches it's a pure append
    // (`k == prev_count`); otherwise the tail diverged (in-place edit,
    // finalize, truncation) and we truncate the base to the matching prefix
    // before re-rendering only the changed tail.
    if k != prev_count {
        truncate_prepared_to_boundary(Arc::make_mut(&mut prev), k);
    }
    super::frame_metrics::note_body_incremental_reuse(k);
    (
        prepare_body_incremental(app, width, prev, k),
        if k == prev_count {
            "incremental"
        } else {
            "prefix_reuse"
        },
    )
}
