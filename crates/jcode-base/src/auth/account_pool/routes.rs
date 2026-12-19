// Purpose: Map account keys to provider routes and synchronize configured defaults with pool order.
// Invariants: Preserve the OAuth or API billing route, retain only compatible model choices and respect explicit exclusions.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_pool/routes.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/account_pool/routes.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// └── crates/jcode-base/src/auth/account_pool/tests.rs
use super::*;

/// The `default_provider` route an account key selects. OAuth and API-key
/// logins of the same vendor map to distinct routes so the billing identity
/// the user ordered is the one new sessions use.
pub fn default_route_for_key(key: &str) -> Option<&'static str> {
    let provider = key.split_once(':').map_or(key, |(provider, _)| provider);
    match provider {
        "claude" => Some("claude-oauth"),
        "anthropic-api" => Some("anthropic-api"),
        "openai" => Some("openai-oauth"),
        "openai-api" => Some("openai-api"),
        other => crate::provider_catalog::resolve_login_provider(other).and_then(|login| {
            crate::provider::MultiProvider::config_default_provider_for_login_provider(login)
        }),
    }
}

/// Keep a configured model when it belongs to the same vendor as `route`,
/// re-prefixed for the new route. A model from another vendor cannot run on
/// the new route, so it is cleared and the provider's own default applies.
pub(super) fn model_for_route(model: Option<&str>, route: &str) -> Option<String> {
    let model = model?.trim();
    let target = jcode_provider_core::AuthRoute::parse(route)?.active_provider();
    let (provider, bare) =
        match jcode_provider_core::selection::explicit_model_provider_prefix(model) {
            Some((provider, _, bare)) => (Some(provider), bare),
            None => (None, model),
        };
    let vendor = provider.or_else(|| {
        if bare.starts_with("claude") {
            Some(jcode_provider_core::ActiveProvider::Claude)
        } else if bare.starts_with("gpt") || bare.starts_with("o3") || bare.starts_with("o4") {
            Some(jcode_provider_core::ActiveProvider::OpenAI)
        } else {
            None
        }
    })?;
    (vendor == target).then(|| format!("{route}:{bare}"))
}

/// Whether two `default_provider` values pick the same route, so `claude`
/// and `claude-oauth` are not treated as a change.
pub fn same_route(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    match (
        jcode_provider_core::AuthRoute::parse(a),
        jcode_provider_core::AuthRoute::parse(b),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// The account a configured default route points at, among `keys`. For
/// multi-account OAuth the active login wins, then the first listed one.
pub fn account_for_route<'a>(
    route: &str,
    keys: impl IntoIterator<Item = &'a str> + Clone,
    active: impl Fn(&str) -> Option<String>,
) -> Option<&'a str> {
    let matches = |key: &&str| default_route_for_key(key).is_some_and(|r| same_route(r, route));
    keys.clone()
        .into_iter()
        .filter(matches)
        .find(|key| {
            key.split_once(':')
                .is_some_and(|(provider, label)| active(provider).as_deref() == Some(label))
        })
        .or_else(|| keys.into_iter().find(matches))
}

fn active_label(provider: &str) -> Option<String> {
    match provider {
        "claude" => crate::auth::claude::active_account_label(),
        "openai" => crate::auth::codex::active_account_label(),
        _ => None,
    }
}

/// Which of `keys` is the default for new sessions, per the saved config.
/// This is the single source of truth: the account order follows it.
pub fn default_account_key<'a>(keys: impl IntoIterator<Item = &'a str> + Clone) -> Option<&'a str> {
    let cfg = crate::config::Config::load();
    let route = cfg.provider.default_provider.as_deref()?;
    account_for_route(route, keys, active_label)
}

impl AccountPool {
    /// Move the auto-switch account for `route` to the front. Accounts the
    /// user kept manual stay manual: choosing a default elsewhere must not
    /// silently enroll a metered key in failover. Returns whether it moved.
    pub(super) fn promote_route(
        &mut self,
        route: &str,
        active: impl Fn(&str) -> Option<String>,
    ) -> bool {
        let members: Vec<&str> = self.members.iter().map(String::as_str).collect();
        let key = account_for_route(route, members.iter().copied(), &active)
            .map(str::to_owned)
            .or_else(|| {
                // A never-placed account that is auto-switch by default.
                let (key, api_key) = key_for_route(route, &active)?;
                (default_member(&key, api_key) && !self.excluded.contains(&key)).then_some(key)
            });
        let Some(key) = key else {
            return false;
        };
        if self.members.first() == Some(&key) {
            return false;
        }
        self.members.retain(|member| *member != key);
        self.members.insert(0, key);
        true
    }
}

/// The pool key a route selects when no placed member matches, and whether
/// it is a metered API key.
fn key_for_route(route: &str, active: impl Fn(&str) -> Option<String>) -> Option<(String, bool)> {
    for provider in ["claude", "openai"] {
        if default_route_for_key(provider).is_some_and(|r| same_route(r, route)) {
            return Some((account_key(provider, Some(&active(provider)?)), false));
        }
    }
    let login = crate::provider_catalog::login_providers()
        .iter()
        .copied()
        .find(|login| default_route_for_key(login.id).is_some_and(|r| same_route(r, route)))?;
    Some((
        login.id.to_string(),
        login.auth_kind == crate::provider_catalog::LoginProviderAuthKind::ApiKey,
    ))
}

/// Keep the auto-switch order in step after the default provider changed
/// through any path (model picker, `/accounts`, login, Desktop).
pub fn sync_order_with_default_route(route: &str) -> Result<()> {
    let mut pool = AccountPool::load();
    if pool.promote_route(route, active_label) {
        pool.save()?;
    }
    Ok(())
}

/// Make `key` the default for new sessions: its route becomes the configured
/// default provider and, for multi-account OAuth, its login becomes active.
/// Returns whether anything changed.
pub fn apply_default_account(key: &str) -> Result<bool> {
    let Some(route) = default_route_for_key(key) else {
        return Ok(false);
    };
    let mut changed = false;
    if let Some((provider, label)) = key.split_once(':') {
        match provider {
            "claude" if crate::auth::claude::active_account_label().as_deref() != Some(label) => {
                crate::auth::claude::set_active_account(label)?;
                changed = true;
            }
            "openai" if crate::auth::codex::active_account_label().as_deref() != Some(label) => {
                crate::auth::codex::set_active_account(label)?;
                changed = true;
            }
            _ => {}
        }
    }
    let cfg = crate::config::Config::load();
    if !cfg
        .provider
        .default_provider
        .as_deref()
        .is_some_and(|current| same_route(current, route))
    {
        // Only prefixed routes can carry the model across. Other providers
        // keep a bare model id only when it is not pinned to another vendor.
        let model = if jcode_provider_core::AuthRoute::parse(route).is_some() {
            model_for_route(cfg.provider.default_model.as_deref(), route)
        } else {
            None
        };
        crate::config::Config::set_default_model(model.as_deref(), Some(route))?;
        changed = true;
    }
    Ok(changed)
}
