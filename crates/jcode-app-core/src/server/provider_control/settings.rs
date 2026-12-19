// Purpose: Apply context cap, reasoning effort, service tier, transport and compaction mode requests to a session's agent or provider.
// Invariants: A busy agent never blocks the connection: context caps apply at the turn boundary, service tiers go to the session provider and other changes are deferred.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control/settings.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/util.rs
// └── external: anyhow [runtime]
use super::*;

/// Apply at a turn boundary, without blocking the connection's request reader.
pub(in crate::server) async fn handle_set_context_cap(
    id: u64,
    session_id: String,
    max_context_tokens: Option<usize>,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let agent = Arc::clone(agent);
    let client_event_tx = client_event_tx.clone();
    crate::runtime_activity::spawn(async move {
        let mut agent = agent.lock().await;
        if agent.session_id() != session_id {
            let _ = client_event_tx.send(ServerEvent::Error {
                server_resumes: false,
                id,
                message: format!(
                    "target session changed before context cap could be applied: {session_id}"
                ),
                retry_after_secs: None,
            });
            return;
        }
        match agent.set_context_cap(max_context_tokens).await {
            Ok(effective_budget) => {
                let _ = client_event_tx.send(ServerEvent::ContextCapChanged {
                    id,
                    session_id: agent.session_id().to_string(),
                    max_context_tokens: max_context_tokens.filter(|cap| *cap > 0),
                    effective_budget,
                });
            }
            Err(error) => {
                let _ = client_event_tx.send(ServerEvent::Error {
                    server_resumes: false,
                    id,
                    message: crate::util::format_error_chain(&error),
                    retry_after_secs: None,
                });
            }
        }
    });
}

pub(in crate::server) async fn handle_set_reasoning_effort(
    id: u64,
    effort: String,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let (result, updated_model) = if let Ok(mut agent_guard) = agent.try_lock() {
        let prev_model = agent_guard.provider_model();
        let result = agent_guard.set_reasoning_effort(&effort);
        let updated_model = result
            .is_ok()
            .then(|| agent_guard.provider_model())
            .filter(|new_model| new_model != &prev_model);
        (result, updated_model)
    } else {
        spawn_deferred_reasoning_effort_change(
            id,
            effort,
            Arc::clone(agent),
            client_event_tx.clone(),
        );
        return;
    };

    send_reasoning_effort_result(id, result, updated_model, client_event_tx);
}

fn send_reasoning_effort_result(
    id: u64,
    result: anyhow::Result<Option<String>>,
    model: Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    match result {
        Ok(effort) => {
            let _ = client_event_tx.send(ServerEvent::ReasoningEffortChanged {
                id,
                effort,
                model,
                error: None,
            });
        }
        Err(e) => {
            let _ = client_event_tx.send(ServerEvent::ReasoningEffortChanged {
                id,
                effort: None,
                model: None,
                error: Some(e.to_string()),
            });
        }
    }
}

fn spawn_deferred_reasoning_effort_change(
    id: u64,
    effort: String,
    agent: Arc<Mutex<Agent>>,
    client_event_tx: mpsc::UnboundedSender<ServerEvent>,
) {
    let queued_at = log_provider_control_deferred("set_reasoning_effort", id);
    crate::runtime_activity::spawn(async move {
        let mut agent_guard = agent.lock().await;
        log_provider_control_lock_acquired("set_reasoning_effort", id, queued_at);
        let prev_model = agent_guard.provider_model();
        let result = agent_guard.set_reasoning_effort(&effort);
        let updated_model = result
            .is_ok()
            .then(|| agent_guard.provider_model())
            .filter(|new_model| new_model != &prev_model);
        crate::logging::info(&format!(
            "Deferred reasoning effort change completed request_id={} requested={} success={}",
            id,
            effort,
            result.is_ok()
        ));
        send_reasoning_effort_result(id, result, updated_model, &client_event_tx);
        log_provider_control_completed("set_reasoning_effort", id, queued_at);
    });
}

pub(in crate::server) async fn handle_set_service_tier(
    id: u64,
    service_tier: String,
    agent: &Arc<Mutex<Agent>>,
    provider: Option<Arc<dyn Provider>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let apply = move |provider: Arc<dyn Provider>,
                      client_event_tx: &mpsc::UnboundedSender<ServerEvent>| {
        match provider.set_service_tier(&service_tier) {
            Ok(()) => {
                let _ = client_event_tx.send(ServerEvent::ServiceTierChanged {
                    id,
                    pending: false,
                    service_tier: provider.service_tier(),
                    error: None,
                });
            }
            Err(e) => {
                let _ = client_event_tx.send(ServerEvent::ServiceTierChanged {
                    id,
                    pending: false,
                    service_tier: None,
                    error: Some(e.to_string()),
                });
            }
        }
    };

    if let Some(provider) = provider {
        // Configures the next provider request, even while the turn owns Agent.
        // The provider cannot rewrite a request already accepted upstream.
        apply(provider, client_event_tx);
    } else if let Ok(agent_guard) = agent.try_lock() {
        apply(agent_guard.provider_handle(), client_event_tx);
    } else {
        let _ = client_event_tx.send(ServerEvent::ServiceTierChanged {
            id,
            pending: true,
            service_tier: None,
            error: None,
        });
        spawn_deferred_provider_operation(
            "set_service_tier",
            id,
            Arc::clone(agent),
            client_event_tx.clone(),
            apply,
        );
    }
}

pub(in crate::server) async fn handle_set_transport(
    id: u64,
    transport: String,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let apply = move |provider: Arc<dyn Provider>,
                      client_event_tx: &mpsc::UnboundedSender<ServerEvent>| {
        match provider.set_transport(&transport) {
            Ok(()) => {
                let _ = client_event_tx.send(ServerEvent::TransportChanged {
                    id,
                    transport: provider.transport(),
                    error: None,
                });
            }
            Err(e) => {
                let _ = client_event_tx.send(ServerEvent::TransportChanged {
                    id,
                    transport: None,
                    error: Some(e.to_string()),
                });
            }
        }
    };

    if let Ok(agent_guard) = agent.try_lock() {
        apply(agent_guard.provider_handle(), client_event_tx);
    } else {
        spawn_deferred_provider_operation(
            "set_transport",
            id,
            Arc::clone(agent),
            client_event_tx.clone(),
            apply,
        );
    }
}

pub(in crate::server) async fn handle_set_compaction_mode(
    id: u64,
    mode: crate::config::CompactionMode,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    if let Ok(agent_guard) = agent.try_lock() {
        let registry = agent_guard.registry();
        drop(agent_guard);
        apply_set_compaction_mode(id, mode, registry, client_event_tx).await;
    } else {
        spawn_deferred_set_compaction_mode(id, mode, Arc::clone(agent), client_event_tx.clone());
    }
}

async fn apply_set_compaction_mode(
    id: u64,
    mode: crate::config::CompactionMode,
    registry: crate::tool::Registry,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let result = {
        let compaction = registry.compaction();
        let mut manager = compaction.write().await;
        manager.set_mode(mode);
        Ok::<(), anyhow::Error>(())
    };

    match result {
        Ok(()) => {
            let updated_mode = registry.compaction().read().await.mode();
            let _ = client_event_tx.send(ServerEvent::CompactionModeChanged {
                id,
                mode: updated_mode,
                error: None,
            });
        }
        Err(e) => {
            let fallback_mode = registry.compaction().read().await.mode();
            let _ = client_event_tx.send(ServerEvent::CompactionModeChanged {
                id,
                mode: fallback_mode,
                error: Some(e.to_string()),
            });
        }
    }
}

fn spawn_deferred_set_compaction_mode(
    id: u64,
    mode: crate::config::CompactionMode,
    agent: Arc<Mutex<Agent>>,
    client_event_tx: mpsc::UnboundedSender<ServerEvent>,
) {
    let queued_at = log_provider_control_deferred("set_compaction_mode", id);
    crate::runtime_activity::spawn(async move {
        let registry = {
            let agent_guard = agent.lock().await;
            log_provider_control_lock_acquired("set_compaction_mode", id, queued_at);
            agent_guard.registry()
        };
        apply_set_compaction_mode(id, mode, registry, &client_event_tx).await;
        log_provider_control_completed("set_compaction_mode", id, queued_at);
    });
}
