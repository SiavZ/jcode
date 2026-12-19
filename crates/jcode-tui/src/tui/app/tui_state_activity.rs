// Purpose: Choose login prompts, transient notices, rate-limit countdowns and cache expiry indicators.
// Invariants: Honor sticky notices and use a cache baseline only for the current session, generation and route.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_activity.rs
// ├── crates/jcode-base/src/provider/cache_retention.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-telemetry-core/src/oauth_account.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/oauth_telemetry.rs
// ├── crates/jcode-tui/src/tui/app_helpers_01.rs
// └── crates/jcode-tui/src/tui/status_rows.rs
use super::*;

impl App {
    pub(super) fn view_login_input_hint(&self) -> Option<&'static str> {
        match self.pending_login.as_ref()? {
            PendingLogin::Exchanging { .. } => {
                Some("Login only: exchanging credentials · not sent to AI · please wait")
            }
            PendingLogin::AutoApiKey => {
                Some("Login only: paste any API key · not sent to AI · /cancel")
            }
            PendingLogin::ApiKeyChooseProvider { .. } => {
                Some("Login only: enter provider number or name · not sent to AI · /cancel")
            }
            PendingLogin::ApiKeyProfile { .. }
            | PendingLogin::CursorApiKey
            | PendingLogin::AzureApiKey { .. } => {
                Some("Login only: paste API key · not sent to AI · /cancel")
            }
            PendingLogin::OpenAiAccount { .. }
            | PendingLogin::Gemini { .. }
            | PendingLogin::Antigravity { .. }
            | PendingLogin::AntigravityCli { .. } => {
                Some("Login only: paste callback URL · not sent to AI · /cancel")
            }
            _ => Some("Login only: authentication input · not sent to AI · /cancel"),
        }
    }

    pub(super) fn view_login_input_is_secret(&self) -> bool {
        matches!(
            self.pending_login.as_ref(),
            Some(
                PendingLogin::AutoApiKey
                    | PendingLogin::ApiKeyProfile { .. }
                    | PendingLogin::CursorApiKey
                    | PendingLogin::AzureApiKey { .. }
            )
        )
    }

    pub(super) fn view_status_notice(&self) -> Option<String> {
        if self.idle_hibernation.frame.is_some() {
            return Some(self.idle_hibernation.notice.clone());
        }
        // This priority notice is owned by the telemetry handshake, not the
        // expiring general status slot. Other notices cannot clobber it.
        if crate::telemetry::pending_oauth_account_notice().is_some()
            || self
                .oauth_notice_displayed_at
                .is_some_and(super::super::oauth_telemetry::readable_notice_active)
        {
            return Some(crate::telemetry::OAUTH_ACCOUNT_NOTICE_TEXT.to_string());
        }
        if !self.is_remote
            && self.provider.uses_jcode_compaction()
            && let Ok(manager) = self.registry.compaction().try_read()
            && manager.is_compacting()
        {
            return Some(Self::format_compaction_progress_notice(
                self.app_started.elapsed(),
            ));
        }
        self.status_notice.as_ref().and_then(|(text, at)| {
            if at.elapsed() <= STATUS_NOTICE_TTL {
                Some(text.clone())
            } else {
                None
            }
        })
    }

    pub(super) fn view_learn_hint(&self) -> Option<String> {
        self.learn_hint.as_ref().and_then(|(text, at)| {
            // Learn-hints linger a little longer than status notices so the user
            // has time to read and register the keybinding.
            if at.elapsed() <= Duration::from_secs(8) {
                Some(text.clone())
            } else {
                None
            }
        })
    }

    pub(super) fn view_hotkey_feedback(&self) -> Option<String> {
        self.hotkey_feedback.as_ref().and_then(|(text, at)| {
            // Long enough to read the chord and its action, short enough to
            // stay out of the way during rapid keying.
            if at.elapsed() <= Duration::from_secs(5) {
                Some(text.clone())
            } else {
                None
            }
        })
    }

    pub(super) fn view_rate_limit_remaining(&self) -> Option<Duration> {
        self.rate_limit_reset.and_then(|reset_time| {
            let now = Instant::now();
            if reset_time > now {
                Some(reset_time - now)
            } else {
                None
            }
        })
    }

    pub(super) fn view_cache_ttl_status(&self) -> Option<crate::tui::CacheTtlInfo> {
        let baseline = self.kv_cache.kv_cache_baseline.as_ref()?;
        if baseline.session_id != self.kv_cache_session_id()
            || baseline.cache_generation != self.kv_cache.cache_generation
            || baseline.provider != self.kv_cache_provider_name()
            || baseline.model != self.kv_cache_provider_model()
        {
            return None;
        }
        let ttl_secs = baseline.cache_ttl_secs?;
        let elapsed = baseline.completed_at.elapsed().as_secs();
        let remaining = ttl_secs.saturating_sub(elapsed);
        Some(crate::tui::CacheTtlInfo {
            remaining_secs: remaining,
            ttl_secs,
            is_cold: remaining == 0,
            cold_for_secs: elapsed.saturating_sub(ttl_secs),
            cached_tokens: Some(baseline.input_tokens),
            is_estimate: crate::provider::cache_ttl_is_estimate(&baseline.provider),
        })
    }
}
