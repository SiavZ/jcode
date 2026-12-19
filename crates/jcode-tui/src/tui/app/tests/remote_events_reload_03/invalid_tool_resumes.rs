// Purpose: Check local and remote retry decisions when a provider rejects tool calls.
// Invariants: Stop automatic retries, prevent poke rearming and reject an invalid server resume.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/invalid_tool_resumes.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_remote_invalid_tool_calls_breaker_stops_auto_retry_immediately() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.auto_poke_incomplete_todos = true;
    app.auto_poke_default_on = true;
    app.last_submitted_input = Some("continue the adapter".to_string());
    app.rate_limit_pending_message = Some(held_user_turn("continue the adapter", true, 0));
    app.is_processing = true;

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 99,
            message: "Invalid tool calls: GLM-5.3 produced null arguments for 3 rounds. Switch with /model.".to_string(),
            retry_after_secs: Some(2),
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.rate_limit_reset.is_none());
    assert!(!app.auto_poke_incomplete_todos);
    assert!(!app.auto_poke_default_on);
    assert_eq!(app.input, "continue the adapter");
}

#[test]
fn test_local_invalid_tool_calls_breaker_prevents_auto_poke_rearming() {
    let mut app = create_test_app();
    app.auto_poke_incomplete_todos = false;
    app.auto_poke_default_on = true;
    app.last_submitted_input = Some("continue the adapter".to_string());

    app.handle_turn_error(
        "Invalid tool calls: GLM-5.3 produced null arguments for 3 rounds. Switch with /model.",
    );

    assert!(!app.auto_poke_default_on);
    assert_eq!(app.input, "continue the adapter");
    assert_eq!(
        app.status_notice.as_ref().map(|(text, _)| text.as_str()),
        Some("Paused: invalid tool arguments")
    );
}

#[test]
fn test_invalid_tool_calls_cannot_be_adopted_as_server_resume() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.auto_poke_default_on = true;
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 0,
            message: "Invalid tool calls: model produced null arguments".to_string(),
            retry_after_secs: Some(2),
            server_resumes: true,
        },
        &mut remote,
    );
    assert!(!app.auto_poke_default_on);
    assert!(app.rate_limit_reset.is_none());
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.content.contains("server will resume"))
    );
}
