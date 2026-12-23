// Purpose: Reconcile account switch countdowns, confirmation and retry notices in the transcript.
// Invariants: Only fold the preceding quota failure into a switch and report retrying after the transport accepts the resend.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/model_context_failover_notices.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/serverless_serving.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/model_context_failover_notices.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// └── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
use super::*;

impl App {
    pub(super) fn failover_countdown_message(to_label: &str) -> String {
        format!("↪ Switching to {to_label} in 3s. Esc to cancel.")
    }

    pub(super) fn failover_switching_message(to_label: &str) -> String {
        format!("↪ Switching to {to_label} and retrying.")
    }

    pub(in super::super) const HOSTED_QUOTA_NOTICE: &str = concat!(
        "Jcode received your message, but this account is out of quota. ",
        "Check /account for the reset or use /model to choose a different account, not just a different model."
    );
    const ACCOUNT_RETRY_TITLE: &str = "Account failover";

    fn failover_notice_index(&self, matches: impl Fn(&DisplayMessage) -> bool) -> Option<usize> {
        self.display_messages
            .iter()
            .enumerate()
            .rev()
            .take_while(|(_, message)| message.role != "user")
            .find_map(|(idx, message)| {
                (message.role == "system" && matches(message)).then_some(idx)
            })
    }

    /// Return the position of the switch so notices arriving during the
    /// acknowledgement wait cannot be mistaken for its original cause.
    pub(in crate::tui::app) fn remove_failover_switching_message(&mut self) -> usize {
        if let Some(idx) = self.failover_notice_index(|message| {
            message.content.starts_with("↪ Switching to ")
                && message.content.ends_with(" and retrying.")
        }) {
            self.remove_display_message(idx);
            return idx;
        }
        self.display_messages.len()
    }

    /// Fold only the spent account's error into the switch notice.
    fn take_failover_cause(&mut self) -> &'static str {
        let end = self.remove_failover_switching_message();
        if self.display_messages[..end].last().is_some_and(|message| {
            message.role == "error"
                && (message.content == Self::HOSTED_QUOTA_NOTICE
                    || jcode_provider_core::is_definitive_usage_exhaustion(&message.content))
        }) {
            self.remove_display_message(end - 1);
            "Usage limit reached. "
        } else {
            ""
        }
    }

    pub(in super::super) fn confirmed_failover_message(
        &mut self,
        model: &str,
        suffix: &str,
    ) -> String {
        let cause = self.take_failover_cause();
        format!("✓ {cause}Switched to model: {model}{suffix}. Retrying.")
    }

    pub(in super::super) fn confirm_serverless_account_failover(&mut self, account: &str) {
        let cause = self.take_failover_cause();
        self.push_display_message(
            DisplayMessage::system(format!("✓ {cause}Switched to account {account}."))
                .with_title(Self::ACCOUNT_RETRY_TITLE),
        );
    }

    /// Only report retrying after the transport accepted the resend. Consume
    /// the marker once so a later manual resend still gets its own notice.
    pub(in super::super) fn finish_account_retry_notice(&mut self, sent: bool) -> bool {
        if !self.is_serverless_session() || self.automatic_failover_targets.is_empty() {
            return false;
        }
        let Some(idx) = self.failover_notice_index(|message| {
            message.title.as_deref() == Some(Self::ACCOUNT_RETRY_TITLE)
        }) else {
            return false;
        };
        let mut content = self.display_messages[idx].content.clone();
        if sent {
            content.push_str(" Retrying.");
        }
        self.replace_display_message_title_and_content(idx, None, content)
    }

    /// The countdown line is only meaningful while the countdown runs. Once the
    /// switch happens (or is canceled), drop it so the transcript keeps just the
    /// outcome rather than how long we waited.
    pub(super) fn remove_failover_countdown_message(&mut self, to_label: &str) {
        let countdown = Self::failover_countdown_message(to_label);
        if let Some(idx) = self
            .display_messages
            .iter()
            .rposition(|message| message.role == "system" && message.content == countdown)
        {
            self.remove_display_message(idx);
        }
    }
}
