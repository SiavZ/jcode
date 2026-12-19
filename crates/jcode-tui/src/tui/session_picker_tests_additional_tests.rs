// Purpose: Check clipboard identifiers and feedback, cloud filtering and independent preview alignment.
// Invariants: Copy the highlighted resume identity, leave search editing intact and restore Markdown context.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_tests_additional_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: chrono [test]
// ├── external: crossterm [test]
// └── external: ratatui [test]
use super::*;

/// Copy the highlighted session without changing selection and report failures.
#[test]
fn copy_session_identifier_reports_success_and_failure() {
    let session = make_session("session_alpha", "alpha", false, SessionStatus::Closed);
    let mut picker = SessionPicker::new(vec![session]);
    let mut copied = String::new();
    picker.copy_selected_session_with(|id| {
        copied = id.to_owned();
        true
    });
    assert_eq!(copied, "session_alpha");
    assert_eq!(picker.copy_notice, Some("Session ID copied"));
    assert_eq!(picker.selected_session().unwrap().id, "session_alpha");
    picker.copy_selected_session_with(|_| false);
    assert_eq!(picker.copy_notice, Some("Could not copy to clipboard"));
}

/// Copy the actual external identifier and label Pi's path accurately.
#[test]
fn copy_external_session_uses_resume_target() {
    let mut session = make_session("internal-id", "external", false, SessionStatus::Closed);
    session.resume_target = ResumeTarget::PiSession {
        session_path: "pi/session.jsonl".into(),
    };
    let mut picker = SessionPicker::new(vec![session]);
    picker.copy_selected_session_with(|id| {
        assert_eq!(id, "pi/session.jsonl");
        true
    });
    assert_eq!(picker.copy_notice, Some("Session path copied"));
}

/// Search still accepts y as text and the copy action handles an empty list.
#[test]
fn copy_shortcut_does_not_interfere_with_search_or_empty_picker() {
    let mut picker = SessionPicker::new(Vec::new());
    picker
        .handle_overlay_key(KeyCode::Char('y'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(picker.copy_notice, Some("No session selected"));
    picker
        .handle_overlay_key(KeyCode::Char('/'), KeyModifiers::empty())
        .unwrap();
    picker
        .handle_overlay_key(KeyCode::Char('y'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(picker.search_query, "y");
    assert_eq!(picker.copy_notice, None);
}

/// The picker shortcut invokes the shared clipboard implementation.
#[test]
fn copy_shortcut_copies_highlighted_session() {
    let _lock = crate::tui::ui::render_state_test_lock();
    let mut picker = SessionPicker::new(vec![make_session(
        "session_alpha",
        "alpha",
        false,
        SessionStatus::Closed,
    )]);
    picker
        .handle_overlay_key(KeyCode::Char('y'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(picker.copy_notice, Some("Session ID copied"));
}

/// The picker advertises the shortcut and shows the result in its footer.
#[test]
fn copy_shortcut_and_result_are_visible() {
    let _lock = crate::tui::ui::render_state_test_lock();
    let mut picker = SessionPicker::new(vec![make_session(
        "session_alpha",
        "alpha",
        false,
        SessionStatus::Closed,
    )]);
    // Exercise the full footer independently of the resume canvas, whose
    // bounded 52-cell card intentionally truncates lower-priority shortcuts.
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    terminal
        .draw(|frame| picker.render_session_list(frame, frame.area()))
        .unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(
        text.contains("y copy ID"),
        "footer missing copy shortcut: {text}"
    );
    picker
        .handle_overlay_key(KeyCode::Char('y'), KeyModifiers::empty())
        .unwrap();
    terminal.draw(|frame| picker.render(frame)).unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("Session ID copied"));
}

#[test]
fn cloud_filter_supports_flat_sessions_and_debug_visibility() {
    let local = make_session("local", "local", false, SessionStatus::Closed);
    let mut cloud = make_session("cloud", "cloud", false, SessionStatus::Closed);
    cloud.server_icon = Some("☁".into());
    let mut debug_cloud = cloud.clone();
    debug_cloud.id = "debug_cloud".into();
    debug_cloud.is_debug = true;
    let mut picker = SessionPicker::new(vec![local, cloud, debug_cloud]);
    picker.filter_mode = SessionFilterMode::Cloud;
    picker.rebuild_items();
    assert_eq!(picker.visible_sessions.len(), 1);
    assert_eq!(picker.selected_session().unwrap().id, "cloud");
    assert_eq!(picker.hidden_test_count, 1);
    picker.toggle_test_sessions();
    assert_eq!(picker.visible_sessions.len(), 2);
    assert_eq!(picker.hidden_test_count, 0);
    picker.cycle_filter_mode_backwards();
    assert_eq!(picker.filter_mode, SessionFilterMode::All);
    picker.cycle_filter_mode();
    assert_eq!(picker.filter_mode, SessionFilterMode::Cloud);
}

#[test]
fn cloud_history_mixes_with_local_and_preserves_real_servers_and_saved_boost() {
    let now = Utc::now();
    let mut local = make_session("local", "local", false, SessionStatus::Closed);
    local.last_message_time = now;
    let mut cloud = make_session("cloud", "cloud", false, SessionStatus::Closed);
    cloud.server_name = Some("cloud: host".into());
    cloud.server_icon = Some("☁".into());
    cloud.last_message_time = now - ChronoDuration::minutes(2);
    let mut old_local = local.clone();
    old_local.id = "old_local".into();
    old_local.last_message_time = now - ChronoDuration::minutes(3);
    let mut saved_cloud = cloud.clone();
    saved_cloud.id = "saved_cloud".into();
    saved_cloud.saved = true;
    let cloud_group = ServerGroup {
        name: "cloud: host".into(),
        icon: "☁".into(),
        version: String::new(),
        git_hash: String::new(),
        is_running: false,
        sessions: vec![cloud, saved_cloud],
    };
    let mut picker = SessionPicker::new_grouped(vec![cloud_group], vec![old_local, local]);
    let ids = |picker: &SessionPicker| {
        picker
            .visible_session_iter()
            .map(|session| session.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&picker), ["saved_cloud", "local", "cloud", "old_local"]);
    assert!(matches!(
        picker.items[0],
        PickerItem::SavedHeader { session_count: 1 }
    ));
    assert!(!picker.items.iter().any(|item| matches!(
        item,
        PickerItem::ServerHeader { .. } | PickerItem::OrphanHeader { .. }
    )));

    let real = make_session("real", "real", false, SessionStatus::Closed);
    picker.all_server_groups.push(ServerGroup {
        name: "real server".into(),
        icon: "🛰".into(),
        version: "1".into(),
        git_hash: String::new(),
        is_running: true,
        sessions: vec![real],
    });
    picker.rebuild_items();
    assert_eq!(
        ids(&picker),
        ["saved_cloud", "real", "local", "cloud", "old_local"]
    );
    assert!(picker.items.iter().any(|item| matches!(item, PickerItem::ServerHeader { name, session_count: 1, .. } if name == "real server")));
    picker.filter_mode = SessionFilterMode::Cloud;
    picker.rebuild_items();
    assert_eq!(ids(&picker), ["cloud", "saved_cloud"]);
    assert!(
        picker
            .items
            .iter()
            .all(|item| matches!(item, PickerItem::Session))
    );
    picker.search_query = "local".into();
    picker.rebuild_items();
    wait_for_picker_search(&mut picker);
    assert!(picker.visible_sessions.is_empty());
}

#[test]
fn test_preview_is_left_aligned_independently_of_chat_markdown_context() {
    let _env_lock = crate::storage::lock_test_env();
    // The preview header shows the unseen changelog, which other tests override.
    let _render_lock = crate::tui::ui::render_state_test_lock();
    for width in [60, 100] {
        let mut reference = None;
        for centered in [false, true] {
            markdown::with_center_code_blocks(centered, || {
                let mut session =
                    make_session("alignment", "alignment", false, SessionStatus::Closed);
                session.messages_preview[1].content =
                    "world\n\n- list item\n\n```text\ncode sample\n```".to_string();
                session.messages_preview[1].tool_calls = vec!["read".to_string()];
                let mut picker = SessionPicker::new(vec![session]);
                picker.auto_scroll_preview = false;
                let backend = ratatui::backend::TestBackend::new(width, 40);
                let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");
                // Exercise both the initial render and a cached redraw.
                for _ in 0..2 {
                    terminal
                        .draw(|frame| picker.render_preview(frame, frame.area()))
                        .expect("render preview");
                    assert_eq!(markdown::center_code_blocks(), centered);
                    let buffer = terminal.backend().buffer();
                    let rows: Vec<String> = (1..39)
                        .map(|y| (1..width - 1).map(|x| buffer[(x, y)].symbol()).collect())
                        .collect();
                    for text in ["1› hello", "world"] {
                        let row = rows.iter().find(|row| row.contains(text)).expect(text);
                        assert!(
                            row.starts_with(&format!(" {text}")),
                            "preview must use the live one-cell gutter: {row:?}"
                        );
                    }
                    assert!(
                        rows.iter().all(|row| !row.contains("tool:")),
                        "preview must not show a tool-name summary line: {rows:?}"
                    );
                    for text in ["list item", "code sample"] {
                        let row = rows.iter().find(|row| row.contains(text)).expect(text);
                        assert!(
                            row.chars().take_while(|c| *c == ' ').count() <= 2,
                            "structured content must not inherit centering padding: {row:?}"
                        );
                    }
                    if let Some(reference) = &reference {
                        assert_eq!(&rows, reference, "chat centering must not affect preview");
                    } else {
                        reference = Some(rows);
                    }
                }
            });
        }
    }
}
