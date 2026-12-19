// Purpose: Exercise loading placeholders, cached and fresh updates, cloud warnings and mixed session history.
// Invariants: Keep local rows usable after cloud failure and preserve search and cancellation before inventory arrives.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker_resume_setup.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/startup_benchmarks.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: crossterm [test]
// └── external: ratatui [test]
use super::*;

#[test]
fn cloud_warning_retains_local_sessions_and_survives_fresh_update() {
    let local = make_session("local", "local session", false, SessionStatus::Closed);
    let mut picker = SessionPicker::new(vec![local.clone()]);
    let warning = "Cloud sessions could not be refreshed. Reopen /resume to retry.";
    assert!(
        !picker
            .apply_session_list_update(SessionListUpdate::CloudUnavailable(warning.into()))
            .unwrap()
    );
    assert_eq!(
        picker.selected_session().map(|s| s.id.as_str()),
        Some("local")
    );
    assert_eq!(picker.visible_sessions.len(), 1);
    assert!(
        picker
            .apply_session_list_update(SessionListUpdate::Fresh(Ok((vec![], vec![local]))))
            .unwrap()
    );
    assert_eq!(picker.cloud_warning.as_deref(), Some(warning));
    assert_eq!(
        picker.selected_session().map(|s| s.id.as_str()),
        Some("local")
    );
    assert!(SessionPicker::loading().cloud_warning.is_none());
    assert!(SessionPicker::new(vec![]).cloud_warning.is_none());
    assert!(
        SessionPicker::new_grouped(vec![], vec![])
            .cloud_warning
            .is_none()
    );

    for width in [12, 80] {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 12)).unwrap();
        terminal
            .draw(|frame| picker.render_session_list_impl(frame, frame.area(), false))
            .unwrap();
        assert_eq!(picker.last_list_area.unwrap().y, 1);
        let buffer = terminal.backend().buffer();
        let first_row: String = (0..width).map(|x| buffer[(x, 0)].symbol()).collect();
        assert!(first_row.starts_with("Cloud"));
        if width == 80 {
            assert!(first_row.contains("Reopen /resume to retry."));
            let text: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
            assert!(text.contains("Test session"));
        } else {
            assert!(first_row.ends_with('…'));
        }
    }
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
fn standalone_resume_picker_starts_in_search_mode() {
    let mut picker = super::standalone_resume_picker(None);
    assert!(picker.search_active);
    picker
        .handle_overlay_key(KeyCode::Char('r'), KeyModifiers::empty())
        .expect("search input");
    assert_eq!(picker.search_query, "r");
}

#[test]
fn shortcut_search_accepts_typing_before_sessions_arrive() {
    let mut picker = SessionPicker::loading();
    picker.activate_search();
    picker
        .handle_overlay_key(KeyCode::Char('b'), KeyModifiers::empty())
        .expect("search input");
    assert!(picker.search_active);
    assert_eq!(picker.search_query, "b");
    picker.reseed_grouped(Vec::new(), Vec::new());
    assert!(picker.search_active);
    assert_eq!(picker.search_query, "b");
}

#[test]
fn loading_picker_accepts_and_renders_search_before_sessions_arrive() {
    let mut picker = SessionPicker::loading();
    let (_sender, receiver) = std::sync::mpsc::channel::<SessionListUpdate>();
    for code in
        std::iter::once(KeyCode::Char('/')).chain("query-before-data".chars().map(KeyCode::Char))
    {
        assert!(matches!(
            picker
                .handle_overlay_key(code, KeyModifiers::empty())
                .expect("loading search input"),
            OverlayAction::Continue
        ));
    }
    assert!(matches!(
        receiver.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    assert!(picker.loading_message.is_some());
    assert!(picker.search_active);
    assert_eq!(picker.search_query, "query-before-data");

    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).expect("test terminal");
    terminal
        .draw(|frame| picker.render(frame))
        .expect("loading search frame");
    let text: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(text.contains("Loading sessions"));
    assert!(text.contains("query-before-data"));
}

#[test]
fn loading_picker_search_is_editable_and_escape_clears_without_closing() {
    let mut picker = SessionPicker::loading();
    for code in [
        KeyCode::Char('/'),
        KeyCode::Char('q'),
        KeyCode::Char('x'),
        KeyCode::Backspace,
        KeyCode::Char('z'),
    ] {
        assert!(matches!(
            picker
                .handle_overlay_key(code, KeyModifiers::empty())
                .expect("edit loading search"),
            OverlayAction::Continue
        ));
    }
    assert_eq!(picker.search_query, "qz");
    assert!(picker.search_active);
    assert!(picker.loading_message.is_some());
    assert!(matches!(
        picker
            .handle_overlay_key(KeyCode::Esc, KeyModifiers::empty())
            .expect("leave search"),
        OverlayAction::Continue
    ));
    assert!(picker.search_active);
    assert!(picker.search_query.is_empty());
    assert!(picker.loading_message.is_some());
    assert!(matches!(
        picker
            .handle_overlay_key(KeyCode::Esc, KeyModifiers::empty())
            .expect("close after leaving search"),
        OverlayAction::Close
    ));
}

#[test]
fn loading_picker_without_search_keeps_escape_and_ctrl_c_cancellation() {
    for (code, modifiers) in [
        (KeyCode::Esc, KeyModifiers::empty()),
        (KeyCode::Char('c'), KeyModifiers::CONTROL),
    ] {
        let mut picker = SessionPicker::loading();
        assert!(!picker.search_active);
        assert!(matches!(
            picker
                .handle_overlay_key(code, modifiers)
                .expect("cancel loading picker"),
            OverlayAction::Close
        ));
    }
}

#[test]
fn loading_picker_search_survives_cached_and_fresh_updates_and_filters_both() {
    let mut picker = SessionPicker::loading();
    for code in std::iter::once(KeyCode::Char('/')).chain("needle".chars().map(KeyCode::Char)) {
        assert!(matches!(
            picker
                .handle_overlay_key(code, KeyModifiers::empty())
                .expect("search before list arrives"),
            OverlayAction::Continue
        ));
    }
    let matching = make_session("matching", "needle", false, SessionStatus::Closed);
    let other = make_session("other", "unrelated", false, SessionStatus::Closed);
    assert!(
        !picker
            .apply_session_list_update(SessionListUpdate::Cached((
                Vec::new(),
                vec![other.clone(), matching.clone()],
            )))
            .expect("cached list")
    );
    wait_for_picker_search(&mut picker);
    assert_eq!(picker.search_query, "needle");
    assert!(picker.search_active);
    assert_eq!(picker.visible_sessions.len(), 1);
    assert_eq!(
        picker.selected_session().map(|s| s.id.as_str()),
        Some("matching")
    );

    assert!(
        picker
            .apply_session_list_update(SessionListUpdate::Fresh(Ok((
                Vec::new(),
                vec![matching, other],
            ))))
            .expect("fresh list")
    );
    wait_for_picker_search(&mut picker);
    assert_eq!(picker.search_query, "needle");
    assert!(picker.search_active);
    assert_eq!(picker.visible_sessions.len(), 1);
    assert_eq!(
        picker.selected_session().map(|s| s.id.as_str()),
        Some("matching")
    );
}

#[test]
fn loading_picker_enter_preserves_search_without_queuing_resume() {
    let mut picker = SessionPicker::loading();
    for code in [KeyCode::Char('/'), KeyCode::Char('q'), KeyCode::Enter] {
        assert!(matches!(
            picker
                .handle_overlay_key(code, KeyModifiers::empty())
                .unwrap(),
            OverlayAction::Continue
        ));
    }
    assert_eq!(picker.search_query, "q");
    assert!(picker.search_active);
    picker
        .apply_session_list_update(SessionListUpdate::Cached((
            Vec::new(),
            vec![make_session("matching", "q", false, SessionStatus::Closed)],
        )))
        .unwrap();
    wait_for_picker_search(&mut picker);
    assert_eq!(picker.search_query, "q");
    assert!(picker.search_active);
    assert_eq!(
        picker.selected_session().map(|s| s.id.as_str()),
        Some("matching")
    );
}

#[test]
fn loading_picker_filter_choice_survives_refresh() {
    let mut picker = SessionPicker::loading();
    picker
        .handle_overlay_key(KeyCode::Char('s'), KeyModifiers::empty())
        .unwrap();
    let chosen = picker.filter_mode;
    assert!(picker.filter_mode_user_chosen);
    assert_eq!(chosen, SessionFilterMode::Cloud);
    picker
        .apply_session_list_update(SessionListUpdate::Cached((
            Vec::new(),
            vec![make_session("first", "first", false, SessionStatus::Closed)],
        )))
        .unwrap();
    assert_eq!(picker.filter_mode, chosen);
    assert!(picker.filter_mode_user_chosen);
    picker
        .apply_session_list_update(SessionListUpdate::Fresh(Ok((Vec::new(), Vec::new()))))
        .unwrap();
    assert_eq!(picker.filter_mode, chosen);
    assert!(picker.filter_mode_user_chosen);
}

#[test]
fn standalone_resume_refresh_preserves_cached_selection_and_search() {
    let mut picker = SessionPicker::loading();
    let first = make_session("first", "first", false, SessionStatus::Closed);
    let second = make_session("second", "second", false, SessionStatus::Closed);
    assert!(
        !picker
            .apply_session_list_update(SessionListUpdate::Cached((
                Vec::new(),
                vec![first.clone(), second.clone()],
            )))
            .expect("cached list")
    );
    assert!(picker.loading_message.is_none());
    let index = picker
        .find_item_index_for_session_id("second")
        .expect("second item");
    picker.list_state.select(Some(index));
    picker.search_query = "test".to_string();
    picker.search_active = true;
    picker.filter_mode_user_chosen = true;
    assert!(
        picker
            .apply_session_list_update(SessionListUpdate::Fresh(Ok((
                Vec::new(),
                vec![second, first],
            ))))
            .expect("fresh list")
    );
    wait_for_picker_search(&mut picker);
    assert_eq!(
        picker.selected_session().map(|s| s.id.as_str()),
        Some("second")
    );
    assert_eq!(picker.search_query, "test");
    assert!(picker.search_active);
    assert!(picker.filter_mode_user_chosen);
}

#[test]
fn standalone_resume_load_error_preserves_existing_list() {
    let mut picker = SessionPicker::loading();
    picker
        .apply_session_list_update(SessionListUpdate::Cached((
            Vec::new(),
            vec![make_session(
                "cached",
                "cached",
                false,
                SessionStatus::Closed,
            )],
        )))
        .expect("cached list");
    let err = picker
        .apply_session_list_update(SessionListUpdate::Fresh(Err(anyhow::anyhow!(
            "scan failed"
        ))))
        .expect_err("report loader failure");
    assert_eq!(err.to_string(), "scan failed");
    assert_eq!(
        picker.selected_session().map(|s| s.id.as_str()),
        Some("cached")
    );
}

#[test]
fn standalone_resume_empty_refresh_finishes_loading() {
    let mut picker = SessionPicker::loading();
    assert!(
        picker
            .apply_session_list_update(SessionListUpdate::Fresh(Ok((Vec::new(), Vec::new(),))))
            .expect("empty list")
    );
    assert!(picker.loading_message.is_none());
    assert!(picker.selected_session().is_none());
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
    assert_eq!(
        picker
            .visible_sessions
            .iter()
            .map(|r| picker.session_by_ref(*r).unwrap().id.clone())
            .collect::<Vec<_>>(),
        ["saved_cloud", "local", "cloud", "old_local"]
    );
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
        picker
            .visible_sessions
            .iter()
            .map(|r| picker.session_by_ref(*r).unwrap().id.clone())
            .collect::<Vec<_>>(),
        ["saved_cloud", "real", "local", "cloud", "old_local"]
    );
    assert!(picker.items.iter().any(|item| matches!(item, PickerItem::ServerHeader { name, session_count: 1, .. } if name == "real server")));
    picker.filter_mode = SessionFilterMode::Cloud;
    picker.rebuild_items();
    assert_eq!(
        picker
            .visible_sessions
            .iter()
            .map(|r| picker.session_by_ref(*r).unwrap().id.clone())
            .collect::<Vec<_>>(),
        ["cloud", "saved_cloud"]
    );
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

#[path = "startup_benchmarks.rs"]
mod startup_benchmarks;
