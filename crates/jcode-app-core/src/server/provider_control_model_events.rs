// Purpose: Publish account notices and the resulting provider, model, credential and reasoning snapshot.
// Invariants: Deliver notices before the model event and retain the fallback model when switching fails.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control_model_events.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/provider_control_model_events.rs
// ├── crates/jcode-app-core/src/server/account_switch.rs
// ├── crates/jcode-app-core/src/server/cycle_model.rs
// ├── crates/jcode-app-core/src/server/debug_model_choice.rs
// └── crates/jcode-app-core/src/server/provider_control.rs
//! Model-change snapshots shared by session attachment and native control.

use super::*;

/// Only a bound gateway can attest that a colon belongs to the runtime ID.
pub(in crate::server) fn gateway_route(
    provider: &dyn crate::provider::Provider,
) -> Option<crate::provider::RouteSelection> {
    provider.gateway_binding()?;
    Some(named_gateway_route(
        provider.config_profile()?,
        provider.model(),
    ))
}

pub(in crate::server) fn named_gateway_route(
    profile: String,
    model: String,
) -> crate::provider::RouteSelection {
    crate::provider::RouteSelection {
        model,
        api_method: format!("openai-compatible:{profile}"),
        runtime_key: jcode_provider_core::RuntimeKey::OpenAiCompatible {
            profile_id: Some(profile.clone()),
        },
        provider_label: profile,
        detail: String::new(),
    }
}

pub(in crate::server) fn model_changed_snapshot(id: u64, agent: &Agent) -> ServerEvent {
    ServerEvent::ModelChanged {
        route_selection: gateway_route(agent.provider_handle().as_ref()),
        id,
        model: agent.provider_model(),
        provider_name: Some(agent.provider_name()),
        context_window: Some(agent.provider_context_window() as u64),
        error: None,
        resolved_credential: agent.active_resolved_credential(),
        provider_oauth_email: super::super::provider_oauth_email(agent.provider_handle().as_ref()),
        reasoning_effort: agent.provider_reasoning_effort(),
        provider_oauth_account_label: agent.provider_handle().serving_oauth_account_label(),
    }
}

pub(in crate::server) fn send_model_changed_result(
    id: u64,
    result: anyhow::Result<(
        String,
        String,
        Option<jcode_provider_core::ResolvedCredential>,
        Option<String>,
    )>,
    fallback_model: String,
    agent: &mut Agent,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    // A saved-account route can move this window's account; show it now.
    for notice in agent.take_account_notices() {
        if client_event_tx.send(notice).is_err() {
            return;
        }
    }
    match result {
        Ok((updated, provider_name, resolved_credential, reasoning_effort)) => {
            crate::telemetry::record_model_switch();
            if updated != fallback_model {
                // The session's other clients hear of the change from its catalog.
                crate::bus::Bus::global().publish(crate::bus::BusEvent::ModelsUpdated);
            }
            crate::logging::event_info(
                "server_model_changed",
                vec![
                    ("id", id.to_string()),
                    ("model", updated.clone()),
                    ("provider", provider_name.clone()),
                ],
            );
            if client_event_tx
                .send(ServerEvent::ModelChanged {
                    route_selection: gateway_route(agent.provider_handle().as_ref()),
                    id,
                    model: updated,
                    provider_name: Some(provider_name),
                    context_window: Some(agent.provider_context_window() as u64),
                    error: None,
                    resolved_credential,
                    provider_oauth_email: super::super::provider_oauth_email(
                        agent.provider_handle().as_ref(),
                    ),
                    provider_oauth_account_label: agent
                        .provider_handle()
                        .serving_oauth_account_label(),
                    reasoning_effort,
                })
                .is_err()
            {
                crate::logging::info("Model change listener disconnected");
            }
        }
        Err(error) => {
            crate::logging::event_error(
                "server_model_change_failed",
                vec![
                    ("id", id.to_string()),
                    ("fallback_model", fallback_model.clone()),
                    ("error", error.to_string()),
                ],
            );
            if client_event_tx
                .send(ServerEvent::ModelChanged {
                    route_selection: None,
                    id,
                    model: fallback_model,
                    provider_name: None,
                    context_window: Some(agent.provider_context_window() as u64),
                    error: Some(error.to_string()),
                    resolved_credential: None,
                    provider_oauth_email: None,
                    provider_oauth_account_label: None,
                    reasoning_effort: None,
                })
                .is_err()
            {
                crate::logging::info("Model change listener disconnected");
            }
        }
    }
}
