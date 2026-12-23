// Purpose: Translate connectivity notices into rollback, status and connection events.
// Invariants: Keep cancellation distinct from retry and report disconnected receivers without aborting cleanup.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/stream_batching.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_blocking.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
use super::*;

pub(in crate::agent) enum NetworkRecoveryAction {
    Retry,
    Cancelled,
    GiveUp,
}

pub(super) fn send_turn_event(
    event_tx: &crate::stream_batching::BatchingSender,
    event: ServerEvent,
) {
    if event_tx.send(event).is_err() {
        logging::debug("Turn event receiver disconnected");
    }
}

impl Agent {
    pub(in crate::agent) async fn wait_for_network_recovery_mpsc(
        &mut self,
        tracker: &mut crate::network_retry::NetworkRecoveryTracker,
        reason: &str,
        error_detail: &str,
        offline_only: bool,
        has_partial_output: bool,
        event_tx: &crate::stream_batching::BatchingSender,
    ) -> NetworkRecoveryAction {
        use crate::network_retry::{NetworkRecoveryOutcome, NetworkWaitNotice};

        let cancel_signal = self.graceful_shutdown.clone();
        let cancel_fut = async move {
            cancel_signal.notified().await;
        };
        tokio::pin!(cancel_fut);

        let raw_tx = event_tx.raw().clone();
        let mut rollback_emitted = false;
        let session_id = self.session.id.clone();

        let outcome = tracker
            .wait_for_recovery(
                offline_only,
                cancel_fut,
                |notice| {
                    if has_partial_output && !rollback_emitted {
                        rollback_emitted = true;
                        let (attempt, max) = match &notice {
                            NetworkWaitNotice::Offline { .. } => (1, 1),
                            NetworkWaitNotice::OnlineRetry { attempt, max, .. } => (*attempt, *max),
                        };
                        send_turn_event(event_tx, ServerEvent::RetryRollback { attempt, max });
                    }
                    match notice {
                        NetworkWaitNotice::Offline { listener_summary } => {
                            logging::warn(&format!(
                                "Network disconnect during turn for {}: {} ({}). Waiting for connectivity ({}).",
                                session_id, reason, error_detail, listener_summary
                            ));
                            send_turn_event(event_tx, ServerEvent::ConnectionPhase {
                                phase: crate::network_retry::waiting_for_network_connection_phase(
                                    &listener_summary,
                                ),
                            });
                            send_turn_event(event_tx, ServerEvent::StatusDetail {
                                detail: format!(
                                    "Network disconnected; waiting to reconnect ({})",
                                    listener_summary
                                ),
                            });
                        }
                        NetworkWaitNotice::OnlineRetry {
                            attempt,
                            max,
                            delay_secs,
                        } => {
                            logging::warn(&format!(
                                "Transient network error during turn for {}: {} ({}). Retrying in {}s ({}/{}).",
                                session_id, reason, error_detail, delay_secs, attempt, max
                            ));
                            send_turn_event(event_tx, ServerEvent::ConnectionPhase {
                                phase: crate::message::ConnectionPhase::Retrying { attempt, max }
                                    .to_string(),
                            });
                            send_turn_event(event_tx, ServerEvent::StatusDetail {
                                detail: format!(
                                    "Connection interrupted; retrying in {}s ({}/{})",
                                    delay_secs, attempt, max
                                ),
                            });
                        }
                    }
                },
                std::time::Duration::from_secs(20),
                || {
                    send_stream_keepalive_mpsc(&raw_tx);
                },
            )
            .await;

        match outcome {
            NetworkRecoveryOutcome::RestoredAfterOffline => {
                logging::info(&format!(
                    "Network connectivity restored for {}; automatically resuming turn",
                    self.session.id
                ));
                if event_tx
                    .send(ServerEvent::ConnectionPhase {
                        phase: crate::message::ConnectionPhase::Connecting.to_string(),
                    })
                    .is_err()
                {
                    crate::logging::debug("Remote event receiver disconnected before delivery");
                }
                if event_tx
                    .send(ServerEvent::StatusDetail {
                        detail: "Network restored; resuming...".to_string(),
                    })
                    .is_err()
                {
                    crate::logging::debug("Remote event receiver disconnected before delivery");
                }
                NetworkRecoveryAction::Retry
            }
            NetworkRecoveryOutcome::RetryingWhileOnline { attempt, max } => {
                logging::info(&format!(
                    "Retrying turn for {} after transient network error ({}/{})",
                    self.session.id, attempt, max
                ));
                if event_tx
                    .send(ServerEvent::ConnectionPhase {
                        phase: crate::message::ConnectionPhase::Retrying { attempt, max }
                            .to_string(),
                    })
                    .is_err()
                {
                    crate::logging::debug("Remote event receiver disconnected before delivery");
                }
                NetworkRecoveryAction::Retry
            }
            NetworkRecoveryOutcome::Cancelled => {
                logging::info(&format!(
                    "Turn cancelled while waiting for network recovery in {}",
                    self.session.id
                ));
                NetworkRecoveryAction::Cancelled
            }
            NetworkRecoveryOutcome::OnlineRetryBudgetExhausted { .. } => {
                NetworkRecoveryAction::GiveUp
            }
        }
    }
}
