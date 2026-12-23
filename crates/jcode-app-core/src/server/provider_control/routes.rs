// Purpose: Apply model and route changes under the session lock and defer busy requests until the agent is available.
// Invariants: Recheck automatic consent and window policy before switching. Preserve the transcript only when reapplying the same Claude Code instance.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control/routes.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/provider_control/routes/source.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

mod source;
pub(in crate::server) use source::automatic_failover_source_is_pool_member;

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
