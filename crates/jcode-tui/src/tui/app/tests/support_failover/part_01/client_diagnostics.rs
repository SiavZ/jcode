// Purpose: Inspect local and remote message retention, memory summaries and pending interrupts.
// Invariants: Retain a provider message copy only for remote clients and expose queue counts in debug state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01/client_diagnostics.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/debug_profile.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn local_add_provider_message_does_not_retain_local_provider_copy() {
    let mut app = create_test_app();
    app.add_provider_message(Message::user("hello"));
    assert!(app.messages.is_empty());
}

#[test]
fn remote_add_provider_message_retains_remote_provider_copy() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.ensure_provider_messages_hydrated();
    let before = app.messages.len();
    app.add_provider_message(Message::user("hello"));
    assert_eq!(app.messages.len(), before + 1);
}

#[test]
fn debug_memory_profile_includes_app_owned_summary_for_large_client_state() {
    let mut app = create_test_app();
    app.remote_side_pane_images
        .push(crate::session::RenderedImage {
            history_message_index: None,
            media_type: "image/png".to_string(),
            data: "x".repeat(32 * 1024),
            label: Some("preview.png".to_string()),
            source: crate::session::RenderedImageSource::UserInput,
            anchor: None,
        });
    app.observe_page_markdown = "# observe\n".repeat(256);
    app.input_undo_stack.push((
        "draft ".repeat(256),
        12,
        std::sync::Arc::default(),
        Default::default(),
        Default::default(),
    ));

    let profile = app.debug_memory_profile();
    let app_owned = &profile["app_owned"];
    let summary = &profile["summary"];

    assert!(app_owned.is_object());
    assert!(summary.is_object());
    assert!(
        app_owned["images_and_views"]["remote_side_pane_images_bytes"]
            .as_u64()
            .unwrap_or(0)
            >= 32 * 1024
    );
    assert!(
        app_owned["input_history"]["undo_stack_bytes"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );
    assert!(
        summary["total_app_owned_estimate_bytes"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );
    assert!(
        !summary["top_buckets"]
            .as_array()
            .unwrap_or(&Vec::new())
            .is_empty()
    );
}

#[test]
fn debug_state_exposes_pending_interrupt_lifecycle() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.current_message_id = Some(88);
    app.pending_soft_interrupts = vec!["correction".to_string()];
    app.pending_soft_interrupt_requests = vec![(89, "correction".to_string())];
    app.pending_queued_dispatch = true;
    app.remote_session_id = Some("session_test".to_string());

    let state: serde_json::Value =
        serde_json::from_str(&app.handle_debug_command("state")).unwrap();
    assert_eq!(state["processing"], true);
    assert_eq!(state["current_message_id"], 88);
    assert_eq!(state["pending_soft_interrupts"], 1);
    assert_eq!(state["pending_soft_interrupt_requests"], 1);
    assert_eq!(state["pending_queued_dispatch"], true);
    assert_eq!(state["remote_session_id"], "session_test");
    assert!(state["processing_status"].is_string());
}
