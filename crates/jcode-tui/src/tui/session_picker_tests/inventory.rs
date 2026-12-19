// Purpose: Test spawned-session visibility, loading frames, cloud targets, compact titles and recent session discovery.
// Invariants: Skip empty or system-only snapshots while retaining visible journal turns and deterministic recency ties.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn resume_hides_spawned_sessions_by_default_and_toggle_shows_parent_label() {
    let mut parent = make_session("main-thread-123456", "main", false, SessionStatus::Closed);
    parent.title = "Main thread title".to_string();
    let mut child = make_session("child", "agent", false, SessionStatus::Closed);
    child.parent_id = Some(parent.id.clone());

    let mut picker = SessionPicker::new(vec![parent, child]);
    assert_eq!(picker.visible_session_iter().count(), 1);
    assert!(picker.find_item_index_for_session_id("child").is_none());

    assert!(matches!(
        picker
            .handle_overlay_key(KeyCode::Char('a'), KeyModifiers::NONE)
            .unwrap(),
        OverlayAction::Continue
    ));
    assert_eq!(picker.visible_session_iter().count(), 2);
    let child = picker
        .visible_session_iter()
        .find(|session| session.id == "child")
        .expect("spawned session is visible after toggle");
    let rendered = picker.render_session_item_lines(child, false);
    assert!(
        rendered
            .iter()
            .any(|line| line_text(line).contains("↳ from Main thread title"))
    );

    picker
        .apply_session_list_update(SessionListUpdate::Fresh(Ok((
            Vec::new(),
            vec![
                make_session("main-thread-123456", "main", false, SessionStatus::Closed),
                {
                    let mut child = make_session("child", "agent", false, SessionStatus::Closed);
                    child.parent_id = Some("main-thread-123456".to_string());
                    child
                },
            ],
        ))))
        .expect("fresh list");
    assert_eq!(picker.visible_session_iter().count(), 2);
    let reopened = SessionPicker::new(vec![
        make_session("main-thread-123456", "main", false, SessionStatus::Closed),
        {
            let mut child = make_session("child", "agent", false, SessionStatus::Closed);
            child.parent_id = Some("main-thread-123456".to_string());
            child
        },
    ]);
    assert_eq!(reopened.visible_session_iter().count(), 1);
}

#[test]
fn standalone_resume_renders_before_list_load_finishes() {
    let mut picker = SessionPicker::loading();
    let (_sender, receiver) = std::sync::mpsc::channel::<SessionListUpdate>();
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).expect("test terminal");
    terminal
        .draw(|frame| picker.render(frame))
        .expect("loading frame");
    assert!(matches!(
        receiver.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    assert!(picker.loading_message.is_some());
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("Loading sessions"));
}

#[test]
fn cloud_session_picker_renders_host_and_preserves_resume_target() {
    let mut session = make_session(
        "session_cloud_1770000000000",
        "cloud",
        false,
        SessionStatus::Closed,
    );
    session.server_name = Some("cloud: dev-cloud".into());
    session.server_icon = Some("☁".into());
    let target = session.resume_target.clone();
    let mut picker = SessionPicker::new_grouped(
        vec![ServerGroup {
            name: "cloud: dev-cloud".into(),
            icon: "☁".into(),
            version: String::new(),
            git_hash: String::new(),
            is_running: false,
            sessions: vec![session],
        }],
        vec![],
    );
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    terminal.draw(|frame| picker.render(frame)).unwrap();
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.to_lowercase().contains("cloud: dev-cloud"));
    assert_eq!(picker.selection_or_current_targets(), vec![target]);
}

#[test]
fn test_format_estimated_tokens_uses_compact_units() {
    assert_eq!(SessionPicker::format_estimated_tokens(0), "~0 tok");
    assert_eq!(SessionPicker::format_estimated_tokens(999), "~999 tok");
    assert_eq!(SessionPicker::format_estimated_tokens(1_000), "~1k tok");
    assert_eq!(SessionPicker::format_estimated_tokens(1_234), "~1.2k tok");
    assert_eq!(SessionPicker::format_estimated_tokens(12_345), "~12k tok");
    assert_eq!(SessionPicker::format_estimated_tokens(999_500), "~1M tok");
    assert_eq!(
        SessionPicker::format_estimated_tokens(1_234_567),
        "~1.2M tok"
    );
    assert_eq!(
        SessionPicker::format_estimated_tokens(1_234_567_890),
        "~1.2B tok"
    );
    assert_eq!(
        SessionPicker::format_estimated_tokens(1_234_567_890_123),
        "~1.2T tok"
    );
}

#[test]
fn test_session_item_uses_single_primary_title_line() {
    let mut session = make_session(
        "session_primary_title",
        "rhino",
        false,
        SessionStatus::Closed,
    );
    session.title = "Generated release planning".to_string();
    session.estimated_tokens = 1_234_567;
    let picker = SessionPicker::new(vec![session.clone()]);

    let rows = picker.render_session_item_lines(&session, false);
    let text_rows: Vec<String> = rows.iter().map(line_text).collect();

    // The title must appear on exactly one row (the primary line); other rows
    // (compact activity/prompt context) must not repeat it.
    assert_eq!(
        text_rows
            .iter()
            .filter(|row| row.contains("Generated release planning"))
            .count(),
        1,
        "title should render on exactly one row: {text_rows:?}"
    );
    assert!(text_rows[0].contains("Generated release planning"));
    assert!(
        text_rows[1..]
            .iter()
            .all(|row| !row.contains("Generated release planning")),
        "title should only be rendered on the primary row: {text_rows:?}"
    );
    assert!(
        text_rows.iter().all(|row| !row.contains("rhino")),
        "memorable short name should remain searchable but not take display space: {text_rows:?}"
    );
    assert_eq!(
        text_rows.len(),
        2,
        "normal entries should use only two rows"
    );
}

#[test]
fn test_status_inference() {
    // Load sessions and ensure status display works
    let sessions = load_sessions().unwrap();
    for session in &sessions {
        let _ = session.status.display();
    }
}

#[test]
fn test_collect_recent_session_stems_skips_empty_recent_sessions() {
    let dir = tempfile::TempDir::new().expect("tempdir");

    write_session_file_with_mtime(
        dir.path().join("session_alpha_1000.json"),
        r#"{"messages":[{"role":"user","content":"hi"}]}"#,
        1000,
    );
    write_session_file_with_mtime(
        dir.path().join("session_beta_2000.json"),
        r#"{"messages":[]}"#,
        2000,
    );
    write_session_file_with_mtime(
        dir.path().join("session_gamma_3000.json"),
        r#"{"messages":[{"role":"user","content":"hello"}]}"#,
        3000,
    );
    write_session_file_with_mtime(
        dir.path().join("session_delta_4000.json"),
        r#"{"messages":[]}"#,
        4000,
    );

    let stems = collect_recent_session_stems(dir.path(), 2).expect("collect stems");
    assert_eq!(stems, vec!["session_gamma_3000", "session_alpha_1000"]);
}

#[test]
fn test_collect_recent_session_stems_skips_system_context_only_sessions() {
    let dir = tempfile::TempDir::new().expect("tempdir");

    write_session_file_with_mtime(
        dir.path().join("session_empty_context_9000.json"),
        r##"{"messages":[{"role":"user","display_role":"system","content":[{"type":"text","text":"<system-reminder>\n# Session Context\n</system-reminder>"}]}]}"##,
        9000,
    );
    write_session_file_with_mtime(
        dir.path().join("session_real_1000.json"),
        r#"{"messages":[{"role":"user","content":"real prompt"}]}"#,
        1000,
    );

    let stems = collect_recent_session_stems(dir.path(), 1).expect("collect stems");
    assert_eq!(stems, vec!["session_real_1000"]);
}

#[test]
fn test_collect_recent_session_stems_keeps_system_context_with_visible_journal_turn() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let stem = "session_context_then_journal_9000";

    write_session_file_with_mtime(
        dir.path().join(format!("{stem}.json")),
        r##"{"messages":[{"role":"user","display_role":"system","content":[{"type":"text","text":"<system-reminder>\n# Session Context\n</system-reminder>"}]}]}"##,
        1000,
    );
    write_session_file_with_mtime(
        dir.path().join(format!("{stem}.journal.jsonl")),
        r#"{"meta":{"updated_at":"2026-05-01T00:00:00Z"},"append_messages":[{"role":"user","content":"real prompt from journal"}]}"#,
        9000,
    );

    let stems = collect_recent_session_stems(dir.path(), 1).expect("collect stems");
    assert_eq!(stems, vec![stem]);
}

#[test]
fn test_collect_recent_session_stems_uses_timestamp_as_mtime_tiebreaker() {
    let dir = tempfile::TempDir::new().expect("tempdir");

    write_session_file_with_mtime(
        dir.path().join("session_old_1111.json"),
        r#"{"messages":[{"role":"user","content":"old"}]}"#,
        1000,
    );
    write_session_file_with_mtime(
        dir.path().join("session_mid_2222.json"),
        r#"{"messages":[{"role":"user","content":"mid"}]}"#,
        1000,
    );
    write_session_file_with_mtime(
        dir.path().join("session_new_3333.json"),
        r#"{"messages":[{"role":"user","content":"new"}]}"#,
        1000,
    );

    let stems = collect_recent_session_stems(dir.path(), 3).expect("collect stems");
    assert_eq!(
        stems,
        vec!["session_new_3333", "session_mid_2222", "session_old_1111"]
    );
}

#[test]
fn test_collect_recent_session_stems_prefers_recently_modified_long_running_session() {
    let dir = tempfile::TempDir::new().expect("tempdir");

    for idx in 0..120 {
        write_session_file_with_mtime(
            dir.path().join(format!(
                "session_newer_created_{:013}.json",
                2_000_000 + idx
            )),
            r#"{"messages":[{"role":"user","content":"short newer-created session"}]}"#,
            1000 + idx,
        );
    }

    let target = "session_long_running_0000000000500";
    write_session_file_with_mtime(
        dir.path().join(format!("{target}.json")),
        r#"{"messages":[{"role":"user","content":"old creation time, recently active"}]}"#,
        10_000,
    );

    let stems = collect_recent_session_stems(dir.path(), 100).expect("collect stems");
    assert_eq!(stems.first().map(String::as_str), Some(target));
    assert!(stems.iter().any(|stem| stem == target));
}
