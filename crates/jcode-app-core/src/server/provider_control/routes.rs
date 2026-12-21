// Purpose: Apply set_model and set_route requests to a session agent and decide whether an automatic failover source belongs to the auto-switch pool.
// Invariants: Automatic route switches need countdown consent, window failover policy and pool membership on both ends, and busy agents change after their lock frees.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control/routes.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: anyhow [runtime]
use super::*;

pub(super) fn apply_set_model(
    id: u64,
    model: String,
    agent: &mut Agent,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    crate::logging::event_info(
        "server_set_model_request",
        vec![
            ("id", id.to_string()),
            ("requested_model", model.clone()),
            ("current_model", agent.provider_model()),
            ("current_provider", agent.provider_name()),
        ],
    );

    let current = agent.provider_model();
    let result = if model.trim() == "auto-account" {
        agent.enable_account_failover().map(|_| {
            send_catalog_activity(
                client_event_tx,
                "Automatic account failover enabled for this session.",
            );
        })
    } else {
        agent.set_model(&model).map(|_| {
            agent.reset_provider_session();
        })
    };
    let result = result.map(|_| {
        (
            agent.provider_model(),
            agent.provider_name(),
            agent.active_resolved_credential(),
            agent.provider_reasoning_effort(),
        )
    });
    send_model_changed_result(id, result, current, agent, client_event_tx);
}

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

pub(super) fn apply_set_route(
    id: u64,
    selection: crate::provider::RouteSelection,
    automatic_failover: bool,
    agent: &mut Agent,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    crate::logging::event_info(
        "server_set_route_request",
        vec![
            ("id", id.to_string()),
            ("requested_model", selection.model.clone()),
            ("requested_provider", selection.provider_label.clone()),
            ("requested_api_method", selection.api_method.clone()),
            ("current_model", agent.provider_model()),
            ("current_provider", agent.provider_name()),
        ],
    );

    let current = agent.provider_model();
    let result = {
        let spec = selection.routed_model_spec();
        // ACP reapplies its saved route after load. Still validate and pin it,
        // but keep the native transcript when the same Claude instance serves it.
        let matching_instance = |agent: &Agent| {
            use jcode_provider_core::RuntimeKey;
            let provider = agent.provider_handle();
            if automatic_failover
                || !matches!(selection.runtime_key, RuntimeKey::ClaudeCode { .. })
                || !matches!(provider.name(), "Claude Code" | "claude-code")
                || agent.provider_model() != selection.model
                || agent.session_provider_key() != Some(selection.runtime_key.stable_id())
                || agent.session_route_api_method().as_ref() != Some(&selection.api_method)
            {
                return None;
            }
            provider.resolved_account_label(crate::provider::AccountProviderKind::ClaudeCode)
        };
        let previous = matching_instance(agent);
        let result = if !automatic_failover {
            agent.set_route_selection(&selection)
        } else if crate::config::Config::load()
            .provider
            .cross_provider_failover
            != crate::config::CrossProviderFailoverMode::Countdown
        {
            Err(anyhow::anyhow!(
                "Auto-switch canceled: countdown auto-switch is disabled."
            ))
        } else if !super::super::turn_failover::window_allows_failover_to(agent, &spec) {
            Err(anyhow::anyhow!(
                "Auto-switch canceled: same-provider account failover is off for this window."
            ))
        } else {
            // Rechecks consent, source membership and the target pool.
            super::super::turn_failover::apply_automatic_switch(agent, &spec, Some(&selection))
        };
        if result.is_ok() && (previous.is_none() || previous != matching_instance(agent)) {
            agent.reset_provider_session();
        }
        result.map(|_| {
            (
                agent.provider_model(),
                agent.provider_name(),
                agent.active_resolved_credential(),
                agent.provider_reasoning_effort(),
            )
        })
    };
    send_model_changed_result(id, result, current, agent, client_event_tx);
}

pub(in crate::server) async fn handle_set_model(
    id: u64,
    model: String,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if let Ok(mut agent_guard) = agent.try_lock() {
        apply_set_model(id, model, &mut agent_guard, client_event_tx);
    } else {
        spawn_deferred_agent_mutation(
            "set_model",
            id,
            Arc::clone(agent),
            client_event_tx.clone(),
            move |agent_guard, client_event_tx| {
                apply_set_model(id, model, agent_guard, client_event_tx);
            },
        );
    }
}

pub(in crate::server) async fn handle_set_route(
    id: u64,
    selection: crate::provider::RouteSelection,
    automatic_failover: bool,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if let Ok(mut agent_guard) = agent.try_lock() {
        apply_set_route(
            id,
            selection,
            automatic_failover,
            &mut agent_guard,
            client_event_tx,
        );
    } else {
        spawn_deferred_agent_mutation(
            "set_route",
            id,
            Arc::clone(agent),
            client_event_tx.clone(),
            move |agent_guard, client_event_tx| {
                apply_set_route(
                    id,
                    selection,
                    automatic_failover,
                    agent_guard,
                    client_event_tx,
                );
            },
        );
    }
}
