// Purpose: Compare silent and ordinary client and live turn completions.
// Invariants: A quiet turn preserves the last real report and sends no duplicate wake.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_completion_tests/quiet.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-session-types/src/lib.rs
// └── external: tokio [test]
use super::*;

async fn finish_with_kept_report(quiet: bool) -> (String, Option<String>, bool) {
    let mut fixture = Fixture::new();
    fixture
        .swarm
        .members
        .write()
        .await
        .get_mut(&fixture.worker)
        .unwrap()
        .latest_completion_report = Some("real report".to_string());
    let publication = begin_turn_publication(&fixture.worker).await;
    let tx = fixture.worker_tx().await;
    live_turn::finish_live_turn(
        &fixture.worker,
        &publication,
        Ok(()),
        None,
        quiet,
        TurnStopReason::Failure,
        &tx,
        &fixture.swarm,
    )
    .await;
    let worker = fixture.swarm.members.read().await[&fixture.worker].clone();
    let notified = std::iter::from_fn(|| fixture.coordinator_rx.try_recv().ok())
        .any(|event| matches!(event, ServerEvent::Notification { .. }));
    (worker.status, worker.latest_completion_report, notified)
}

/// A stale provider wake (a deliberate empty reply) returns the worker to
/// `ready` without erasing its real report or notifying its owner again.
#[tokio::test]
async fn quiet_live_turn_keeps_report_and_notifies_no_owner() {
    let (status, report, notified) = finish_with_kept_report(true).await;
    assert_eq!(status, "ready");
    assert_eq!(report.as_deref(), Some("real report"));
    assert!(!notified);
    // Control: an ordinary empty completion does notify the owner.
    let (_, _, notified) = finish_with_kept_report(false).await;
    assert!(notified);
}

/// A client turn that did no work (a deliberate empty reply, or a wake dropped
/// before it ran) keeps the worker's last report and tells its owner nothing.
#[tokio::test]
async fn quiet_client_turn_keeps_the_last_report() {
    let mut fixture = Fixture::new();
    super::super::update_member_status_with_report(
        &fixture.worker,
        "ready",
        None,
        Some("earlier report".into()),
        &fixture.swarm.members,
        &fixture.swarm.swarms_by_id,
        None,
        None,
        None,
    )
    .await;
    super::super::update_member_status(
        &fixture.worker,
        "running",
        None,
        &fixture.swarm.members,
        &fixture.swarm.swarms_by_id,
        None,
        None,
        None,
    )
    .await;
    while fixture.coordinator_rx.try_recv().is_ok() {}
    let publication = begin_turn_publication(&fixture.worker).await;
    let tx = fixture.worker_tx().await;
    client_lifecycle::complete_client_turn(
        18,
        &fixture.worker,
        &publication,
        &Ok(()),
        None,
        TurnStopReason::Failure,
        true,
        &tx,
        &fixture.swarm,
    )
    .await;
    let members = fixture.swarm.members.read().await;
    let worker = &members[&fixture.worker];
    assert_eq!(worker.status, "ready");
    assert_eq!(
        worker.latest_completion_report.as_deref(),
        Some("earlier report")
    );
    drop(members);
    while let Ok(event) = fixture.coordinator_rx.try_recv() {
        assert!(
            !matches!(event, ServerEvent::Notification { .. }),
            "{event:?}"
        );
    }
}
