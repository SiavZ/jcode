// Purpose: Check automatic failover pool membership for a live native credential or a relay route.
// Invariants: Match resolved credentials and account labels. Never infer relay consent from a local login or an ambiguous excluded account.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control/routes/source.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/provider_control/routes/source.rs
// ├── crates/jcode-app-core/src/server/provider_control/routes.rs
// └── crates/jcode-app-core/src/server/turn_failover.rs
use crate::agent::Agent;
use crate::provider::Provider;

/// A vault login need not exist on this machine. Check the selected route,
/// not the relay's display name or the local active account.
fn relay_source_is_pool_member(provider: &dyn Provider, method: &str) -> bool {
    use crate::auth::account_pool::{AccountPool, account_key};
    use jcode_provider_core::{AuthRoute, oauth_account_label};

    let label = oauth_account_label(method);
    let base = match method.split_once('@') {
        Some((base, _)) if label.is_some() => base,
        Some(_) => return false,
        None => method,
    };
    let Some(route) = AuthRoute::parse_explicit_credential_prefix(base) else {
        return false;
    };
    if provider.active_resolved_credential() != Some(route.resolved_credential()) {
        return false;
    }
    let pool = AccountPool::load();
    if !route.mode.is_subscription() {
        return jcode_provider_core::route_pool_key(route.route_api_method())
            .is_some_and(|key| pool.is_member(&key, false));
    }
    let family = route.provider.bare_model_prefix();
    let bound = provider.oauth_account_label();
    if label.zip(bound.as_deref()).is_some_and(|(a, b)| a != b) {
        return false;
    }
    if let Some(label) = label.or(bound.as_deref()) {
        return pool.is_member(&account_key(family, Some(label)), true);
    }
    // Older relays persisted just the subscription method. If a login is
    // excluded and the source is ambiguous, don't infer consent to leave it.
    let prefix = format!("{family}:");
    !pool
        .excluded
        .iter()
        .any(|key| key == family || key.starts_with(&prefix))
}

pub(in crate::server) fn automatic_failover_source_is_pool_member(agent: &Agent) -> bool {
    let provider = agent.provider_handle();
    let name = provider.name().to_ascii_lowercase();
    let name = match name.as_str() {
        "anthropic" | "claude" => "claude",
        "openai" => "openai",
        "copilot" | "gemini" | "cursor" | "antigravity" | "bedrock" | "openrouter" => name.as_str(),
        "serverless" => {
            return agent
                .session_route_api_method()
                .is_some_and(|method| relay_source_is_pool_member(provider.as_ref(), &method));
        }
        _ => return false,
    };
    let key = match (name, provider.active_resolved_credential()) {
        ("claude" | "openai", Some(jcode_provider_core::ResolvedCredential::Oauth)) => {
            // An explicit saved-account route, else the account this window
            // resolved to (its pin or the default login).
            let kind = if name == "openai" {
                crate::provider::AccountProviderKind::OpenAi
            } else {
                crate::provider::AccountProviderKind::Claude
            };
            let Some(label) = provider
                .oauth_account_label()
                .or_else(|| provider.resolved_account_label(kind))
            else {
                return false;
            };
            let exists = if name == "openai" {
                crate::auth::codex::list_accounts()
                    .unwrap_or_else(|error| {
                        crate::logging::warn(&format!(
                            "Failed to inspect OpenAI accounts for pool routing: {error}"
                        ));
                        Vec::new()
                    })
                    .iter()
                    .any(|account| account.label == label)
            } else {
                crate::auth::claude::list_accounts()
                    .unwrap_or_else(|error| {
                        crate::logging::warn(&format!(
                            "Failed to inspect Claude accounts for pool routing: {error}"
                        ));
                        Vec::new()
                    })
                    .iter()
                    .any(|account| account.label == label)
            };
            if !exists {
                return false;
            }
            crate::auth::account_pool::account_key(name, Some(&label))
        }
        ("claude", Some(jcode_provider_core::ResolvedCredential::ApiKey)) => {
            "anthropic-api".to_string()
        }
        ("openai", Some(jcode_provider_core::ResolvedCredential::ApiKey)) => {
            "openai-api".to_string()
        }
        ("claude" | "openai", _) => return false,
        _ => name.to_string(),
    };
    let api_key = key.ends_with("-api")
        || provider.active_resolved_credential()
            == Some(jcode_provider_core::ResolvedCredential::ApiKey)
        || crate::provider_catalog::login_providers()
            .iter()
            .any(|login| {
                login.id == key
                    && login.auth_kind == crate::provider_catalog::LoginProviderAuthKind::ApiKey
            });
    let pool = crate::auth::account_pool::AccountPool::load();
    !pool.excluded.contains(&key)
        && pool.is_member(
            &key,
            crate::auth::account_pool::default_member(&key, api_key),
        )
}
