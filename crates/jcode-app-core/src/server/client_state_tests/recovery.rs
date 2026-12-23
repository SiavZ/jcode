// Purpose: Inspect pending user and tool transcripts and saved continuation intents during reload.
// Invariants: Require matching reload evidence and consume only an accepted matching continuation.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_state_tests/recovery.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

fn write_pending_user_session(
    session_id: &str,
    status: crate::session::SessionStatus,
) -> Result<()> {
    let mut session = crate::session::Session::create_with_id(session_id.to_string(), None, None);
    session.status = status;
    session.add_message(
        crate::message::Role::User,
        vec![crate::message::ContentBlock::Text {
            text: "continue this after reload".to_string(),
            cache_control: None,
        }],
    );
    session.save()
}

#[test]
fn history_reload_recovery_infers_pending_active_user_turn_during_reload() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new()?;
    let runtime = tempfile::TempDir::new()?;
    let _guard = ReloadHistoryEnvGuard::new(home.path(), runtime.path());
    let session_id = "session_history_reload_fallback";
    write_pending_user_session(session_id, crate::session::SessionStatus::Active)?;
    crate::server::write_reload_state(
        "reload-history-fallback",
        "test-hash",
        crate::server::ReloadPhase::SocketReady,
        Some(session_id.to_string()),
    );

    let snapshot = super::super::history_reload_recovery_snapshot(session_id, None);
    assert!(
        snapshot.is_some(),
        "pending user turn during reload should get recovery directive"
    );
    let Some(snapshot) = snapshot else {
        return Ok(());
    };

    assert!(
        snapshot
            .continuation_message
            .contains("interrupted by a server reload")
    );
    Ok(())
}

#[test]
fn history_reload_recovery_does_not_infer_pending_user_turn_without_reload_marker() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new()?;
    let runtime = tempfile::TempDir::new()?;
    let _guard = ReloadHistoryEnvGuard::new(home.path(), runtime.path());
    let session_id = "session_history_no_reload_fallback";
    write_pending_user_session(session_id, crate::session::SessionStatus::Active)?;

    assert!(super::super::history_reload_recovery_snapshot(session_id, None).is_none());
    Ok(())
}

#[test]
fn history_reload_recovery_infers_pending_assistant_tool_during_reload() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new()?;
    let runtime = tempfile::TempDir::new()?;
    let _guard = ReloadHistoryEnvGuard::new(home.path(), runtime.path());
    let session_id = "session_history_pending_bg";
    let mut session = crate::session::Session::create_with_id(session_id.into(), None, None);
    session.status = crate::session::SessionStatus::Active;
    session.add_message(
        crate::message::Role::Assistant,
        vec![crate::message::ContentBlock::ToolUse {
            id: "wait_1".into(),
            name: "bg".into(),
            input: serde_json::json!({"action": "wait", "max_wait_seconds": 400}),
            thought_signature: None,
        }],
    );
    session.save()?;
    assert!(super::super::history_reload_recovery_snapshot(session_id, None).is_none());
    crate::server::write_reload_state(
        "reload-pending-bg",
        "test-hash",
        crate::server::ReloadPhase::SocketReady,
        None,
    );
    assert!(super::super::history_reload_recovery_snapshot(session_id, None).is_some());
    Ok(())
}

#[test]
fn history_reload_recovery_does_not_mark_delivered_until_continuation_is_accepted() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new()?;
    let runtime = tempfile::TempDir::new()?;
    let _guard = ReloadHistoryEnvGuard::new(home.path(), runtime.path());
    let session_id = "session_history_store_owned";
    super::super::super::reload_recovery::persist_intent(
        "reload-store-owned",
        session_id,
        super::super::super::reload_recovery::ReloadRecoveryRole::InterruptedPeer,
        crate::tool::selfdev::ReloadRecoveryDirective {
            reconnect_notice: Some("stored notice".to_string()),
            continuation_message: "stored continuation".to_string(),
        },
        "test store intent",
    )?;

    let Some(snapshot) = super::super::history_reload_recovery_snapshot(session_id, None) else {
        anyhow::bail!("server-owned recovery intent should be used");
    };
    assert_eq!(snapshot.continuation_message, "stored continuation");
    assert!(
        super::super::super::reload_recovery::has_pending_for_session(session_id),
        "building a History payload must not consume the intent; the client may disconnect before queuing it"
    );

    let Some(snapshot_again) = super::super::history_reload_recovery_snapshot(session_id, None)
    else {
        anyhow::bail!("pending server-owned recovery intent should be re-emitted until accepted");
    };
    assert_eq!(snapshot_again.continuation_message, "stored continuation");

    assert!(
        !super::super::super::reload_recovery::mark_delivered_if_matching_continuation(
            session_id,
            "different continuation",
            "unit_test_mismatch",
        )?,
        "mismatched reminders must not consume a pending reload recovery intent"
    );
    assert!(super::super::super::reload_recovery::has_pending_for_session(session_id));

    assert!(
        super::super::super::reload_recovery::mark_delivered_if_matching_continuation(
            session_id,
            "stored continuation",
            "unit_test_accept",
        )?,
        "matching accepted continuation should mark the recovery intent delivered"
    );
    assert!(
        !super::super::super::reload_recovery::has_pending_for_session(session_id),
        "accepted continuation should consume the durable pending intent"
    );
    // Leftover initiating context and interrupted-session evidence must not
    // recreate a continuation that the durable store says was consumed.
    crate::tool::selfdev::ReloadContext {
        task_context: Some("finish reload task".to_string()),
        version_before: "before".to_string(),
        version_after: "after".to_string(),
        session_id: session_id.to_string(),
        timestamp: chrono::Utc::now().to_rfc3339(),
    }
    .save()?;
    assert!(
        super::super::history_reload_recovery_snapshot(session_id, Some(true)).is_none(),
        "delivered intent must override leftover context and interruption evidence"
    );
    assert!(
        super::super::history_reload_recovery_snapshot(session_id, None).is_none(),
        "delivered server-owned recovery intent should no longer be emitted"
    );
    super::super::super::reload_recovery::persist_intent(
        "reload-next",
        session_id,
        super::super::super::reload_recovery::ReloadRecoveryRole::Initiator,
        crate::tool::selfdev::ReloadRecoveryDirective {
            reconnect_notice: None,
            continuation_message: "new reload continuation".to_string(),
        },
        "next reload",
    )?;
    assert_eq!(
        super::super::history_reload_recovery_snapshot(session_id, None)
            .unwrap()
            .continuation_message,
        "new reload continuation"
    );
    Ok(())
}
