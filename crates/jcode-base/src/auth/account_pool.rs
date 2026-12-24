// Purpose: Persist manual exclusions, membership order and priority overrides and rank candidates using cached plan and quota data.
// Invariants: Persist keys only. Keep metered defaults manual and retain hidden members when visible accounts move.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/account_pool/routes.rs
// ├── crates/jcode-base/src/auth/account_pool/tests.rs
// ├── crates/jcode-base/src/auth/account_pool_rename.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-app-core/src/account_slot_tests.rs
// ├── crates/jcode-app-core/src/server/provider_control/routes/source.rs
// ├── crates/jcode-app-core/src/server/provider_control_busy_tests/failover.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests/claude_code.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests/message_turns.rs
// ├── crates/jcode-app-core/src/server/turn_failover_instance_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog_part_01.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_manifest.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_01.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/auth/account_pool/routes.rs
// ├── crates/jcode-base/src/auth/account_pool/tests.rs
// ├── crates/jcode-base/src/auth/account_pool_rename.rs
// ├── crates/jcode-base/src/auth/account_pool_rename_tests.rs
// ├── crates/jcode-base/src/auth/account_store/display.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/router_transfer.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/config/config_preferences.rs
// ├── crates/jcode-base/src/config_tests/default_provider.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/tests/account_rotation.rs
// ├── crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/provider/tests/agent_failover.rs
// ├── crates/jcode-base/src/provider/tests/agent_pool_priority.rs
// ├── crates/jcode-base/src/provider/tests/automatic_reset.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-base/src/provider/tests/pool_targets.rs
// ├── crates/jcode-base/src/provider/tests/startup_pool.rs
// ├── crates/jcode-base/src/provider/tests/startup_pool/defaults.rs
// ├── crates/jcode-base/src/usage/cache/account_snapshot_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/targets.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/actions.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
// ├── crates/jcode-tui/src/tui/app/window_account/failover.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory/loading.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests/router_inventory.rs
// └── src/cli/dispatch/login_command.rs
//! The auto-switch pool: which accounts Jcode may rotate through when the
//! active one runs out, and in what order.
//!
//! Entries are keyed `provider` for single-credential providers (API keys,
//! device logins) and `provider:label` for multi-account OAuth providers
//! (`openai:openai-otter`). Accounts the user never placed fall back to a
//! caller-supplied default: subscription logins join the pool, metered API
//! keys stay out, so nobody is silently billed per token after a quota runs out.
//!
//! The file stores only keys and order, never credentials.

use anyhow::Result;
use jcode_provider_core::{
    account_routing_rank, order_account_candidates, rotate_account_candidates,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

const FILE_NAME: &str = "account-pool.json";

#[path = "account_pool_rename.rs"]
mod rename;
pub(super) use rename::save_renamed_account;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountPool {
    /// Auto-switch members in rotation order within each priority tier.
    #[serde(default)]
    pub members: Vec<String>,
    /// Accounts the user explicitly kept out of rotation.
    #[serde(default)]
    pub excluded: Vec<String>,
    /// Explicit priority overrides. Lower numbers are preferred. Missing keys
    /// derive their priority from locally known subscription metadata.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub priorities: BTreeMap<String, u32>,
}

/// Locally known plan only. Never probes the network or exposes token material.
pub fn subscription_label(key: &str) -> Option<String> {
    let (provider, label) = key.split_once(':')?;
    match provider {
        "claude" => {
            crate::auth::claude::list_accounts()
                .ok()?
                .into_iter()
                .find(|account| account.label == label)?
                .subscription_type
        }
        "openai" => {
            let account = crate::auth::codex::list_accounts()
                .ok()?
                .into_iter()
                .find(|account| account.label == label)?;
            account
                .id_token
                .as_deref()
                .and_then(crate::auth::codex::extract_subscription_type)
                .or_else(|| crate::auth::codex::extract_subscription_type(&account.access_token))
        }
        _ => None,
    }
}

/// A conservative routing preference, not a statement about plan prices or
/// credit balances. Explicit overrides always win over these defaults.
fn subscription_priority(key: &str, plan: Option<&str>) -> u32 {
    if key.ends_with("-api")
        || (!key.contains(':')
            && key != JCODE_SUBSCRIPTION_KEY
            && crate::provider_catalog::login_providers()
                .iter()
                .any(|login| {
                    login.id == key
                        && login.auth_kind == crate::provider_catalog::LoginProviderAuthKind::ApiKey
                }))
    {
        return 2;
    }
    let plan = plan.unwrap_or("").trim().to_ascii_lowercase();
    match (key.split(':').next().unwrap_or(key), plan.as_str()) {
        ("claude", "max" | "max_5x" | "max_20x")
        | ("openai", "pro" | "promax" | "enterprise" | "edu") => 0,
        (_, "free") => 2,
        _ => 1,
    }
}

/// Stable pool key for an account.
pub fn account_key(provider: &str, label: Option<&str>) -> String {
    match label {
        Some(label) => format!("{provider}:{label}"),
        None => provider.to_string(),
    }
}

/// One stored OAuth login, without any token material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthLogin {
    /// Auth-status provider id: `openai` or `claude`.
    pub provider: &'static str,
    pub label: String,
    pub email: Option<String>,
    /// The login new requests use right now.
    pub active: bool,
}

/// Every multi-account OAuth login on this machine, in stored order.
pub fn oauth_logins() -> Vec<OAuthLogin> {
    let mut logins = Vec::new();
    let openai_active = crate::auth::codex::active_account_label();
    for account in crate::auth::codex::list_accounts().unwrap_or_else(|_| {
        crate::logging::debug("Could not list OpenAI accounts for account pool");
        Vec::new()
    }) {
        logins.push(OAuthLogin {
            provider: "openai",
            active: openai_active.as_deref() == Some(account.label.as_str()),
            label: account.label,
            email: account.email,
        });
    }
    let claude_active = crate::auth::claude::active_account_label();
    for account in crate::auth::claude::list_accounts().unwrap_or_else(|_| {
        crate::logging::debug("Could not list Claude accounts for account pool");
        Vec::new()
    }) {
        logins.push(OAuthLogin {
            provider: "claude",
            active: claude_active.as_deref() == Some(account.label.as_str()),
            label: account.label,
            email: account.email,
        });
    }
    logins
}

mod routes;
pub use routes::{
    account_for_route, apply_default_account, default_account_key, default_route_for_key,
    same_route, sync_order_with_default_route,
};

/// Pool key of the Jcode subscription. It joins auto-switch by default but
/// always comes last among defaulted members: it is the fallback once the
/// user's own subscriptions run out.
pub const JCODE_SUBSCRIPTION_KEY: &str = "jcode";

/// Default auto-switch membership for an account the user never placed:
/// subscription logins (OAuth, device sign-in, the Jcode subscription) join,
/// metered API keys stay manual so nobody is silently billed per token.
pub fn default_member(key: &str, api_key: bool) -> bool {
    key != "antigravity" && (key == JCODE_SUBSCRIPTION_KEY || !api_key)
}

fn path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join(FILE_NAME))
}

impl AccountPool {
    pub fn priority(&self, key: &str) -> u32 {
        self.priorities
            .get(key)
            .copied()
            .unwrap_or_else(|| subscription_priority(key, subscription_label(key).as_deref()))
    }

    pub fn set_priority(&mut self, key: &str, priority: u32) {
        self.priorities.insert(key.to_owned(), priority);
    }

    pub fn clear_priority(&mut self, key: &str) {
        self.priorities.remove(key);
    }

    /// Missing or unreadable files mean "use defaults", never an error.
    pub fn load() -> Self {
        path()
            .ok()
            .filter(|path| path.exists())
            .and_then(|path| crate::storage::read_json(&path).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        crate::storage::write_json(&path()?, self)
    }

    /// Whether `key` rotates automatically. `default` applies to accounts the
    /// user has not placed yet.
    pub fn is_member(&self, key: &str, default: bool) -> bool {
        if self.members.iter().any(|member| member == key) {
            return !self.excluded.iter().any(|excluded| excluded == key);
        }
        if self.excluded.iter().any(|excluded| excluded == key) {
            return false;
        }
        default
    }

    /// Split `accounts` (key, default membership) into ordered pool members and
    /// the rest. Placed members keep the user's order, and new defaults follow
    /// in the caller's order, except the Jcode subscription, which defaults to
    /// the end of the pool.
    pub fn partition<'a>(&self, accounts: &'a [(String, bool)]) -> (Vec<&'a str>, Vec<&'a str>) {
        let mut members: Vec<&str> = self
            .members
            .iter()
            .filter_map(|member| {
                accounts
                    .iter()
                    .find(|(key, _)| key == member && !self.excluded.contains(key))
                    .map(|(key, _)| key.as_str())
            })
            .collect();
        let mut others = Vec::new();
        let mut last = None;
        for (key, default) in accounts {
            if members.contains(&key.as_str()) {
                continue;
            }
            if self.is_member(key, *default) {
                if key == JCODE_SUBSCRIPTION_KEY {
                    last = Some(key.as_str());
                } else {
                    members.push(key);
                }
            } else {
                others.push(key.as_str());
            }
        }
        members.extend(last);
        order_account_candidates(&mut members, |key| self.routing_rank(key));
        (members, others)
    }

    /// Move `key` into (or out of) the pool at `index` among the currently
    /// visible members. `visible` is the member order the user saw, so
    /// defaulted members are pinned in place when the first edit is made.
    pub fn place(&mut self, key: &str, pooled: bool, index: usize, visible: &[&str]) {
        let mut order: Vec<String> = visible
            .iter()
            .filter(|member| **member != key)
            .map(|member| member.to_string())
            .collect();
        // Keep placed members that are not visible (for example logged-out
        // accounts) so hiding an account never forgets its position.
        for member in &self.members {
            if member != key && !order.contains(member) {
                order.push(member.clone());
            }
        }
        self.excluded.retain(|excluded| excluded != key);
        if pooled {
            order.insert(index.min(visible.len()).min(order.len()), key.to_string());
        } else {
            self.excluded.push(key.to_string());
        }
        self.members = order;
    }

    /// Order same-provider failover candidates: pool members only, cycling
    /// from the account after `current` so rotation spreads load instead of
    /// always retrying the first account.
    pub fn rotation(
        &self,
        provider: &str,
        current: Option<&str>,
        labels: &[String],
    ) -> Vec<String> {
        let keyed: Vec<(String, bool)> = labels
            .iter()
            .map(|label| (account_key(provider, Some(label)), true))
            .collect();
        let current_key = current.map(|label| account_key(provider, Some(label)));
        let mut members: Vec<String> = self
            .partition(&keyed)
            .0
            .into_iter()
            .map(str::to_string)
            .collect();
        let current_position = current_key
            .as_ref()
            .and_then(|key| members.iter().position(|member| member == key));
        // Cycle only within a tier, exactly as the shared serverless policy.
        rotate_account_candidates(&mut members, current_position, |key| self.routing_rank(key));
        let prefix = format!("{provider}:");
        members
            .into_iter()
            .filter(|key| Some(key) != current_key.as_ref())
            .filter_map(|key| key.strip_prefix(&prefix).map(str::to_string))
            .collect()
    }
}

impl AccountPool {
    /// Local-only routing preference. Unknown quota remains eligible, but a
    /// healthy fresh report wins within the same user-selected priority tier.
    fn routing_rank(&self, key: &str) -> (u32, bool) {
        let known_available = key
            .split_once(':')
            .and_then(|(provider, label)| {
                let kind = match provider {
                    "claude" => crate::usage::MultiAccountProviderKind::Anthropic,
                    "openai" => crate::usage::MultiAccountProviderKind::OpenAI,
                    _ => return None,
                };
                crate::usage::cached_account_usage_snapshot(kind, label)
            })
            .is_some_and(|usage| {
                !usage.exhausted
                    && [usage.five_hour_ratio, usage.seven_day_ratio]
                        .into_iter()
                        .flatten()
                        .any(|ratio| ratio.is_finite() && ratio < 0.99)
            });
        account_routing_rank(self.priority(key), known_available)
    }

    /// Explicit pool members in effective priority and quota-health order.
    pub fn ordered_members(&self) -> Vec<String> {
        let mut members = self.members.clone();
        members.retain(|key| !self.excluded.contains(key));
        order_account_candidates(&mut members, |key| self.routing_rank(key));
        members
    }
}

#[cfg(test)]
mod tests;
