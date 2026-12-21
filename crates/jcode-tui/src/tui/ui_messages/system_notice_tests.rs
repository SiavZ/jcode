use super::*;

// The token-cost and late-MCP card tests live in `tests_helpers_01_tests.rs`.

#[test]
fn todo_adoption_reminder_fits_one_system_line() {
    assert_one_line_reminder(
        crate::todo::TODO_ADOPTION_NUDGE_MESSAGE,
        "Todo reminder: asked the agent to start a plan",
    );
}

#[test]
fn swarm_parallelism_reminder_fits_one_system_line() {
    assert_one_line_reminder(
        crate::todo::SWARM_PARALLELISM_NUDGE_MESSAGE,
        "Swarm reminder: can workers tackle some tasks in parallel?",
    );
}

fn assert_one_line_reminder(reminder: &str, expected: &str) {
    let summary = crate::todo::auto_poke_display_summary(reminder).expect("reminder summary");
    let msg = DisplayMessage::system(summary);
    for width in [12, 24, 80] {
        let lines = render_system_message(&msg, width, crate::config::DiffDisplayMode::Off);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].width() <= usize::from(width));
        if width == 80 {
            assert!(extract_line_text(&lines[0]).contains(expected));
        }
    }
}
