// Purpose: Exercise live and queued turn events through attached and fallback receivers.
// Invariants: Deliver each accepted payload once and retain the original backing allocation through drain.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/state_turn_delivery_tests/channel.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/state_turn_delivery_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use crate::provider::Provider;

#[derive(Clone)]
struct UnusedProvider;

#[async_trait::async_trait]
impl Provider for UnusedProvider {
    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> anyhow::Result<crate::provider::EventStream> {
        panic!("delivery tests must not invoke a provider")
    }

    fn name(&self) -> &str {
        "turn-delivery-test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

// Match the client_lifecycle_tests lease fixture without accessing its private
// items or mutating its source. Restore the environment even after a panic.
struct IsolatedHome {
    previous: Option<std::ffi::OsString>,
    _directory: tempfile::TempDir,
}

impl IsolatedHome {
    fn new() -> Self {
        let directory = tempfile::TempDir::new().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", directory.path());
        Self {
            previous,
            _directory: directory,
        }
    }
}

impl Drop for IsolatedHome {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            crate::env::set_var("JCODE_HOME", previous);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

#[tokio::test]
async fn turn_channel_fallback_and_attached_delivery_move_live_and_drained_payloads_once() {
    let _guard = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let provider: Arc<dyn Provider> = Arc::new(UnusedProvider);
    let registry = crate::tool::Registry::new(Arc::clone(&provider)).await;
    let agent = crate::agent::Agent::new(provider, registry);
    for attached in [false, true] {
        let session_id = format!("turn-delivery-channel-{attached}");
        let members = Arc::new(RwLock::new(HashMap::new()));
        let (fallback, mut fallback_rx) = mpsc::unbounded_channel();
        let (attached_tx, mut attached_rx) = mpsc::unbounded_channel();
        if attached {
            let mut member = member(&session_id, attached_tx.clone());
            member
                .event_txs
                .insert("attached".into(), attached_tx.clone());
            members.write().await.insert(session_id.clone(), member);
        }
        let lease = agent.claim_server_turn().unwrap();
        let identity = lease.identity().clone();
        let channel = TurnEventChannel::new(session_id, Arc::clone(&members), fallback, &lease);
        let sender = channel.sender();
        let output = if attached {
            &mut attached_rx
        } else {
            &mut fallback_rx
        };
        let started = tokio::time::timeout(std::time::Duration::from_secs(2), output.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(started, ServerEvent::TurnStarted { identity: actual } if actual == identity)
        );

        let live = "live payload ".repeat(16_384);
        let live_pointer = live.as_ptr();
        sender.send(ServerEvent::TextDelta { text: live }).unwrap();
        let delivered = tokio::time::timeout(std::time::Duration::from_secs(2), output.recv())
            .await
            .unwrap()
            .unwrap();
        match delivered {
            ServerEvent::TurnEvent {
                identity: actual,
                event,
                ..
            } => {
                assert_eq!(actual, identity);
                assert!(
                    matches!(*event, ServerEvent::TextDelta { text } if text.as_ptr() == live_pointer)
                );
            }
            other => panic!("unexpected live event {other:?}"),
        }

        // Hold the fanout lock so finish() closes the producer queue before it
        // can drain. A retained producer sender must not keep finish blocked.
        let blocked = members.write().await;
        let mut pointers = Vec::new();
        for index in 0..8 {
            let text = format!("drain-{index}:{}", "payload".repeat(16_384));
            pointers.push(text.as_ptr());
            sender.send(ServerEvent::TextDelta { text }).unwrap();
        }
        sender.send(ServerEvent::Done { id: 99 }).unwrap();
        drop(lease);
        assert!(
            agent.claim_server_turn().is_err(),
            "publication pin must reserve runtime"
        );
        let finishing = tokio::spawn(channel.finish());
        tokio::task::yield_now().await;
        drop(blocked);
        tokio::time::timeout(std::time::Duration::from_secs(2), finishing)
            .await
            .unwrap()
            .unwrap();
        for (index, pointer) in pointers.into_iter().enumerate() {
            match output.try_recv().unwrap() {
                ServerEvent::TurnEvent {
                    identity: actual,
                    event,
                    ..
                } => {
                    assert_eq!(actual, identity);
                    match *event {
                        ServerEvent::TextDelta { text } => {
                            assert!(text.starts_with(&format!("drain-{index}:")));
                            assert_eq!(text.as_ptr(), pointer);
                        }
                        other => panic!("unexpected drained payload {other:?}"),
                    }
                }
                other => panic!("unexpected drained event {other:?}"),
            }
        }
        assert!(
            matches!(output.try_recv().unwrap(), ServerEvent::TurnEvent { event, .. } if matches!(*event, ServerEvent::Done { id: 99 }))
        );
        assert!(output.try_recv().is_err());
        assert!(sender.send(ServerEvent::Done { id: 100 }).is_err());
        assert!(agent.claim_server_turn().is_ok());
        if attached {
            assert!(
                fallback_rx.try_recv().is_err(),
                "attached delivery must not duplicate to fallback"
            );
        }
    }
}

/// A cancelled or superseded turn returns without a terminal event. Its drain
/// still tells readers it is over, once, after its output and before the next turn.
#[tokio::test]
async fn a_turn_without_a_terminal_reports_its_drain_once_before_the_next_turn() {
    let _guard = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let provider: Arc<dyn Provider> = Arc::new(UnusedProvider);
    let registry = crate::tool::Registry::new(Arc::clone(&provider)).await;
    let agent = crate::agent::Agent::new(provider, registry);
    let parked = || ServerEvent::Error {
        id: 0,
        message: "limit".into(),
        retry_after_secs: Some(18_000),
        server_resumes: true,
    };
    let failed = ServerEvent::Error {
        id: 0,
        message: "limit".into(),
        retry_after_secs: None,
        server_resumes: false,
    };
    // Superseded mid-run, superseded while parked, then the two real endings.
    for (last, drained) in [
        (None, true),
        (Some(parked()), true),
        (Some(ServerEvent::Done { id: 0 }), false),
        (Some(failed), false),
    ] {
        let (fallback, mut output) = mpsc::unbounded_channel();
        let lease = agent.claim_server_turn().unwrap();
        let identity = lease.identity().clone();
        assert!(agent.server_turn_observer().is_latest(&identity));
        let channel = TurnEventChannel::new(
            "turn-drain".into(),
            Arc::new(RwLock::new(HashMap::new())),
            fallback,
            &lease,
        );
        let sender = channel.sender();
        sender
            .send(ServerEvent::TextDelta {
                text: "last output".into(),
            })
            .unwrap();
        if let Some(last) = last {
            sender.send(last).unwrap();
        }
        drop(lease);
        // Dropped, not finished: the producer was aborted.
        drop(channel);
        let events: Vec<_> = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            let mut events = Vec::new();
            while let Some(event) = output.recv().await {
                events.push(event);
            }
            events
        })
        .await
        .unwrap();
        let ends = |event: &ServerEvent| {
            matches!(event, ServerEvent::TurnEvent { identity: scope, event, .. }
                if *scope == identity && matches!(event.as_ref(), ServerEvent::TurnState {
                    turn_id: None, latest_turn_id, runtime_generation, ..
                } if *latest_turn_id == identity.turn_id
                    && *runtime_generation == identity.runtime_generation))
        };
        assert_eq!(
            events.iter().filter(|event| ends(event)).count(),
            usize::from(drained)
        );
        assert_eq!(events.last().is_some_and(ends), drained);

        // A cancel naming this turn must not reach the one that follows it.
        let next = agent.claim_server_turn().unwrap();
        assert!(!agent.server_turn_observer().is_latest(&identity));
        assert!(agent.server_turn_observer().is_latest(next.identity()));
    }
}
