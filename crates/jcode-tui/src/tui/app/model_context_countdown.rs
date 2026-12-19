// Purpose: Queue input during an account switch and advance, cancel or confirm the switch.
// Invariants: Keep the held payload recoverable and recheck window consent before dispatch.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-config-types/src/update_policy.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/window_account/failover.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/failover_prompt.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
// └── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn cancel_pending_provider_failover(
        &mut self,
        notice: impl Into<String>,
    ) {
        let notice = notice.into();
        let staged = self.pending_automatic_failover_route.take().is_some();
        let awaiting_ack = self.pending_automatic_failover_request_id.take().is_some();
        self.pending_automatic_failover_started = None;
        if staged || awaiting_ack {
            self.remote_model_switch_in_flight = false;
            if let Some(payload) = self.pending_fallback_resend.take() {
                self.restore_failover_payload(payload);
            }
            self.set_status_notice(notice.clone());
        }
        let Some(pending) = self.pending_provider_failover.take() else {
            return;
        };
        if !self.is_remote {
            self.pending_turn = false;
        }
        if let Some(payload) = pending.remote_resend {
            self.restore_failover_payload(payload);
        }
        self.remove_failover_countdown_message(&pending.prompt.to_label);
        self.push_display_message(DisplayMessage::system(format!(
            "Auto-switch canceled. Kept {} active. Use /model to switch manually.",
            pending.prompt.from_label,
        )));
        self.set_status_notice(notice);
    }

    /// Key handling while an automatic account switch counts down. Returns
    /// true when the key was fully consumed.
    ///
    /// Only Esc cancels. Typing the next prompt must not silently abort the
    /// switch and leave the session on the exhausted account. Enter on a plain
    /// prompt queues it to run after the switch and the held resend. Slash and
    /// shell commands (for example a manual `/model`) cancel and run as usual.
    pub(in crate::tui::app) fn handle_key_during_provider_failover(
        &mut self,
        code: crossterm::event::KeyCode,
    ) -> bool {
        use crossterm::event::KeyCode;
        if self.pending_provider_failover.is_none() || self.is_processing {
            return false;
        }
        match code {
            KeyCode::Esc => {
                self.cancel_pending_provider_failover("Provider auto-switch canceled");
                true
            }
            KeyCode::Enter => {
                let trimmed = self.input.trim();
                if trimmed.is_empty() {
                    return true;
                }
                if trimmed.starts_with('/')
                    || trimmed.starts_with('!')
                    || !self.pending_images.is_empty()
                {
                    self.cancel_pending_provider_failover("Provider auto-switch canceled");
                    return false;
                }
                let prepared = super::super::input::take_prepared_input(self);
                self.queued_messages.push(prepared.expanded);
                let to_label = self
                    .pending_provider_failover
                    .as_ref()
                    .map(|pending| pending.prompt.to_label.clone())
                    .unwrap_or_default();
                self.set_status_notice(format!("Queued. Sends after switching → {to_label}"));
                true
            }
            _ => false,
        }
    }

    pub(super) fn failover_countdown_message(to_label: &str) -> String {
        format!("↪ Switching to {to_label} in 3s. Esc to cancel.")
    }

    pub(super) fn failover_switching_message(to_label: &str) -> String {
        format!("↪ Switching to {to_label} and retrying.")
    }

    /// The in-flight switch line is superseded by the confirmed
    /// "Switched to model" notice, which names the model and account.
    fn remove_failover_switching_message(&mut self) {
        if let Some(idx) = self.display_messages.iter().rposition(|message| {
            message.role == "system"
                && message.content.starts_with("↪ Switching to ")
                && message.content.ends_with(" and retrying.")
        }) {
            self.remove_display_message(idx);
        }
    }

    /// The whole outcome of an automatic failover on one line. A spent
    /// account's error says nothing the notice does not, so it is folded in
    /// as the cause. Any other error stays visible above the notice.
    pub(in crate::tui::app) fn confirmed_failover_message(
        &mut self,
        model: &str,
        suffix: &str,
    ) -> String {
        self.remove_failover_switching_message();
        let usage_exhausted = self.display_messages.last().is_some_and(|message| {
            message.role == "error"
                && jcode_provider_core::is_definitive_usage_exhaustion(&message.content)
        });
        let cause = if usage_exhausted {
            self.remove_display_message(self.display_messages.len() - 1);
            "Usage limit reached. "
        } else {
            ""
        };
        format!("✓ {cause}Switched to model: {model}{suffix}. Retrying.")
    }

    /// The countdown line is only meaningful while the countdown runs. Once the
    /// switch happens (or is canceled), drop it so the transcript keeps just the
    /// outcome rather than how long we waited.
    fn remove_failover_countdown_message(&mut self, to_label: &str) {
        let countdown = Self::failover_countdown_message(to_label);
        if let Some(idx) = self
            .display_messages
            .iter()
            .rposition(|message| message.role == "system" && message.content == countdown)
        {
            self.remove_display_message(idx);
        }
    }

    pub(in crate::tui::app) fn maybe_progress_provider_failover_countdown(&mut self) -> bool {
        let Some(pending) = self.pending_provider_failover.clone() else {
            return false;
        };
        if self.is_processing {
            return false;
        }
        if crate::config::Config::load()
            .provider
            .cross_provider_failover
            != crate::config::CrossProviderFailoverMode::Countdown
        {
            self.cancel_pending_provider_failover("Auto-switch disabled");
            return true;
        }
        // The window policy may have been turned off during the countdown.
        if let Some(route) = pending.prompt.target_route.as_deref()
            && !self.window_allows_automatic_switch(route)
        {
            self.cancel_pending_provider_failover("Account failover is off for this window");
            return true;
        }
        let now = Instant::now();
        if now < pending.deadline {
            let remaining = pending
                .deadline
                .saturating_duration_since(now)
                .as_secs()
                .saturating_add(1)
                .min(3);
            self.set_status_notice(format!(
                "Provider auto-switch → {} in {}s (Esc to cancel)",
                pending.prompt.to_label, remaining
            ));
            return true;
        }

        self.pending_provider_failover = None;
        self.remove_failover_countdown_message(&pending.prompt.to_label);
        if self.is_remote {
            if Self::is_profile_failover_prompt(&pending.prompt) {
                // The remote tick loop sends the switch to the server; the
                // failed turn is resent once the server confirms it.
                self.pending_model_switch = Some(pending.prompt.to_provider.clone());
                self.pending_fallback_resend = pending.remote_resend.clone();
                self.push_display_message(DisplayMessage::system(format!(
                    "Switching {} → {}. Retrying once the server confirms.",
                    pending.prompt.from_label, pending.prompt.to_label,
                )));
                self.set_status_notice(format!(
                    "Provider → {} (retrying)",
                    pending.prompt.to_label
                ));
                return true;
            }
            let selection = pending.prompt.target_route.as_deref().and_then(|target| {
                self.fallback_candidate_routes()
                    .iter()
                    .filter(|route| route.available)
                    .map(crate::provider::RouteSelection::from_model_route)
                    .find(|selection| selection.routed_model_spec() == target)
            });
            let Some(selection) = selection else {
                self.automatic_failover_stopped = true;
                if let Some(payload) = pending.remote_resend {
                    self.restore_failover_payload(payload);
                }
                self.push_display_message(DisplayMessage::error(
                    "Auto-switch target is no longer available. Use /model to switch manually."
                        .to_string(),
                ));
                return true;
            };
            self.pending_automatic_failover_route = Some(selection);
            self.pending_fallback_resend = pending.remote_resend;
            self.set_status_notice(format!(
                "Switching → {} (will retry)",
                pending.prompt.to_label
            ));
            return true;
        }
        match self.apply_provider_switch_for_failover(&pending.prompt) {
            Ok(active_model) => {
                let suffix = switched_model_account_suffix(
                    self.provider.active_auth_method_label(),
                    self.provider.active_oauth_account_email().as_deref(),
                );
                let message = self.confirmed_failover_message(&active_model, &suffix);
                self.push_display_message(DisplayMessage::system(message));
                self.set_status_notice(format!(
                    "Provider → {} (retrying)",
                    pending.prompt.to_label
                ));
                self.pending_turn = true;
                true
            }
            Err(error) => {
                self.automatic_failover_stopped = true;
                self.pending_turn = false;
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to switch provider to {}: {}",
                    pending.prompt.to_label, error
                )));
                self.set_status_notice("Provider switch failed");
                true
            }
        }
    }
}
