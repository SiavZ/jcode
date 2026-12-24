// Purpose: Draw the local and remote account rows with their priority and quotas.
// Invariants: Read only the cached inventory. Drawing never checks credentials or refreshes usage.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/account_router_inventory.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/active_method.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory/loading.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory/location.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory/quota.rs
// └── crates/jcode-tui/src/tui/ui_header/provider_label.rs
//! Account inventory and width-constrained rows.

use super::*;

#[path = "account_router_inventory/quota.rs"]
mod quota;
pub(super) use quota::{Quota, inline_account_row, remaining_bars, reset_countdown};

#[path = "account_router_inventory/loading.rs"]
mod loading;
#[cfg(test)]
pub(super) use loading::antigravity_quota_pools;
pub(super) use loading::load_inventory;
#[cfg(test)]
pub(crate) use loading::set_test_logins;

#[path = "account_router_inventory/location.rs"]
mod location;
pub(super) use location::{Location, insert_location_glyph};
use location::{serverless_vault_keys, vault_key_label};

pub(super) fn priority_row(mut row: Line<'static>, priority: u32, tiers: &[u32]) -> Line<'static> {
    let rank = tiers.binary_search(&priority).unwrap_or(0);
    let dimming = if tiers.len() < 2 {
        0
    } else {
        rank * 40 / (tiers.len() - 1)
    };
    // Only decorate the identity span. Arrows, status dots and the info widget's
    // usage-limit bars retain their established glyphs and colors.
    if let Some(identity) = row.spans.get_mut(2)
        && dimming > 0
        && let Some(base) = identity.style.fg
    {
        let (r, g, b) = match base {
            Color::Rgb(r, g, b) => (r, g, b),
            Color::Indexed(index) => jcode_tui_style::indexed_to_rgb(index),
            _ => return row,
        };
        let scale = |value: u8| (usize::from(value) * (100 - dimming) / 100) as u8;
        identity.style = identity.style.fg(Color::Rgb(scale(r), scale(g), scale(b)));
    }
    row
}

pub(super) fn inventory_lines(
    auth: &AuthStatus,
    active: ActiveCredentialOverrides,
    inventory: &Inventory,
    provider_name: &str,
    selected_label: Option<&str>,
    serving_key: Option<&str>,
    budget: usize,
) -> Vec<Line<'static>> {
    use crate::auth::{ActiveCredential, resolve_dual_credential_auth};
    use jcode_provider_core::ActiveProvider;
    let mut entries = Vec::new();
    let mut quota_rows = std::collections::BTreeMap::new();
    let runtime = jcode_env::var("JCODE_RUNTIME_PROVIDER").ok();
    let current_provider = jcode_provider_core::parse_provider_hint(provider_name);
    // Preserve the stored login order for defaulted members. Explicit pool
    // positions below take precedence across providers, including API keys.
    for account in &inventory.logins {
        let (name, provider, oauth_state, usage_provider) = if account.provider == "claude" {
            (
                "anthropic",
                ActiveProvider::Claude,
                auth.anthropic.oauth_state,
                crate::usage::MultiAccountProviderKind::Anthropic,
            )
        } else {
            (
                "openai",
                ActiveProvider::OpenAI,
                auth.openai_oauth_state,
                crate::usage::MultiAccountProviderKind::OpenAI,
            )
        };
        let resolved = resolve_dual_credential_auth(provider, auth, runtime.as_deref());
        let credential = active.get(provider).or(resolved.map(|r| r.active));
        let bound = (current_provider == Some(provider))
            .then_some(selected_label)
            .flatten();
        let selected = bound.map_or(account.active, |label| account.label == label);
        let expired = inventory
            .expired
            .iter()
            .any(|(p, label)| *p == account.provider && label == &account.label)
            || (selected && bound.is_none() && oauth_state == AuthState::Expired);
        let key = account_key(account.provider, Some(&account.label));
        let is_current = serving_key.map_or(
            current_provider == Some(provider)
                && selected
                && credential == Some(ActiveCredential::OAuth),
            |serving| serving == key,
        );
        let usage =
            crate::usage::cached_account_usage_status_snapshot(usage_provider, &account.label);
        let display_usage = usage
            .as_ref()
            .or_else(|| inventory.pending_limits(account.provider, &account.label));
        // An expired login cannot serve (and is not uploaded to serverless),
        // so old cached quota bars would wrongly suggest it is usable.
        let quotas = match display_usage {
            _ if expired => Vec::new(),
            Some(usage) => {
                remaining_bars(usage, crate::config::config().display.usage_display_used())
            }
            // Accounts without cached usage have no quota rows yet.
            None => Vec::new(),
        };
        let mut row = oauth_row(
            expired,
            usage.as_ref(),
            format!("{name:<9} {}", masked_identity(account.email.as_deref())),
            is_current,
            serving_key.is_some(),
        );
        if expired {
            row.spans
                .push(Span::styled(" · ", Style::default().fg(dim_color())));
            row.spans.push(Span::styled(
                format!("login expired, /login {}", account.provider),
                Style::default().fg(auth_dot_color(AuthState::Expired)),
            ));
        } else if usage.is_none() && !quotas.is_empty() {
            row.spans
                .push(Span::styled(" · cached", Style::default().fg(dim_color())));
        } else if quotas.is_empty() || usage.as_ref().is_some_and(|usage| usage.error.is_some()) {
            row.spans.push(Span::styled(
                format!(" · {}", usage_status_label(usage.as_ref())),
                Style::default().fg(dim_color()),
            ));
        }
        if let Some(banked) = header_account_banked_resets(usage_provider, &account.label) {
            append_banked_resets(&mut row, &banked);
        }
        quota_rows.insert(key.clone(), quotas);
        entries.push((key, true, row));
    }
    for (name, key, provider) in [
        ("anthropic", "anthropic-api", ActiveProvider::Claude),
        ("openai", "openai-api", ActiveProvider::OpenAI),
    ] {
        if let Some(resolved) = resolve_dual_credential_auth(provider, auth, runtime.as_deref())
            && resolved.has_api_key
        {
            let credential = active.get(provider).unwrap_or(resolved.active);
            let is_current = serving_key.map_or(
                current_provider == Some(provider) && credential == ActiveCredential::ApiKey,
                |serving| serving == key,
            );
            let mut row = detail(
                AuthState::Available,
                format!("{name:<9} API key"),
                is_current,
            );
            if provider == ActiveProvider::OpenAI
                && let Some(remaining) = inventory.openai_remaining_usd
            {
                row.spans.push(Span::styled(
                    format!(" · monthly cap: ~${remaining:.2} left"),
                    Style::default().fg(dim_color()),
                ));
            }
            entries.push((key.into(), false, row));
        }
    }
    for (name, key, state, api_key) in [
        ("jcode", "jcode", auth.jcode, false),
        ("azure", "azure", auth.azure, true),
        ("bedrock", "bedrock", auth.bedrock, true),
        ("grok build", "grok-build", auth.grok_build, true),
        (
            "OpenAI-compatible profiles",
            "openai-compatible",
            auth.openai_compatible_any,
            true,
        ),
        ("openrouter", "openrouter", auth.openrouter, true),
        ("cursor", "cursor", auth.cursor, false),
        ("copilot", "copilot", auth.copilot, false),
        // Code Assist OAuth only serves paid Cloud projects now; personal
        // Google accounts route through the Antigravity row instead.
        (
            "gemini",
            "gemini",
            if jcode_env::var_os("GOOGLE_CLOUD_PROJECT").is_some() {
                auth.gemini
            } else {
                AuthState::NotConfigured
            },
            false,
        ),
    ] {
        if state != AuthState::NotConfigured {
            let is_current = current_provider.is_some()
                && current_provider == jcode_provider_core::parse_provider_hint(key);
            let label = if api_key {
                format!("{name:<9} API key")
            } else {
                name.into()
            };
            entries.push((
                key.into(),
                crate::auth::account_pool::default_member(key, api_key),
                detail(state, label, is_current),
            ));
        }
    }
    if auth.antigravity != AuthState::NotConfigured {
        let key = "antigravity";
        let is_current = current_provider.is_some()
            && current_provider == jcode_provider_core::parse_provider_hint(key);
        let quota = match inventory.antigravity.as_ref() {
            Some(quota) => quota.clone(),
            None => AntigravityQuota::default(),
        };
        let mut row = detail(
            auth.antigravity,
            format!(
                "{:<9} {}",
                "google",
                masked_identity(quota.email.as_deref())
            ),
            is_current,
        );
        if quota.pools.is_empty() {
            row.spans
                .push(Span::styled(" · ", Style::default().fg(dim_color())));
            row.spans.push(Span::styled(
                "quota unknown",
                Style::default().fg(dim_color()),
            ));
        }
        let display_used = crate::config::config().display.usage_display_used();
        let quotas = quota
            .pools
            .iter()
            .map(|(label, used_milli, reset)| {
                let full = if *used_milli < 1000 { 99 } else { 100 };
                let used_pct = ((*used_milli as u32 + 5) / 10).min(full) as u8;
                Quota::new(label, used_pct, reset.as_deref(), display_used)
            })
            .collect::<Vec<_>>();
        quota_rows.insert(key.to_string(), quotas);
        entries.push((
            key.into(),
            crate::auth::account_pool::default_member(key, false),
            row,
        ));
    }
    let keys: Vec<_> = entries
        .iter()
        .map(|(key, default, _)| (key.clone(), *default))
        .collect();
    let (mut ordered, others) = inventory.pool.partition(&keys);
    // Showing a serving credential does not enroll it in automatic routing.
    if let Some(key) = serving_key.filter(|key| others.contains(key)) {
        ordered.push(key);
    }
    let mut tiers: Vec<_> = ordered
        .iter()
        .map(|key| inventory.pool.priority(key))
        .collect();
    tiers.sort_unstable();
    tiers.dedup();
    let vault = serverless_vault_keys();
    let mut lines: Vec<_> = ordered
        .into_iter()
        .filter_map(|key| {
            entries
                .iter()
                .find(|(candidate, _, _)| candidate == key)
                .map(|(_, _, line)| {
                    let mut line = line.clone();
                    if let Some(vault) = vault.as_ref() {
                        let location = if serving_key == Some(key) || vault.iter().any(|k| k == key)
                        {
                            Location::Both
                        } else {
                            Location::LocalOnly
                        };
                        insert_location_glyph(&mut line, location);
                    }
                    let row = priority_row(line, inventory.pool.priority(key), &tiers);
                    match quota_rows.remove(key) {
                        Some(quotas) => inline_account_row(row, quotas, budget),
                        None => row,
                    }
                })
        })
        .collect();
    // The successful inference outranks a missing or stale vault inventory.
    if let Some(key) = serving_key.filter(|key| !entries.iter().any(|(local, _, _)| local == key)) {
        lines.push(hosted_only_row(key));
    }
    if let Some(vault) = vault.as_ref() {
        for key in vault {
            if serving_key == Some(key.as_str())
                || entries.iter().any(|(candidate, _, _)| candidate == key)
            {
                continue;
            }
            let mut line = detail(AuthState::Available, vault_key_label(key), false);
            insert_location_glyph(&mut line, Location::ServerlessOnly);
            lines.push(line);
        }
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "No auto-routing accounts · /login to add credential",
            Style::default().fg(dim_color()),
        )));
    }
    if jcode_env::var(crate::serverless_client::SERVERLESS_GRANT_ENV)
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
    {
        let host = jcode_env::var(crate::serverless_client::SERVERLESS_URL_ENV)
            .unwrap_or_else(|_| crate::serverless_client::DEFAULT_SERVERLESS_URL.to_string());
        let host = host
            .strip_prefix("https://")
            .or_else(|| host.strip_prefix("http://"))
            .unwrap_or(&host)
            .to_string();
        lines.insert(
            0,
            Line::from(Span::styled(
                format!("serverless {host}"),
                Style::default().fg(dim_color()),
            )),
        );
    }
    lines
}

fn oauth_row(
    expired: bool,
    usage: Option<&crate::usage::AccountUsageSnapshot>,
    label: String,
    current: bool,
    confirmed: bool,
) -> Line<'static> {
    let status = oauth_credential_status(expired, usage);
    let mut row = detail(status, label, current);
    if current
        && confirmed
        && status == CredentialStatus::Blocked
        && usage.is_some_and(|u| u.error.is_none())
    {
        row.spans.push(Span::styled(
            " · still serving via OAuth",
            Style::default().fg(dim_color()),
        ));
    }
    row
}

fn hosted_only_row(key: &str) -> Line<'static> {
    let mut row = detail(AuthState::Available, vault_key_label(key), true);
    insert_location_glyph(&mut row, Location::ServerlessOnly);
    row
}

pub(super) fn remote_inventory_lines(
    anthropic: &[crate::usage::AccountUsageSnapshot],
    openai: &[crate::usage::AccountUsageSnapshot],
    provider_name: &str,
    selected_label: Option<&str>,
    serving_key: Option<&str>,
    budget: usize,
) -> Vec<Line<'static>> {
    use jcode_provider_core::ActiveProvider;
    let current_provider = jcode_provider_core::parse_provider_hint(provider_name);
    let display_used = crate::config::config().display.usage_display_used();
    let mut lines = Vec::new();
    let mut found_current = false;
    for (name, provider, accounts) in [
        ("openai", ActiveProvider::OpenAI, openai),
        ("anthropic", ActiveProvider::Claude, anthropic),
    ] {
        for usage in accounts {
            let account = usage;
            let is_current = current_provider == Some(provider)
                && selected_label.is_some_and(|label| label == account.label);
            found_current |= is_current;
            let mut row = oauth_row(
                false,
                Some(usage),
                format!("{name:<9} {}", masked_identity(account.email.as_deref())),
                is_current,
                serving_key.is_some(),
            );
            let quotas = remaining_bars(usage, display_used);
            if quotas.is_empty() || usage.error.is_some() {
                row.spans.push(Span::styled(
                    format!(" · {}", usage_status_label(Some(usage))),
                    Style::default().fg(dim_color()),
                ));
            }
            let provider_kind = if provider == ActiveProvider::OpenAI {
                crate::usage::MultiAccountProviderKind::OpenAI
            } else {
                crate::usage::MultiAccountProviderKind::Anthropic
            };
            if let Some(banked) =
                crate::usage::remote_account_banked_resets(provider_kind, &account.label)
            {
                append_banked_resets(&mut row, &banked);
            }
            lines.push(inline_account_row(row, quotas, budget));
        }
    }
    if let Some(key) = serving_key.filter(|_| !found_current) {
        lines.push(hosted_only_row(key));
    }
    lines
}
