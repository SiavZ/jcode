// Purpose: Compare virtualized list buffers with full rendering and check compact rows, stripes, selection and todo indicators.
// Invariants: Exercise wide text, long paths, variable row heights and selection offsets at constrained widths.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/list_layout_tests.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── external: chrono [test]
// └── external: ratatui [test]
use super::*;

#[test]
fn self_dev_entries_keep_here_marker_on_directory_row() {
    let mut item = session(0, 1);
    item.is_canary = true;
    item.working_dir = Some("/project/picker-layout".into());
    let mut picker = SessionPicker::new(vec![item.clone()]);
    picker.current_dir = item.working_dir.clone();
    for selected in [false, true] {
        let rows = picker.render_session_item_lines(&item, selected);
        assert!(!rows[0].to_string().contains("🔬"));
        assert!(!rows[0].to_string().contains("▸ here"));
        assert!(rows[1].to_string().contains("picker-layout  ▸ here"));
        assert!(rows[1].spans.last().unwrap().content.contains("ago"));
    }
    picker.current_dir = Some("/different-project".into());
    picker.current_repo = None;
    let rows = picker.render_session_item_lines(&item, false);
    assert!(!rows[1].to_string().contains("▸ here"));
}

#[test]
fn compact_session_entries_keep_context_without_spacer_rows() {
    let mut item = session(0, 1);
    item.working_dir = Some("/project/resume-layout".into());
    let picker = SessionPicker::new(vec![item.clone()]);
    let rows = picker.render_session_item_lines(&item, false);
    assert_eq!(rows.len(), 2);
    assert!(!rows[0].to_string().contains("tok"));
    assert!(rows[1].to_string().contains("resume-layout"));
    assert!(rows[1].to_string().contains("ago"));
    assert!(!rows[1].to_string().contains("active"));
    assert!(
        !rows[1]
            .to_string()
            .contains("improve resume responsiveness")
    );
    assert!(!rows[1].to_string().contains("messages"));

    item.first_user_prompt = Some("  \n ".into());
    let rows = picker.render_session_item_lines(&item, false);
    assert_eq!(rows.len(), 2);
    assert!(rows[1].to_string().contains("resume-layout"));

    item.working_dir = None;
    let rows = picker.render_session_item_lines(&item, false);
    assert_eq!(rows.len(), 2);
    assert!(rows[1].to_string().contains("No directory"));
    assert!(!rows[0].to_string().contains("tok"));

    item.status = SessionStatus::Crashed {
        message: Some("connection failed".into()),
    };
    let rows = picker.render_session_item_lines(&item, false);
    assert_eq!(
        rows.len(),
        3,
        "crash reasons remain visible, not hidden for density"
    );
    assert!(rows[2].to_string().contains("connection failed"));
    assert!(rows.iter().all(|row| !row.to_string().trim().is_empty()));
}

#[test]
fn resume_todo_dots_follow_item_statuses() {
    let mut item = session(0, 1);
    item.todo_statuses = ["completed", "in_progress", "pending", "cancelled"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let dots = SessionPicker::todo_dot_spans(&item, 20);
    assert_eq!(dots.len(), 4);
    for (dot, color) in dots.iter().zip([
        rgb(129, 199, 132),
        rgb(255, 213, 79),
        rgb(140, 140, 140),
        rgb(80, 80, 80),
    ]) {
        assert_eq!(dot.content, "●");
        assert_eq!(dot.style.fg, Some(color));
    }
    assert_eq!(SessionPicker::todo_dot_spans(&item, 2)[1].content, "…");
    assert!(SessionPicker::todo_dot_spans(&item, 0).is_empty());
    item.todo_statuses.clear();
    assert!(SessionPicker::todo_dot_spans(&item, 20).is_empty());
}

#[test]
fn session_entry_reserves_todo_dots_and_activity_for_long_names_and_directories() {
    let mut item = session(0, 1);
    item.title = "界".repeat(60);
    item.working_dir = Some(format!("/{}", "界".repeat(80)));
    item.todo_statuses = vec!["completed".into(); 5];
    item.last_active_at = Some(chrono::Utc::now());
    let mut picker = SessionPicker::new(vec![item]);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(48, 12)).unwrap();
    terminal
        .draw(|f| picker.render_session_list_impl(f, f.area(), true))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (1..11)
        .filter(|&y| buffer[(1, y)].symbol() == "▌")
        .map(|y| (2..47).map(|x| buffer[(x, y)].symbol()).collect())
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].trim_end().ends_with("●●●●●"), "{}", rows[0]);
    assert!(!rows[0].contains("tok"));
    assert!(rows[1].contains("ago"), "{}", rows[1]);
    assert!(rows.iter().all(|row| row.contains('…')));
}

#[test]
fn compact_session_list_fits_ten_sessions_in_twenty_two_rows() {
    let mut picker = SessionPicker::new((0..20).map(|id| session(id, 1)).collect());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(48, 24)).unwrap();
    terminal
        .draw(|f| picker.render_session_list_impl(f, f.area(), true))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let count = (1..23)
        .filter(|&y| {
            let text: String = (1..47).map(|x| buffer[(x, y)].symbol()).collect();
            text.contains("Performance session")
        })
        .count();
    assert!(
        count >= 10,
        "expected at least ten compact sessions, got {count}"
    );
}

#[test]
fn compact_rows_truncate_wide_text_without_wrapping() {
    for width in [8, 20, 42] {
        let mut item = session(0, 1);
        item.title = "界".repeat(60);
        item.todo_statuses = vec!["pending".into(); 1_000];
        item.working_dir = Some(format!("/{}", "界".repeat(80)));
        let mut picker = SessionPicker::new(vec![item]);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 12)).unwrap();
        terminal
            .draw(|f| picker.render_session_list_impl(f, f.area(), true))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let selected_rows: Vec<_> = (1..11)
            .filter(|&y| buffer[(1, y)].symbol() == "▌")
            .collect();
        assert_eq!(
            selected_rows.len(),
            2,
            "entries never wrap at width {width}"
        );
        for y in selected_rows {
            // A double-width glyph may leave one spare cell before the border.
            assert!(
                (1..width - 1).any(|x| buffer[(x, y)].symbol() == "…"),
                "missing truncation marker: width={width}, row={y}"
            );
        }
    }
}

#[test]
fn session_list_stripes_cover_whole_entries() {
    let mut picker = SessionPicker::new((0..3).map(|id| session(id, 1)).collect());
    picker.list_state.select(None);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    terminal
        .draw(|f| picker.render_session_list_impl(f, f.area(), true))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let mut backgrounds = Vec::new();
    for y in 1..29 {
        let text: String = (1..99).map(|x| buffer[(x, y)].symbol()).collect();
        if text.contains("Performance session") {
            let bg = buffer[(98, y)].bg;
            // Both compact lines share one full-width session stripe.
            for row in y..y + 2 {
                assert_eq!(buffer[(1, row)].bg, bg);
                assert_eq!(buffer[(98, row)].bg, bg);
            }
            backgrounds.push(bg);
        }
    }
    assert_eq!(backgrounds.len(), 3);
    assert_eq!(backgrounds[0], backgrounds[2]);
    assert_ne!(backgrounds[0], backgrounds[1]);
    assert_eq!(backgrounds[1], rgb(28, 30, 34));
}

#[test]
fn session_selection_has_stable_rail_and_blended_background() {
    let mut picker = SessionPicker::new((0..3).map(|id| session(id, 1)).collect());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    let indices: Vec<_> = picker
        .item_to_session
        .iter()
        .enumerate()
        .filter_map(|(i, session)| session.map(|_| i))
        .collect();
    let mut positions = Vec::new();
    for selected in indices {
        picker.list_state.select(Some(selected));
        terminal
            .draw(|f| picker.render_session_list_impl(f, f.area(), true))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let mut titles = Vec::new();
        let mut rail_rows = 0;
        for y in 1..29 {
            if buffer[(1, y)].symbol() == "▌" {
                rail_rows += 1;
                assert_eq!(buffer[(1, y)].bg, rgb(36, 43, 42));
                assert_eq!(buffer[(98, y)].bg, rgb(36, 43, 42));
            }
            let text: String = (1..99).map(|x| buffer[(x, y)].symbol()).collect();
            if text.contains("Performance session") {
                let x = (1..99).find(|&x| buffer[(x, y)].symbol() == "P").unwrap();
                titles.push((x, y));
            }
        }
        assert_eq!(rail_rows, 2);
        assert_eq!(titles.len(), 3);
        positions.push(titles);
    }
    assert!(positions.windows(2).all(|pair| pair[0] == pair[1]));
}

#[test]
fn virtualized_session_list_matches_full_ratatui_list() {
    let sessions: Vec<_> = (0..18)
        .map(|id| {
            let mut item = session(id, 1);
            if id % 3 == 0 {
                item.first_user_prompt = None;
            }
            if id % 4 == 0 {
                item.status = SessionStatus::Crashed {
                    message: Some("reason".into()),
                };
            }
            item
        })
        .collect();
    let mut actual = SessionPicker::new(sessions.clone());
    let mut expected = SessionPicker::new(sessions);
    // Include one-row headers among variable-height prompt/crash entries.
    actual
        .items
        .insert(0, PickerItem::SavedHeader { session_count: 18 });
    actual.item_to_session.insert(0, None);
    expected
        .items
        .insert(0, PickerItem::SavedHeader { session_count: 18 });
    expected.item_to_session.insert(0, None);
    for width in [1, 2, 3, 18, 48] {
        for height in [1, 2, 3, 4, 7, 14, 40] {
            let mut a =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            let mut b =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            for offset in [0, 4, 17] {
                for selected in [None, Some(1), Some(6), Some(18)] {
                    actual.list_state = ListState::default()
                        .with_offset(offset)
                        .with_selected(selected);
                    expected.list_state = actual.list_state;
                    a.draw(|f| actual.render_session_list_impl(f, f.area(), true))
                        .unwrap();
                    b.draw(|f| expected.render_session_list_impl(f, f.area(), false))
                        .unwrap();
                    assert_eq!(
                        a.backend().buffer(),
                        b.backend().buffer(),
                        "width={width} height={height} offset={offset} selected={selected:?}"
                    );
                    assert_eq!(
                        actual.list_state, expected.list_state,
                        "width={width} height={height} offset={offset} selected={selected:?}"
                    );
                }
            }
        }
    }
}
