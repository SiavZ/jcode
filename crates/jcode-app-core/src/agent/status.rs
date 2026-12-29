//! Purpose: Project Agent transcript and provider status and restore its persisted provider route.
//! Invariants: Assistant output previews exclude tool and private reasoning blocks; metadata mutation remains in a narrow child adapter.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/agent/status.rs
//! ├── crates/jcode-app-core/src/agent.rs
//! ├── crates/jcode-app-core/src/agent/metadata_commands.rs
//! ├── crates/jcode-app-core/src/agent/status/output_tail_tests.rs
//! ├── crates/jcode-app-core/src/session_accounts.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/provider/mod.rs
//! ├── crates/jcode-base/src/session.rs
//! ├── crates/jcode-base/src/util.rs
//! ├── crates/jcode-message-types/src/lib.rs
//! ├── crates/jcode-provider-core/src/lib.rs
//! └── crates/jcode-swarm-core/src/lib.rs
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/agent/status.rs
//! ├── crates/jcode-app-core/src/agent.rs
//! ├── crates/jcode-app-core/src/agent/conversation_reset.rs
//! ├── crates/jcode-app-core/src/agent/provider.rs
//! ├── crates/jcode-app-core/src/agent/provider/selection.rs
//! ├── crates/jcode-app-core/src/agent/session_lease_check.rs
//! ├── crates/jcode-app-core/src/agent/session_memory_extraction.rs
//! ├── crates/jcode-app-core/src/agent/session_restore.rs
//! ├── crates/jcode-app-core/src/agent/startup_accounts.rs
//! ├── crates/jcode-app-core/src/agent/status/output_tail_tests.rs
//! ├── crates/jcode-app-core/src/agent/swarm_reminder_tests.rs
//! ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
//! ├── crates/jcode-app-core/src/agent/turn_usage.rs
//! ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
//! ├── crates/jcode-app-core/src/server/comm_session_stop.rs
//! ├── crates/jcode-app-core/src/server/comm_sync.rs
//! └── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
use super::*;

#[path = "metadata_commands.rs"]
mod metadata_commands;

fn assistant_output_tail_after(messages: &[StoredMessage], start_index: usize) -> Option<String> {
    messages
        .iter()
        .skip(start_index)
        .rev()
        .filter(|message| message.role == Role::Assistant)
        .find_map(|message| {
            let text = message
                .content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text { text, .. } => Some(text.as_str()),
                    // Never include tool activity, private reasoning, or results.
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            jcode_swarm_core::normalize_completion_report(Some(text))
        })
}

impl Agent {
    pub(super) fn persist_session_exit(&mut self, status: SessionStatus) {
        // A close normally checkpoints the entire in-memory conversation. An
        // old relay must not replace a newer local route or erase a completed
        // continuation just because its socket closed last.
        if self.provider.name() == "serverless"
            && (crate::server::another_daemon_owns_session(&self.session.id)
                || self.session.relay_storage_changed())
        {
            logging::info(&format!(
                "Skipping stale relay exit save for {}",
                self.session.id
            ));
            return;
        }
        self.persist_soft_interrupt_snapshot();
        if let SessionStatus::Crashed { message } = status {
            self.session.mark_crashed(message);
        } else {
            self.session.mark_closed();
        }
        if !self.session.messages.is_empty() {
            self.persist_session_best_effort("session exit state");
        }
    }

    /// Read-only source for splitting a new session before its first persistence.
    pub(crate) fn session_for_split(&self) -> &Session {
        &self.session
    }

    pub fn session_memory_profile_snapshot(
        &mut self,
    ) -> crate::session::SessionMemoryProfileSnapshot {
        self.session.memory_profile_snapshot()
    }

    pub fn message_count(&self) -> usize {
        self.session.messages.len()
    }

    /// Number of model-visible conversation messages (excludes the immutable
    /// session-context header and internal system reminders).
    pub fn visible_conversation_message_count(&self) -> usize {
        self.session.visible_conversation_message_count()
    }

    /// Role of the most recent model-visible conversation message, if any.
    ///
    /// When this is `User` and the agent is idle, the model still owes a
    /// response for that turn (e.g. the turn errored or was interrupted before
    /// the assistant replied).
    pub fn last_visible_conversation_role(&self) -> Option<Role> {
        self.session
            .visible_conversation_messages()
            .last()
            .map(|message| message.role.clone())
    }

    pub fn last_message_role(&self) -> Option<Role> {
        self.session.messages.last().map(|m| m.role.clone())
    }

    /// The input after the last assistant message, newest first and reminders
    /// aside. `None` stands for a block that is not text.
    fn pending_input(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.session
            .messages
            .iter()
            .rev()
            .take_while(|message| message.role == Role::User)
            .flat_map(|message| {
                message.content.iter().rev().map(move |block| {
                    let text = match block {
                        ContentBlock::Text { text, .. } => Some(text.as_str()),
                        _ => None,
                    };
                    (message.id.as_str(), text)
                })
            })
            .filter(|(_, text)| {
                !text.is_some_and(|text| text.trim_start().starts_with("<system-reminder>"))
            })
    }

    /// The provider wakes the pending turn shows, if it has no prompt of its
    /// own. Any other block (an image, a tool result) is real input.
    fn pending_wakes(&self) -> Vec<(&str, &str)> {
        self.pending_input()
            .map(|(id, text)| {
                text.filter(|text| jcode_message_types::is_provider_wake(text))
                    .map(|wake| (id, wake))
            })
            .collect::<Option<_>>()
            .unwrap_or(vec![])
    }

    /// Only a validated parked wait may recover the wake after restart.
    /// Restore both the provider token and its original transient row.
    pub(crate) fn restore_wait_wakes(&mut self) {
        let mut rows = Vec::new();
        for (id, wake) in self.pending_wakes() {
            self.provider.take_back_wake(wake);
            if rows.last().map(String::as_str) != Some(id) {
                rows.push(id.to_owned());
            }
        }
        self.claude_transient = rows;
    }

    /// A named background completion can authorize a continuation of its
    /// own interrupted worker. Never use an arbitrary trailing prompt.
    pub(crate) fn has_interrupted_completion(&self) -> bool {
        let Some((id, Some(text))) = self.pending_input().next() else {
            return false;
        };
        let local = self
            .session
            .messages
            .iter()
            .rev()
            .take_while(|row| self.session.retained_through.as_ref() != Some(&row.id))
            .any(|row| row.id == id);
        local
            && crate::message::parse_background_task_notification_markdown(text).is_some_and(
                |task| crate::soft_interrupt_store::completion_delivery(&task.task_id) == id,
            )
    }

    pub fn pending_input_has_wake(&self) -> bool {
        !self.pending_wakes().is_empty()
    }

    /// Whether the pending turn collects what the provider's process holds.
    pub fn newest_input_is_wake(&self) -> bool {
        let newest = self.pending_input().next().and_then(|(_, text)| text);
        newest.is_some_and(jcode_message_types::is_provider_wake)
    }

    /// A failed login or first prompt has no conversation to extract. The
    /// synthetic session context alone can exceed the sidecar's length gate.
    /// Returning an empty transcript also covers the disconnect and stop paths.
    pub fn build_transcript_for_extraction(&self) -> String {
        let messages = self.session.visible_conversation_messages();
        if !messages.iter().any(|msg| {
            msg.role == Role::Assistant
                && msg.content.iter().any(|block| match block {
                    ContentBlock::Text { text, .. } => !text.trim().is_empty(),
                    ContentBlock::ToolUse { .. } => true,
                    _ => false,
                })
        }) {
            return String::new();
        }
        crate::memory_agent::build_transcript_for_extraction(
            &self.session.messages_for_provider_uncached(),
        )
    }

    pub fn last_assistant_text(&self) -> Option<String> {
        self.session
            .messages
            .iter()
            .rev()
            .find(|msg| msg.role == Role::Assistant)
            .map(|msg| {
                msg.content
                    .iter()
                    .filter_map(|c| {
                        if let ContentBlock::Text { text, .. } = c {
                            Some(text.clone())
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
    }

    /// Latest non-empty assistant text added at or after `start_index`.
    pub fn latest_assistant_text_after(&self, start_index: usize) -> Option<String> {
        self.session
            .messages
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, message)| {
                if index < start_index || !matches!(&message.role, Role::Assistant) {
                    return None;
                }

                let text = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let text = text.trim();
                (!text.is_empty()).then(|| text.to_string())
            })
    }

    /// Tail of the latest non-empty assistant text response at or after `start_index`.
    /// Earlier commentary, tool activity, reasoning, and results are excluded.
    pub fn recent_assistant_output_tail_after(&self, start_index: usize) -> Option<String> {
        assistant_output_tail_after(&self.session.messages, start_index)
    }

    /// The final visible assistant prose of this turn (its answer), used for
    /// notification previews. Tool calls and reasoning are excluded.
    pub fn final_assistant_text_after(&self, start_index: usize) -> Option<String> {
        self.session
            .messages
            .iter()
            .skip(start_index)
            .rev()
            .filter(|message| message.role == Role::Assistant)
            .find_map(|message| {
                let text = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text, .. } => Some(text.trim()),
                        _ => None,
                    })
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                (!text.is_empty()).then_some(text)
            })
    }

    pub fn last_upstream_provider(&self) -> Option<String> {
        self.last_upstream_provider
            .clone()
            .or_else(|| self.provider.preferred_provider())
    }

    pub fn last_connection_type(&self) -> Option<String> {
        self.last_connection_type.clone()
    }

    pub fn last_status_detail(&self) -> Option<String> {
        self.last_status_detail.clone()
    }

    pub fn provider_name(&self) -> String {
        // `display_name()` resolves the active runtime profile (e.g. NVIDIA NIM)
        // for the OpenRouter slot; for all other providers it equals `name()`.
        self.provider.display_name()
    }

    /// Reasoning effort the active provider is running with, if any.
    pub fn provider_reasoning_effort(&self) -> Option<String> {
        self.provider.reasoning_effort()
    }

    pub fn provider_model(&self) -> String {
        let model = self.provider.model();
        self.provider
            .explicit_provider_pin_for_current_model()
            .map(|pin| format!("{model}@{pin}"))
            .unwrap_or(model)
    }

    pub(super) fn provider_key_for_new_session(&self) -> Option<String> {
        // This is only for newly created sessions. Saved route/account pins
        // remain untouched and must pass the inference capability guard.
        if self.provider.name() == "serverless" {
            return Some("serverless".to_string());
        }
        if let Some((method, label)) = self.observed_oauth_account_route() {
            return Some(format!("{method}@{label}"));
        }
        if self.provider.credential_mode() == jcode_provider_core::CredentialMode::ApiKey
            && self.provider.active_resolved_credential()
                == Some(jcode_provider_core::ResolvedCredential::ApiKey)
        {
            match self.provider.name().to_ascii_lowercase().as_str() {
                "openai" => return Some("openai-api".to_string()),
                "claude" | "anthropic" => return Some("claude-api".to_string()),
                _ => {}
            }
        }
        if self
            .provider
            .explicit_provider_pin_for_current_model()
            .is_some()
        {
            // Provider pins are explicit OpenRouter route identity. Prefer that
            // over ambient runtime env state when a CLI-created Agent snapshots
            // a provider that was configured before the Agent existed.
            return crate::provider::MultiProvider::session_provider_key_for_model_request(
                &self.provider_model(),
                self.provider.name(),
            );
        }

        crate::session::derive_session_provider_key(self.provider.name())
    }

    pub(super) fn uses_local_provider(&self) -> bool {
        !matches!(self.provider.name(), "serverless" | "serverless-byok")
            && !crate::tool::remote_exec::reserved_worker_scope(&self.session.id)
    }

    pub(super) fn unresolved_relay_route(&self) -> bool {
        self.session.provider_key.as_deref() == Some("serverless") && self.uses_local_provider()
    }

    fn restore_relay_route_locally(&mut self) {
        use crate::provider::{MultiProvider, set_model_with_auth_refresh};
        // The runtime badge describes where we are now. Keep the relay key
        // as a non-runnable marker until the exact route is accepted. Older
        // snapshots can carry their only account pin in the provider key.
        self.session.runtime = None;
        if self.session.route_api_method.is_none()
            && let Some(key) = self.session.provider_key.as_deref()
        {
            self.session.route_api_method =
                if jcode_provider_core::oauth_account_label(key).is_some() {
                    Some(key.to_owned())
                } else {
                    jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(key)
                        .map(|route| route.route_api_method().to_owned())
                };
        }
        let model = self
            .session
            .model
            .clone()
            .unwrap_or_else(|| self.provider_model());
        let request = MultiProvider::model_switch_request_for_session_route(
            &model,
            self.session.provider_key.as_deref(),
            self.session.route_api_method.as_deref(),
        );
        // Switching runtimes is not consent to heal an unavailable credential
        // onto a different billing method. Retry the exact route only.
        if let Err(error) = set_model_with_auth_refresh(self.provider.as_ref(), &request) {
            self.session.provider_key = Some("serverless".into());
            logging::error(&format!(
                "Failed to restore hosted model '{model}' locally: {error}"
            ));
            return;
        }
        // Keep the saved account for the lease check. Do not substitute the
        // daemon's default login, even if the provider reports it as active.
        self.session.provider_key =
            MultiProvider::session_provider_key_for_model_request(&request, self.provider.name());
        self.session.model = Some(self.provider_model());
        self.session.allow_account_failover = self.provider.automatic_account_failover();
        self.session.allow_model_fallback = self.provider.automatic_model_fallback();
        self.reconcile_explicit_provider_pin_route();
    }

    /// Re-apply the persisted session model on resume (or attach). A stale
    /// credential pin (the deployment's credential changed type since the
    /// session was created) is recovered onto the usable credential and the
    /// session's route metadata is rewritten to match, so swarm workers and
    /// later resumes inherit the route this session actually runs on.
    pub(crate) fn restore_session_model_from_session(&mut self) {
        crate::session_accounts::refresh_bound_account_route(&mut self.session);
        if self.uses_local_provider() && self.session.has_serverless_route() {
            return self.restore_relay_route_locally();
        }
        let Some(model) = self.session.model.clone() else {
            self.session.model = Some(self.provider_model());
            if self.session.route_api_method.is_none() {
                self.session.capture_route(self.provider.as_ref());
            }
            return;
        };
        match crate::provider::restore_session_model(
            self.provider.as_ref(),
            &model,
            self.session.provider_key.as_deref(),
            self.session.route_api_method.as_deref(),
            self.session.allow_account_failover,
        ) {
            Ok(restore) => {
                self.session.gateway_binding = self.provider.gateway_binding();
                self.session.allow_account_failover = self.provider.automatic_account_failover();
                if self.session.allow_model_fallback && restore.healed_route.is_none() {
                    self.provider.set_automatic_model_fallback_for(
                        &model,
                        self.session.route_api_method.as_deref(),
                    );
                }
                self.session.allow_model_fallback = self.provider.automatic_model_fallback();
                if let Some(healed) = restore.healed_route {
                    logging::warn(&format!(
                        "Session {} route healed: '{}' -> '{}' (provider_key {:?} -> {:?})",
                        self.session.id,
                        healed.stale_request,
                        restore.request,
                        self.session.provider_key,
                        healed.provider_key,
                    ));
                    self.session.provider_key = healed.provider_key;
                    self.session.route_api_method = healed.route_api_method;
                }
                self.reconcile_explicit_provider_pin_route();
            }
            Err(e) => {
                logging::error(&format!(
                    "Failed to restore session model '{}': {}",
                    model, e
                ));
            }
        }
    }

    pub(super) fn reconcile_explicit_provider_pin_route(&mut self) {
        if self
            .provider
            .explicit_provider_pin_for_current_model()
            .is_some()
        {
            self.session.model = Some(self.provider_model());
            self.session.provider_key = Some("openrouter".to_string());
            self.session.pin_route("openrouter".to_string());
        }
    }

    /// Get the short/friendly name for this session (e.g., "fox")
    pub fn session_short_name(&self) -> Option<&str> {
        self.session.short_name.as_deref()
    }
}

#[cfg(test)]
mod output_tail_tests;
