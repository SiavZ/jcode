// Purpose: Schedule network and overload retries and release holds on relevant credential changes.
// Invariants: Bound retries, leave offline holds alone on account changes and restore failed input before stopping.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/auth/login_diagnostics.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/model_context_recovery_log.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_keybindings.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_policy_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_retry_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_terminal_retry_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// └── crates/jcode-tui/src/tui/backend.rs
#[path = "tui_lifecycle_keybindings.rs"]
mod keybindings;
#[path = "tui_lifecycle_reload_input.rs"]
pub(super) mod reload_input;

#[path = "tui_lifecycle_remote_startup.rs"]
mod remote_startup;
use super::*;
use crate::tui::{backend, keybind};

use super::tui_lifecycle_runtime::credential_change_applies_to;
pub(super) use super::tui_lifecycle_runtime::remote_auto_server_reload;

#[cfg(test)]
#[path = "tui_lifecycle_reload_policy_tests.rs"]
mod reload_policy_tests;

#[cfg(test)]
#[path = "tui_lifecycle_retry_tests.rs"]
mod retry_tests;

#[cfg(test)]
#[path = "tui_lifecycle_terminal_retry_tests.rs"]
mod terminal_retry_tests;

#[path = "tui_lifecycle_history.rs"]
mod history;
#[path = "tui_lifecycle_initial_state.rs"]
mod initial_state;
#[path = "tui_lifecycle_startup.rs"]
mod startup;
impl App {
    pub(super) async fn begin_remote_send(
        &mut self,
        remote: &mut backend::RemoteConnection,
        content: String,
        images: Vec<(String, String)>,
        is_system: bool,
    ) -> Result<u64> {
        remote::begin_remote_send(self, remote, content, images, is_system, None, false, 0).await
    }

    /// The server saved every completed step of a turn that already streamed
    /// output or ran tools. Make the held turn continue from there instead of
    /// sending the prompt again. Returns false when the turn did nothing yet.
    pub(super) fn continue_pending_remote_turn(&mut self) -> bool {
        if !self.remote_turn_streamed_output {
            return false;
        }
        let Some(pending) = self.rate_limit_pending_message.as_mut() else {
            return false;
        };
        pending.content = String::new();
        pending.images.clear();
        pending.is_system = true;
        pending.system_reminder = Some(Self::PROVIDER_ERROR_CONTINUATION.to_string());
        // The model never saw the reply it was writing when the provider
        // failed, so it writes it again. Drop the partial copy on screen.
        self.rollback_streaming_attempt();
        true
    }

    /// Hold the in-flight remote turn after the provider reported it is
    /// overloaded (5xx, 529, "heavy usage, try again in a moment"), then
    /// resend it. Unlike ordinary failures this also covers turns the user
    /// typed: the provider will likely take the same request a moment later,
    /// so making the user resend it by hand is only friction. Bounded by
    /// [`Self::OVERLOAD_RETRY_MAX_ATTEMPTS`] with a growing delay; after that
    /// the turn fails as before and the prompt is restored.
    ///
    /// When the turn already streamed output or ran tools, a full resend would
    /// redo that work and append a second answer. The server saved every
    /// completed step, so the held turn becomes a hidden continuation instead
    /// and the model resumes where it stopped.
    pub(super) fn schedule_pending_remote_overload_retry(&mut self, reason: &str) -> bool {
        if self
            .rate_limit_pending_message
            .as_ref()
            .is_none_or(|pending| pending.overload_attempts >= Self::OVERLOAD_RETRY_MAX_ATTEMPTS)
        {
            return false;
        }
        let continues_turn = self.continue_pending_remote_turn();
        let Some(pending) = self.rate_limit_pending_message.as_mut() else {
            return false;
        };
        pending.auto_retry = true;
        pending.overload_attempts += 1;
        let attempt = pending.overload_attempts;
        let delay_secs = Self::OVERLOAD_RETRY_DELAYS_SECS
            .get(usize::from(attempt - 1))
            .copied()
            .unwrap_or(60);
        let retry_at = Instant::now() + Duration::from_secs(delay_secs);
        pending.retry_at = Some(retry_at);
        self.rate_limit_reset = Some(retry_at);
        self.status_detail = Some(format!(
            "provider overloaded; retrying in {delay_secs}s ({attempt}/{})",
            Self::OVERLOAD_RETRY_MAX_ATTEMPTS
        ));
        let first_line = reason.lines().next().unwrap_or(reason).trim();
        if continues_turn {
            self.push_display_message(DisplayMessage::system(format!(
                "⏳ The provider failed mid-turn. Continuing from the last saved step in {delay_secs}s (attempt {attempt}/{}). {first_line}",
                Self::OVERLOAD_RETRY_MAX_ATTEMPTS
            )));
        } else {
            self.push_display_message(DisplayMessage::system(format!(
                "⏳ The provider is overloaded. Retrying automatically in {delay_secs}s (attempt {attempt}/{}). {first_line}",
                Self::OVERLOAD_RETRY_MAX_ATTEMPTS
            )));
        }
        self.set_status_notice(format!("Provider overloaded; retrying in {delay_secs}s"));
        true
    }

    /// Hold the in-flight remote turn until the network recovers, then resume it.
    ///
    /// Connectivity failures (DNS, connection reset, no route, transient TLS,
    /// timeouts) usually recover: the request never reached the provider, so
    /// resending is safe. When `force` is set (a real provider attempt just
    /// failed) we wait regardless of the pending message's `auto_retry` flag
    /// and promote it to auto-retry so the tick-based resume re-sends it.
    ///
    /// A provider-specific failure (for example DNS for one host) can persist
    /// while the generic connectivity probe succeeds, so each forced wait
    /// consumes one attempt from the per-turn retry budget and returns `false`
    /// once it is spent. Offline probe re-waits (`force == false`) do not
    /// consume attempts because no request was sent.
    pub(super) fn schedule_pending_remote_network_wait_with_force(
        &mut self,
        reason: &str,
        force: bool,
    ) -> bool {
        let Some(pending) = self.rate_limit_pending_message.as_mut() else {
            self.log_recovery_event(
                crate::logging::LogLevel::Warn,
                "RECOVERY_NETWORK_WAIT_SKIPPED",
                "no_pending_turn",
            );
            return false;
        };
        if force {
            if pending.retry_attempts >= Self::AUTO_RETRY_MAX_ATTEMPTS {
                self.log_recovery_event(
                    crate::logging::LogLevel::Warn,
                    "RECOVERY_NETWORK_WAIT_STOPPED",
                    "retry_budget_exhausted",
                );
                return false;
            }
            pending.retry_attempts = pending.retry_attempts.saturating_add(1);
        }
        if !pending.auto_retry {
            if force {
                pending.auto_retry = true;
            } else {
                self.log_recovery_event(
                    crate::logging::LogLevel::Info,
                    "RECOVERY_NETWORK_WAIT_SKIPPED",
                    "auto_retry_disabled",
                );
                return false;
            }
        }

        let plan = crate::network_retry::wait_plan();
        let retry_at =
            Instant::now() + Duration::from_secs(5 * u64::from(pending.retry_attempts.max(1)));
        pending.retry_at = Some(retry_at);
        self.rate_limit_reset = Some(retry_at);
        self.status = ProcessingStatus::WaitingForNetwork {
            listener: plan.listener_summary.clone(),
        };
        self.status_detail = Some("connection failed; waiting before retry".to_string());
        self.log_recovery_event(
            crate::logging::LogLevel::Info,
            "RECOVERY_NETWORK_WAIT_ARMED",
            if force {
                "provider_network_failure"
            } else {
                "offline_probe"
            },
        );

        let content = format!(
            "📡 Network appears offline or the provider is unreachable - waiting to retry automatically. {} - {}",
            plan.listener_summary,
            reason.trim().trim_end_matches('.')
        );
        if let Some(idx) = self.display_messages.iter().rposition(|message| {
            message.role == "system"
                && (message.title.as_deref() == Some("Connection")
                    || message.content.starts_with("📡 Network appears offline"))
        }) {
            self.replace_display_message_title_and_content(
                idx,
                Some("Connection".to_string()),
                content,
            );
        } else {
            self.push_display_message(DisplayMessage {
                role: "system".to_string(),
                content,
                tool_calls: Vec::new(),
                duration_secs: None,
                title: Some("Connection".to_string()),
                tool_data: None,
            });
        }
        true
    }

    /// Notice shown when a held turn is resent because credentials changed.
    pub(super) const ACCOUNT_CHANGED_RESEND_NOTICE: &'static str =
        "🔑 Account changed. Resending your message";

    /// Credentials changed (login, account switch, credential file edit).
    ///
    /// Release a turn waiting for the previous account's reset or backoff.
    ///
    /// Idempotent: once released the hold is due now (or already resent), so
    /// repeated auth broadcasts neither add notices nor resend twice. Offline
    /// holds are left alone because the network, not the account, blocks them.
    ///
    /// `changed_provider` scopes the change: an OpenAI login must not resend a
    /// turn held on an exhausted Claude account (or the reverse). `None` means
    /// the change may affect any provider.
    pub(super) fn release_rate_limit_hold_after_credentials_changed(
        &mut self,
        changed_provider: Option<&str>,
    ) -> bool {
        let held_provider = self.held_turn_provider_name();
        if !credential_change_applies_to(changed_provider, held_provider.as_deref()) {
            crate::logging::info(&format!(
                "Credentials changed for {:?}; keeping hold on {:?}",
                changed_provider, held_provider
            ));
            return false;
        }
        let now = Instant::now();
        self.credentials_changed_at = Some(now);
        self.local_usage_limit_resume_attempts = 0;
        if self.is_processing
            || (self.is_remote && self.rate_limit_pending_message.is_none())
            || matches!(self.status, ProcessingStatus::WaitingForNetwork { .. })
        {
            return false;
        }
        let Some(reset) = self.rate_limit_reset else {
            return false;
        };
        if reset <= now {
            return false;
        }
        self.arm_account_change_resend(now);
        true
    }

    pub(super) fn held_turn_provider_name(&self) -> Option<String> {
        if let Some(name) = self.remote_provider_name.clone() {
            return Some(name);
        }
        if self.is_remote || self.uses_server_or_replay_metadata() {
            return self.remote_effort_identity().0;
        }
        Some(self.provider.name().to_string())
    }

    pub(super) fn arm_account_change_resend(&mut self, at: Instant) {
        if let Some(pending) = self.rate_limit_pending_message.as_mut() {
            pending.retry_attempts = 0;
            pending.overload_attempts = 0;
            pending.retry_at = Some(at);
        }
        self.rate_limit_reset = Some(at);
        self.account_change_resend_at = Some(at);
        self.consecutive_credential_failures = 0;
        self.push_display_message(DisplayMessage::system(
            Self::ACCOUNT_CHANGED_RESEND_NOTICE.to_string(),
        ));
        self.set_status_notice("Account changed; resending");
    }

    /// True when a limit error belongs to a turn that was sent before the
    /// latest credential change, i.e. it reports the previous account's limit.
    pub(super) fn turn_predates_credentials_change(&self) -> bool {
        match (self.credentials_changed_at, self.processing_started) {
            (Some(changed), Some(started)) => started <= changed,
            _ => false,
        }
    }
    /// Stop automatically resuming a held turn whose retry budget is spent.
    ///
    /// Drops the held resend, disarms auto-poke (which would otherwise start
    /// the same loop again at turn end), puts the user's prompt back in the
    /// input box, and explains why the turn paused.
    pub(super) fn pause_exhausted_auto_resume(&mut self, message: String, notice: &str) {
        self.log_recovery_event(
            crate::logging::LogLevel::Warn,
            "RECOVERY_AUTO_RESUME_STOPPED",
            "retry_budget_exhausted",
        );
        self.restore_terminal_remote_retry_input();
        self.clear_pending_remote_retry();
        super::commands::disable_auto_poke(self);
        self.overnight_auto_poke = None;
        self.push_display_message(DisplayMessage::system(format!("🛑 {message}")));
        self.set_status_notice(notice);
    }

    /// Track a failed turn for the credential-failure circuit breaker.
    ///
    /// Returns `true` when the error classifies as a credential/auth failure
    /// AND the consecutive-failure count has reached the breaker threshold,
    /// meaning the caller must stop all automatic resend paths. Non-credential
    /// errors reset the streak (the breaker only guards against retrying a
    /// dead credential, not mixed transient failures).
    pub(super) fn note_error_for_credential_breaker(&mut self, message: &str) -> bool {
        if crate::provider::error_looks_like_credential_failure(message) {
            self.consecutive_credential_failures =
                self.consecutive_credential_failures.saturating_add(1);
            self.consecutive_credential_failures >= Self::CREDENTIAL_FAILURE_BREAKER_THRESHOLD
        } else {
            self.consecutive_credential_failures = 0;
            false
        }
    }

    /// Reset the credential-failure streak. Called when a turn completes
    /// successfully or the user changes auth (login, provider/model switch),
    /// so a fixed credential gets a fresh retry budget.
    pub(super) fn reset_credential_failure_breaker(&mut self) {
        self.consecutive_credential_failures = 0;
    }

    /// Hard-stop every automatic resend path because the session has hit
    /// repeated credential/auth failures. Retrying the identical request
    /// against a dead credential can never succeed; before this breaker,
    /// auto-poke/queued-retry loops logged thousands of 401s in a single
    /// session (one failed turn per resend) until the user noticed.
    pub(super) fn trip_credential_failure_breaker(&mut self, message: &str) {
        self.log_recovery_event(
            crate::logging::LogLevel::Warn,
            "RECOVERY_CREDENTIAL_BREAKER_STOPPED",
            "repeated_auth_failure",
        );
        let failures = self.consecutive_credential_failures;
        self.restore_terminal_remote_retry_input();
        self.clear_pending_remote_retry();
        let cleared_pokes = if self.auto_poke_incomplete_todos {
            super::commands::disable_auto_poke(self)
        } else {
            0
        };
        self.overnight_auto_poke = None;

        // Surface the streak as an explicit auth_failed telemetry event to
        // distinguish "breaker tripped on a dead credential" from blips.
        let reason = crate::auth::login_diagnostics::classify_auth_failure_message(message);
        let provider = self.provider_name().to_string();
        crate::telemetry::record_auth_failed_reason(&provider, "session", reason.label());

        self.push_display_message(DisplayMessage::error(format!(
            "🛑 Stopped automatic retries: {failures} consecutive credential/auth failures. \
             The current login or API key for {provider} is not working, so resending the same \
             request cannot succeed.{} Run /login to re-authenticate (or /model to switch to a \
             working route), then send again.",
            if cleared_pokes == 0 {
                String::new()
            } else {
                format!(" Cleared {cleared_pokes} queued auto-poke follow-up(s).")
            }
        )));
        self.set_status_notice("Stopped: repeated auth failures");
        self.consecutive_credential_failures = 0;
    }

    /// Ask the server to switch the new session to `spec` once connected, the
    /// way a `/model` pick does (`--model` alone only reaches a fresh server).
    pub fn set_startup_model_switch(&mut self, spec: String) {
        self.pending_model_switch = Some(spec);
    }

    pub(in crate::tui::app) fn take_pending_initial_model_spec(&mut self) -> Option<String> {
        self.pending_initial_model_spec.take()
    }
}

include!("tui_lifecycle_helpers_01.rs");
