// Purpose: Bind a held request to a daemon account cursor and consume fresh recovery events.
// Invariants: Require the same route, account and hold with a newer observation before resuming.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/usage_remote_recovery.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/selection/identity.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset/state.rs
// └── crates/jcode-tui/src/tui/ui_prepare.rs
//! Resume a remote usage hold only after its own login has a newer daemon observation.
use super::*;

use super::usage_reset::RemoteUsageHold;

impl App {
    pub(super) fn apply_remote_account_usage(
        &mut self,
        usage: crate::protocol::ServerEvent,
    ) -> bool {
        if let crate::protocol::ServerEvent::AccountUsage {
            anthropic,
            openai,
            recoveries,
            cli_accounts,
            ..
        } = usage
        {
            if self.is_remote && !self.is_replay {
                crate::tui::ui::header::startup_limits::remember(&anthropic, &openai);
            }
            crate::usage::set_remote_account_usage(anthropic, openai);
            self.usage_reset.remote_cli_accounts = cli_accounts;
            for recovery in recoveries {
                self.resume_after_remote_usage_recovery(&recovery);
            }
            crate::tui::ui::prepare::invalidate_header_prep_cache();
        }
        true
    }

    pub(super) fn subscription_usage_route(
        &self,
    ) -> Option<(jcode_provider_core::ActiveProvider, String)> {
        use jcode_provider_core::ActiveProvider;
        if self.remote_resolved_credential != Some(jcode_provider_core::ResolvedCredential::Oauth) {
            return None;
        }
        let provider = self
            .remote_provider_name
            .as_deref()
            .and_then(jcode_provider_core::parse_provider_hint)
            .filter(|provider| {
                matches!(provider, ActiveProvider::OpenAI | ActiveProvider::Claude)
            })?;
        Some((provider, self.remote_provider_oauth_account_label.clone()?))
    }

    pub(super) fn watch_remote_usage_recovery(
        &mut self,
        cursor: Option<crate::protocol::UsageRecoveryCursor>,
    ) {
        self.usage_reset.remote_limit_wait = self
            .rate_limit_reset
            .zip(cursor)
            .zip(self.subscription_usage_route())
            .map(|((reset, cursor), route)| RemoteUsageHold {
                reset,
                cursor,
                route,
            });
    }

    pub(super) fn expire_remote_usage_hold(&mut self) {
        if self
            .usage_reset
            .remote_limit_wait
            .as_ref()
            .is_some_and(|held| self.rate_limit_reset != Some(held.reset))
        {
            self.usage_reset.remote_limit_wait = None;
        }
    }

    pub(super) fn resume_after_remote_usage_recovery(
        &mut self,
        recovery: &crate::protocol::AccountUsageRecovery,
    ) -> bool {
        let Some(held) = self.usage_reset.remote_limit_wait.as_ref() else {
            return false;
        };
        let Some(cursor) = recovery.cursor.as_ref() else {
            return false;
        };
        if self.rate_limit_reset != Some(held.reset)
            || cursor.daemon != held.cursor.daemon
            || cursor.sequence <= held.cursor.sequence
            || jcode_provider_core::parse_provider_hint(&recovery.provider) != Some(held.route.0)
            || recovery.account_label != held.route.1
            || self.subscription_usage_route().as_ref() != Some(&held.route)
            || self.is_processing
            || self.rate_limit_pending_message.is_none()
            || matches!(self.status, ProcessingStatus::WaitingForNetwork { .. })
        {
            return false;
        }
        let now = Instant::now();
        if let Some(pending) = self.rate_limit_pending_message.as_mut() {
            pending.retry_at = Some(now);
        }
        self.rate_limit_reset = Some(now);
        self.account_change_resend_at = Some(now);
        self.usage_reset.remote_limit_wait = None;
        self.usage_reset.openai_quota_rejected = false;
        self.push_display_message(DisplayMessage::system(
            "Usage available again. Resuming the held turn.",
        ));
        self.set_status_notice("Usage available; resuming");
        true
    }
}
