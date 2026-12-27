// Purpose: Resolve saved pins, defaults and inherited accounts and produce client account snapshots.
// Invariants: Prefer authoritative runtime state and keep presentation fallback separate from credential selection.
// Outbound module/file tree:
// crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-app-core/src/session_account_routes.rs
// ├── crates/jcode-app-core/src/session_accounts/metadata_tests.rs
// ├── crates/jcode-app-core/src/session_accounts/migrate_pin_identity_tests.rs
// ├── crates/jcode-app-core/src/session_accounts/pin_updates.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-app-core/src/agent/provider/accounts.rs
// ├── crates/jcode-app-core/src/agent/session_lease_check.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent_tests/session_accounts.rs
// ├── crates/jcode-app-core/src/agent_tests/session_accounts/identity.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/overnight/supervisor.rs
// ├── crates/jcode-app-core/src/server/account_startup_choice.rs
// ├── crates/jcode-app-core/src/server/client_state/catalog.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/provider_control/accounts.rs
// ├── crates/jcode-app-core/src/server/provider_control_replacement.rs
// ├── crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/server/swarm/inline.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/session_account_routes.rs
// ├── crates/jcode-app-core/src/session_accounts/metadata_tests.rs
// ├── crates/jcode-app-core/src/session_accounts/migrate_pin_identity_tests.rs
// ├── crates/jcode-app-core/src/session_accounts/pin_updates.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/usage_limit_notice.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// └── crates/jcode-tui/src/tui/app/window_account/local.rs
//! Per-session account helpers shared by the agent and the server.
//!
//! A session pins one stored account per provider family (see
//! `jcode_provider_core::account_pin`). These helpers resolve labels to pins,
//! read the stored default without the process-global runtime override, and
//! build the `SessionAccountInfo` snapshot clients render.
//!
//! The label/identity lookups mirror slice S1's `auth::{claude,codex}`
//! helpers (`pin_for_label`, `resolve_pin`, `default_account_label`). They
//! live here so this slice builds on its own; after the merge they can
//! delegate to the S1 functions.

use crate::protocol::SessionAccountInfo;
use crate::provider::{AccountPin, AccountProviderKind, Provider};
use crate::session::Session;
use anyhow::Result;
use std::collections::BTreeMap;

#[path = "session_account_routes.rs"]
mod routes;
pub(crate) use routes::{
    ensure_bound_account_route, refresh_bound_account_route, sync_bound_account_pin_label,
};

/// Account state a child session (swarm worker, split, transfer, overnight
/// coordinator) inherits from its parent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountInheritance {
    pub pins: BTreeMap<String, AccountPin>,
    pub failover: Option<bool>,
}

impl AccountInheritance {
    pub fn from_session(session: &Session) -> Self {
        Self {
            pins: session.account_pins.clone(),
            failover: session.account_failover,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pins.is_empty() && self.failover.is_none()
    }

    /// Copy the pins and the failover toggle onto a child session. The
    /// failover "home" is not inherited: it belongs to the parent's history.
    pub fn apply_to_session(&self, session: &mut Session) {
        session.account_pins = self.pins.clone();
        session.account_failover = self.failover;
    }
}

/// Stored (label, identity) pairs for one provider family. The identity is
/// the same one credential loading checks (`auth::*::account_identity`), so a
/// pin built here is one the provider will accept.
fn stored_accounts(kind: AccountProviderKind) -> Vec<(String, Option<String>)> {
    match kind {
        AccountProviderKind::Claude => crate::auth::claude::list_accounts()
            .unwrap_or_default()
            .into_iter()
            .map(|account| {
                let identity = crate::auth::claude::account_identity(&account);
                (account.label, identity)
            })
            .collect(),
        AccountProviderKind::OpenAi => crate::auth::codex::list_accounts()
            .unwrap_or_default()
            .into_iter()
            .map(|account| {
                let identity = crate::auth::codex::account_identity(&account);
                (account.label, identity)
            })
            .collect(),
        // Claude Code instances come from `[provider.claude_code]`. They only
        // count as "stored accounts" when configured explicitly, so sessions
        // without Claude Code mode do not grow a Claude Code account row.
        AccountProviderKind::ClaudeCode => {
            if crate::config::config()
                .provider
                .claude_code
                .instances
                .is_empty()
            {
                Vec::new()
            } else {
                crate::auth::claude_code::instance_ids()
                    .into_iter()
                    .map(|id| (id, None))
                    .collect()
            }
        }
    }
}

/// Stored labels for one provider family, in stored order.
pub fn stored_labels(kind: AccountProviderKind) -> Vec<String> {
    stored_accounts(kind)
        .into_iter()
        .map(|(label, _)| label)
        .collect()
}

/// Build a pin for a stored account label. Fails when no such account exists.
pub fn pin_for_label(kind: AccountProviderKind, label: &str) -> Result<AccountPin> {
    let label = label.trim();
    match kind {
        AccountProviderKind::Claude => crate::auth::claude::pin_for_label(label),
        AccountProviderKind::OpenAi => crate::auth::codex::pin_for_label(label),
        AccountProviderKind::ClaudeCode => crate::auth::claude_code::pin_for_label(label),
    }
}

/// Current label of the account a pin names. Identity wins (labels are
/// positional and move when an earlier account is removed). A label match is
/// accepted only when the identities cannot tell the accounts apart (no
/// identity, or a rotating refresh-token hash). A pin whose identity is gone
/// while another subscription holds its label resolves to `None`, exactly as
/// credential loading does.
pub fn resolve_pin(kind: AccountProviderKind, pin: &AccountPin) -> Option<String> {
    match kind {
        AccountProviderKind::Claude => crate::auth::claude::resolve_pin(pin),
        AccountProviderKind::OpenAi => crate::auth::codex::resolve_pin(pin),
        AccountProviderKind::ClaudeCode => crate::auth::claude_code::resolve_pin(pin),
    }
}

/// Why a restored pin was dropped, for the user: "claude-fox was removed,
/// this window uses the default claude-otter".
pub fn dropped_pin_reason(kind: AccountProviderKind, pin: &AccountPin) -> String {
    let relabeled = stored_accounts(kind)
        .iter()
        .any(|(label, _)| *label == pin.label);
    if relabeled {
        format!(
            "{} now belongs to a different {} login",
            pin.label,
            provider_display(kind)
        )
    } else {
        format!("{} was removed", pin.label)
    }
}

/// ", this window uses X" for the account `provider` uses right now. Built
/// when a notice is sent, so a pin applied after it was queued is reflected.
pub fn current_use_suffix(provider: &dyn Provider, kind: AccountProviderKind) -> String {
    current_use_suffix_with_pins(provider, &BTreeMap::new(), kind)
}

pub fn current_use_suffix_with_pins(
    provider: &dyn Provider,
    pins: &BTreeMap<String, AccountPin>,
    kind: AccountProviderKind,
) -> String {
    let info = account_info_with_pins(provider, pins, kind);
    match (info.label, info.pinned) {
        (Some(label), true) => format!(", this window uses {label}"),
        (Some(label), false) => format!(", this window uses the default {label}"),
        (None, _) => ", this window uses the default account".to_string(),
    }
}

/// Stored default account (`active_*_account`, else the first account). Never
/// consults the process-global runtime override.
pub fn default_label(kind: AccountProviderKind) -> Option<String> {
    match kind {
        AccountProviderKind::Claude => {
            let auth = crate::auth::claude::load_auth_file().ok()?;
            auth.active_anthropic_account
                .filter(|label| auth.anthropic_accounts.iter().any(|a| &a.label == label))
                .or_else(|| auth.anthropic_accounts.first().map(|a| a.label.clone()))
        }
        AccountProviderKind::OpenAi => {
            let auth = crate::auth::codex::load_auth_file().ok()?;
            auth.active_openai_account
                .filter(|label| auth.openai_accounts.iter().any(|a| &a.label == label))
                .or_else(|| auth.openai_accounts.first().map(|a| a.label.clone()))
        }
        AccountProviderKind::ClaudeCode => Some(crate::auth::claude_code::default_instance_id()),
    }
}

/// Change the stored default account used by new and unpinned sessions.
/// Unlike `auth::*::set_active_account`, this never sets the process-global
/// runtime override, so no pinned session moves.
pub fn set_default_label(kind: AccountProviderKind, label: &str) -> Result<()> {
    let label = label.trim();
    match kind {
        // Locked read/change/save, so a concurrent refresh or removal survives.
        AccountProviderKind::Claude => crate::auth::claude::set_default_account(label)?,
        AccountProviderKind::OpenAi => crate::auth::codex::set_default_account(label)?,
        AccountProviderKind::ClaudeCode => {
            anyhow::bail!(
                "The default Claude Code instance is set by [provider.claude_code].default_instance in config.toml (currently '{}'); use /accounts claude-code switch {label} to pin this session",
                crate::auth::claude_code::default_instance_id()
            );
        }
    }
    // Keep the auto-switch order in step when this provider is the configured
    // default route. Another provider's default route keeps its place.
    if let Some(route) = crate::auth::account_pool::default_route_for_key(kind.key())
        && crate::config::Config::load()
            .provider
            .default_provider
            .as_deref()
            .is_some_and(|current| crate::auth::account_pool::same_route(current, route))
        && let Err(error) = crate::auth::account_pool::sync_order_with_default_route(route)
    {
        crate::logging::warn(&format!("Could not sync account order: {error}"));
    }
    crate::auth::AuthStatus::invalidate_cache();
    Ok(())
}

pub fn provider_display(kind: AccountProviderKind) -> &'static str {
    match kind {
        AccountProviderKind::Claude => "Claude",
        AccountProviderKind::OpenAi => "OpenAI",
        AccountProviderKind::ClaudeCode => "Claude Code",
    }
}

/// Legacy runtime name used by `CredentialsChanged` and the refresh path.
pub fn runtime_provider_name(kind: AccountProviderKind) -> &'static str {
    match kind {
        AccountProviderKind::Claude => "anthropic",
        AccountProviderKind::OpenAi => "openai",
        AccountProviderKind::ClaudeCode => "claude-code",
    }
}

/// Provider family named by a wire `provider` value, else by the label prefix.
pub fn kind_for_request(provider: &str, label: Option<&str>) -> Option<AccountProviderKind> {
    AccountProviderKind::from_key(provider)
        .or_else(|| label.and_then(AccountProviderKind::from_label))
}

/// What one provider instance uses for `kind`.
pub fn account_info(provider: &dyn Provider, kind: AccountProviderKind) -> SessionAccountInfo {
    account_info_with_pins(provider, &BTreeMap::new(), kind)
}

/// Snapshot for every provider family that has a stored account or a pin.
pub fn account_infos(provider: &dyn Provider) -> Vec<SessionAccountInfo> {
    account_infos_with_pins(provider, &BTreeMap::new())
}

/// Live runtime reports are authoritative, including a resolved default after
/// unpinning or failover. Direct compatible runtimes cannot report native OAuth
/// accounts, so their persisted session pin supplies that family's metadata.
/// This fallback changes only presentation, never the active API credentials.
pub fn account_info_with_pins(
    provider: &dyn Provider,
    pins: &BTreeMap<String, AccountPin>,
    kind: AccountProviderKind,
) -> SessionAccountInfo {
    let runtime_pin = provider.account_pin(kind);
    let resolved = provider.resolved_account_label(kind);
    let pin = if runtime_pin.is_none() && resolved.is_none() {
        pins.get(kind.key()).cloned()
    } else {
        runtime_pin
    };
    let default = default_label(kind);
    let label = resolved
        .or_else(|| {
            pin.as_ref()
                .map(|pin| resolve_pin(kind, pin).unwrap_or_else(|| pin.label.clone()))
        })
        .or_else(|| default.clone());
    SessionAccountInfo {
        provider: kind.key().to_string(),
        is_default: label.is_some() && label == default,
        pinned: pin.is_some(),
        label,
        home: home_info(kind, provider.account_failover_home(kind).as_ref()),
    }
}

/// Snapshot used by live History and model-catalog responses. When no runtime
/// account state is available, this agrees with the persisted busy snapshot.
pub fn account_infos_with_pins(
    provider: &dyn Provider,
    pins: &BTreeMap<String, AccountPin>,
) -> Vec<SessionAccountInfo> {
    AccountProviderKind::ALL
        .into_iter()
        .filter(|kind| {
            provider.account_pin(*kind).is_some()
                || pins.contains_key(kind.key())
                || !stored_accounts(*kind).is_empty()
        })
        .map(|kind| account_info_with_pins(provider, pins, kind))
        .collect()
}

/// Account-change notification using the same metadata as History/catalog.
pub fn account_changed_event_with_pins(
    provider: &dyn Provider,
    pins: &BTreeMap<String, AccountPin>,
    kind: AccountProviderKind,
    reason: Option<String>,
) -> crate::protocol::ServerEvent {
    let info = account_info_with_pins(provider, pins, kind);
    crate::protocol::ServerEvent::SessionAccountChanged {
        provider: info.provider,
        label: info.label,
        pinned: info.pinned,
        is_default: info.is_default,
        home: info.home,
        reason,
    }
}

/// The assigned account to report while a failover serves the session.
fn home_info(
    kind: AccountProviderKind,
    home: Option<&AccountPin>,
) -> Option<Box<SessionAccountInfo>> {
    let label = resolve_pin(kind, home?)?;
    Some(Box::new(SessionAccountInfo {
        provider: kind.key().to_string(),
        is_default: default_label(kind).as_ref() == Some(&label),
        pinned: true,
        label: Some(label),
        home: None,
    }))
}

/// Snapshot for a persisted session whose live provider is not at hand (the
/// agent is busy). The label is the pin's current label, else the default.
pub fn account_infos_from_pins(
    pins: &BTreeMap<String, AccountPin>,
    homes: &BTreeMap<String, AccountPin>,
) -> Vec<SessionAccountInfo> {
    AccountProviderKind::ALL
        .into_iter()
        .filter(|kind| pins.contains_key(kind.key()) || !stored_accounts(*kind).is_empty())
        .map(|kind| {
            let pin = pins.get(kind.key());
            let default = default_label(kind);
            let label = pin
                .map(|pin| resolve_pin(kind, pin).unwrap_or_else(|| pin.label.clone()))
                .or_else(|| default.clone());
            SessionAccountInfo {
                provider: kind.key().to_string(),
                is_default: label.is_some() && label == default,
                pinned: pin.is_some(),
                label,
                home: home_info(kind, homes.get(kind.key())),
            }
        })
        .collect()
}

/// `SessionAccountChanged` event for one provider family.
pub fn account_changed_event(
    provider: &dyn Provider,
    kind: AccountProviderKind,
    reason: Option<String>,
) -> crate::protocol::ServerEvent {
    account_changed_event_with_pins(provider, &BTreeMap::new(), kind, reason)
}
mod pin_updates;
pub use pin_updates::{
    ObservedPins, apply_manual_pin, migrate_pin_identity, observe_pins, return_home_if_reset,
    sync_pins_after_stream,
};
#[cfg(test)]
mod metadata_tests;
#[cfg(test)]
mod migrate_pin_identity_tests;
