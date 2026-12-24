// Purpose: Check that extending a prepared body rerenders a stale Mermaid tail, reuses a unique allocation and keeps prompt numbers.
// Invariants: Extending a prepared body gives the same prompt numbers and lines as preparing it from scratch.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/basic/body_cache/incremental_prepare.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_cached.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_incremental.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// └── external: ratatui [test]
/// Regression: a deferred mermaid render completing does not change the
/// transcript (`messages_version` stays put), so the staleness must be carried
/// by the prepared body itself. A base whose pending placeholder became stale
/// (epoch advanced) must be cut at the owning message and re-rendered, not
/// reused verbatim, or the placeholder sticks on screen forever.
#[test]
fn test_build_body_from_base_rerenders_stale_mermaid_pending_tail() {
    let width = 80;
    let state = TestState {
        display_messages: vec![
            DisplayMessage::user("draw me a diagram"),
            DisplayMessage::assistant("Sure!"),
        ],
        messages_version: 1,
        ..Default::default()
    };

    let mut base = super::prepare::prepare_body(&state, width, false);
    assert!(
        base.mermaid_pending_epoch.is_none(),
        "plain text body must not carry a pending stamp"
    );

    // Simulate a body whose assistant message baked in the deferred
    // placeholder at epoch E, where the live epoch has since moved past E.
    let placeholder_line_idx = base.message_boundaries[0].wrapped_len;
    base.wrapped_lines.insert(
        placeholder_line_idx,
        Line::from(markdown::MERMAID_PENDING_PLACEHOLDER_TEXT),
    );
    Arc::make_mut(&mut base.wrapped_plain_lines).insert(
        placeholder_line_idx,
        markdown::MERMAID_PENDING_PLACEHOLDER_TEXT.to_string(),
    );
    Arc::make_mut(&mut base.wrapped_copy_offsets).insert(placeholder_line_idx, 0);
    Arc::make_mut(&mut base.wrapped_line_map).insert(
        placeholder_line_idx,
        WrappedLineMap {
            raw_line: 0,
            start_col: 0,
            end_col: 0,
        },
    );
    for boundary in &mut base.message_boundaries[1..] {
        boundary.wrapped_len += 1;
    }
    let live_epoch = crate::tui::mermaid::deferred_render_epoch();
    base.mermaid_pending_epoch = Some(live_epoch.wrapping_sub(1));

    let (rebuilt, path) = super::prepare::build_body_from_base(
        &state,
        width,
        Arc::new(base),
        state.display_messages.len(),
        0,
        state.display_messages.len(),
    );

    assert!(
        !rebuilt
            .wrapped_lines
            .iter()
            .any(markdown::line_is_mermaid_pending_placeholder),
        "stale pending placeholder must be re-rendered away (path: {path})"
    );
    assert!(
        rebuilt.mermaid_pending_epoch.is_none()
            || rebuilt.mermaid_pending_epoch == Some(crate::tui::mermaid::deferred_render_epoch()),
        "rebuilt body must not keep a stale pending stamp"
    );
}

/// A base with a *current* pending stamp (epoch unchanged: the background
/// render is still running) is still reusable as-is; rebuilding early would
/// just churn frames without new information.
#[test]
fn test_build_body_from_base_keeps_current_mermaid_pending_base() {
    let width = 80;
    let state = TestState {
        display_messages: vec![
            DisplayMessage::user("draw me a diagram"),
            DisplayMessage::assistant("Sure!"),
        ],
        messages_version: 1,
        ..Default::default()
    };

    let mut base = super::prepare::prepare_body(&state, width, false);
    base.mermaid_pending_epoch = Some(crate::tui::mermaid::deferred_render_epoch());
    let base = Arc::new(base);
    let base_ptr = Arc::as_ptr(&base) as usize;

    let (rebuilt, path) = super::prepare::build_body_from_base(
        &state,
        width,
        base,
        state.display_messages.len(),
        0,
        state.display_messages.len(),
    );

    assert_eq!(
        Arc::as_ptr(&rebuilt) as usize,
        base_ptr,
        "current-epoch pending base should be reused exactly (path: {path})"
    );
}

#[test]
fn test_prepare_body_swarm_await_wake_is_not_a_numbered_prompt() {
    let report = "🐝 **Swarm await finished**\n\nAll members done.\n\nMember statuses:\n  ✓ jaguar (ready)\n\nRecent outputs:\n\n--- jaguar (ready) ---\n[Tool: bash · Inspect graph rules]\nworker transcript";
    let base_state = TestState {
        display_messages: vec![DisplayMessage::user("first prompt")],
        messages_version: 1,
        ..Default::default()
    };
    let state = TestState {
        display_messages: vec![
            DisplayMessage::user("first prompt"),
            DisplayMessage::user(report),
            DisplayMessage::user("second prompt"),
        ],
        messages_version: 2,
        ..Default::default()
    };
    for width in [24, 80, 140] {
        let base = Arc::new(super::prepare::prepare_body(&base_state, width, false));
        let incremental = super::prepare::prepare_body_incremental(&state, width, base, 1);
        let full = super::prepare::prepare_body(&state, width, false);
        for prepared in [&*incremental, &full] {
            let text = prepared
                .wrapped_lines
                .iter()
                .map(extract_line_text)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(!text.contains("🐝 Swarm await"), "{text}");
            assert!(text.contains("1› first prompt"), "{text}");
            assert!(text.contains("2› second prompt"), "{text}");
            assert!(!text.contains("worker transcript"), "{text}");
            assert!(!text.contains("Swarm await finished"), "{text}");
            assert_eq!(prepared.user_prompt_texts.len(), 2);
        }
    }
}

#[test]
fn test_prepare_body_incremental_reuses_unique_prepared_arc() {
    let width = 80;
    let base_state = TestState {
        display_messages: vec![
            DisplayMessage::user("first prompt"),
            DisplayMessage::assistant("initial answer"),
        ],
        messages_version: 1,
        ..Default::default()
    };
    let grown_state = TestState {
        display_messages: vec![
            DisplayMessage::user("first prompt"),
            DisplayMessage::assistant("initial answer"),
            DisplayMessage::user("second prompt"),
            DisplayMessage::assistant("follow-up answer"),
        ],
        messages_version: 2,
        ..Default::default()
    };

    let prepared = Arc::new(super::prepare::prepare_body(&base_state, width, false));
    let base_ptr = Arc::as_ptr(&prepared) as usize;
    let incremented = super::prepare::prepare_body_incremental(&grown_state, width, prepared, 2);

    assert_eq!(Arc::as_ptr(&incremented) as usize, base_ptr);
    assert!(
        incremented.wrapped_lines.len() >= 4,
        "expected incremental prep to append new wrapped content"
    );
}

#[test]
fn test_prepare_body_incremental_applies_compaction_prompt_offset() {
    // When earlier prompts have been hidden by compaction, the prompt number
    // gutter must include the hidden-prompt offset on BOTH the full-rebuild
    // path (prepare_body) and the incremental fast path (prepare_body_incremental).
    // Regression test: previously the incremental path forgot the offset, so
    // newly appended prompts were rendered with small local numbers while the
    // rest of the transcript kept the offset-adjusted numbers.
    let width = 80;
    let hidden = 70usize;

    let base_state = TestState {
        display_messages: vec![
            DisplayMessage::user("first prompt"),
            DisplayMessage::assistant("initial answer"),
        ],
        messages_version: 1,
        compacted_hidden_user_prompts: hidden,
        ..Default::default()
    };
    let grown_state = TestState {
        display_messages: vec![
            DisplayMessage::user("first prompt"),
            DisplayMessage::assistant("initial answer"),
            DisplayMessage::user("second prompt"),
            DisplayMessage::assistant("follow-up answer"),
        ],
        messages_version: 2,
        compacted_hidden_user_prompts: hidden,
        ..Default::default()
    };

    let prepared = Arc::new(super::prepare::prepare_body(&base_state, width, false));
    let incremented = super::prepare::prepare_body_incremental(&grown_state, width, prepared, 2);
    let full = super::prepare::prepare_body(&grown_state, width, false);

    let prompt_number_for = |prep: &PreparedMessages, content: &str| -> Option<usize> {
        for line in &prep.wrapped_lines {
            let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
            if let Some((prefix, rest)) = text.split_once("› ")
                && rest.starts_with(content)
            {
                return prefix.trim().parse::<usize>().ok();
            }
        }
        None
    };

    // first prompt is hidden+1, second prompt is hidden+2 on the full path.
    assert_eq!(prompt_number_for(&full, "first prompt"), Some(hidden + 1));
    assert_eq!(prompt_number_for(&full, "second prompt"), Some(hidden + 2));

    // The incremental path must agree with the full rebuild for the appended prompt.
    assert_eq!(
        prompt_number_for(&incremented, "second prompt"),
        Some(hidden + 2),
        "incremental prep must apply the compaction prompt offset"
    );
}
