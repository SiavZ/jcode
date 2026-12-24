// Purpose: Check which swarm members get a recovery intent at daemon exit.
// Invariants: Idle, completed, cancelled, parked, headless and detached members get none, and a turn that ends during the write loses its intent.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_shutdown_intent_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_tests.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

/// A member whose client is still attached: the receiver is held open.
fn attached(session_id: &str, status: &str) -> (SwarmMember, impl Sized) {
    let (event_tx, client) = mpsc::unbounded_channel();
    let member = SwarmMember {
        event_tx,
        ..member(session_id, status)
    };
    (member, client)
}

#[test]
fn shutdown_intents_cover_only_live_uncancelled_attached_turns() -> anyhow::Result<()> {
    use crate::server::reload_recovery;
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new()?;
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());

    let (live, _live_client) = attached("sigterm-live", "running");
    // Swarm status can outlive the turn: no registered turn, nothing to cut.
    let (completed, _completed_client) = attached("sigterm-completed", "running");
    let (idle, _idle_client) = attached("sigterm-idle", "ready");
    let (cancelled, _cancelled_client) = attached("sigterm-cancelled", "running");
    let (parked, _parked_client) = attached("sigterm-parked", "rate_limited");
    let (mut headless, _headless_client) = attached("sigterm-headless", "running");
    headless.is_headless = true;
    let detached = member("sigterm-detached", "running");
    // Its prompt is parked on the closed save gate: nothing on disk to continue.
    let (unsaved, _unsaved_client) = attached("sigterm-unsaved", "running");

    let stop = InterruptSignal::new();
    stop.fire();
    let turns = [
        ("sigterm-live", InterruptSignal::new()),
        ("sigterm-cancelled", stop),
        ("sigterm-parked", InterruptSignal::new()),
        ("sigterm-headless", InterruptSignal::new()),
        ("sigterm-detached", InterruptSignal::new()),
        ("sigterm-unsaved", InterruptSignal::new()),
    ];
    let _streaming = (turns.each_ref()).map(|(id, _)| {
        (*id != "sigterm-unsaved").then(|| crate::storage::StreamingGuard::new(*id))
    });
    let _turns =
        turns.map(|(id, signal)| crate::turn_cancel_registry::register_active_turn(id, signal));

    let members = [
        live, completed, idle, cancelled, parked, headless, detached, unsaved,
    ];
    assert_eq!(
        reload_recovery::shutdown::persist_shutdown_intents(&members),
        1
    );
    for member in &members {
        assert_eq!(
            reload_recovery::has_pending_for_session(&member.session_id),
            member.session_id == "sigterm-live",
            "{}",
            member.session_id
        );
    }
    let text = crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message();
    assert!(
        reload_recovery::pending_directive_for_session("sigterm-live")?
            .is_some_and(|directive| directive.continuation_message.starts_with(&text))
    );
    Ok(())
}

#[test]
fn shutdown_intent_is_withdrawn_when_the_turn_ends_during_the_write() -> anyhow::Result<()> {
    use crate::server::reload_recovery;
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new()?;
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());

    let (ended, _client) = attached("sigterm-ended", "running");
    let checks = std::cell::Cell::new(0);
    let still_cut_on_first_check_only = |_: &SwarmMember| checks.replace(checks.get() + 1) == 0;
    assert_eq!(
        reload_recovery::shutdown::record_cut_turns([&ended], still_cut_on_first_check_only),
        0
    );
    assert_eq!(checks.get(), 2);
    assert!(reload_recovery::peek_for_session("sigterm-ended")?.is_none());
    Ok(())
}
