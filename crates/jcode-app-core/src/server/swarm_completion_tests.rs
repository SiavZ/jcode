// Purpose: Drive real client, headless and live completion paths after cancellation and replacement.
// Invariants: Only the current generation can publish completion. Preserve genuine provider failures on uncancelled turns.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_cascade_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/publication.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/quiet.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// ├── crates/jcode-app-core/src/server/swarm_publication_replacement_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/publication.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/quiet.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests/resume.rs
// └── crates/jcode-app-core/src/server/swarm_publication_replacement_tests.rs
//! Actual terminal publishers must not turn a cancelled descendant into success.
#![allow(clippy::await_holding_lock)]

use super::super::{client_lifecycle, comm_session, live_turn};
use super::{TurnPublication, begin_turn_publication, cancel_spawned_descendant_turns};
use crate::protocol::{ServerEvent, TurnStopReason};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::{RwLock, broadcast, mpsc, oneshot};

#[derive(Clone, Copy, Debug)]
enum CompletionPath {
    Headless,
    Live,
    Client,
}

struct Fixture {
    worker: String,
    coordinator: String,
    stranger: String,
    swarm: live_turn::LiveTurnSwarmContext,
    worker_rx: mpsc::UnboundedReceiver<ServerEvent>,
    coordinator_rx: mpsc::UnboundedReceiver<ServerEvent>,
    stranger_rx: mpsc::UnboundedReceiver<ServerEvent>,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let prefix = format!("publication-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let coordinator = format!("{prefix}-coordinator");
        let worker = format!("{prefix}-worker");
        let stranger = format!("{prefix}-stranger");
        let (coordinator_member, coordinator_rx) =
            super::swarm_cascade_tests::member(&coordinator, None);
        let (worker_member, worker_rx) =
            super::swarm_cascade_tests::member(&worker, Some(&coordinator));
        let (stranger_member, stranger_rx) = super::swarm_cascade_tests::member(&stranger, None);
        let members = Arc::new(RwLock::new(HashMap::from([
            (coordinator.clone(), coordinator_member),
            (worker.clone(), worker_member),
            (stranger.clone(), stranger_member),
        ])));
        let swarms = Arc::new(RwLock::new(HashMap::from([(
            "swarm-1".to_string(),
            HashSet::from([coordinator.clone(), worker.clone(), stranger.clone()]),
        )])));
        let (event_tx, _) = broadcast::channel(32);
        Self {
            worker,
            coordinator,
            stranger,
            swarm: live_turn::LiveTurnSwarmContext::new(
                &members,
                &swarms,
                &Arc::new(RwLock::new(VecDeque::new())),
                &Arc::new(AtomicU64::new(0)),
                &event_tx,
            ),
            worker_rx,
            coordinator_rx,
            stranger_rx,
        }
    }

    async fn cancel(&self) {
        let stopped = cancel_spawned_descendant_turns(
            &self.coordinator,
            &self.swarm.members,
            &self.swarm.swarms_by_id,
            Some(&self.swarm.event_history),
            Some(&self.swarm.event_counter),
            Some(&self.swarm.event_tx),
        )
        .await;
        assert_eq!(stopped, vec![self.worker.clone()]);
    }

    async fn worker_tx(&self) -> mpsc::UnboundedSender<ServerEvent> {
        self.swarm.members.read().await[&self.worker]
            .event_tx
            .clone()
    }
}

async fn complete(
    path: CompletionPath,
    session_id: &str,
    publication: &TurnPublication,
    failed: bool,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    swarm: &live_turn::LiveTurnSwarmContext,
) {
    let result = if failed {
        Err(anyhow::anyhow!("late provider failure"))
    } else {
        Ok(())
    };
    let report = Some("partial output must not count as success".to_string());
    match path {
        CompletionPath::Headless => {
            comm_session::complete_headless_turn(session_id, publication, result, report, swarm)
                .await
        }
        CompletionPath::Live => {
            live_turn::complete_live_turn(
                session_id,
                publication,
                result.map_err(|error| (error, None)),
                report,
                TurnStopReason::Failure,
                tx,
                swarm,
            )
            .await
        }
        CompletionPath::Client => {
            client_lifecycle::complete_client_turn(
                17,
                session_id,
                publication,
                &result,
                report,
                TurnStopReason::Failure,
                false,
                tx,
                swarm,
            )
            .await
        }
    }
}

fn terminal_events(rx: &mut mpsc::UnboundedReceiver<ServerEvent>) -> Vec<ServerEvent> {
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if matches!(
            event,
            ServerEvent::TurnStopped { .. } | ServerEvent::Done { .. } | ServerEvent::Error { .. }
        ) {
            events.push(event);
        }
    }
    events
}

async fn cancellation_then_completion(path: CompletionPath, failed: bool) {
    let mut fixture = Fixture::new();
    let publication = begin_turn_publication(&fixture.worker).await;
    let signal = jcode_agent_runtime::InterruptSignal::new();
    let active = crate::turn_cancel_registry::register_active_turn(&fixture.worker, signal.clone());
    let stranger_signal = jcode_agent_runtime::InterruptSignal::new();
    let _stranger_active = crate::turn_cancel_registry::register_active_turn(
        &fixture.stranger,
        stranger_signal.clone(),
    );
    let stranger_publication = begin_turn_publication(&fixture.stranger).await;
    let tx = fixture.worker_tx().await;
    let worker = fixture.worker.clone();
    let swarm = fixture.swarm.clone();
    let (release_tx, release_rx) = oneshot::channel();
    let completion = tokio::spawn(async move {
        release_rx.await.expect("completion barrier released");
        complete(path, &worker, &publication, failed, &tx, &swarm).await;
    });

    fixture.cancel().await;
    assert!(signal.is_set());
    // Model the real agent's RAII cleanup, which resets its interrupt signal
    // before the server completion callback. Cancellation must remain latched.
    drop(active);
    assert!(!signal.is_set());
    release_tx.send(()).unwrap();
    completion.await.unwrap();

    let members = fixture.swarm.members.read().await;
    assert_eq!(members[&fixture.worker].status, "stopped", "{path:?}");
    assert_eq!(members[&fixture.worker].latest_completion_report, None);
    assert_eq!(members[&fixture.stranger].status, "running");
    assert!(!stranger_signal.is_set());
    drop(members);
    let terminals = terminal_events(&mut fixture.worker_rx);
    assert!(
        matches!(
            terminals.as_slice(),
            [ServerEvent::TurnStopped {
                reason: TurnStopReason::Interrupted,
                ..
            }]
        ),
        "{path:?}: {terminals:?}"
    );
    while let Ok(event) = fixture.coordinator_rx.try_recv() {
        if let ServerEvent::Notification { message, .. } = event {
            assert!(!message.contains("partial output"));
            assert!(!message.contains("is ready for more"));
        }
    }
    assert!(terminal_events(&mut fixture.stranger_rx).is_empty());
    // An unrelated turn still owns its completion, not just its signal.
    let stranger_tx = fixture.swarm.members.read().await[&fixture.stranger]
        .event_tx
        .clone();
    complete(
        path,
        &fixture.stranger,
        &stranger_publication,
        false,
        &stranger_tx,
        &fixture.swarm,
    )
    .await;
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.stranger].status,
        "ready"
    );
}

#[tokio::test]
async fn cancelled_headless_success_stays_stopped() {
    cancellation_then_completion(CompletionPath::Headless, false).await;
}
#[tokio::test]
async fn cancelled_live_success_has_only_interrupted_terminal() {
    cancellation_then_completion(CompletionPath::Live, false).await;
}
#[tokio::test]
async fn cancelled_client_success_has_only_interrupted_terminal() {
    cancellation_then_completion(CompletionPath::Client, false).await;
}
#[tokio::test]
async fn cancelled_headless_error_stays_stopped() {
    cancellation_then_completion(CompletionPath::Headless, true).await;
}
#[tokio::test]
async fn cancelled_live_error_has_only_interrupted_terminal() {
    cancellation_then_completion(CompletionPath::Live, true).await;
}
#[tokio::test]
async fn cancelled_client_error_has_only_interrupted_terminal() {
    cancellation_then_completion(CompletionPath::Client, true).await;
}

async fn new_generation_owns_completion(path: CompletionPath) {
    let mut fixture = Fixture::new();
    let old = begin_turn_publication(&fixture.worker).await;
    let active = crate::turn_cancel_registry::register_active_turn(
        &fixture.worker,
        jcode_agent_runtime::InterruptSignal::new(),
    );
    fixture.cancel().await;
    drop(active);
    let new = begin_turn_publication(&fixture.worker).await;
    super::update_member_status(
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
    let tx = fixture.worker_tx().await;
    let _ = terminal_events(&mut fixture.worker_rx);
    complete(path, &fixture.worker, &old, false, &tx, &fixture.swarm).await;
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "running"
    );
    assert!(terminal_events(&mut fixture.worker_rx).is_empty());
    complete(path, &fixture.worker, &new, false, &tx, &fixture.swarm).await;
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "ready"
    );
    assert!(
        fixture.swarm.members.read().await[&fixture.worker]
            .latest_completion_report
            .is_some()
    );
    let terminals = terminal_events(&mut fixture.worker_rx);
    match path {
        CompletionPath::Headless => assert!(matches!(
            terminals.as_slice(),
            [ServerEvent::Done { id: 0 }]
        )),
        CompletionPath::Live => assert!(matches!(
            terminals.as_slice(),
            [ServerEvent::Done { id: 0 }]
        )),
        CompletionPath::Client => assert!(matches!(
            terminals.as_slice(),
            [ServerEvent::Done { id: 17 }]
        )),
    }
    complete(path, &fixture.worker, &new, true, &tx, &fixture.swarm).await;
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "ready"
    );
    assert!(
        terminal_events(&mut fixture.worker_rx).is_empty(),
        "completion is single-owner"
    );
}

#[tokio::test]
async fn headless_successor_owns_completion() {
    new_generation_owns_completion(CompletionPath::Headless).await;
}
#[tokio::test]
async fn live_successor_owns_completion() {
    new_generation_owns_completion(CompletionPath::Live).await;
}
#[tokio::test]
async fn client_successor_owns_completion() {
    new_generation_owns_completion(CompletionPath::Client).await;
}

#[tokio::test]
async fn uncancelled_superseded_turn_cannot_publish() {
    let mut fixture = Fixture::new();
    let old = begin_turn_publication(&fixture.worker).await;
    let _new = begin_turn_publication(&fixture.worker).await;
    let tx = fixture.worker_tx().await;
    complete(
        CompletionPath::Live,
        &fixture.worker,
        &old,
        false,
        &tx,
        &fixture.swarm,
    )
    .await;
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "running"
    );
    assert!(terminal_events(&mut fixture.worker_rx).is_empty());
}

#[tokio::test]
async fn uncancelled_failure_keeps_each_actual_error_path() {
    for path in [
        CompletionPath::Headless,
        CompletionPath::Live,
        CompletionPath::Client,
    ] {
        let mut fixture = Fixture::new();
        let publication = begin_turn_publication(&fixture.worker).await;
        let tx = fixture.worker_tx().await;
        complete(
            path,
            &fixture.worker,
            &publication,
            true,
            &tx,
            &fixture.swarm,
        )
        .await;
        let members = fixture.swarm.members.read().await;
        assert_eq!(members[&fixture.worker].status, "failed", "{path:?}");
        assert_eq!(
            members[&fixture.worker].latest_completion_report.as_deref(),
            if matches!(path, CompletionPath::Client) {
                Some("partial output must not count as success")
            } else {
                None
            }
        );
        drop(members);
        let events = terminal_events(&mut fixture.worker_rx);
        match path {
            CompletionPath::Headless | CompletionPath::Live | CompletionPath::Client => assert!(
                matches!(
                    events.as_slice(),
                    [
                        ServerEvent::TurnStopped {
                            reason: TurnStopReason::Failure,
                            ..
                        },
                        ServerEvent::Error { .. }
                    ]
                ),
                "{path:?}: {events:?}"
            ),
        }
    }
}

#[path = "swarm_publication_replacement_tests.rs"]
mod replacement_tests;

#[path = "swarm_completion_tests/publication.rs"]
mod publication;
#[path = "swarm_completion_tests/quiet.rs"]
mod quiet;
#[path = "swarm_completion_tests/resume.rs"]
mod resume;
