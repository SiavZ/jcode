//! Purpose: Release transport resources and finish any retained turn before session cleanup.
//! Invariants: Fail unanswered prompts before waiting for the Agent. A retained task keeps its completion receiver and publishes only its own unfinished generation.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_disconnect.rs
//! ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_processing.rs
//! ├── crates/jcode-app-core/src/server/client_session.rs
//! ├── crates/jcode-app-core/src/turn_cancel_registry.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
use super::*;

impl Connection<'_> {
    pub(super) async fn disconnect(mut self, connection_result: Result<()>) -> Result<()> {
        disconnect_response(
            self.control.sessions,
            self.control.client_connections,
            &self.client_connection_id,
            &self.client_session_id,
        )
        .await;
        // Fail questions this transport can no longer answer before cleanup,
        // which may wait on the Agent that the asking turn still holds.
        self.supports_ask_user
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.ask_user_responses.lock().await.clear();
        if let Some(session) = self.tool_approval_session.take() {
            tool::client_approval::unroute(&session, &self.stdin_req_tx);
        }
        // After the unroute, which takes a closed channel for a lost client.
        stop_client_input(&mut self.stdin_forwarder, &self.tool_approvals).await;

        // A parked turn resumes with no client, like a remote one. While its
        // approving host is away its gated calls would only be refused: that
        // wait is kept for the next attach, whoever leaves last.
        let reloading = crate::server::reload_marker_active(
            crate::server::client_disconnect_cleanup::RELOAD_DISCONNECT_MARKER_MAX_AGE,
        );
        let mut unattended = None;
        let mut only_in_memory = false;
        if !reloading && !tool::client_approval::waits_for_host(&self.client_session_id) {
            unattended = crate::server::usage_limit_resume::unattended(&self.client_session_id);
        } else if !reloading
            && crate::server::usage_limit_resume::running_wait(&self.client_session_id).is_some()
        {
            self.continue_on_disconnect = false;
            // Unloading would lose a wait that the disk takes no record of.
            only_in_memory =
                crate::server::usage_limit_resume::only_in_memory(&self.client_session_id);
        }

        // A failed live-only attach never offered its placeholder to the client.
        // Do not retain it for remote continuation or the empty-session grace period.
        let idle_reconnect_grace = if self.live_only && self.provisional_session {
            self.continue_on_disconnect = false;
            Duration::ZERO
        } else {
            crate::server::client_disconnect_cleanup::IDLE_RECONNECT_GRACE
        };

        crate::server::client_disconnect_cleanup::record_transport_closed(
            &self.client_session_id,
            &self.client_connection_id,
            self.control.client_connections,
        )
        .await;

        // Cleanup serializes the successor decision against live attachment claims.
        // A successor must inherit the active owner, including its completion receiver,
        // rather than just an Agent whose processing task was already aborted.
        let retained_handle =
            if !self.continue_on_disconnect && unattended.is_none() && !only_in_memory {
                let retained = with_client_terminal_env(
                    self.active_terminal_env.clone(),
                    cleanup_client_connection(
                        self.control.sessions,
                        &self.client_session_id,
                        self.client_is_processing,
                        self.continue_on_disconnect,
                        &mut self.processing_task,
                        self.event_handle,
                        self.control.swarm_members,
                        self.control.swarms_by_id,
                        self.control.swarm_coordinators,
                        self.control.swarm_plans,
                        self.control.file_touch,
                        self.control.channel_subscriptions,
                        self.control.channel_subscriptions_by_session,
                        &self.client_debug_state,
                        &self.client_debug_id,
                        self.control.client_connections,
                        &self.client_connection_id,
                        &self.shutdown_signals,
                        self.control.soft_interrupt_queues,
                        self.control.event_history,
                        self.control.event_counter,
                        self.control.swarm_event_tx,
                        &self.client_event_tx,
                        idle_reconnect_grace,
                    ),
                )
                .await?;
                match retained {
                    Some(handle) => handle,
                    None => return connection_result,
                }
            } else {
                self.event_handle
            };

        {
            // Retain the existing turn owner, not the socket. Its JoinHandle and
            // completion receiver stay alive so normal finalization still runs and
            // the daemon cannot idle-shutdown midway through remote work. New
            // attachments receive future events through the existing session fanout.
            detach_client_attachment(
                &self.client_session_id,
                &self.client_connection_id,
                &self.client_debug_id,
                self.control.client_connections,
                &self.client_debug_state,
                self.control.swarm_members,
            )
            .await;
            retained_handle.abort();
            drop(self.reader);
            drop(self.writer);
            // Input prompts belong to this transport and cannot safely be replayed
            // to a new client. Close response channels instead of waiting forever.
            self.stdin_responses.lock().await.clear();
            while only_in_memory
                && crate::server::usage_limit_resume::only_in_memory(&self.client_session_id)
            {
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            // The disk has it now, so the next attach can take it up. Otherwise
            // the turn goes on: the host is back, or a person took it over.
            let kept_on_disk = only_in_memory
                && tool::client_approval::waits_for_host(&self.client_session_id)
                && crate::server::usage_limit_resume::running_wait(&self.client_session_id)
                    .is_some();
            if let Some(handle) = self.processing_task.take() {
                crate::logging::info(&format!(
                    "Retaining disconnected turn for session {}",
                    self.client_session_id
                ));
                let owner_id = handle.id();
                if let Err(error) = handle.await {
                    crate::logging::warn(&format!("Disconnected turn task failed: {error}"));
                }
                while let Ok((done_id, result, report, owner, _finalization, published)) =
                    self.processing_done_rx.try_recv()
                {
                    if Some(done_id) == self.processing_message_id
                        && owner == owner_id
                        && !published
                    {
                        record_processing_completion(
                            self.processing_session_id.as_deref(),
                            &result,
                            report,
                            &self.control.swarm_status(),
                        )
                        .await;
                    }
                }
                self.client_is_processing = false;
            } else {
                // A reattached remote connection may disconnect again while the
                // original lifecycle owns the task. Wait for its active-turn lease
                // before attempting cleanup. Returning early here would leak the
                // session if the original owner had just skipped cleanup for this
                // successor. All finishers serialize cleanup against live attach.
                // A parked server turn has only its lease.
                let leased = || {
                    let observer = self.control.sessions.turn_observer(&self.client_session_id);
                    observer.is_some_and(|observer| observer.snapshot().1.is_some())
                };
                while !kept_on_disk
                    && (leased()
                        || crate::turn_cancel_registry::has_active_turn(&self.client_session_id))
                {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                self.client_is_processing = false;
            }
        }

        with_client_terminal_env(
            self.active_terminal_env,
            cleanup_client_connection(
                self.control.sessions,
                &self.client_session_id,
                self.client_is_processing,
                self.continue_on_disconnect,
                &mut self.processing_task,
                retained_handle,
                self.control.swarm_members,
                self.control.swarms_by_id,
                self.control.swarm_coordinators,
                self.control.swarm_plans,
                self.control.file_touch,
                self.control.channel_subscriptions,
                self.control.channel_subscriptions_by_session,
                &self.client_debug_state,
                &self.client_debug_id,
                self.control.client_connections,
                &self.client_connection_id,
                &self.shutdown_signals,
                self.control.soft_interrupt_queues,
                self.control.event_history,
                self.control.event_counter,
                self.control.swarm_event_tx,
                &self.client_event_tx,
                idle_reconnect_grace,
            ),
        )
        .await?;
        connection_result
    }
}
