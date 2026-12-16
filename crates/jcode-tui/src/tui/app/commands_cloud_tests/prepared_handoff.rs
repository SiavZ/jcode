// Purpose: Check when a prepared cloud handoff may interrupt a running turn.
// Invariants: Only a prepared move requests a single interrupt. A preview preserves both queued text and soft interrupts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud_tests/prepared_handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
use super::*;

#[test]
fn prepared_handoff_interrupts_running_turn_once() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = super::super::super::commands::active_session_id(&app);
    let mut request = pending(CloudCommand::Move { host: None }, &session);
    app.is_processing = true;
    app.pending_cloud_handoff = Some(request.clone());
    app.poll_cloud_job_interrupt_only_for_test();
    assert!(!app.cancel_requested, "unprepared host must not interrupt");

    request.prepared = true;
    app.pending_cloud_handoff = Some(request);
    app.poll_cloud_job_interrupt_only_for_test();
    assert!(app.cancel_requested, "ready host interrupts the turn");
    assert!(app.take_cloud_remote_interrupt());
    assert!(!app.cancel_requested, "remote mode clears the local flag");

    app.poll_cloud_job_interrupt_only_for_test();
    assert!(!app.take_cloud_remote_interrupt(), "interrupts only once");
}

#[test]
fn prepared_preview_does_not_interrupt_or_discard_pending_work() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = super::super::super::commands::active_session_id(&app);
    let mut request = pending(parse_cloud_command("/cloud --dry-run").unwrap(), &session);
    request.prepared = true;
    app.is_processing = true;
    app.pending_cloud_handoff = Some(request);
    app.poll_cloud_job_interrupt_only_for_test();
    assert!(!app.cancel_requested);
    assert!(!app.take_cloud_remote_interrupt());

    app.interleave_message = Some("queued".into());
    app.pending_soft_interrupts.push("interrupt".into());
    app.poll_cloud_job_interrupt_only_for_test();
    assert_eq!(app.interleave_message.as_deref(), Some("queued"));
    assert_eq!(app.pending_soft_interrupts.len(), 1);
    assert!(!app.cancel_requested);
    assert!(!app.take_cloud_remote_interrupt());
}
