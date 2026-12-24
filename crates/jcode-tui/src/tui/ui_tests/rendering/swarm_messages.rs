// Purpose: Check compact rows for direct, channel, assignment, await and file activity swarm messages, including centered mode.
// Invariants: Await rows stay on one line, and tests that change code block centering restore the saved value.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/rendering/swarm_messages.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/swarm_collapse.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_task.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_await.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// ├── external: ratatui [test]
// └── external: unicode-width [test]
use super::*;

#[test]
fn test_render_direct_message_as_compact_agent_row() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::swarm("DM from fox", "Can you take parser tests?");

    let lines = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered.len(), 1);
    assert!(rendered[0].starts_with("DM · 🦊 · "));
    assert!(rendered[0].contains("tok"));
    assert!(!rendered[0].contains("parser tests"));
    assert!(
        rendered
            .iter()
            .all(|line| !line.contains('│') && !line.contains('✉')),
        "direct messages should render without rails or type icons: {:?}",
        rendered
    );
}

#[test]
fn test_render_swarm_message_matches_exact_compact_snapshot() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::swarm("Task · sheep", "Implement compaction asymptotic fixes");

    let lines = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(
        rendered,
        vec!["🐑 Implement compaction asymptotic fixes".to_string()]
    );
}

#[test]
fn test_render_swarm_await_as_compact_rail_free_summary() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::swarm("🐝 Swarm await", "✓ 2/2");

    let lines = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered, vec!["🐝 Swarm await · outcome unknown"]);
    assert!(rendered.iter().all(|line| !line.contains('│')));
}

#[test]
fn test_swarm_await_summary_reports_outcomes_not_just_target_matches() {
    for (statuses, expected) in [
        (
            "✓ fox (completed)\n✓ wolf (completed)",
            "2/2 matched · 2 completed",
        ),
        (
            "✓ fox (failed)\n✓ wolf (stopped)",
            "2/2 matched · 1 failed, 1 stopped",
        ),
        (
            "✓ fox (ready)\n✗ wolf (running)",
            "1/2 matched · 1 ready, 1 running",
        ),
        (
            "✓ fox (unknown)\n✓ wolf (future-status)",
            "0/2 matched · 2 unknown",
        ),
        ("✓ fox", "0/1 matched · 1 unknown"),
        ("", "outcome unknown"),
    ] {
        let report = format!(
            "🐝 **Swarm await finished**\n\nMember statuses:\n{statuses}\n\nRecent outputs:\n✓ transcript (completed)"
        );
        assert_eq!(compact_swarm_await_summary(&report), expected);
    }
    assert_eq!(
        compact_swarm_await_summary("All members done."),
        "outcome unknown"
    );
}

#[test]
fn test_swarm_await_summary_preserves_recovered_wait_counts_and_timeouts() {
    let recovery = "Await incomplete. Recovered 55 swarm wait(s) after restart: 2 completed, 53 timed out. Missing workers are not confirmed complete.";
    for (members, expected) in [
        (
            "",
            "recovered 55 waits · 2 completed, 53 timed out · member outcome unknown",
        ),
        (
            "\n\nMember statuses:\n✗ fox (unknown)\n✗ wolf (unknown)",
            "recovered 55 waits · 2 completed, 53 timed out · 0/2 matched · 2 unknown",
        ),
        (
            "\n\nMember statuses:\n✓ fox (completed)",
            "recovered 55 waits · 2 completed, 53 timed out · 1/1 matched · 1 completed",
        ),
    ] {
        let report = format!("🐝 **Swarm await finished**\n\n{recovery}{members}");
        assert_eq!(compact_swarm_await_summary(&report), expected);
    }
    assert_eq!(
        compact_swarm_await_summary(
            "All members done. Recovered 3 swarm wait(s) after restart: 3 completed, 0 timed out."
        ),
        "recovered 3 waits · 3 completed, 0 timed out · member outcome unknown"
    );
    assert_eq!(
        compact_swarm_await_summary(
            "Await incomplete. Timed out. Still waiting on: fox\n\nMember statuses:\n✗ fox (unknown)"
        ),
        "timed out · 0/1 matched · 1 unknown"
    );
    assert_eq!(
        compact_swarm_await_summary("Await incomplete. Timed out. Still waiting on: fox"),
        "timed out · member outcome unknown"
    );
    assert_eq!(
        compact_swarm_await_summary(
            "All members done.\n\nRecent outputs:\nTimed out. Recovered 55 swarm wait(s) after restart: 0 completed, 55 timed out."
        ),
        "outcome unknown"
    );
}

#[test]
fn test_swarm_await_row_is_single_line_and_display_width_safe() {
    crate::tui::markdown::set_center_code_blocks(false);
    for content in [
        "3/3 matched · 3 unknown",
        "recovered 55 waits · 2 completed, 53 timed out · 0/2 matched · 2 unknown",
        "✓ 3/3",
        "finished",
        "1/1 matched\n界界界 completed",
    ] {
        let msg = DisplayMessage::swarm("🐝 Swarm await", content);
        for width in [0, 1, 2, 3, 8, 16, 24, 40, 80] {
            let lines = render_swarm_message(&msg, width, crate::config::DiffDisplayMode::Off);
            assert_eq!(lines.len(), usize::from(width > 0));
            for line in lines {
                let text = extract_line_text(&line);
                assert!(!text.contains('\n'));
                assert!(
                    unicode_width::UnicodeWidthStr::width(text.as_str()) <= width as usize,
                    "{width}: {text}"
                );
            }
        }
    }
}

#[test]
fn test_render_swarm_await_wake_message_as_compact_rail_free_summary() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::background_task(
        "🐝 **Swarm await finished**\n\nAll members done. All 1 members are done: sabertooth\n\nMember statuses:\n  ✓ sabertooth (completed)\n\nRecent outputs:\n\n--- sabertooth (completed) ---\nAwait UI demo complete."
            .to_string(),
    );

    let lines = render_background_task_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered, vec!["🐝 Swarm await · 1/1 matched · 1 completed"]);
    assert!(rendered.iter().all(|line| !line.contains('│')));
    assert!(!rendered.join("\n").contains("sabertooth"));
}

#[test]
fn test_render_swarm_await_applies_semantic_span_styles() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::swarm(
        "🐝 Swarm await",
        "timed out · 0/2 matched · 1 failed, 1 completed",
    );

    let lines = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    assert_eq!(lines.len(), 1);
    let spans = &lines[0].spans;

    let find_fg = |text: &str| {
        spans
            .iter()
            .find(|span| span.content.as_ref() == text)
            .and_then(|span| span.style.fg)
    };
    assert_eq!(find_fg("Swarm await"), Some(rgb(145, 155, 175)));
    assert_eq!(find_fg(" · "), Some(dim_color()));
    assert_eq!(find_fg(", "), Some(dim_color()));
    assert_eq!(find_fg("timed out"), Some(rgb(225, 180, 80)));
    assert_eq!(find_fg("0/2 matched"), Some(rgb(155, 165, 180)));
    assert_eq!(find_fg("1 failed"), Some(rgb(225, 105, 105)));
    assert_eq!(find_fg("1 completed"), Some(rgb(105, 205, 165)));
}

#[test]
fn test_render_swarm_message_trims_extra_newlines() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::swarm("Broadcast · coordinator", "\n\nPlan updated\n\n");

    let lines = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered, vec!["💫 📣 Plan updated"]);
    assert!(rendered.iter().all(|line| !line.contains('│')));
}

#[test]
fn test_render_channel_and_shared_context_as_compact_agent_rows() {
    crate::tui::markdown::set_center_code_blocks(false);

    let channel = DisplayMessage::swarm("#dev · fox", "Can someone review this?");
    let context = DisplayMessage::swarm("Shared context · fox", "branch = feature/auth");

    let channel_lines = render_swarm_message(&channel, 80, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>();
    let context_lines = render_swarm_message(&context, 80, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>();

    assert_eq!(channel_lines, vec!["🦊 #dev · Can someone review this?"]);
    assert_eq!(context_lines, vec!["🦊 🧠 branch · feature/auth"]);
}

#[test]
fn test_render_file_activity_as_collapsible_compact_row() {
    crate::tui::markdown::set_center_code_blocks(false);
    let content = jcode_tui_messages::encode_collapsible_swarm_content(
        "src/auth.rs · modified",
        "```text\n-old\n+new\n```",
    );
    let msg = DisplayMessage::swarm("File activity · fox", content);

    let rendered = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>();

    assert_eq!(rendered, vec!["🦊 ✎ src/auth.rs · modified  ▸ diff"]);
    assert!(rendered.iter().all(|line| !line.contains('│')));
}

#[test]
fn test_render_file_conflict_places_warning_before_agent() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::swarm("File conflict · fox", "src/auth.rs · concurrent edits");

    let rendered = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>();

    assert_eq!(rendered, vec!["⚠ 🦊 src/auth.rs · concurrent edits"]);
}

#[test]
fn test_render_swarm_message_uses_agent_emoji_for_assignments() {
    crate::tui::markdown::set_center_code_blocks(false);
    let msg = DisplayMessage::swarm("Task · sheep", "Implement compaction asymptotic fixes");

    let lines = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered, vec!["🐑 Implement compaction asymptotic fixes"]);
}

#[test]
fn test_render_swarm_message_centered_mode_left_aligns_with_shared_padding() {
    let saved = crate::tui::markdown::center_code_blocks();
    crate::tui::markdown::set_center_code_blocks(true);

    let msg = DisplayMessage::swarm("Plan · sheep", "4 items · v1");
    let lines = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert_eq!(rendered.len(), 1, "expected one compact plan row");

    let header_pad = rendered[0].chars().take_while(|c| *c == ' ').count();
    assert!(
        header_pad > 0,
        "centered swarm header should be padded: {rendered:?}"
    );
    assert_eq!(rendered[0].trim_start(), "🐝 Plan · 4 items · v1");
    assert!(!rendered[0].contains('│'));
    for line in &lines {
        assert_eq!(
            line.alignment,
            Some(ratatui::layout::Alignment::Left),
            "centered swarm lines should be left-aligned after padding"
        );
    }

    crate::tui::markdown::set_center_code_blocks(saved);
}

#[test]
fn test_render_swarm_message_centered_mode_keeps_task_icon_and_padding() {
    let saved = crate::tui::markdown::center_code_blocks();
    crate::tui::markdown::set_center_code_blocks(true);

    let msg = DisplayMessage::swarm("Task · sheep", "Implement compaction asymptotic fixes");
    let lines = render_swarm_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();

    assert!(
        rendered[0].starts_with(' '),
        "centered task header should be padded: {rendered:?}"
    );
    assert_eq!(
        rendered[0].trim_start(),
        "🐑 Implement compaction asymptotic fixes"
    );

    crate::tui::markdown::set_center_code_blocks(saved);
}

#[test]
fn test_render_swarm_message_centered_mode_keeps_file_activity_preview_centered_when_diff_wraps() {
    let saved = crate::tui::markdown::center_code_blocks();
    crate::tui::markdown::set_center_code_blocks(true);

    let msg = DisplayMessage::swarm(
        "File activity · rose",
        "`…/jcode/src/server/comm_sync.rs`

Modified via apply_patch

```text
331-             persist_swarm_state_for(&swarm_id, swarm_state.clone()).await;
331+             persist_swarm_state_for(&swarm_id, swarm_state).await;
```",
    );

    let lines = render_swarm_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let collapsed: Vec<String> = lines.iter().map(extract_line_text).collect();
    assert_eq!(
        collapsed.len(),
        1,
        "plain multi-line swarm content must render as one row by default: {collapsed:?}"
    );
    assert!(
        !collapsed[0].contains("persist_swarm_state_for"),
        "collapsed row must not dump the diff: {collapsed:?}"
    );

    let expanded_content = jcode_tui_messages::toggle_collapsible_swarm_content(
        &jcode_tui_messages::collapse_long_swarm_content(&msg.content),
    )
    .expect("toggle");
    let msg = DisplayMessage::swarm("File activity · rose", expanded_content);
    let lines = render_swarm_message(&msg, 120, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();
    let first_pad = rendered[0].chars().take_while(|c| *c == ' ').count();
    assert!(
        first_pad >= 8,
        "centered file activity notification should preserve a visible left gutter: {rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .all(|line| line.is_empty() || line.starts_with(&" ".repeat(first_pad))),
        "wrapped file activity preview should keep one shared left pad: {rendered:?}"
    );
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("persist_swarm_state_for")),
        "expected diff preview to remain visible after wrapping: {rendered:?}"
    );

    crate::tui::markdown::set_center_code_blocks(saved);
}

#[test]
fn swarm_await_timeout_with_active_workers_shows_still_working() {
    let msg = "🐝 **Swarm await finished**\n\nTimed out. Still waiting on: fox (running)\n\nMember statuses:\n  ✓ owl (ready)\n  ✗ fox (running)";
    assert_eq!(
        compact_swarm_await_summary(msg),
        "still working: fox running · 1/2 matched · 1 ready, 1 running"
    );
    let dead = "🐝 **Swarm await finished**\n\nTimed out.\n\nMember statuses:\n  ✓ owl (ready)\n  ✗ fox (unknown)";
    assert!(compact_swarm_await_summary(dead).starts_with("timed out"));
}
