// Purpose: Render collapsible swarm text, the command palette and expanded prompt history.
// Invariants: Toggle the intended badge and avoid shifting transcript rows when opening the palette.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_03/transcript_overlays.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench_scroll_content.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── external: crossterm [test]
// └── external: ratatui [test]
use super::*;

/// End-to-end: a swarm notification carrying a sender-provided tldr renders
/// collapsed (shared token row + `⊞` badge, body hidden) through a REAL draw,
/// and a left click on the badge expands it in place (body visible, `⊟`
/// badge). Exercises the full path: collapsible encoding -> body render ->
/// live copy-viewport snapshot -> `swarm_expand_target_from_screen` ->
/// `toggle_swarm_message_expand`.
#[test]
fn test_click_on_swarm_expand_badge_toggles_tldr_collapse() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();

    let body = "The flaky test was caused by a race in the setup helper. \
                I rewrote it to use a barrier and verified 200 consecutive runs pass.";
    let content =
        jcode_tui_messages::encode_collapsible_swarm_content("fixed the flaky test", body);
    app.display_messages = vec![
        DisplayMessage::user("hi"),
        DisplayMessage::swarm("DM from sheep", content),
    ];
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(90, 30);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");

    let collapsed = render_and_snap(&app, &mut terminal);
    assert!(
        collapsed.contains("tok") && !collapsed.contains("fixed the flaky test"),
        "collapsed DM must show only token usage:\n{collapsed}"
    );
    assert!(
        collapsed.contains("⊞"),
        "collapsed card must show the expand badge:\n{collapsed}"
    );
    assert!(
        !collapsed.contains("race in the setup helper"),
        "collapsed card must hide the body:\n{collapsed}"
    );

    // Locate the badge in the real frame buffer and click its first cell.
    let buf = terminal.backend().buffer();
    let area = *buf.area();
    let mut badge: Option<(u16, u16)> = None;
    'rows: for row in 0..area.height {
        let mut line = String::new();
        for col in 0..area.width {
            line.push_str(buf[(col, row)].symbol());
        }
        if let Some(byte) = line.find("⊞") {
            let col = line[..byte].chars().count() as u16;
            badge = Some((col, row));
            break 'rows;
        }
    }
    let (badge_col, badge_row) = badge.expect("expand badge must be visible in the frame");

    let click = |app: &mut App, col: u16, row: u16| {
        app.handle_mouse_event(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::empty(),
        });
        app.handle_mouse_event(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: col,
            row,
            modifiers: KeyModifiers::empty(),
        });
    };

    // Neither the token text nor the blank space after the badge is a button.
    for col in [badge_col - 6, badge_col + 1] {
        click(&mut app, col, badge_row);
        assert!(
            jcode_tui_messages::parse_collapsible_swarm_content(&app.display_messages[1].content)
                .is_some_and(|parsed| !parsed.expanded),
            "click at {col} outside the badge at {badge_col} must not expand the card"
        );
    }

    click(&mut app, badge_col, badge_row);
    let parsed =
        jcode_tui_messages::parse_collapsible_swarm_content(&app.display_messages[1].content)
            .expect("content stays collapsible after toggle");
    assert!(parsed.expanded, "badge click must expand the card");
    assert_eq!(
        app.status_notice(),
        Some("Swarm message expanded".to_string())
    );

    let expanded = render_and_snap(&app, &mut terminal);
    assert!(
        expanded.contains("race in the setup helper"),
        "expanded card must show the body:\n{expanded}"
    );
    assert!(
        expanded.contains("⊟"),
        "expanded card must show the collapse badge:\n{expanded}"
    );

    // Click the collapse badge to fold it back down.
    let buf = terminal.backend().buffer();
    let area = *buf.area();
    let mut collapse_badge: Option<(u16, u16)> = None;
    'rows2: for row in 0..area.height {
        let mut line = String::new();
        for col in 0..area.width {
            line.push_str(buf[(col, row)].symbol());
        }
        if let Some(byte) = line.find("⊟") {
            let col = line[..byte].chars().count() as u16;
            collapse_badge = Some((col, row));
            break 'rows2;
        }
    }
    let (collapse_col, collapse_row) =
        collapse_badge.expect("collapse badge must be visible in the frame");
    click(&mut app, collapse_col + 1, collapse_row);
    assert!(
        jcode_tui_messages::parse_collapsible_swarm_content(&app.display_messages[1].content)
            .is_some_and(|parsed| parsed.expanded),
        "click right of the badge must not collapse the card"
    );
    click(&mut app, collapse_col, collapse_row);
    assert!(
        jcode_tui_messages::parse_collapsible_swarm_content(&app.display_messages[1].content)
            .is_some_and(|parsed| !parsed.expanded),
        "collapse badge click must fold the card back down"
    );
}

/// Opening the slash-command palette must not move anything already on
/// screen: the palette renders as an overlay (over blank rows, the pinned
/// footer, or the transcript tail), never by reserving layout height.
/// Regression for the "/ makes the whole screen jump 8 rows" report.
#[test]
fn command_palette_open_does_not_move_existing_rows() {
    let _render_lock = scroll_render_test_lock();

    // Case 1: mostly-empty session (packed layout, free space below input).
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 0, 4);
    let before = render_and_snap(&app, &mut terminal);
    app.input = "/".to_string();
    app.cursor_pos = 1;
    let after = render_and_snap(&app, &mut terminal);
    let before_rows: Vec<&str> = before.lines().collect();
    let after_rows: Vec<&str> = after.lines().collect();
    // No row may relocate: any before-row content still visible after opening
    // the palette must be at the exact same y. In-place content changes (the
    // input row gaining "/", the idle footer hint shortening, palette rows
    // covering blank space) are fine; vertical motion is the regression.
    for (y, row) in before_rows.iter().enumerate() {
        if row.trim().is_empty() {
            continue;
        }
        if after_rows.get(y).copied() == Some(*row) {
            continue;
        }
        if let Some(new_y) = after_rows.iter().position(|now| now == row) {
            panic!(
                "row moved from y={y} to y={new_y} when opening the palette:\n{row:?}\n\nbefore:\n{before}\nafter:\n{after}"
            );
        }
    }
    let palette_rows = after_rows
        .iter()
        .filter(|row| {
            let t = row.trim_start();
            t.starts_with('/') && t.contains("  ")
        })
        .count();
    assert!(
        palette_rows >= 2,
        "palette should be visible as overlay rows:\n{after}"
    );

    // Case 2: overflowing transcript (scrolling layout). The transcript must
    // not shift up: the messages area keeps its height and the palette covers
    // the bottom rows instead.
    let (mut app, mut terminal) = create_scroll_test_app(100, 30, 0, 60);
    let before = render_and_snap(&app, &mut terminal);
    app.input = "/".to_string();
    app.cursor_pos = 1;
    let after = render_and_snap(&app, &mut terminal);
    let before_rows: Vec<&str> = before.lines().collect();
    let after_rows: Vec<&str> = after.lines().collect();
    // Sample transcript rows near the top of the viewport: they must be at the
    // exact same y after opening the palette.
    let mut checked = 0;
    for (y, row) in before_rows.iter().enumerate().take(10) {
        if row.trim().is_empty() {
            continue;
        }
        let now = after_rows.get(y).copied().unwrap_or("");
        assert_eq!(
            now, *row,
            "transcript row {y} moved when opening the palette on a full screen"
        );
        checked += 1;
    }
    assert!(
        checked >= 3,
        "expected transcript rows to sample:\n{before}"
    );
}

#[test]
fn test_alt_e_expands_prompt_preview_to_multiple_prompts() {
    use crossterm::event::{KeyCode, KeyModifiers};
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    let mut msgs = Vec::new();
    for i in 1..=4 {
        msgs.push(DisplayMessage {
            role: "user".to_string(),
            content: format!("question number {i}"),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        msgs.push(DisplayMessage {
            role: "assistant".to_string(),
            content: App::build_scroll_test_content(0, 12, None),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
    }
    app.display_messages = msgs;
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(60, 12);
    let mut terminal = ratatui::Terminal::new(backend).expect("terminal");
    let before = render_and_snap(&app, &mut terminal);
    assert!(!before.contains("question number 2"), "{before}");

    app.handle_key(KeyCode::Char('e'), KeyModifiers::ALT)
        .unwrap();
    let after = render_and_snap(&app, &mut terminal);
    app.handle_key(KeyCode::Char('e'), KeyModifiers::ALT)
        .unwrap();
    assert!(after.contains("question number 2"), "{after}");
    assert!(after.contains("question number 3"), "{after}");
}
