// Purpose: Verify background task completions reach a local session once, at the right time.
// Invariants: A mid-turn completion is queued without history injection, and a non-waking idle completion is shown but kept out of model history.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/local/background_delivery_tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// └── crates/jcode-tui/src/tui/app/tests.rs
use super::*;

#[test]
fn completion_during_turn_is_queued_for_next_turn_and_delivered_once() {
    let mut app = super::super::tests::create_test_app();
    app.is_processing = true;
    let before = app.session.messages.len();
    let task = BackgroundTaskCompleted {
        task_id: "bg-midturn".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: app.session.id.clone(),
        status: crate::bus::BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done\n".to_string(),
        output_file: std::env::temp_dir().join("bg-midturn.output"),
        duration_secs: 1.0,
        notify: true,
        wake: true,
    };

    handle_bus_event(
        &mut app,
        Ok(BusEvent::BackgroundTaskCompleted(task.clone())),
    );

    assert_eq!(app.hidden_queued_system_messages.len(), 1);
    assert!(app.hidden_queued_system_messages[0].contains("bg-midturn"));
    assert_eq!(app.session.messages.len(), before, "no mid-turn injection");

    // The main loop's receiver sees the same event after the turn ends.
    app.is_processing = false;
    handle_bus_event(&mut app, Ok(BusEvent::BackgroundTaskCompleted(task)));
    assert_eq!(app.session.messages.len(), before);
    assert_eq!(app.hidden_queued_system_messages.len(), 1);
    assert!(!app.pending_turn);
}

#[test]
fn passive_completion_does_not_block_a_later_waking_republish() {
    let mut app = super::super::tests::create_test_app();
    let before = app.session.messages.len();
    let mut task = BackgroundTaskCompleted {
        task_id: "bg-held".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: app.session.id.clone(),
        status: crate::bus::BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done\n".to_string(),
        output_file: std::env::temp_dir().join("bg-held.output"),
        duration_secs: 1.0,
        notify: true,
        wake: false,
    };
    handle_bus_event(
        &mut app,
        Ok(BusEvent::BackgroundTaskCompleted(task.clone())),
    );
    assert_eq!(app.session.messages.len(), before);

    task.wake = true;
    handle_bus_event(
        &mut app,
        Ok(BusEvent::BackgroundTaskCompleted(task.clone())),
    );
    assert_eq!(app.session.messages.len(), before + 1, "delivered once");
    assert!(app.pending_turn);
    handle_bus_event(&mut app, Ok(BusEvent::BackgroundTaskCompleted(task)));
    assert_eq!(app.session.messages.len(), before + 1, "not twice");
}

#[test]
fn idle_completion_that_must_not_wake_is_shown_but_kept_out_of_history() {
    let mut app = super::super::tests::create_test_app();
    let before = app.session.messages.len();
    let task = BackgroundTaskCompleted {
        task_id: "bg-stopped".to_string(),
        tool_name: "bash".to_string(),
        display_name: None,
        session_id: app.session.id.clone(),
        status: crate::bus::BackgroundTaskStatus::Failed,
        exit_code: None,
        output_preview: "Cancelled by user".to_string(),
        output_file: std::env::temp_dir().join("bg-stopped.output"),
        duration_secs: 1.0,
        notify: true,
        wake: false,
    };

    handle_bus_event(&mut app, Ok(BusEvent::BackgroundTaskCompleted(task)));

    assert_eq!(app.session.messages.len(), before, "no model history write");
    assert!(!app.pending_turn);
    assert!(
        app.display_messages()
            .iter()
            .any(|message| message.content.contains("bg-stopped")),
        "the user still sees the completion"
    );
}
