// Purpose: Exercise rewind boundaries for queued images and synthetic reminders.
// Invariants: An image-only human prompt gets a checkpoint. Automatic reminders create neither checkpoints nor binding errors.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/checkpoint_input.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
use super::*;

#[test]
fn checkpoint_local_automatic_queue_keeps_human_boundaries() {
    let mut app = create_test_app();
    app.append_queued_user_payload(&crate::todo::build_auto_poke_message(2));
    app.append_queued_user_payload("<system-reminder>Continue.</system-reminder>");
    assert!(app.session.rewind_checkpoints().unwrap().is_empty());
    assert!(
        !app.display_messages
            .iter()
            .any(|message| message.role == "error")
    );
    let boundary = app.session.messages.len();
    app.queued_message_images = vec![("image/png".into(), "AA==".into())];
    app.append_queued_user_payload("");
    let targets = app.session.rewind_checkpoints().unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].message_index, boundary);
    assert!(targets[0].can_restore_files);
}

#[test]
fn checkpoint_local_submission_ignores_synthetic_envelope_without_bind_error() {
    let mut app = create_test_app();
    app.input = crate::todo::build_auto_poke_message(2);
    app.cursor_pos = app.input.len();
    app.submit_input();
    assert!(app.session.rewind_checkpoints().unwrap().is_empty());
    assert!(
        !app.display_messages
            .iter()
            .any(|message| message.role == "error")
    );
}
