// Purpose: Open URL and repository links from wrapped chat labels and side documents.
// Invariants: Resolve each label to its own destination and keep document navigation inside the working directory.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/markdown_clicks.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui/src/tui/app/navigation_repository_links.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── external: ratatui [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn test_try_open_link_at_opens_clicked_url_and_sets_notice() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    crate::tui::ui::clear_copy_viewport_snapshot();
    crate::tui::ui::record_copy_viewport_snapshot(
        std::sync::Arc::new(vec!["Docs: https://example.com/docs".to_string()]),
        std::sync::Arc::new(vec![0]),
        std::sync::Arc::new(vec!["Docs: https://example.com/docs".to_string()]),
        std::sync::Arc::new(vec![crate::tui::ui::WrappedLineMap {
            raw_line: 0,
            start_col: 0,
            end_col: 30,
        }]),
        0,
        1,
        Rect::new(0, 0, 80, 5),
        &[0],
    );

    let opened = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let opened_for_closure = opened.clone();

    let handled = app.try_open_link_at_with(10, 0, |url| {
        *opened_for_closure.lock().unwrap() = Some(url.to_string());
        Ok::<(), &'static str>(())
    });

    assert!(handled);
    assert_eq!(
        *opened.lock().unwrap(),
        Some("https://example.com/docs".to_string())
    );
    assert_eq!(
        app.status_notice(),
        Some("Opened link: https://example.com/docs".to_string())
    );
}

#[test]
fn test_repository_markdown_link_opens_in_focused_side_panel() {
    let _render_lock = scroll_render_test_lock();
    let repository = tempfile::tempdir().unwrap();
    std::fs::create_dir(repository.path().join("docs")).unwrap();
    std::fs::write(
        repository.path().join("docs/guide.md"),
        "# Repository guide\n",
    )
    .unwrap();
    let mut app = create_test_app();
    app.session.working_dir = Some(repository.path().to_string_lossy().into_owned());
    crate::tui::ui::clear_copy_viewport_snapshot();
    crate::tui::ui::record_copy_viewport_snapshot(
        std::sync::Arc::new(vec!["Read the guide".to_string()]),
        std::sync::Arc::new(vec![0]),
        std::sync::Arc::new(vec!["Read the [guide](docs/guide.md#setup)".to_string()]),
        std::sync::Arc::new(vec![crate::tui::ui::WrappedLineMap {
            raw_line: 0,
            start_col: 0,
            end_col: 40,
        }]),
        0,
        1,
        Rect::new(0, 0, 80, 5),
        &[0],
    );

    assert!(app.try_open_link_at(10, 0));

    let page = app
        .side_panel
        .focused_page()
        .expect("focused Markdown page");
    assert_eq!(page.title, "guide.md");
    assert_eq!(page.content, "# Repository guide\n");
    assert_eq!(
        page.source,
        crate::side_panel::SidePanelPageSource::LinkedFile
    );
    assert!(app.diff_pane_focus);
    assert!(!app.side_panel_user_hidden);
    assert_eq!(
        app.status_notice(),
        Some("Opened Markdown: guide.md".to_string())
    );
}

#[test]
fn test_rendered_markdown_link_labels_open_their_own_message_targets() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.set_centered(false);
    app.diagram_pane_enabled = false;
    app.push_display_message(DisplayMessage::assistant(
        "First [guide](https://one.example/docs).",
    ));
    app.push_display_message(DisplayMessage::assistant(
        "Second [**guide**](https://two.example/docs).",
    ));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 30)).unwrap();
    let screen = render_and_snap(&app, &mut terminal);
    let rows: Vec<_> = screen.lines().collect();
    for (prefix, expected) in [
        ("First guide", "https://one.example/docs"),
        ("Second guide", "https://two.example/docs"),
    ] {
        let row = rows
            .iter()
            .position(|row| row.contains(prefix))
            .expect("rendered link label");
        let col = rows[row].find("guide").unwrap();
        assert_eq!(
            crate::tui::ui::link_target_from_screen_with_state(col as u16, row as u16, &app)
                .as_deref(),
            Some(expected)
        );
        assert_eq!(
            crate::tui::ui::link_target_from_screen_with_state((col - 2) as u16, row as u16, &app),
            None
        );
    }
}

#[test]
fn test_rendered_wrapped_markdown_link_label_is_clickable() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.set_centered(false);
    app.diagram_pane_enabled = false;
    app.push_display_message(DisplayMessage::assistant(
        "Read [a long linked guide with several words and destination](https://wrapped.example).",
    ));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(35, 30)).unwrap();
    let screen = render_and_snap(&app, &mut terminal);
    let rows: Vec<_> = screen.lines().collect();
    let row = rows
        .iter()
        .position(|row| row.contains("destination"))
        .expect("wrapped label tail");
    let col = rows[row].find("destination").unwrap();
    assert_eq!(
        crate::tui::ui::link_target_from_screen_with_state(col as u16, row as u16, &app).as_deref(),
        Some("https://wrapped.example")
    );
}

#[test]
fn test_side_pane_markdown_link_label_is_clickable() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.side_panel = test_side_panel_snapshot("links", "Links");
    app.side_panel.pages[0].content = "Read [the guide](https://pane.example/docs).".to_string();
    let lines = crate::tui::markdown::render_markdown(&app.side_panel.pages[0].content);
    let row = lines
        .iter()
        .position(|line| line.to_string().contains("the guide"))
        .unwrap();
    crate::tui::ui::clear_copy_viewport_snapshot();
    crate::tui::ui::record_side_pane_snapshot(&lines, 0, lines.len(), Rect::new(40, 2, 40, 10));
    assert_eq!(
        crate::tui::ui::link_target_from_screen_with_state(46, 2 + row as u16, &app).as_deref(),
        Some("https://pane.example/docs")
    );
}

#[test]
fn test_repository_markdown_link_cannot_escape_working_directory() {
    let parent = tempfile::tempdir().unwrap();
    let repository = parent.path().join("repo");
    std::fs::create_dir(&repository).unwrap();
    std::fs::write(parent.path().join("outside.md"), "secret").unwrap();
    let mut app = create_test_app();
    app.session.working_dir = Some(repository.to_string_lossy().into_owned());

    assert!(app.try_open_repository_markdown_link("../outside.md"));
    assert!(app.side_panel.focused_page().is_none());
    assert_eq!(
        app.status_notice(),
        Some("Refused to open a Markdown file outside the repository".to_string())
    );
}
