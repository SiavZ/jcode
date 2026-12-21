// Purpose: Summarize default-model validation and other configured providers and recommend a relevant login.
// Invariants: Discard stale session results and distinguish expired credentials from incomplete configuration.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/readiness.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/readiness.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_flow/startup_validation.rs
use super::super::{DisplayMessage, onboarding_flow::ExternalCli};
use super::App;

impl App {
    /// Whether a validation detail string looks like an authentication failure
    /// (expired/invalid credentials), which is fixed by logging in again rather
    /// than by switching models.
    fn onboarding_detail_looks_like_auth(detail: &str) -> bool {
        let lower = detail.to_ascii_lowercase();
        lower.contains("401")
            || lower.contains("unauthorized")
            || lower.contains("authentication")
            || lower.contains("invalid api key")
            || lower.contains("invalid x-api-key")
            || lower.contains("credentials")
            || lower.contains("login expired")
            || lower.contains("expired or invalid")
    }

    /// Suggest a concrete `/login <provider>` command the user can actually
    /// complete, instead of the generic `/login`. Preference order:
    /// 1. A jcode login that exists but expired (they clearly use it).
    /// 2. Credentials detected from another CLI (Codex -> openai, Claude Code
    ///    -> claude, Cursor -> cursor), since that login will succeed instantly.
    ///
    /// Falls back to plain `/login` when nothing is detected.
    pub(in crate::tui::app) fn onboarding_login_suggestion() -> String {
        Self::onboarding_login_suggestion_provider()
            .map(|p| format!("/login {p}"))
            .unwrap_or_else(|| "/login".to_string())
    }

    fn onboarding_login_suggestion_provider() -> Option<&'static str> {
        use crate::auth::AuthState;
        let status = crate::auth::AuthStatus::check_fast();
        // An expired login is the strongest signal: the user already picked
        // this provider once, so re-login is the fastest path back to working.
        let states = [
            ("claude", status.anthropic.state),
            ("openai", status.openai),
            ("gemini", status.gemini),
            ("copilot", status.copilot),
            ("cursor", status.cursor),
            ("openrouter", status.openrouter),
        ];
        for (id, state) in states {
            if matches!(state, AuthState::Expired) {
                return Some(id);
            }
        }
        // Otherwise suggest a provider whose credentials another CLI on this
        // machine already holds, so the import/login completes without any
        // new sign-up.
        for cli in super::super::onboarding_flow::detect_external_cli_oauths() {
            let id = match cli {
                ExternalCli::Codex => Some("openai"),
                ExternalCli::ClaudeCode => Some("claude"),
                ExternalCli::Cursor => Some("cursor"),
                ExternalCli::Pi | ExternalCli::OpenCode => None,
            };
            if id.is_some() {
                return id;
            }
        }
        None
    }

    /// Build the "other providers" rows for the onboarding readiness summary.
    ///
    /// We already ran a live ping for the default model; for the remaining
    /// configured providers we trust the cached auth probe (Available -> ready,
    /// Expired -> needs attention). `skip` is the provider key backing the
    /// default model so we don't list it twice.
    fn onboarding_other_provider_rows(skip: Option<&str>) -> (Vec<String>, Vec<String>) {
        use crate::auth::AuthState;
        let status = crate::auth::AuthStatus::check_fast();
        // (display name, provider-key, state)
        let providers: [(&str, &str, AuthState); 8] = [
            ("Anthropic (Claude)", "anthropic", status.anthropic.state),
            ("OpenAI", "openai", status.openai),
            ("Jcode subscription", "jcode", status.jcode),
            ("Gemini", "gemini", status.gemini),
            ("GitHub Copilot", "copilot", status.copilot),
            ("Cursor", "cursor", status.cursor),
            ("OpenRouter", "openrouter", status.openrouter),
            ("Antigravity", "antigravity", status.antigravity),
        ];
        // Normalize the default provider's key so aliases like "claude" map to
        // the canonical "anthropic" bucket we list below.
        let skip = skip.map(|s| {
            let s = s.trim().to_ascii_lowercase();
            match s.as_str() {
                "claude" | "claude cli" => "anthropic".to_string(),
                other => other.to_string(),
            }
        });
        let mut ready = Vec::new();
        let mut attention = Vec::new();
        for (name, key, state) in providers {
            if skip.as_deref() == Some(key) {
                continue;
            }
            match state {
                AuthState::Available => ready.push(name.to_string()),
                AuthState::Expired => attention.push(format!(
                    "{name} - {}",
                    Self::onboarding_attention_reason(key)
                )),
                AuthState::NotConfigured => {}
            }
        }
        (ready, attention)
    }

    /// Why a provider needs attention, taken from its recorded credential
    /// lifecycle rather than assumed.
    ///
    /// `AuthState::Expired` is overloaded: it means both "partially configured"
    /// and "the token is dead". Reporting the wrong one is how the readiness
    /// summary told a user "GitHub Copilot - login expired" for a provider that
    /// was never configured. `CredState` knows the difference, so ask it.
    fn onboarding_attention_reason(provider_key: &str) -> &'static str {
        use crate::auth::refresh_state::{CredState, cred_state};
        // No refresh token to fingerprint here: `cred_state` then reports
        // `Stale` rather than `Rejected`, which is the conservative answer.
        match cred_state(provider_key, None) {
            // Nothing was ever recorded for this provider, so there is no
            // evidence of an expiry. Say what we actually know.
            CredState::Absent => "needs sign-in",
            CredState::Present => "configured, not verified",
            CredState::Verified => "needs a retry",
            CredState::Stale => "login needs a refresh",
            CredState::Rejected => "login expired, sign in again",
        }
    }

    /// Handle the result of the onboarding default-model validation: render one
    /// clean readiness summary listing the logins that work and the ones that
    /// need attention. Stale results (from a previous session) are ignored.
    pub(in crate::tui::app) fn handle_onboarding_model_validated(
        &mut self,
        result: crate::bus::OnboardingModelValidated,
    ) -> bool {
        if result.session_id != self.session.id {
            return false;
        }

        let detail_text = result.detail.clone().unwrap_or_default();
        let looks_like_auth = !result.ok && Self::onboarding_detail_looks_like_auth(&detail_text);

        // Gather the other configured providers so the summary shows the full
        // picture, not just the default model. We skip the default model's own
        // provider since it gets the live-ping line below.
        let (mut ready, mut attention) =
            Self::onboarding_other_provider_rows(result.provider_key.as_deref());

        // Place the freshly-pinged default model at the top of whichever list it
        // belongs in, so it always reads first.
        if result.ok {
            ready.insert(0, format!("{} (default)", result.model_label));
        } else {
            let reason = if detail_text.is_empty() {
                "could not be validated".to_string()
            } else {
                detail_text.clone()
            };
            attention.insert(0, format!("{} (default) - {reason}", result.model_label));
        }

        // Render a single tidy block with the two sections.
        let mut body = String::new();
        if !ready.is_empty() {
            body.push_str("**Ready to use**\n");
            for row in &ready {
                body.push_str(&format!("- ✓ {row}\n"));
            }
        }
        if !attention.is_empty() {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str("**Needs attention**\n");
            for row in &attention {
                body.push_str(&format!("- ✕ {row}\n"));
            }
            let fix_hint = if let Some(hint) = super::validation_rules::action(&detail_text) {
                hint.to_owned()
            } else if looks_like_auth || !ready.is_empty() {
                format!(
                    "Run {} to fix a login, or /model to pick another.",
                    Self::onboarding_login_suggestion()
                )
            } else {
                format!(
                    "Run {} to add a login, or /model to pick another.",
                    Self::onboarding_login_suggestion()
                )
            };
            body.push_str(&format!("\n{fix_hint}"));
        }
        if body.is_empty() {
            // Defensive: should not happen because the default model always
            // lands in one of the lists.
            body.push_str("Type anything to start.");
        }
        self.push_display_message(DisplayMessage::system(body.trim_end().to_string()));

        // Status-bar notice: concise, action-oriented.
        if attention.is_empty() {
            self.set_status_notice(format!(
                "{} ready - type anything to start",
                result.model_label
            ));
        } else if result.ok {
            self.set_status_notice(format!(
                "{} ready - type anything to start ({} login{} need attention)",
                result.model_label,
                attention.len(),
                if attention.len() == 1 { "" } else { "s" }
            ));
        } else {
            let hint = if let Some(hint) = super::validation_rules::action(&detail_text) {
                hint.to_owned()
            } else if looks_like_auth {
                format!(
                    "{} to fix credentials, or /model",
                    Self::onboarding_login_suggestion()
                )
            } else {
                "type anything to try, or /model".to_string()
            };
            self.set_status_notice(format!("{} not validated - {hint}", result.model_label));
        }
        true
    }
}
