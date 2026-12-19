// Purpose: Compare rendered compact and expanded task rows with mouse hit rectangles.
// Invariants: Keep the more control aligned with its drawn row and allow the full list to collapse.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/todo_card/todo_expansion.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn pinned_todo_band_restores_frame_without_spending_task_rows() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let todos = [
        pinned_band_todo("t1", "first checklist item", "completed"),
        pinned_band_todo("t2", "second checklist item", "in_progress"),
        pinned_band_todo("t3", "third checklist item", "pending"),
    ];
    let (_app, text) = render_pinned_band_fixture(&todos, 70, 50);
    let rows: Vec<&str> = text.lines().collect();
    let first = rows
        .iter()
        .position(|row| row.contains("first checklist item"))
        .unwrap();
    assert!(rows[first + 1].contains("second checklist item"), "{text}");
    assert!(rows[first + 2].contains("third checklist item"), "{text}");
    assert!(
        rows[first..first + 3]
            .iter()
            .all(|row| row.trim_start().starts_with('│')),
        "{text}"
    );
    assert!(text.contains("Todos 1/3"), "{text}");
    let transcript = rows
        .iter()
        .position(|row| row.contains("TRANSCRIPT_START"))
        .unwrap();
    assert!(transcript > first + 2, "{text}");
    let payload = serde_json::json!({"todos": todos}).to_string();
    for width in [16, 17, 40, 70] {
        let (lines, more) = crate::tui::ui::viewport::pinned_todo_band_lines_for_payload(
            Some(&payload),
            false,
            crate::config::DiffDisplayMode::Off,
            width,
            50,
        );
        assert_eq!(lines.len(), 6);
        assert!(more.is_none());
        assert!(lines.iter().all(|line| line.width() <= width as usize));
        assert!(lines[0].to_string().contains("Todos 1/3"));
    }
    let many: Vec<_> = (0..20)
        .map(|i| pinned_band_todo(&i.to_string(), &format!("Task {i}"), "pending"))
        .collect();
    let payload = serde_json::json!({"todos": many}).to_string();
    let (lines, more) = crate::tui::ui::viewport::pinned_todo_band_lines_for_payload(
        Some(&payload),
        false,
        crate::config::DiffDisplayMode::Off,
        70,
        24,
    );
    assert_eq!(
        lines.len(),
        10,
        "frame keeps the checklist's content budget"
    );
    assert_eq!(more, Some(8));
}

#[test]
fn pinned_todo_more_row_click_rect_matches_rendered_row() {
    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let todos: Vec<_> = (0..12)
        .map(|i| pinned_band_todo(&format!("t{i}"), &format!("many item {i}"), "pending"))
        .collect();
    let (_app, text) = render_pinned_band_fixture(&todos, 70, 24);
    let rows: Vec<&str> = text.lines().collect();
    let more_row = rows
        .iter()
        .position(|r| r.contains("more (todo)"))
        .unwrap_or_else(|| panic!("missing more row:\n{text}"));
    let area = crate::tui::ui::viewport::pinned_todo_more_area().expect("more area");
    assert_eq!(area.y as usize, more_row, "{area:?}\n{text}");
    let row_chars: Vec<char> = rows[more_row].chars().collect();
    let ellipsis_x = row_chars.iter().position(|c| *c == '…').expect("ellipsis");
    assert!(
        (area.x as usize) <= ellipsis_x && ellipsis_x < (area.x + area.width) as usize,
        "{area:?}\n{text}"
    );
    crate::tui::ui::viewport::set_pinned_todo_more_area_for_test(None);
}

#[test]
fn expanded_pinned_todo_band_shows_all_rows_and_can_collapse() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    fn click_compact_item(
        app: &mut App,
        terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>,
        row_text: &str,
    ) {
        let compact = render_and_snap(app, terminal);
        assert!(
            compact.contains("more (todo)"),
            "compact control missing:\n{compact}"
        );
        let card_area = crate::tui::ui::viewport::pinned_todo_card_area()
            .expect("compact band should publish a card hitbox");
        let item_row = compact
            .lines()
            .position(|row| row.contains(row_text))
            .expect("clicked compact TODO row should be visible") as u16;
        assert!(
            item_row >= card_area.y && item_row < card_area.y + card_area.height,
            "TODO row {item_row} is outside compact card {card_area:?}"
        );
        let control_area = crate::tui::ui::viewport::pinned_todo_more_area()
            .expect("compact band should publish an expand control");
        assert_ne!(
            item_row, control_area.y,
            "item click must be distinct from more control"
        );
        app.handle_mouse_event(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: card_area.x + 7,
            row: item_row,
            modifiers: KeyModifiers::NONE,
        });
        assert!(
            app.pinned_todos_expanded,
            "clicking {row_text} should expand the list"
        );
    }

    fn click_expanded_row(
        app: &mut App,
        terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>,
        row_text: &str,
    ) {
        let expanded = render_and_snap(app, terminal);
        assert!(
            expanded.contains("many item 11"),
            "last TODO row missing:\n{expanded}"
        );
        let last_item_row = expanded
            .lines()
            .position(|row| row.contains("many item 11"))
            .expect("last TODO row should be visible");
        let collapse_row = expanded
            .lines()
            .position(|row| row.contains("Collapse todos"))
            .expect("collapse control row should be visible");
        assert!(
            collapse_row > last_item_row,
            "collapse control must follow the last TODO row:\n{expanded}"
        );
        assert!(
            !expanded.contains("more (todo)"),
            "expanded list still shows a more summary:\n{expanded}"
        );
        let card_area = crate::tui::ui::viewport::pinned_todo_card_area()
            .expect("expanded band should publish a card hitbox");
        let item_row = expanded
            .lines()
            .position(|row| row.contains(row_text))
            .expect("clicked TODO row should be visible") as u16;
        assert!(
            item_row >= card_area.y && item_row < card_area.y + card_area.height,
            "TODO item row {item_row} is outside card area {card_area:?}"
        );
        let area = crate::tui::ui::viewport::pinned_todo_more_area()
            .expect("expanded band should publish collapse label hitbox");
        assert_ne!(
            item_row, area.y,
            "item click must be distinct from collapse label"
        );
        app.handle_mouse_event(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: card_area.x + 7,
            row: item_row,
            modifiers: KeyModifiers::NONE,
        });
        assert!(
            !app.pinned_todos_expanded,
            "clicking {row_text} should collapse the list"
        );
    }

    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let _pin = PinTodosEnvGuard::enable();
    let todos: Vec<_> = (0..12)
        .map(|i| pinned_band_todo(&format!("t{i}"), &format!("many item {i}"), "pending"))
        .collect();
    let (mut app, _) = render_pinned_band_fixture(&todos, 70, 40);

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 40)).unwrap();

    for row_text in ["many item 0", "many item 5", "many item 11"] {
        click_compact_item(&mut app, &mut terminal, "many item 0");
        click_expanded_row(&mut app, &mut terminal, row_text);
        let collapsed = render_and_snap(&app, &mut terminal);
        assert!(
            collapsed.contains("more (todo)"),
            "collapsed list should restore its more summary:\n{collapsed}"
        );
        assert!(
            !collapsed.contains("Collapse todos"),
            "collapse control remained after closing:\n{collapsed}"
        );
    }

    click_compact_item(&mut app, &mut terminal, "many item 0");
    let expanded = render_and_snap(&app, &mut terminal);
    let label_row = expanded
        .lines()
        .position(|row| row.contains("Collapse todos"))
        .expect("bottom collapse control row");
    let label_area =
        crate::tui::ui::viewport::pinned_todo_more_area().expect("collapse label hitbox");
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: label_area.x,
        row: label_row as u16,
        modifiers: KeyModifiers::NONE,
    });
    assert!(
        !app.pinned_todos_expanded,
        "bottom collapse label should collapse the list"
    );

    crate::tui::ui::viewport::set_pinned_todo_more_area_for_test(None);
    crate::tui::ui::viewport::set_pinned_todo_card_area_for_test(None);
}

#[test]
fn clicking_pinned_todo_more_row_expands_the_band() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let _env_lock = crate::storage::lock_test_env();
    let _render_lock = crate::tui::ui::render_state_test_lock();
    let mut app = create_test_app();
    app.pinned_todos_expanded = false;
    crate::tui::ui::viewport::set_pinned_todo_more_area_for_test(Some(ratatui::layout::Rect {
        x: 2,
        y: 4,
        width: 20,
        height: 1,
    }));

    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 8,
        row: 4,
        modifiers: KeyModifiers::NONE,
    });

    assert!(app.pinned_todos_expanded);
    let _pin = PinTodosEnvGuard::enable();
    app.pinned_todos_payload = Some(
        serde_json::json!({"todos": [
            pinned_band_todo("active", "Current task", "in_progress")
        ]})
        .to_string(),
    );
    let (lines, control) = crate::tui::ui::viewport::pinned_todo_band_lines(&app, 80, 30);
    let control = control.expect("expanded band needs a collapse control");
    assert!(lines[control].to_string().contains("Collapse todos"));
    app.handle_mouse_event(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 8,
        row: 4,
        modifiers: KeyModifiers::NONE,
    });
    assert!(!app.pinned_todos_expanded);
    let (lines, control) = crate::tui::ui::viewport::pinned_todo_band_lines(&app, 80, 30);
    assert!(control.is_none());
    assert!(
        !lines
            .iter()
            .any(|line| line.to_string().contains("Collapse todos"))
    );
    crate::tui::ui::viewport::set_pinned_todo_more_area_for_test(None);
}
