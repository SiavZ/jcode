//! Purpose: Apply session changes, resume attachments and dispatch persistence and feature requests.
//! Invariants: Session changes refresh the current control handle. Busy checks precede guarded mutations and explicit persistence waits for its lock.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_session.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/server/client_actions.rs
//! ├── crates/jcode-app-core/src/server/client_event_control.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_processing.rs
//! ├── crates/jcode-app-core/src/server/client_session.rs
//! ├── crates/jcode-app-core/src/server/request_watchdog.rs
//! ├── crates/jcode-base/src/background.rs
//! ├── crates/jcode-base/src/bus.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/util.rs
//! └── external: tokio [runtime]
use super::*;
use crate::bus::BackgroundTaskCompleted;
use crate::server::background_tasks::emit_external_wake;
use crate::server::live_turn::{
    LiveTurnSwarmContext, spawn_stranded_background_completions_after_release,
};
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};

impl Connection<'_> {
    pub(super) async fn dispatch_session(&mut self, request: Request) -> Result<Dispatch> {
        match request {
            Request::Clear { id } => {
                if reject_if_agent_busy_for_request(
                    id,
                    "clear",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                ) {
                    return Ok(Dispatch::Next);
                }
                self.agent = with_client_terminal_env(
                    self.active_terminal_env.clone(),
                    handle_clear_session(
                        id,
                        self.client_selfdev,
                        &mut self.client_session_id,
                        &self.client_connection_id,
                        &self.agent,
                        &self.provider,
                        &mut self.registry,
                        self.control.mcp_pool,
                        self.control.sessions,
                        &self.shutdown_signals,
                        self.control.soft_interrupt_queues,
                        self.control.client_connections,
                        self.control.swarm_members,
                        self.control.swarms_by_id,
                        self.control.file_touch,
                        self.control.channel_subscriptions,
                        self.control.channel_subscriptions_by_session,
                        self.control.swarm_plans,
                        self.control.event_history,
                        self.control.event_counter,
                        self.control.swarm_event_tx,
                        &self.client_event_tx,
                    ),
                )
                .await;
                self.session_control = refresh_session_control_handle(
                    &self.client_session_id,
                    &self.agent,
                    &self.shutdown_signals,
                    self.control.soft_interrupt_queues,
                )
                .await;
            }
            Request::ResumeSession {
                id,
                session_id,
                client_instance_id,
                client_has_local_history,
                allow_session_takeover,
                client_name: _,
            } => {
                let pre_resume_session_id = self.client_session_id.clone();
                let resume_working_dir = {
                    let agent_guard = self.agent.lock().await;
                    agent_guard.working_dir().map(str::to_string)
                };
                self.current_client_instance_id = client_instance_id.clone();
                let queued = queued_before_attach(&session_id);
                {
                    let mut connections = self.control.client_connections.write().await;
                    if let Some(info) = connections.get_mut(&self.client_connection_id) {
                        info.client_instance_id = client_instance_id.clone();
                    }
                }
                self.agent = with_client_terminal_env(
                    self.active_terminal_env.clone(),
                    handle_resume_session(
                        id,
                        session_id,
                        false,
                        resume_working_dir.as_deref(),
                        client_instance_id.as_deref(),
                        client_has_local_history,
                        self.recent_history_messages
                            .map(protocol::HistoryBase::recent),
                        allow_session_takeover,
                        &mut self.client_selfdev,
                        &mut self.client_session_id,
                        &self.client_connection_id,
                        &self.agent,
                        &self.provider,
                        &mut self.registry,
                        self.control.sessions,
                        &self.shutdown_signals,
                        self.control.soft_interrupt_queues,
                        self.control.client_connections,
                        &self.client_debug_state,
                        self.control.swarm_members,
                        self.control.swarms_by_id,
                        self.control.file_touch,
                        self.control.channel_subscriptions,
                        self.control.channel_subscriptions_by_session,
                        self.control.swarm_plans,
                        self.control.swarm_coordinators,
                        &self.client_count,
                        &self.writer,
                        &self.server_name,
                        &self.server_icon,
                        &self.client_event_tx,
                        self.control.mcp_pool,
                        self.control.event_history,
                        self.control.event_counter,
                        self.control.swarm_event_tx,
                        self.supports_pdf_panels,
                        self.supports_turn_identity,
                    ),
                )
                .await?;
                if self.client_session_id != pre_resume_session_id {
                    self.provisional_session = false;
                }
                send_pending_account_notices(&self.agent, &self.client_event_tx);
                refresh_session(
                    self.control.sessions,
                    self.control.client_connections,
                    &self.client_session_id,
                )
                .await;
                self.session_control = refresh_session_control_handle(
                    &self.client_session_id,
                    &self.agent,
                    &self.shutdown_signals,
                    self.control.soft_interrupt_queues,
                )
                .await;
                if let Some(snapshot) = try_available_models_snapshot(&self.agent).await {
                    self.last_available_models_snapshot = Some(snapshot);
                }
                self.deliver_reload_completions(queued);
            }
            Request::ResumeAllSessions { id } => {
                crate::server::client_actions::handle_resume_all_sessions(
                    id,
                    self.control.sessions,
                    self.control.swarm_members,
                    self.control.swarms_by_id,
                    self.control.event_history,
                    self.control.event_counter,
                    self.control.swarm_event_tx,
                    &self.client_event_tx,
                    Some(&crate::server::SwarmState {
                        members: Arc::clone(self.control.swarm_members),
                        swarms_by_id: Arc::clone(self.control.swarms_by_id),
                        plans: Arc::clone(self.control.swarm_plans),
                        coordinators: Arc::clone(self.control.swarm_coordinators),
                    }),
                )
                .await;
            }
            Request::SetSessionEnv { id, env } => {
                let result = crate::server::set_live_session_env(
                    self.control.sessions,
                    &self.client_session_id,
                    env,
                )
                .await;
                if self
                    .client_event_tx
                    .send(match result {
                        Ok(()) => ServerEvent::Done { id },
                        Err(_) => ServerEvent::Error {
                            server_resumes: false,
                            id,
                            message: "Invalid session environment".to_string(),
                            retry_after_secs: None,
                        },
                    })
                    .is_err()
                {
                    crate::logging::debug("Client control response receiver disconnected");
                }
            }
            Request::SetSessionSaved { id, saved, label } => {
                if reject_if_agent_busy_for_request(
                    id,
                    "set_session_saved",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                ) {
                    return Ok(Dispatch::Next);
                }
                handle_set_session_saved(
                    id,
                    saved,
                    label,
                    &self.agent,
                    &self.client_session_id,
                    self.control.swarm_members,
                    &self.client_event_tx,
                )
                .await;
            }
            Request::PersistSession { id } => {
                // Wait for the lock instead of rejecting: this runs at an idle
                // turn boundary and must not fail spuriously.
                let result = self.agent.lock().await.persist_session_now();
                if self
                    .client_event_tx
                    .send(match result {
                        Ok(()) => ServerEvent::Done { id },
                        Err(error) => ServerEvent::Error {
                            server_resumes: false,
                            id,
                            message: crate::util::format_error_chain(&error),
                            retry_after_secs: None,
                        },
                    })
                    .is_err()
                {
                    crate::logging::debug("Client control response receiver disconnected");
                }
            }
            Request::RenameSession { id, title } => {
                if reject_if_agent_busy_for_request(
                    id,
                    "rename_session",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                ) {
                    return Ok(Dispatch::Next);
                }
                handle_rename_session(
                    id,
                    title,
                    &self.agent,
                    &self.client_session_id,
                    self.control.swarm_members,
                    &self.client_event_tx,
                )
                .await;
            }
            Request::SetFeature {
                id,
                feature,
                enabled,
            } => {
                if reject_if_agent_busy_for_request(
                    id,
                    "set_feature",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                ) {
                    return Ok(Dispatch::Next);
                }
                handle_set_feature(
                    id,
                    feature,
                    enabled,
                    &self.agent,
                    &self.client_session_id,
                    &self.friendly_name,
                    &mut self.swarm_enabled,
                    self.control.swarm_members,
                    self.control.swarms_by_id,
                    self.control.swarm_coordinators,
                    self.control.channel_subscriptions,
                    self.control.channel_subscriptions_by_session,
                    self.control.swarm_plans,
                    &self.client_event_tx,
                )
                .await;
            }
            Request::Split { id, feedback_role } => {
                handle_split(
                    id,
                    &self.client_session_id,
                    &self.agent,
                    &self.client_event_tx,
                    feedback_role.as_deref(),
                )
                .await;
            }
            Request::Transfer { id } => {
                if reject_if_agent_busy_for_request(
                    id,
                    "transfer",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                ) {
                    return Ok(Dispatch::Next);
                }
                handle_transfer(
                    id,
                    &self.client_session_id,
                    &self.agent,
                    &self.client_event_tx,
                )
                .await;
            }
            Request::Compact { id, focus } => {
                handle_compact(
                    id,
                    focus,
                    &self.client_connection_id,
                    &self.agent,
                    &self.client_event_tx,
                );
            }

            Request::TriggerMemoryExtraction { id } => {
                if reject_if_agent_busy_for_request(
                    id,
                    "trigger_memory_extraction",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                ) {
                    return Ok(Dispatch::Next);
                }
                handle_trigger_memory_extraction(id, &self.agent, &self.client_event_tx).await;
            }

            _ => unreachable!("only session requests are dispatched here"),
        }
        Ok(Dispatch::Handled)
    }

    /// Show what finished while the daemon reloaded, and wake the session for it.
    /// Each completion moves to the session's queue on disk before it leaves the
    /// pending file, so a kill loses none. One that also waited in the queue
    /// already wakes there, once.
    pub(super) fn deliver_reload_completions(&self, queued: Vec<SoftInterruptMessage>) {
        let (session_id, agent) = (self.client_session_id.clone(), Arc::clone(&self.agent));
        let swarm = LiveTurnSwarmContext::new(
            self.control.swarm_members,
            self.control.swarms_by_id,
            self.control.event_history,
            self.control.event_counter,
            self.control.swarm_event_tx,
        );
        tokio::spawn(async move {
            let accept = |completed: &BackgroundTaskCompleted| {
                let wakes = completed.wake
                    && !crate::soft_interrupt_store::holds_completion(&queued, &completed.task_id);
                let notification =
                    crate::message::format_background_task_notification_markdown(completed);
                // A second hand-over of the same completion has the same id.
                let delivery = format!("delivery_done_{}", completed.task_id);
                let (session_id, members) = (session_id.clone(), Arc::clone(&swarm.members));
                async move {
                    let reason = "background_task_completed";
                    if !wakes
                        || emit_external_wake(&session_id, reason, &notification, &members).await
                    {
                        return true;
                    }
                    let message = SoftInterruptMessage {
                        content: notification,
                        images: Vec::new(),
                        urgent: false,
                        source: SoftInterruptSource::BackgroundTask,
                        client_id: Some(delivery),
                    };
                    crate::soft_interrupt_store::append(&session_id, message)
                        .inspect_err(|error| {
                            crate::logging::warn(&format!("Completion stays pending: {error:#}"));
                        })
                        .is_ok()
                }
                .boxed()
            };
            let handed_over = crate::background::global()
                .hand_over_reload_completions(&session_id, accept)
                .await;
            if handed_over.is_empty() {
                return;
            }
            for mut completed in handed_over {
                completed.wake = false;
                crate::bus::Bus::global()
                    .publish(crate::bus::BusEvent::BackgroundTaskCompleted(completed));
            }
            agent.lock().await.adopt_late_soft_interrupts();
            spawn_stranded_background_completions_after_release(
                std::future::ready(()),
                session_id,
                agent,
                swarm,
            );
        });
    }
}

/// Read this before the attach: its queue delivers, and drops its copies, at once.
pub(super) fn queued_before_attach(session_id: &str) -> Vec<SoftInterruptMessage> {
    crate::soft_interrupt_store::load(session_id).unwrap_or_else(|error| {
        crate::logging::warn(&format!("Queued messages of {session_id}: {error:#}"));
        Vec::new()
    })
}
