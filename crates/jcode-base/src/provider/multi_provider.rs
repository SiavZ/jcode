// Purpose: Resolve session account labels, validate saved logins and maintain preferred home pins across account changes.
// Invariants: Match the active credential and resolved account before falling back to the stored default. Move only the affected session.
// Outbound module/file tree:
// crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/account_failover/session.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/catalog_routes_claude_code.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/request.rs
// ├── crates/jcode-base/src/provider/stream_start.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// └── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
//! Per-session same-provider account failover.
//!
//! When the active Claude or OpenAI account of *this session* runs out of
//! subscription usage, move only this session to the next stored account and
//! resend the same request. Other sessions (their pins) and the stored
//! default account are never touched: the move is `set_account_pin` on this
//! provider instance.
//!
//! The runtimes report the usage-limit 429 inside the stream, so the stream
//! is peeked before anything reaches the consumer. A resend only happens when
//! the request failed before any output.

use super::account_failover::{
    account_exhausted, account_failover_return_home_config, account_kind, account_kind_display,
    account_label_prefix, account_resets_at, default_account_label, format_reset_clock,
    pin_for_label, record_account_exhausted, same_provider_account_failover_config,
    stored_accounts,
};
use super::*;
use jcode_provider_core::{AccountPin, AccountProviderKind};

mod pool;
mod retry;

impl MultiProvider {
    pub(super) fn bound_session_id(&self) -> Option<String> {
        self.session_id
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub(super) fn bind_provider_session(&self, provider: &dyn Provider) {
        if let Some(session_id) = self.bound_session_id() {
            provider.set_session_id(&session_id);
        }
    }

    pub(super) fn selected_account_for_provider(&self, target: ActiveProvider) -> Option<String> {
        let runtime = match target {
            ActiveProvider::Claude => self.anthropic_provider(),
            ActiveProvider::OpenAI => self.openai_provider(),
            _ => None,
        }?;
        if target == ActiveProvider::OpenAI
            && jcode_provider_core::is_chatgpt_web_model(&runtime.model())
        {
            return None;
        }
        if runtime.credential_mode() != CredentialMode::OAuth {
            return None;
        }
        let kind = match target {
            ActiveProvider::Claude => AccountProviderKind::Claude,
            ActiveProvider::OpenAI => AccountProviderKind::OpenAi,
            _ => return None,
        };
        // The label is presentation, not account identity. Another process can
        // rename this login while this runtime and its session stay alive.
        // Keep an unresolved label so the request gate still fails closed for
        // a genuinely removed account rather than selecting the default.
        runtime.account_pin(kind).map_or_else(
            || runtime.oauth_account_label(),
            |pin| {
                let label = match kind {
                    AccountProviderKind::Claude => crate::auth::claude::resolve_pin(&pin),
                    AccountProviderKind::OpenAi => crate::auth::codex::resolve_pin(&pin),
                    _ => None,
                };
                Some(label.unwrap_or(pin.label))
            },
        )
    }

    // Startup no longer auto-selects another account through the process-wide
    // override: that moved every window. The per-request precheck and
    // same-provider account failover now move only the session that is out
    // of usage (see `multi_provider.rs`).

    /// Check if Anthropic OAuth usage is exhausted (both 5hr and 7d at 100%)
    pub(super) fn is_claude_usage_exhausted(&self) -> bool {
        if !self.has_claude_runtime() {
            return false;
        }

        crate::usage::active_claude_usage_exhausted_sync()
    }

    pub(super) fn approved_account_switch_origin(
        &self,
        provider: ActiveProvider,
    ) -> Option<(AccountProviderKind, Option<AccountPin>, String)> {
        let kind = account_kind(provider)?;
        let from = self.session_account_label(kind)?;
        if self.account_failover.home(kind).is_none() && account_exhausted(kind, &from).is_none() {
            return None;
        }
        Some((kind, self.account_pin(kind), from))
    }

    pub(super) fn record_approved_account_switch(
        &self,
        origin: Option<(AccountProviderKind, Option<AccountPin>, String)>,
        to: &str,
    ) {
        if let Some((kind, pin, from)) = origin
            && from != to
        {
            self.record_account_move(kind, pin.as_ref(), &from, to);
        }
    }

    /// Effective failover setting: the session toggle, else config.
    pub(super) fn account_failover_enabled(&self) -> bool {
        self.account_failover
            .enabled()
            .unwrap_or_else(same_provider_account_failover_config)
    }

    /// Label this session uses for `kind`: its pin, else the label the last
    /// request resolved to, else the stored default.
    pub(super) fn session_account_label(&self, kind: AccountProviderKind) -> Option<String> {
        let explicit = match kind {
            AccountProviderKind::Claude => {
                self.selected_account_for_provider(ActiveProvider::Claude)
            }
            AccountProviderKind::OpenAi => {
                self.selected_account_for_provider(ActiveProvider::OpenAI)
            }
            AccountProviderKind::ClaudeCode => None,
        };
        explicit
            .or_else(|| self.account_pin(kind).map(|pin| pin.label))
            .or_else(|| self.resolved_account_label(kind))
            .or_else(|| default_account_label(kind))
    }

    /// True when this session's account for `provider` is known to be out of
    /// usage: recorded by a usage-limit response (any session), or, for an
    /// unpinned Claude session, the default account's usage probe.
    pub(super) fn session_account_exhausted(&self, provider: ActiveProvider) -> Option<String> {
        let kind = account_kind(provider)?;
        let label = self.session_account_label(kind)?;
        if account_exhausted(kind, &label).is_none()
            && let Some(usage_kind) = super::account_failover::multi_account_provider_kind(provider)
            && let Some(resets_at) =
                crate::usage::account_label_usage_exhausted_sync(usage_kind, &label)
        {
            // The label's cached usage (5h and weekly windows spent) says it
            // is out: remember it like a usage-limit response would.
            record_account_exhausted(kind, &label, resets_at);
        }
        if let Some(until) = account_exhausted(kind, &label) {
            return Some(format!(
                "{label} is out of usage (resets {})",
                format_reset_clock(until)
            ));
        }
        if provider == ActiveProvider::Claude
            && self.account_pin(kind).is_none()
            && self.is_claude_usage_exhausted()
        {
            return Some(super::account_failover::usage_exhausted_reason(provider));
        }
        None
    }

    /// After a successful move: remember where to return, and tell the user.
    fn record_account_move(
        &self,
        kind: AccountProviderKind,
        original_pin: Option<&AccountPin>,
        from: &str,
        to: &str,
    ) {
        if self.account_failover.home(kind).is_none() {
            let home = original_pin
                .cloned()
                .or_else(|| match pin_for_label(kind, from) {
                    Ok(pin) => Some(pin),
                    Err(error) => {
                        crate::logging::warn(&format!(
                            "Could not retain account failover home: {error:#}"
                        ));
                        None
                    }
                });
            self.account_failover.set_home(kind, home);
        }
        let reset = match account_resets_at(kind, from) {
            Some(at) => format!("{from} resets {}", format_reset_clock(at)),
            None => format!("{from} is out of usage"),
        };
        self.startup_notices
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(format!(
                "⚡ This window moved from {from} to {to} ({reset})"
            ));
    }

    /// Turn-start check: re-pin the preferred account once its recorded
    /// usage limit has reset. Never runs mid-turn (the agent calls it).
    pub(super) fn return_home_if_reset(&self) -> Vec<AccountProviderKind> {
        if !account_failover_return_home_config() {
            return Vec::new();
        }
        let mut moved = Vec::new();
        for kind in AccountProviderKind::ALL {
            let Some(home) = self.account_failover.home(kind) else {
                continue;
            };
            if self.session_account_label(kind).as_deref() == Some(home.label.as_str()) {
                self.account_failover.set_home(kind, None);
                continue;
            }
            if account_exhausted(kind, &home.label).is_some() {
                continue;
            }
            let reset_observed = std::time::Instant::now();
            match self.set_account_pin(kind, Some(home.clone())) {
                Ok(()) => {
                    self.account_failover.set_home(kind, None);
                    models::clear_quota_unavailability_observed_before(
                        account_label_prefix(kind),
                        &home.label,
                        reset_observed,
                    );
                    crate::logging::info(&format!(
                        "{} account {} reset; this session is back on it",
                        account_kind_display(kind),
                        home.label
                    ));
                    moved.push(kind);
                }
                Err(err) => crate::logging::warn(&format!(
                    "Failed to return to preferred account {}: {err}",
                    home.label
                )),
            }
        }
        moved
    }
}

pub(super) fn saved_account_can_serve_model(provider: &str, label: &str, model: &str) -> bool {
    let now = chrono::Utc::now().timestamp_millis();
    let (access_present, refresh, expired, known_model) = match provider {
        "openai" => {
            let Ok(credentials) = crate::auth::codex::load_credentials_for_account(label) else {
                return false;
            };
            let known = models::known_openai_model_ids_for_scope(label)
                .iter()
                .any(|known| known == model)
                && models::model_availability_for_scope(label, model).state
                    != models::AccountModelAvailabilityState::Unavailable
                && !jcode_provider_core::is_openai_api_only_pro_model(model);
            (
                !credentials.access_token.is_empty(),
                credentials.refresh_token,
                credentials.expires_at.is_some_and(|expires| expires <= now),
                known,
            )
        }
        "claude" => {
            let Ok(credentials) = crate::auth::claude::load_credentials_for_account(label) else {
                return false;
            };
            let scope = format!("oauth::{label}");
            let cached = models::cached_anthropic_model_ids_for_scope(&scope).is_some();
            let pro = credentials
                .subscription_type
                .as_deref()
                .is_some_and(|plan| plan.eq_ignore_ascii_case("pro"));
            let known = models::known_anthropic_model_ids_for_scope(&scope)
                .iter()
                .any(|known| known == model)
                && !(model.contains("opus") && pro && !cached)
                && (!model.ends_with("[1m]") || cached);
            (
                !credentials.access_token.is_empty(),
                credentials.refresh_token,
                credentials.expires_at <= now,
                known,
            )
        }
        _ => return false,
    };
    let rejected = !refresh.is_empty()
        && crate::auth::refresh_state::refresh_token_is_known_rejected(provider, &refresh);
    if provider == "claude" {
        known_model && ((access_present && !expired) || (!refresh.is_empty() && !rejected))
    } else {
        known_model && !((!access_present || expired) && refresh.is_empty()) && !rejected
    }
}

fn saved_account_labels(provider: &str) -> Vec<String> {
    match provider {
        "openai" => match crate::auth::codex::list_accounts() {
            Ok(accounts) => accounts.into_iter().map(|account| account.label).collect(),
            Err(error) => {
                crate::logging::warn(&format!("Cannot list saved openai accounts: {error}"));
                Vec::new()
            }
        },
        "claude" => match crate::auth::claude::list_accounts() {
            Ok(accounts) => accounts.into_iter().map(|account| account.label).collect(),
            Err(error) => {
                crate::logging::warn(&format!("Cannot list saved claude accounts: {error}"));
                Vec::new()
            }
        },
        _ => Vec::new(),
    }
}

#[cfg(test)]
#[test]
fn claude_saved_account_readiness_uses_live_access_or_usable_refresh() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let rejected = "saved-account-rejected-refresh";
    crate::auth::refresh_state::record_permanent_rejection("claude", rejected, "invalid_grant")
        .unwrap();
    for (expires, refresh, expected) in [
        (now - 60_000, rejected, false),
        (now + 120_000, rejected, true),
        (now - 60_000, "saved-account-fresh-refresh", true),
    ] {
        crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
            record_id: None,
            label: "claude-otter".into(),
            access: "saved-access".into(),
            refresh: refresh.into(),
            expires,
            email: None,
            subscription_type: Some("max".into()),
            scopes: vec!["user:inference".into()],
        })
        .unwrap();
        assert_eq!(
            saved_account_can_serve_model("claude", "claude-otter", "claude-sonnet-4-6"),
            expected
        );
    }
}
