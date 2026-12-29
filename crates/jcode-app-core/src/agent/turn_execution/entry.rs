// Purpose: Run foreground, capture, resumed and streamed turns with the caller's lease and hooks.
// Invariants: Validate execution policy before inference and avoid duplicating input or reminders during failover.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/planning.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/stream_request_preparation.rs
// ├── crates/jcode-app-core/src/agent/tool_unlock.rs
// ├── crates/jcode-app-core/src/agent/turn_announcements.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/local_resume.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent/turn_history.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_usage.rs
// ├── crates/jcode-app-core/src/agent/utils.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/idle_hibernation.rs
// ├── crates/jcode-app-core/src/agent/model_usage_tests.rs
// ├── crates/jcode-app-core/src/agent/prompting_profile_tests.rs
// ├── crates/jcode-app-core/src/agent/prompting_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/swarm_reminder_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/agent_tests/cache_session_affinity.rs
// ├── crates/jcode-app-core/src/agent_tests/checkpoint_input.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/usage_history.rs
// ├── crates/jcode-app-core/src/agent_tests/system_prompt_reminder.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/resume_bookkeeping.rs
// └── crates/jcode-app-core/src/server/swarm/inline.rs
use super::*;
use crate::terminal_eprintln as eprintln;

impl Agent {
    pub(crate) async fn resume_turn_streaming_mpsc(
        &mut self,
        system_reminder: Option<String>,
        event_tx: mpsc::UnboundedSender<ServerEvent>,
    ) -> Result<()> {
        let lease = self.claim_server_turn()?;
        self.resume_reserved_turn_streaming_mpsc(&lease, system_reminder, event_tx)
            .await
    }

    pub(crate) async fn resume_reserved_turn_streaming_mpsc(
        &mut self,
        lease: &TurnLease,
        system_reminder: Option<String>,
        event_tx: mpsc::UnboundedSender<ServerEvent>,
    ) -> Result<()> {
        self.validate_server_turn(lease)?;
        self.ensure_execution_policy_supported()?;
        let _runtime_activity =
            crate::runtime_activity::global().try_enter_session(&self.session.id)?;
        if let Some(reminder) = system_reminder {
            self.append_turn_system_reminder(&reminder)?;
        }
        let turn_started_at = Instant::now();
        let start_message_index = self.message_count();
        self.fire_turn_start_hook("usage_limit_resume");
        // Keep the streaming loop off enclosing resume/publication future stacks.
        let result = Box::pin(self.run_reserved_turn_streaming_mpsc(lease, event_tx)).await;
        self.fire_turn_end_hook(&result, turn_started_at, start_message_index);
        result
    }

    async fn refresh_plugin_mcp_before_prompt(&mut self) {
        match self.registry.refresh_plugin_mcp_before_prompt().await {
            Ok(true) => {
                self.refresh_prompt_skills_snapshot();
                self.unlock_tools();
            }
            Ok(false) => {}
            Err(error) => logging::warn(&format!("Unable to refresh plugin MCP sources: {error}")),
        }
    }

    /// Run a single turn with the given user message
    pub async fn run_once(&mut self, user_message: &str) -> Result<()> {
        self.run_once_with_attachments(user_message, Vec::new())
            .await
    }

    pub async fn run_once_with_attachments(
        &mut self,
        user_message: &str,
        attachments: Vec<(String, String)>,
    ) -> Result<()> {
        self.run_foreground(user_message, attachments, true)
            .await
            .map(|_| ())
    }

    /// `run --json` and plain `run` differ in rendering, not lifecycle.
    /// Internal captures must not start a foreground telemetry turn.
    async fn run_foreground(
        &mut self,
        user_message: &str,
        attachments: Vec<(String, String)>,
        print_output: bool,
    ) -> Result<String> {
        self.ensure_execution_policy_supported()?;
        let rewind_checkpoint =
            self.checkpoint_user_input(user_message, !attachments.is_empty(), false);
        self.refresh_plugin_mcp_before_prompt().await;
        let lease = self.claim_server_turn()?;
        let _runtime_activity =
            crate::runtime_activity::global().try_enter_session(&self.session.id)?;
        self.announce_late_mcp_tools().await;
        self.announce_late_skills();
        self.inject_active_skill(user_message);
        self.append_user_context_message_with_display_role(
            user_message,
            attachments,
            None,
            false,
            true,
        )?;
        self.bind_user_checkpoint(rewind_checkpoint)?;
        if trace_enabled() {
            eprintln!("[trace] session_id {}", self.session.id);
        }
        crate::telemetry::record_turn();
        let turn_started_at = Instant::now();
        let start_message_index = self.message_count();
        self.fire_turn_start_hook("run");
        // This loop never reports `no_reply`; drop a streaming turn's flag.
        self.last_turn_no_reply = false;
        let result = self.run_turn_observed(&lease, print_output, None).await;
        // `jcode run` uses this path, so headless turns fire the same
        // lifecycle hooks as streaming turns (docs/HOOKS.md).
        self.fire_turn_end_hook(&result, turn_started_at, start_message_index);
        result
    }

    pub async fn run_once_capture(&mut self, user_message: &str) -> Result<String> {
        self.run_once_capture_with_display_role(user_message, None)
            .await
            .map(|turn| turn.text)
    }

    pub(crate) async fn run_once_capture_with_display_role(
        &mut self,
        user_message: &str,
        display_role: Option<crate::session::StoredDisplayRole>,
    ) -> Result<crate::agent::turn_loops::CapturedTurn> {
        self.run_once_capture_turn(user_message, display_role, None)
            .await
    }

    pub(crate) async fn run_once_capture_observed(
        &mut self,
        user_message: &str,
        display_role: Option<crate::session::StoredDisplayRole>,
        status: Option<&crate::server::CaptureStatus>,
    ) -> Result<String> {
        Ok(self
            .run_once_capture_turn(user_message, display_role, status)
            .await?
            .text)
    }

    async fn run_once_capture_turn(
        &mut self,
        user_message: &str,
        display_role: Option<crate::session::StoredDisplayRole>,
        status: Option<&crate::server::CaptureStatus>,
    ) -> Result<crate::agent::turn_loops::CapturedTurn> {
        self.ensure_execution_policy_supported()?;
        let rewind_checkpoint = self.checkpoint_user_input(
            user_message,
            false,
            display_role.is_some_and(|role| role != crate::session::StoredDisplayRole::JarvisUser),
        );
        self.refresh_plugin_mcp_before_prompt().await;
        let lease = self.claim_server_turn()?;
        let _runtime_activity =
            crate::runtime_activity::global().try_enter_session(&self.session.id)?;
        self.announce_late_mcp_tools().await;
        self.announce_late_skills();
        self.inject_active_skill(user_message);
        self.append_user_context_message_with_display_role(
            user_message,
            Vec::new(),
            display_role,
            false,
            true,
        )?;
        self.bind_user_checkpoint(rewind_checkpoint)?;
        if trace_enabled() {
            eprintln!("[trace] session_id {}", self.session.id);
        }
        self.run_turn_with_outcome(&lease, false, status).await
    }

    pub async fn run_once_capture_with_attachments(
        &mut self,
        user_message: &str,
        attachments: Vec<(String, String)>,
    ) -> Result<String> {
        self.run_foreground(user_message, attachments, false).await
    }

    /// Run one conversation turn with streaming events via mpsc channel (per-client)
    pub async fn run_once_streaming_mpsc(
        &mut self,
        user_message: &str,
        images: Vec<(String, String)>,
        system_reminder: Option<String>,
        event_tx: mpsc::UnboundedSender<ServerEvent>,
    ) -> Result<()> {
        self.run_once_streaming_mpsc_with_display_role(
            user_message,
            images,
            system_reminder,
            event_tx,
            None,
        )
        .await
    }

    pub(crate) async fn run_once_streaming_mpsc_with_display_role(
        &mut self,
        user_message: &str,
        images: Vec<(String, String)>,
        system_reminder: Option<String>,
        event_tx: mpsc::UnboundedSender<ServerEvent>,
        display_role: Option<crate::session::StoredDisplayRole>,
    ) -> Result<()> {
        let lease = self.claim_server_turn()?;
        self.run_reserved_streaming_mpsc(
            &lease,
            user_message,
            images,
            system_reminder,
            event_tx,
            display_role,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn run_reserved_streaming_mpsc(
        &mut self,
        lease: &TurnLease,
        user_message: &str,
        images: Vec<(String, String)>,
        system_reminder: Option<String>,
        event_tx: mpsc::UnboundedSender<ServerEvent>,
        display_role: Option<crate::session::StoredDisplayRole>,
    ) -> Result<()> {
        self.validate_server_turn(lease)?;
        self.ensure_execution_policy_supported()?;
        let _runtime_activity =
            crate::runtime_activity::global().try_enter_session(&self.session.id)?;
        let rewind_checkpoint = self.checkpoint_user_input(
            user_message,
            !images.is_empty(),
            display_role.is_some_and(|role| role != crate::session::StoredDisplayRole::JarvisUser),
        );
        // Inject any pending notifications before the user message
        let alert_start = self.session.messages.len();
        let alerts = self.take_alerts();
        for alert in alerts {
            let alert_text = format!(
                "[NOTIFICATION]\nYou received a notification from another agent working in this codebase:\n\n{alert}\n\nUse the communicate tool to coordinate with other agents (prefer dm; broadcast reaches only your spawned subtree)."
            );
            self.add_message_with_display_role(
                Role::User,
                vec![ContentBlock::Text {
                    text: alert_text,
                    cache_control: None,
                }],
                Some(crate::session::StoredDisplayRole::System),
            );
        }
        self.emit_context_messages_since(alert_start, &event_tx);

        let system_reminder = system_reminder.filter(|value| !value.trim().is_empty());
        // The F2 client renders its own switch notice. Keep the instruction
        // out of both the live context echo and the rendered transcript.
        let local_resume = user_message.trim().is_empty()
            && images.is_empty()
            && system_reminder.as_deref() == Some(Self::LOCAL_RESUME_REMINDER);
        if local_resume {
            anyhow::ensure!(
                self.uses_local_provider(),
                "Local continuation requires a local provider"
            );
            anyhow::ensure!(
                Self::local_resume_prompt(&self.session.messages).is_some(),
                "Local continuation stopped: the request is missing or was already continued. Check the transcript before retrying."
            );
        }
        // A reminder-only turn (e.g. reload recovery) used to persist an empty
        // user message, so the model saw a blank prompt and asked about it.
        // Carry the reminder as the turn's message instead.
        let (user_message, system_reminder, display_role, continues_turn) = match system_reminder {
            Some(reminder) if user_message.trim().is_empty() && images.is_empty() => (
                std::borrow::Cow::Owned(if local_resume {
                    reminder
                } else {
                    format!("[auto] {}", reminder.trim())
                }),
                None,
                display_role.or(Some(crate::session::StoredDisplayRole::System)),
                true,
            ),
            reminder => (
                std::borrow::Cow::Borrowed(user_message),
                reminder,
                display_role,
                false,
            ),
        };

        // Keep synchronous transcript shaping ahead of the prompt, but commit
        // the authentic prompt and bind its rewind boundary before any
        // cancellable async preparation. A remote Cancel/SoftInterrupt can
        // arrive immediately after Message is accepted; if plugin/MCP refresh
        // runs first, cancellation used to leave only an unbound checkpoint and
        // no transcript message, so the prompt vanished from Esc rewind.
        let announcement_start = self.session.messages.len();
        self.announce_late_skills();
        self.emit_context_messages_since(announcement_start, &event_tx);
        self.inject_active_skill(&user_message);
        let input_start = self.session.messages.len();
        self.input_owner.clone_from(&lease.input_owner);
        if let Some((_, pickup)) = &lease.pickup
            && let ServerEvent::SoftInterruptInjected { client_ids, .. } = pickup.as_ref()
            && self.on_claude_code()
        {
            self.turn_delivery = client_ids.first().cloned();
        }
        let appended = self.append_user_context_message_with_display_role(
            &user_message,
            images,
            display_role,
            continues_turn,
            true,
        );
        if lease.pickup.is_some() {
            self.turn_delivery = None;
        }
        appended?;
        self.bind_user_checkpoint(rewind_checkpoint)?;
        if let Some((client, event)) = &lease.pickup
            && client.send(event.as_ref().clone()).is_err()
        {
            crate::logging::debug("Client disconnected after saving queued input");
        }
        // Jarvis input already has a user echo (or a turn-start pickup).
        if !local_resume
            && (continues_turn
                || display_role
                    .is_some_and(|role| role != crate::session::StoredDisplayRole::JarvisUser))
        {
            self.emit_context_messages_since(input_start, &event_tx);
        }
        // The per-turn reminder (swarm DM wake, mission continuation, ...) goes
        // into the transcript after the prompt, never into the system prompt.
        // The system prompt precedes every message, so changing it for one turn
        // invalidated the whole cached conversation on that turn and again on
        // the next turn when it disappeared.
        if let Some(reminder) = system_reminder {
            let reminder_start = self.session.messages.len();
            // The input is saved and must get its answer. The next save writes
            // the reminder too.
            if let Err(error) = self.append_turn_system_reminder(&reminder) {
                logging::warn(&format!("Turn reminder not saved yet: {error:#}"));
            }
            self.emit_context_messages_since(reminder_start, &event_tx);
        }

        if !continues_turn {
            self.refresh_plugin_mcp_before_prompt().await;
        }
        let mcp_announcement_start = self.session.messages.len();
        self.announce_late_mcp_tools().await;
        self.emit_context_messages_since(mcp_announcement_start, &event_tx);
        crate::session_metrics::record_turn(&self.session.id);
        crate::telemetry::record_turn();
        let turn_started_at = Instant::now();
        let start_message_index = self.message_count();
        self.fire_turn_start_hook("chat");
        let result = Box::pin(self.run_reserved_turn_streaming_mpsc(lease, event_tx)).await;
        self.fire_turn_end_hook(&result, turn_started_at, start_message_index);
        result
    }

    /// Re-run the model loop for the turn already in history, without
    /// appending a new user message. Used after the server switched routes
    /// because the previous account hit a usage limit: the failed request is
    /// retried on the new route exactly as if it had never been sent.
    pub(crate) async fn continue_turn_after_failover(
        &mut self,
        lease: &TurnLease,
        system_reminder: Option<String>,
        event_tx: mpsc::UnboundedSender<ServerEvent>,
    ) -> Result<()> {
        self.validate_server_turn(lease)?;
        self.ensure_execution_policy_supported()?;
        if self.is_graceful_shutdown() {
            return Ok(());
        }
        // The original attempt already persisted the turn's reminder in the
        // transcript, so the retried request carries it unchanged.
        let _ = system_reminder;
        let turn_started_at = Instant::now();
        let start_message_index = self.message_count();
        self.fire_turn_start_hook("failover");
        let result = self.run_reserved_turn_streaming_mpsc(lease, event_tx).await;
        self.fire_turn_end_hook(&result, turn_started_at, start_message_index);
        result
    }

    /// Prepare the static provider prefix while a client is idle. Unlike
    /// `tool_definitions`, this does not pin the tool snapshot or consume the
    /// one-shot late-MCP-discovery check before the first real turn.
    pub(crate) async fn prewarm_provider(&self) {
        self.provider.set_session_id(&self.session.id);
        self.bind_provider_workspace();
        if self.provider.owns_agent_loop() {
            return;
        }
        if self.session.is_canary {
            self.registry.register_selfdev_tools().await;
        }
        let tools = match &self.locked_tools {
            Some(tools) => tools.clone(),
            None => self.build_filtered_tool_definitions().await,
        };
        let prompt = self.build_system_prompt_split(None);
        self.provider.prewarm(&tools, &prompt.static_part).await;
    }
}
