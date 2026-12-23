// Purpose: Classify active and closed transcripts across pending turns, tool results and reload phases.
// Invariants: Require a valid reload marker for closed pending turns and exclude ordinary tool failures.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session_tests/reload.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/reload_signals.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session_tests/reload.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// └── crates/jcode-app-core/src/server/client_session_tests/reload_signals.rs
use super::*;
use anyhow::anyhow;

#[test]
fn restored_active_pending_tool_counts_as_interrupted() {
    let message = crate::session::StoredMessage {
        id: "pending_bg".into(),
        role: crate::message::Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: "wait_1".into(),
            name: "bg".into(),
            input: serde_json::json!({"action": "wait", "max_wait_seconds": 400}),
            thought_signature: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    };
    let agent = test_agent(vec![message]);
    assert!(restored_session_was_interrupted(
        "session_pending_bg",
        &crate::session::SessionStatus::Active,
        &agent,
    ));
}

#[test]
fn restored_active_completed_assistant_does_not_count_as_interrupted() {
    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "done".into(),
        role: crate::message::Role::Assistant,
        content: vec![ContentBlock::Text {
            text: "Done".into(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);
    assert!(!restored_session_was_interrupted(
        "session_done",
        &crate::session::SessionStatus::Active,
        &agent,
    ));
}

#[test]
fn detects_reload_interrupted_generation_text() {
    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "msg_1".to_string(),
        role: crate::message::Role::Assistant,
        content: vec![ContentBlock::Text {
            text: "partial\n\n[generation interrupted - server reloading]".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);

    assert!(session_was_interrupted_by_reload(&agent));
}

#[test]
fn detects_reload_interrupted_tool_result() {
    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "msg_2".to_string(),
        role: crate::message::Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "tool_1".to_string(),
            content: "[Tool 'bash' interrupted by server reload after 0.2s]".to_string(),
            is_error: Some(true),
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);

    assert!(session_was_interrupted_by_reload(&agent));
}

#[test]
fn detects_reload_skipped_tool_result() {
    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "msg_3".to_string(),
        role: crate::message::Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "tool_2".to_string(),
            content: "[Skipped - server reloading]".to_string(),
            is_error: Some(true),
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);

    assert!(session_was_interrupted_by_reload(&agent));
}

#[test]
fn detects_selfdev_reload_tool_result_even_when_not_marked_error() {
    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "msg_3b".to_string(),
        role: crate::message::Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "tool_2b".to_string(),
            content: "Reload initiated. Process restarting...".to_string(),
            is_error: Some(false),
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);

    assert!(session_was_interrupted_by_reload(&agent));
}

#[test]
fn ignores_normal_tool_errors() {
    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "msg_4".to_string(),
        role: crate::message::Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "tool_3".to_string(),
            content: "Error: file not found".to_string(),
            is_error: Some(true),
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);

    assert!(!session_was_interrupted_by_reload(&agent));
}

#[test]
fn restored_closed_session_with_reload_marker_still_counts_as_interrupted() {
    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "msg_5".to_string(),
        role: crate::message::Role::Assistant,
        content: vec![ContentBlock::Text {
            text: "partial\n\n[generation interrupted - server reloading]".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);

    assert!(restored_session_was_interrupted(
        "session_test_reload",
        &crate::session::SessionStatus::Closed,
        &agent,
    ));
}

#[test]
fn restored_closed_session_with_pending_user_message_during_reload_should_count_as_interrupted()
-> Result<()> {
    let _guard = crate::storage::lock_test_env();
    let runtime = tempfile::TempDir::new().map_err(|e| anyhow!(e))?;
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    crate::server::write_reload_state(
        "reload-pending-user",
        "test-hash",
        crate::server::ReloadPhase::Starting,
        Some("session_test_reload".to_string()),
    );

    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "msg_pending_reload".to_string(),
        role: crate::message::Role::User,
        content: vec![ContentBlock::Text {
            text: "continue this after reload".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);

    let interrupted = restored_session_was_interrupted(
        "session_test_reload",
        &crate::session::SessionStatus::Closed,
        &agent,
    );

    crate::server::clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }

    assert!(
        interrupted,
        "a session closed by reload cleanup while processing should be auto-resumed"
    );
    Ok(())
}

#[test]
fn restored_closed_session_with_pending_user_message_during_socket_ready_handoff_counts_as_interrupted()
-> Result<()> {
    let _guard = crate::storage::lock_test_env();
    let runtime = tempfile::TempDir::new().map_err(|e| anyhow!(e))?;
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    crate::server::write_reload_state(
        "reload-pending-user-ready",
        "test-hash",
        crate::server::ReloadPhase::SocketReady,
        Some("session_test_reload".to_string()),
    );

    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "msg_pending_reload_ready".to_string(),
        role: crate::message::Role::User,
        content: vec![ContentBlock::Text {
            text: "continue this after socket-ready handoff".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);

    let interrupted = restored_session_was_interrupted(
        "session_test_reload",
        &crate::session::SessionStatus::Closed,
        &agent,
    );

    crate::server::clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }

    assert!(
        interrupted,
        "a pending user turn closed during socket-ready handoff should still be auto-resumed"
    );
    Ok(())
}

fn pending_user_message() -> crate::session::StoredMessage {
    crate::session::StoredMessage {
        id: "msg_pending_normal_close".to_string(),
        role: crate::message::Role::User,
        content: vec![ContentBlock::Text {
            text: "normal pending user text".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }
}

#[test]
fn restored_closed_session_with_pending_user_message_without_reload_marker_is_not_interrupted() {
    let _guard = crate::storage::lock_test_env();
    let runtime = tempfile::TempDir::new().expect("runtime dir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    crate::server::clear_reload_marker();

    let agent = test_agent(vec![pending_user_message()]);

    let interrupted = restored_session_was_interrupted(
        "session_test_reload",
        &crate::session::SessionStatus::Closed,
        &agent,
    );

    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }

    assert!(!interrupted);
}

#[test]
fn restored_closed_session_without_reload_marker_is_not_interrupted() {
    let agent = test_agent(vec![crate::session::StoredMessage {
        id: "msg_6".to_string(),
        role: crate::message::Role::Assistant,
        content: vec![ContentBlock::Text {
            text: "finished normally".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    }]);

    assert!(!restored_session_was_interrupted(
        "session_test_reload",
        &crate::session::SessionStatus::Closed,
        &agent,
    ));
}

#[path = "reload_signals.rs"]
mod reload_signals;
