// Purpose: Exercise paging and dismissal while connected and disconnected.
// Invariants: PageDown advances the overlay and its close keys clear the scroll position.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/issue_998_model_status_overlay.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
#[test]
fn issue_998_connected_station_routes_model_status_overlay_keys() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.model_status_scroll = Some(0);

    rt.block_on(app.handle_remote_key(KeyCode::PageDown, KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert_eq!(app.model_status_scroll, Some(20));

    rt.block_on(app.handle_remote_key(KeyCode::Esc, KeyModifiers::empty(), &mut remote))
        .unwrap();
    assert_eq!(app.model_status_scroll, None);
}

#[test]
fn issue_998_disconnected_station_routes_model_status_overlay_keys() {
    let mut app = create_test_app();
    app.model_status_scroll = Some(0);

    super::remote::handle_disconnected_key(&mut app, KeyCode::PageDown, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.model_status_scroll, Some(20));

    super::remote::handle_disconnected_key(&mut app, KeyCode::Char('q'), KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.model_status_scroll, None);
}

#[test]
fn model_status_overlay_end_shows_the_last_rows_and_up_scrolls_back() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.model_status_content = (0..50)
        .map(|row| format!("row {row}"))
        .collect::<Vec<_>>()
        .join("\n");
    app.model_status_scroll = Some(0);
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 12)).expect("terminal");
    render_and_snap(&app, &mut terminal);

    app.handle_key(KeyCode::End, KeyModifiers::empty()).unwrap();
    let end = render_and_snap(&app, &mut terminal);
    assert!(
        end.contains("row 49") && end.contains("q/Esc close"),
        "{end}"
    );

    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    let up = render_and_snap(&app, &mut terminal);
    assert!(up.contains("row 41") && !up.contains("q/Esc close"), "{up}");
}

#[test]
fn help_and_changelog_scroll_back_up_after_end() {
    let _render_lock = scroll_render_test_lock();
    let fields: [fn(&mut App) -> &mut Option<usize>; 2] =
        [|app| &mut app.help_scroll, |app| &mut app.changelog_scroll];
    for field in fields {
        let mut app = create_test_app();
        *field(&mut app) = Some(0);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 12)).expect("terminal");
        render_and_snap(&app, &mut terminal);

        app.handle_key(KeyCode::End, KeyModifiers::empty()).unwrap();
        render_and_snap(&app, &mut terminal);
        app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
        let after_key = field(&mut app).expect("overlay stays open");
        assert!(after_key < 10_000, "{after_key}");

        app.handle_key(KeyCode::End, KeyModifiers::empty()).unwrap();
        render_and_snap(&app, &mut terminal);
        app.handle_mouse_event(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 10,
            row: 5,
            modifiers: KeyModifiers::empty(),
        });
        let after_wheel = field(&mut app).expect("overlay stays open");
        assert!(after_wheel <= after_key, "{after_wheel} {after_key}");
    }
}
