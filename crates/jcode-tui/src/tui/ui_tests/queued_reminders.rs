// Purpose: Check that auto-poke reminders stay out of the visible prompt queue and that queued previews render directly above the input row.
// Invariants: Hiding a reminder never removes it from the pending queue.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/queued_reminders.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// └── external: ratatui [test]
use super::*;

#[test]
fn auto_poke_reminders_stay_out_of_visible_prompt_queue() {
    let reminder =
        "You have 4 incomplete todos. Keep working on them.\nActionable todos:\n- \"Finish work\"";
    assert!(crate::todo::is_auto_poke_message(reminder));
    for user_prompt in [None, Some("my queued followup")] {
        let mut app = TestState {
            queued_messages: vec![reminder.into()],
            ..Default::default()
        };
        if let Some(prompt) = user_prompt {
            app.queued_messages.push(prompt.into());
        }
        assert_eq!(
            input_ui::pending_prompt_count(&app),
            usize::from(user_prompt.is_some())
        );
        let previews = input_ui::pending_queue_preview(&app);
        assert_eq!(previews.len(), usize::from(user_prompt.is_some()));
        assert!(
            previews
                .iter()
                .all(|line| !line.contains("incomplete todos"))
        );

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 4)).unwrap();
        terminal
            .draw(|frame| {
                input_ui::draw_queued(frame, &app, frame.area(), 37);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(!text.contains("incomplete todos"));
        if let Some(prompt) = user_prompt {
            assert!(text.contains(prompt));
        }
        // Hiding presentation must not consume the pending continuation.
        assert_eq!(app.queued_messages[0], reminder);
    }
}

#[test]
fn image_only_interrupt_keeps_its_row_and_number() {
    let app = TestState {
        status: ProcessingStatus::Sending,
        pending_soft_interrupts: vec![String::new(), "next".into()],
        ..Default::default()
    };
    assert_eq!(input_ui::pending_prompt_count(&app), 2);
    assert_eq!(input_ui::pending_queue_preview(&app).len(), 2);

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 2)).unwrap();
    terminal
        .draw(|frame| input_ui::draw_queued(frame, &app, frame.area(), 7))
        .unwrap();
    let rows: Vec<String> = terminal
        .backend()
        .buffer()
        .content
        .chunks(40)
        .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect();
    assert!(rows[0].trim_start().starts_with('7'), "{rows:?}");
    assert!(rows[1].trim_start().starts_with('8'), "{rows:?}");
    assert!(rows[1].contains("next"), "{rows:?}");
}

#[test]
fn queued_preview_renders_directly_above_the_input_row() {
    let app = TestState {
        input: "draft".into(),
        queued_messages: vec!["next task".into(), "later".into()],
        ..Default::default()
    };
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| draw(frame, &app)).unwrap();
    let rows: Vec<String> = terminal
        .backend()
        .buffer()
        .content
        .chunks(100)
        .map(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect();
    let idx = rows
        .iter()
        .position(|row| row.contains("draft"))
        .expect("draft input");
    assert!(!rows[idx].contains("next task"), "{}", rows[idx]);
    for (row, number, text) in [(idx - 2, "1 ", "next task"), (idx - 1, "2 ", "later")] {
        assert!(rows[row].trim_start().starts_with(number), "{}", rows[row]);
        assert!(rows[row].contains(text), "{}", rows[row]);
        assert!(!rows[row].contains("+1"));
    }
    assert!(rows[idx].trim_start().starts_with('3'), "{}", rows[idx]);
}

#[test]
fn queue_mode_icon_reserves_its_terminal_cells_not_its_bytes() {
    let app = TestState {
        queue_mode: true,
        ..Default::default()
    };
    // "1> " takes 3 cells, the two-cell icon and its gap take 3.
    assert_eq!(input_ui::composer_line_width(&app, 40, 1), Some(34));
}
