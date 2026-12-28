// Purpose: Determine which saved subscriptions can take over and explain exhausted alternatives.
// Invariants: Respect session policy, pool exclusions and label-specific cooldowns. Web and metered requests cannot spend another OAuth login.
// Outbound module/file tree:
// crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/account_failover/session.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/failover.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/stream_start.rs
// ├── crates/jcode-base/src/provider/tests/account_exhaustion.rs
// ├── crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/provider/tests/catalog_subscription.rs
// ├── crates/jcode-base/src/provider/tests/failover_cases_1_tests.rs
// ├── crates/jcode-base/src/provider/tests/quota_snapshot.rs
// └── crates/jcode-tui/src/tui/app/window_account/failover.rs
//! Same-provider account failover helpers.
//!
//! Account state here is per *account label*, never "the active account":
//! each session (provider instance) has its own pin, so one window running
//! out of usage must not move or block any other window.

use super::ActiveProvider;
use jcode_provider_core::{AccountPin, AccountProviderKind, Provider};
use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex, RwLock};

mod session;
pub(super) use session::SessionAccountFailover;

impl super::MultiProvider {
    /// A stored OAuth login does not imply this request uses it. Explicit API
    /// routes, and Auto requests that resolved to an API key, must never rotate
    /// OAuth accounts or poison their cooldowns.
    pub(super) fn provider_uses_oauth_accounts(&self, provider: ActiveProvider) -> bool {
        let runtime = match provider {
            ActiveProvider::Claude => self.anthropic_provider(),
            ActiveProvider::OpenAI => self.openai_provider(),
            _ => None,
        };
        let Some(runtime) = runtime else {
            return false;
        };
        if provider == ActiveProvider::OpenAI
            && jcode_provider_core::is_chatgpt_web_model(&runtime.model())
        {
            return false;
        }
        if let Some(credential) = runtime.active_resolved_credential() {
            return credential.is_subscription();
        }
        match runtime.credential_mode() {
            super::CredentialMode::OAuth => true,
            super::CredentialMode::ApiKey => false,
            super::CredentialMode::Auto => match provider {
                ActiveProvider::Claude => crate::auth::claude::load_credentials().is_ok(),
                ActiveProvider::OpenAI => crate::auth::codex::load_oauth_credentials().is_ok(),
                _ => false,
            },
        }
    }

    pub(super) fn provider_runtime_cooldown_key(&self, provider: ActiveProvider) -> String {
        let key = match provider {
            ActiveProvider::OpenRouter => {
                let runtime = self.active_openrouter_execution_provider();
                let name = runtime.map(|runtime| runtime.runtime_display_name());
                return super::models::openrouter_slot_cooldown_key(
                    name.as_deref().unwrap_or("openrouter"),
                );
            }
            ActiveProvider::OpenAI if jcode_provider_core::is_chatgpt_web_model(&self.model()) => {
                "openai-web"
            }
            ActiveProvider::OpenAI if !self.provider_uses_oauth_accounts(provider) => "openai-api",
            ActiveProvider::Claude if !self.provider_uses_oauth_accounts(provider) => {
                let profile = self.anthropic_provider().and_then(|p| p.config_profile());
                return super::models::anthropic_api_cooldown_key(profile.as_deref());
            }
            _ => Self::provider_key(provider),
        };
        key.to_string()
    }
}

pub(super) fn multi_account_provider_kind(
    provider: ActiveProvider,
) -> Option<crate::usage::MultiAccountProviderKind> {
    match provider {
        ActiveProvider::Claude => Some(crate::usage::MultiAccountProviderKind::Anthropic),
        ActiveProvider::OpenAI => Some(crate::usage::MultiAccountProviderKind::OpenAI),
        _ => None,
    }
}

pub(super) fn account_kind(provider: ActiveProvider) -> Option<AccountProviderKind> {
    match provider {
        ActiveProvider::Claude => Some(AccountProviderKind::Claude),
        ActiveProvider::OpenAI => Some(AccountProviderKind::OpenAi),
        _ => None,
    }
}

pub(super) fn account_label_prefix(kind: AccountProviderKind) -> &'static str {
    match kind {
        AccountProviderKind::Claude => "claude",
        AccountProviderKind::OpenAi => "openai",
        AccountProviderKind::ClaudeCode => "claude-code",
    }
}

pub(super) fn account_kind_display(kind: AccountProviderKind) -> &'static str {
    match kind {
        AccountProviderKind::Claude => "Claude",
        AccountProviderKind::OpenAi => "OpenAI",
        AccountProviderKind::ClaudeCode => "Claude Code",
    }
}

/// Config default for same-provider account failover. Sessions can override
/// it (`MultiProvider::set_account_failover`).
pub(super) fn same_provider_account_failover_config() -> bool {
    crate::config::Config::load()
        .provider
        .same_provider_account_failover
}

/// Whether a window's same-provider account policy (`None` = config) allows
/// an automatic switch from `from_provider` to `target_spec`. A target on
/// another provider follows cross-provider consent instead; manual switches
/// never consult this.
pub fn window_allows_automatic_switch(
    from_provider: &str,
    target_spec: &str,
    window_policy: Option<bool>,
) -> bool {
    let method = target_spec
        .split_once(':')
        .map_or(target_spec, |(method, _)| method);
    let method = jcode_provider_core::ModelRouteApiMethod::parse(method);
    let target = if method.is_anthropic_credential_route() {
        "claude"
    } else if method.is_openai_credential_route() {
        "openai"
    } else {
        return true;
    };
    let from = match from_provider.to_ascii_lowercase().as_str() {
        "claude" | "anthropic" => "claude",
        "openai" => "openai",
        _ => return true,
    };
    from != target || window_policy.unwrap_or_else(same_provider_account_failover_config)
}

pub(super) fn account_failover_return_home_config() -> bool {
    crate::config::Config::load()
        .provider
        .account_failover_return_home
}

/// Stored account of `kind`: (label, identity) in stored order. The identity
/// is the one credential loading compares (`auth::*::account_identity`), so
/// a pin built here survives relabeling and is accepted by the provider.
pub(super) fn stored_accounts(kind: AccountProviderKind) -> Vec<(String, Option<String>)> {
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
        // Claude Code instances come from config; the CLI owns the logins.
        AccountProviderKind::ClaudeCode => crate::auth::claude_code::instance_ids()
            .into_iter()
            .map(|id| (id, None))
            .collect(),
    }
}

/// Pin for a stored label (with its identity when known).
pub(super) fn pin_for_label(kind: AccountProviderKind, label: &str) -> anyhow::Result<AccountPin> {
    match kind {
        AccountProviderKind::Claude => crate::auth::claude::pin_for_label(label),
        AccountProviderKind::OpenAi => crate::auth::codex::pin_for_label(label),
        AccountProviderKind::ClaudeCode => crate::auth::claude_code::pin_for_label(label),
    }
}

/// The stored default account label (what an unpinned session uses).
pub(super) fn default_account_label(kind: AccountProviderKind) -> Option<String> {
    match kind {
        AccountProviderKind::Claude => crate::auth::claude::active_account_label(),
        AccountProviderKind::OpenAi => crate::auth::codex::active_account_label(),
        AccountProviderKind::ClaudeCode => Some(crate::auth::claude_code::default_instance_id()),
    }
}

/// Failover order after `current`: pool members only (upstream
/// `AccountPool::rotation`, which cycles from the account after `current` and
/// wraps), minus accounts whose recorded usage limit has not reset yet. A
/// known-exhausted account is a doomed request, so it is skipped rather than
/// tried last.
#[cfg(test)]
pub(super) fn account_rotation(
    kind: AccountProviderKind,
    current: Option<&str>,
    stored_labels: &[String],
) -> Vec<String> {
    crate::auth::account_pool::AccountPool::load()
        .rotation(account_label_prefix(kind), current, stored_labels)
        .into_iter()
        .filter(|label| account_exhausted(kind, label).is_none())
        .collect()
}

/// Account-pool key of Claude Code instance `id`: the saved jcode Claude
/// account it runs (`claude:<label>`), else `claude-code:<id>`.
fn claude_code_pool_key(id: &str) -> String {
    match crate::auth::claude_code::instance(id).and_then(|instance| instance.jcode_account) {
        Some(label) => crate::auth::account_pool::account_key("claude", Some(&label)),
        None => crate::auth::account_pool::account_key("claude-code", Some(id)),
    }
}

/// Claude Code instances to retry on after instance `current` failed with the
/// usage limit `reason`, in config order after `current`. Marks `current` out
/// of usage when `reason` carries the account-usage-limit marker. Empty when
/// the window's same-provider policy is off or `current` is outside the
/// account pool: a manual account is never left automatically.
pub fn claude_code_failover_instances(
    current: &str,
    reason: &str,
    window_policy: Option<bool>,
) -> Vec<String> {
    let kind = AccountProviderKind::ClaudeCode;
    let pool = crate::auth::account_pool::AccountPool::load();
    let in_pool = |id: &str| pool.is_member(&claude_code_pool_key(id), true);
    if !window_policy.unwrap_or_else(same_provider_account_failover_config) || !in_pool(current) {
        return Vec::new();
    }
    if let Some(limit) = jcode_provider_core::classify_account_usage_limit(reason) {
        record_account_exhausted(kind, current, limit.resets_at);
    }
    // shortcut: config order, not pool priority tiers; rank by tier if users
    // set priorities for Claude Code instances.
    let ids = crate::auth::claude_code::instance_ids();
    let start = ids.iter().position(|id| id == current).map_or(0, |i| i + 1);
    ids.iter()
        .cycle()
        .skip(start)
        .take(ids.len())
        .filter(|id| {
            *id != current
                && in_pool(id)
                && account_exhausted(kind, id).is_none()
                && !crate::auth::claude_code::instance(id)
                    .and_then(|instance| instance.jcode_account)
                    .is_some_and(|label| {
                        crate::usage::account_known_exhausted(
                            crate::usage::MultiAccountProviderKind::Anthropic,
                            &label,
                        )
                    })
        })
        .cloned()
        .collect()
}

/// Route and selection that run the current model on the next ready Claude
/// Code instance after `provider`'s instance failed with `error`.
pub fn claude_code_failover_route(
    provider: &dyn Provider,
    routes: &[super::ModelRoute],
    error: &str,
    window_policy: Option<bool>,
) -> Option<(super::ModelRoute, super::RouteSelection)> {
    let current = provider.resolved_account_label(AccountProviderKind::ClaudeCode)?;
    let model = provider.model();
    let default = crate::auth::claude_code::default_instance_id();
    claude_code_failover_instances(&current, error, window_policy)
        .into_iter()
        .find_map(|id| {
            let method =
                jcode_provider_core::claude_code_api_method((id != default).then_some(&*id));
            let route = routes.iter().find(|route| {
                route.available && route.model == model && route.api_method == method
            })?;
            let mut selection = super::RouteSelection::from_model_route(route);
            // Capture the configured default's identity across countdown-time configuration changes.
            selection.runtime_key =
                jcode_provider_core::RuntimeKey::ClaudeCode { instance: Some(id) };
            Some((route.clone(), selection))
        })
}

mod exhaustion;
pub(crate) use exhaustion::*;

/// "All 3 Claude accounts are out of usage. First reset: claude-fox at 14:05
/// (in 1h12m)."
pub(super) fn all_accounts_exhausted_reason(
    kind: AccountProviderKind,
    stored_labels: &[String],
) -> String {
    let mut reason = format!(
        "All {} {} accounts are out of usage.",
        stored_labels.len(),
        account_kind_display(kind)
    );
    let earliest = stored_labels
        .iter()
        .filter_map(|label| account_resets_at(kind, label).map(|at| (at, label)))
        .min();
    if let Some((at, label)) = earliest {
        reason.push_str(&format!(
            " First reset: {} at {} (in {}).",
            label,
            format_reset_clock(at),
            format_reset_in(at - now_unix())
        ));
    }
    reason
}

// ---------------------------------------------------------------------------
// Guidance text
// ---------------------------------------------------------------------------

/// Process-wide default label (the stored active account) for `provider`.
pub(super) fn active_account_label_for_provider(provider: ActiveProvider) -> Option<String> {
    account_kind(provider).and_then(default_account_label)
}

/// Pool rotation after the default account. Routing must not synchronously
/// query every login's usage endpoint: the live request is the authoritative
/// probe and failures establish a scoped cooldown or exhaustion mark, which
/// can be inspected without network IO or switching accounts.
fn same_provider_account_rotation(provider: ActiveProvider) -> Vec<String> {
    let Some(kind) = account_kind(provider) else {
        return Vec::new();
    };
    let labels: Vec<String> = stored_accounts(kind)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    let current_label = default_account_label(kind);
    crate::auth::account_pool::AccountPool::load().rotation(
        account_label_prefix(kind),
        current_label.as_deref(),
        &labels,
    )
}

pub(super) fn same_provider_account_candidates(provider: ActiveProvider) -> Vec<String> {
    let Some(kind) = account_kind(provider) else {
        return Vec::new();
    };
    // Native Claude failover skips accounts that run through the CLI.
    let cli = (kind == AccountProviderKind::Claude).then(crate::auth::claude_code::settings);
    // Never clear a known cooldown just to try the same spent login again.
    same_provider_account_rotation(provider)
        .into_iter()
        .filter(|label| {
            cli.as_ref()
                .is_none_or(|cli| !cli.routes_jcode_account(label))
                && account_exhausted(kind, label).is_none()
                && super::models::provider_unavailability_detail_for_account_label(
                    super::MultiProvider::provider_key(provider),
                    Some(label),
                )
                .is_none()
                && multi_account_provider_kind(provider).is_none_or(|usage_kind| {
                    !crate::usage::account_known_exhausted(usage_kind, label)
                })
        })
        .collect()
}

/// Whether another pool login is ready, based on local account cooldowns only.
pub fn has_eligible_alternate_account(provider: &str) -> bool {
    let provider = match provider {
        "claude" | "anthropic" => ActiveProvider::Claude,
        "openai" => ActiveProvider::OpenAI,
        _ => return false,
    };
    same_provider_account_failover_config()
        && active_account_label_for_provider(provider).is_some()
        && !same_provider_account_candidates(provider).is_empty()
}

/// Whether the multi-account router owns an OAuth account failure. Includes
/// cooling-down pool members so the final login in a rotation also returns its
/// failure immediately rather than sleeping before reporting pool exhaustion.
pub fn has_alternate_account_in_pool(provider: &str) -> bool {
    let provider = match provider {
        "claude" | "anthropic" => ActiveProvider::Claude,
        "openai" => ActiveProvider::OpenAI,
        _ => return false,
    };
    same_provider_account_failover_config()
        && active_account_label_for_provider(provider).is_some()
        && !same_provider_account_rotation(provider).is_empty()
}

pub(super) fn account_switch_guidance(provider: ActiveProvider) -> Option<String> {
    let kind = multi_account_provider_kind(provider)?;
    active_account_label_for_provider(provider)?;
    let alternatives = same_provider_account_candidates(provider);
    Some(if alternatives.is_empty() {
        format!(
            "No alternate {} accounts are ready in the auto-switch pool. Use `/usage` to inspect limits and reset times.",
            kind.display_name()
        )
    } else {
        format!(
            "Alternate {} accounts in the auto-switch pool: {}. Use `/usage` to inspect limits.",
            kind.display_name(),
            alternatives.join(", ")
        )
    })
}

pub(super) fn usage_exhausted_reason(provider: ActiveProvider) -> String {
    let mut reason = "OAuth usage exhausted".to_string();
    if let Some(guidance) = account_switch_guidance(provider) {
        reason.push_str(". ");
        reason.push_str(&guidance);
    }
    reason
}

fn error_looks_like_usage_limit(summary: &str) -> bool {
    let lower = summary.to_ascii_lowercase();
    [
        "quota",
        "insufficient_quota",
        "rate limit",
        "rate_limit",
        "rate_limit_exceeded",
        "too many requests",
        "billing",
        "credit",
        "payment required",
        "usage exhausted",
        "limit reached",
        "429",
        "402",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub(super) fn maybe_annotate_limit_summary(provider: ActiveProvider, summary: String) -> String {
    if !error_looks_like_usage_limit(&summary) {
        return summary;
    }
    let Some(guidance) = account_switch_guidance(provider) else {
        return summary;
    };
    if summary.contains(&guidance) {
        return summary;
    }
    format!("{}. {}", summary, guidance)
}
