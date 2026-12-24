// Purpose: Load the saved logins, account order and quotas for the header.
// Invariants: Runs on the inventory worker and reads saved data only.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/account_router_inventory/loading.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/antigravity.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// └── crates/jcode-tui/src/tui/ui_header/account_router.rs
use super::*;

/// Test-only fixture: render the router from these `(provider, label, email)`
/// logins, in priority order, instead of the saved auth files.
#[cfg(test)]
pub(crate) fn set_test_logins(logins: &[(&'static str, &str, &str)]) {
    if logins.is_empty() {
        TEST_INVENTORY.with(|slot| *slot.borrow_mut() = None);
        return;
    }
    let mut inventory = Inventory {
        logins: logins
            .iter()
            .map(|(provider, label, email)| OAuthLogin {
                provider,
                label: (*label).into(),
                email: Some((*email).into()),
                active: true,
            })
            .collect(),
        pool: AccountPool {
            members: logins
                .iter()
                .map(|(provider, label, _)| account_key(provider, Some(label)))
                .collect(),
            priorities: logins
                .iter()
                .zip(1..)
                .map(|((provider, label, _), priority)| {
                    (account_key(provider, Some(label)), priority)
                })
                .collect(),
            ..Default::default()
        },
        ..Default::default()
    };
    inventory.startup_limits = limits::load(&inventory.logins);
    TEST_INVENTORY.with(|slot| *slot.borrow_mut() = Some(Arc::new(inventory)));
}

pub(in crate::tui::ui::header::account_router) fn load_inventory() -> Inventory {
    // Local auth files only. Retain metadata, never access/refresh tokens.
    let now = chrono::Utc::now().timestamp_millis();
    let mut expired = Vec::new();
    let claude_accounts = match crate::auth::claude::list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            crate::logging::debug(&format!(
                "Header Claude account inventory unavailable: {error}"
            ));
            Vec::new()
        }
    };
    for account in claude_accounts {
        if account.expires <= now {
            expired.push(("claude", account.label));
        }
    }
    let codex_accounts = match crate::auth::codex::list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            crate::logging::debug(&format!(
                "Header Codex account inventory unavailable: {error}"
            ));
            Vec::new()
        }
    };
    for account in codex_accounts {
        if account.expires_at.is_some_and(|expires| expires <= now) {
            expired.push(("openai", account.label));
        }
    }
    let logins = crate::auth::account_pool::oauth_logins();
    let mut pool = AccountPool::load();
    let keys: std::collections::BTreeSet<_> = logins
        .iter()
        .map(|login| account_key(login.provider, Some(&login.label)))
        .chain(
            crate::provider_catalog::login_providers()
                .iter()
                .map(|provider| provider.id.to_string()),
        )
        .chain(pool.members.iter().cloned())
        .chain(pool.excluded.iter().cloned())
        .chain(["openai-compatible".to_string()])
        .collect();
    // This is an in-memory render snapshot, not saved overrides. Resolve local
    // subscription metadata on this background worker, never on each frame.
    for key in keys {
        let priority = pool.priority(&key);
        pool.priorities.insert(key, priority);
    }
    Inventory {
        startup_limits: limits::load(&logins),
        openai_key: openai_key_budget::Scope::configured(),
        openai_remaining_usd: None,
        logins,
        pool,
        expired,
        antigravity: load_antigravity_quota(),
    }
}

/// Summarize Antigravity's per-model quotas into the shared pools Google
/// meters them by. Models that share a remaining fraction and reset time draw
/// from one pool, so a row shows a handful of limits instead of every model.
fn load_antigravity_quota() -> Option<AntigravityQuota> {
    if !crate::auth::antigravity::official_cli_available() {
        return None;
    }
    // ACP owns the account session and does not expose an account identity.
    // Never extract legacy OAuth tokens while probing header inventory.
    let email = None;
    let models = match crate::provider::antigravity::load_persisted_catalog() {
        Some(catalog) => catalog.models,
        None => Vec::new(),
    };
    Some(AntigravityQuota {
        email,
        pools: antigravity_quota_pools(&models),
    })
}

pub(in crate::tui::ui::header::account_router) fn antigravity_quota_pools(
    models: &[crate::provider::antigravity::CatalogModel],
) -> Vec<(String, u16, Option<String>)> {
    type QuotaPoolGroup<'a> = (
        (u16, Option<String>),
        Vec<&'a crate::provider::antigravity::CatalogModel>,
    );
    let mut groups: Vec<QuotaPoolGroup<'_>> = Vec::new();
    for model in models {
        let Some(remaining) = model.remaining_fraction_milli else {
            continue;
        };
        if model.id.starts_with("tab_") || model.id.starts_with("chat_") {
            continue;
        }
        let key = (remaining, model.reset_time.clone());
        match groups.iter_mut().find(|(candidate, _)| *candidate == key) {
            Some((_, members)) => members.push(model),
            None => groups.push((key, vec![model])),
        }
    }
    let mut pools: Vec<_> = groups
        .into_iter()
        .map(|((remaining, reset), members)| {
            let has = |prefix: &str| members.iter().any(|m| m.id.starts_with(prefix));
            let label = if has("claude") {
                "Claude"
            } else if members.iter().all(|m| m.id.starts_with("gemini-4-argon")) {
                "Argon"
            } else if has("gemini") {
                "Gemini"
            } else {
                "Other"
            };
            (
                label.to_string(),
                1000u16.saturating_sub(remaining.min(1000)),
                reset,
            )
        })
        .collect();
    let order = |label: &str| match label {
        "Gemini" => 0,
        "Argon" => 1,
        "Claude" => 2,
        _ => 3,
    };
    pools.sort_by_key(|(label, _, _)| order(label));
    pools
}
