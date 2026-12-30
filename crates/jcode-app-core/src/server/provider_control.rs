// Purpose: Coordinate provider requests, refresh generations, catalog snapshots and model cycling for server sessions.
// Invariants: Only the current generation can finish an auth refresh and explicit model refresh publishes the catalog even after partial failure.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/account_switch.rs
// ├── crates/jcode-app-core/src/server/available_models_cache.rs
// ├── crates/jcode-app-core/src/server/cycle_model.rs
// ├── crates/jcode-app-core/src/server/gateway_consent_tests.rs
// ├── crates/jcode-app-core/src/server/premium_mode_control.rs
// ├── crates/jcode-app-core/src/server/provider_control/accounts.rs
// ├── crates/jcode-app-core/src/server/provider_control/auth_change.rs
// ├── crates/jcode-app-core/src/server/provider_control/catalog_activity.rs
// ├── crates/jcode-app-core/src/server/provider_control/deferred_operations.rs
// ├── crates/jcode-app-core/src/server/provider_control/routes.rs
// ├── crates/jcode-app-core/src/server/provider_control/settings.rs
// ├── crates/jcode-app-core/src/server/provider_control_busy_tests.rs
// ├── crates/jcode-app-core/src/server/provider_control_model_events.rs
// ├── crates/jcode-app-core/src/server/provider_control_replacement.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/model_usage.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/account_switch.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_catalog_retry_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_provider.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/discovery.rs
// ├── crates/jcode-app-core/src/server/client_turn_controls.rs
// ├── crates/jcode-app-core/src/server/client_turn_runner.rs
// ├── crates/jcode-app-core/src/server/gateway_consent_tests.rs
// ├── crates/jcode-app-core/src/server/lightweight_messaging.rs
// ├── crates/jcode-app-core/src/server/provider_control/accounts.rs
// ├── crates/jcode-app-core/src/server/provider_control/auth_change.rs
// ├── crates/jcode-app-core/src/server/provider_control/routes.rs
// ├── crates/jcode-app-core/src/server/provider_control/settings.rs
// ├── crates/jcode-app-core/src/server/provider_control_busy_tests.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/model_catalog.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume_tests/scheduled.rs
#![cfg_attr(test, allow(clippy::items_after_test_module))]

#[path = "provider_control_model_events.rs"]
mod model_events;
#[path = "provider_control_replacement.rs"]
mod replacement;
use crate::agent::Agent;
use crate::auth::lifecycle::AuthActivationRequest;
use crate::protocol::{AuthChanged, NotificationType, ServerEvent};
use crate::provider::{ModelCatalogRefreshSummary, Provider};
use jcode_provider_core::ModelCatalogSnapshot;
pub(super) use model_events::{
    gateway_route, model_changed_snapshot, named_gateway_route, send_model_changed_result,
};
pub(super) use replacement::handle_replace_session_account_identity;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::Instant;
use tokio::sync::{Mutex, mpsc};

use super::SessionAgents;
static AUTH_REFRESH_GENERATIONS: OnceLock<StdMutex<HashMap<String, u64>>> = OnceLock::new();
static NEXT_AUTH_REFRESH_GENERATION: AtomicU64 = AtomicU64::new(1);

fn begin_auth_refresh(session_id: &str) -> u64 {
    let generation = NEXT_AUTH_REFRESH_GENERATION.fetch_add(1, Ordering::Relaxed);
    let mut generations = AUTH_REFRESH_GENERATIONS
        .get_or_init(|| StdMutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    generations.insert(session_id.to_string(), generation);
    generation
}

fn auth_refresh_is_current(session_id: &str, generation: u64) -> bool {
    let generations = AUTH_REFRESH_GENERATIONS
        .get_or_init(|| StdMutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    generations.get(session_id).copied() == Some(generation)
}

fn finish_auth_refresh(session_id: &str, generation: u64) {
    let mut generations = AUTH_REFRESH_GENERATIONS
        .get_or_init(|| StdMutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if generations.get(session_id).copied() == Some(generation) {
        generations.remove(session_id);
    }
}

fn available_models_snapshot_into_event(snapshot: ModelCatalogSnapshot) -> ServerEvent {
    ServerEvent::AvailableModelsUpdated {
        provider_name: snapshot.provider_name,
        provider_model: snapshot.provider_model,
        available_models: snapshot.available_models,
        available_model_routes: snapshot.model_routes,
    }
}

async fn available_models_snapshot(agent: &Arc<Mutex<Agent>>) -> ModelCatalogSnapshot {
    let agent_guard = agent.lock().await;
    super::available_models_cache::for_agent(&agent_guard).snapshot()
}

fn available_models_snapshot_from_provider(provider: &Arc<dyn Provider>) -> ModelCatalogSnapshot {
    let mut snapshot = ModelCatalogSnapshot::from_provider(provider.as_ref());
    crate::model_usage::enrich_routes(&mut snapshot.model_routes);
    snapshot
}

pub(super) async fn available_models_updated_event(agent: &Arc<Mutex<Agent>>) -> ServerEvent {
    let agent_guard = agent.lock().await;
    super::available_models_cache::for_agent(&agent_guard)
        .event
        .clone()
}

pub(super) async fn try_available_models_catalog_offloaded(
    agent: &Arc<Mutex<Agent>>,
) -> Option<Arc<super::available_models_cache::Catalog>> {
    match super::available_models_cache::try_for_agent(agent, |_| ()).await {
        Ok(catalog) => catalog.map(|(catalog, ())| catalog),
        Err(error) => {
            crate::logging::warn(&format!("Model catalog build task failed: {error}"));
            None
        }
    }
}

#[path = "provider_control/catalog_activity.rs"]
mod catalog_activity;
use catalog_activity::format_auth_catalog_refresh_complete;

#[path = "provider_control/deferred_operations.rs"]
mod deferred_operations;
pub(super) use deferred_operations::spawn_deferred_agent_mutation;
use deferred_operations::{
    AuthRefreshTargets, apply_auth_route_to_agent, apply_auth_runtime_model_to_agent,
    auth_refresh_targets, log_provider_control_completed, log_provider_control_deferred,
    log_provider_control_lock_acquired, spawn_deferred_auth_refreshes,
    spawn_deferred_provider_operation,
};

mod routes;
#[cfg(test)]
use routes::{apply_set_model, apply_set_route};
pub(super) use routes::{
    automatic_failover_source_is_pool_member, handle_set_model, handle_set_route,
};
mod settings;
pub(super) use settings::{
    handle_set_compaction_mode, handle_set_context_cap, handle_set_reasoning_effort,
    handle_set_service_tier, handle_set_transport,
};
mod auth_change;
use accounts::parse_account_kind;
pub(super) use auth_change::{handle_notify_auth_changed, handle_notify_auth_changed_process_wide};
mod accounts;
pub(super) use accounts::{
    apply_subscribe_account_pins, handle_invalidate_anthropic_usage,
    handle_invalidate_openai_usage, handle_set_account_failover, handle_set_default_account,
    handle_set_session_account_request, handle_switch_anthropic_account,
    handle_switch_openai_account,
};

#[path = "cycle_model.rs"]
mod cycle_model;
use cycle_model::apply_cycle_model;

pub(super) async fn handle_cycle_model(
    id: u64,
    direction: i8,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if let Ok(mut agent_guard) = agent.try_lock() {
        apply_cycle_model(id, direction, &mut agent_guard, client_event_tx);
    } else {
        spawn_deferred_agent_mutation(
            "cycle_model",
            id,
            Arc::clone(agent),
            client_event_tx.clone(),
            move |agent_guard, client_event_tx| {
                apply_cycle_model(id, direction, agent_guard, client_event_tx);
            },
        );
    }
}

#[path = "premium_mode_control.rs"]
mod premium_mode_control;
pub(super) use premium_mode_control::handle_set_premium_mode;

pub(super) async fn handle_refresh_models(
    id: u64,
    provider: &Arc<dyn Provider>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let provider_clone = provider.clone();
    let agent_clone = agent.clone();
    let client_event_tx_clone = client_event_tx.clone();
    crate::runtime_activity::spawn(async move {
        send_catalog_activity(
            &client_event_tx_clone,
            &crate::message::format_model_refresh_progress_markdown(
                "Starting provider model catalog refresh",
                Some(5),
            ),
        );

        let refresh_started = Instant::now();
        let refresh_future = provider_clone.refresh_model_catalog();
        tokio::pin!(refresh_future);
        let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(2));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let result = loop {
            tokio::select! {
                result = &mut refresh_future => break result,
                _ = heartbeat.tick() => {
                    let elapsed_secs = refresh_started.elapsed().as_secs();
                    if elapsed_secs > 0 {
                        send_catalog_activity(
                            &client_event_tx_clone,
                            &crate::message::format_model_refresh_progress_markdown(
                                &format!("Waiting on provider APIs ({elapsed_secs}s elapsed)"),
                                None,
                            ),
                        );
                    }
                }
            }
        };
        // Unified refresh can return an error after publishing fresh catalogs
        // for other providers. Send the current snapshot on both paths.
        crate::bus::Bus::global().publish_models_updated();
        let event = available_models_updated_event(&agent_clone).await;
        let _ = client_event_tx_clone.send(event);
        match result {
            Ok(_) => {
                send_catalog_activity(
                    &client_event_tx_clone,
                    &crate::message::format_model_refresh_progress_markdown(
                        "Updating model picker",
                        Some(95),
                    ),
                );
                send_catalog_activity(
                    &client_event_tx_clone,
                    &crate::message::format_model_refresh_progress_markdown(
                        "Model list refresh complete",
                        Some(100),
                    ),
                );
            }
            Err(err) => {
                send_catalog_activity(
                    &client_event_tx_clone,
                    &crate::message::format_model_refresh_progress_markdown(
                        "Model list refresh failed",
                        None,
                    ),
                );
                let _ = client_event_tx_clone.send(ServerEvent::Error {
                    id,
                    message: format!("Failed to refresh models: {}", err),
                    retry_after_secs: None,
                    server_resumes: false,
                });
            }
        }
    });
    let _ = client_event_tx.send(ServerEvent::Done { id });
}

fn send_catalog_activity(client_event_tx: &mpsc::UnboundedSender<ServerEvent>, message: &str) {
    let _ = client_event_tx.send(ServerEvent::Notification {
        from_session: "jcode".to_string(),
        from_name: Some("Jcode".to_string()),
        notification_type: NotificationType::Message {
            scope: Some("catalog_activity".to_string()),
            channel: None,
            tldr: None,
        },
        message: message.to_string(),
    });
}

#[cfg(test)]
#[path = "provider_control_tests.rs"]
mod provider_control_tests;

#[path = "account_switch.rs"]
mod account_switch;
use account_switch::spawn_account_switch_refresh;
#[cfg(test)]
use account_switch::{account_switch_selection, apply_account_switch};

#[cfg(test)]
#[path = "provider_control_busy_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "gateway_consent_tests.rs"]
mod gateway_consent_tests;
