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

fn apply_set_model(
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
    let result = {
        let result = agent.set_model(&model);
        if result.is_ok() {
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

pub(in crate::server) fn automatic_failover_source_is_pool_member(agent: &Agent) -> bool {
    let provider = agent.provider_handle();
    let name = provider.name().to_ascii_lowercase();
    let is_gateway = name == "serverless";
    // A relay's display name is not an account identity. Only an explicit
    // session route can authorize leaving an account through this path.
    let gateway_method = is_gateway
        .then(|| agent.session_route_api_method())
        .flatten();
    if is_gateway {
        use jcode_provider_core::{ModelRouteApiMethod, ResolvedCredential};
        let expected = match gateway_method.as_deref().map(ModelRouteApiMethod::parse) {
            Some(ModelRouteApiMethod::ClaudeOAuth | ModelRouteApiMethod::OpenAIOAuth) => {
                Some(ResolvedCredential::Oauth)
            }
            Some(ModelRouteApiMethod::AnthropicApiKey | ModelRouteApiMethod::OpenAIApiKey) => {
                Some(ResolvedCredential::ApiKey)
            }
            _ => return false,
        };
        if provider.active_resolved_credential() != expected {
            return false;
        }
    }
    let name = match name.as_str() {
        "anthropic" | "claude" => "claude",
        "openai" => "openai",
        "copilot" | "gemini" | "cursor" | "antigravity" | "bedrock" | "openrouter" => name.as_str(),
        "serverless" => match gateway_method
            .as_deref()
            .map(jcode_provider_core::ModelRouteApiMethod::parse)
        {
            Some(jcode_provider_core::ModelRouteApiMethod::ClaudeOAuth)
            | Some(jcode_provider_core::ModelRouteApiMethod::AnthropicApiKey) => "claude",
            Some(jcode_provider_core::ModelRouteApiMethod::OpenAIOAuth)
            | Some(jcode_provider_core::ModelRouteApiMethod::OpenAIApiKey) => "openai",
            _ => return false,
        },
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
            let Some(label) = (if is_gateway {
                gateway_method
                    .as_deref()
                    .and_then(jcode_provider_core::oauth_account_label)
                    .map(str::to_string)
            } else {
                provider
                    .oauth_account_label()
                    .or_else(|| provider.resolved_account_label(kind))
            }) else {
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

fn apply_set_route(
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
        let ineligible = if !automatic_failover {
            None
        } else if crate::config::Config::load()
            .provider
            .cross_provider_failover
            != crate::config::CrossProviderFailoverMode::Countdown
        {
            Some("countdown auto-switch is disabled")
        } else if !super::super::turn_failover::window_allows_failover_to(
            agent,
            &selection.routed_model_spec(),
        ) {
            Some("same-provider account failover is off for this window")
        } else if !automatic_failover_source_is_pool_member(agent) {
            Some("source account is not in the auto-switch group")
        } else if !crate::provider::MultiProvider::is_failover_route_pool_approved(
            &selection.routed_model_spec(),
        ) {
            Some("target account is not eligible in the auto-switch group")
        } else {
            jcode_provider_core::AutomaticFailoverEligibility {
                automatic_consent: crate::config::Config::load()
                    .provider
                    .cross_provider_failover
                    == crate::config::CrossProviderFailoverMode::Countdown,
                source_pool_member: automatic_failover_source_is_pool_member(agent),
                target_pool_approved:
                    crate::provider::MultiProvider::is_failover_route_pool_approved(
                        &selection.routed_model_spec(),
                    ),
            }
            .denial_reason()
        };
        let result = if let Some(why) = ineligible {
            Err(anyhow::anyhow!("Auto-switch canceled: {why}."))
        } else {
            agent.set_route_selection(&selection)
        };
        if result.is_ok() {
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
