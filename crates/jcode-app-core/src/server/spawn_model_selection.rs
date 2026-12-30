// Purpose: Resolve a coordinator from a live agent or startup stub and select a worker model and credential route.
// Invariants: Explicit worker choices take priority. Preserve matching routes and honor inheritance sentinels without waiting on a busy agent.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// └── crates/jcode-provider-core/src/selection.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// └── crates/jcode-app-core/src/server/comm_session_tests/selection.rs
use super::*;

pub(in crate::server) use super::spawn_policy::SwarmSpawnSelection;
pub(super) use super::spawn_policy::{CoordinatorSpawnIdentity, provider_key_for_spawn_model};

impl CoordinatorSpawnIdentity {
    fn from_session(session: &crate::session::Session) -> Self {
        Self {
            model: session.model.clone(),
            effort: session.reasoning_effort.clone(),
            provider_key: session.provider_key.clone(),
            route_api_method: session.route_api_method.clone(),
            gateway_binding: session.gateway_binding.clone(),
            allow_account_failover: session.allow_account_failover,
            is_canary: session.is_canary,
            accounts: crate::session_accounts::AccountInheritance::from_session(session),
        }
    }
}

impl SwarmSpawnSelection {
    pub(in crate::server) fn for_fork(
        session: &crate::session::Session,
        choice: Option<String>,
    ) -> Self {
        let identity = CoordinatorSpawnIdentity::from_session(session);
        resolve_swarm_spawn_selection(choice, None, &identity)
    }
}

/// Resolve the coordinator's model/auth identity without blocking on its agent
/// mutex. During an active coordinator turn the agent lock is held for the
/// whole turn, so `try_lock` fails exactly when a spawn is issued. We fall back
/// to the persisted session snapshot so spawned agents still inherit the
/// coordinator's model, provider key, and auth route instead of silently
/// dropping to the config default (e.g. Claude OAuth instead of the API route).
pub(super) async fn resolve_coordinator_spawn_identity(
    req_session_id: &str,
    sessions: &SessionAgents,
) -> anyhow::Result<CoordinatorSpawnIdentity> {
    let resident = sessions.read().await.get(req_session_id).cloned();
    if let Some(agent) = &resident
        && let Ok(agent_guard) = agent.try_lock()
    {
        return Ok(CoordinatorSpawnIdentity {
            model: Some(agent_guard.provider_model()),
            effort: agent_guard.provider_reasoning_effort(),
            provider_key: agent_guard.session_provider_key(),
            route_api_method: agent_guard.session_route_api_method(),
            gateway_binding: agent_guard.provider_handle().gateway_binding(),
            allow_account_failover: agent_guard.session_for_split().allow_account_failover,
            is_canary: agent_guard.is_canary(),
            accounts: agent_guard.account_inheritance(),
        });
    }

    // Agent busy (mid-turn) or not resident: read the authoritative persisted
    // session snapshot instead of falling back to config defaults.
    match crate::server::run_blocking_io(|| Session::load_for_execution(req_session_id)) {
        Ok(session) => {
            let mut identity = CoordinatorSpawnIdentity::from_session(&session);
            if resident.is_some()
                && let Some(live) = crate::session_effort::session_effort(req_session_id)
            {
                identity.effort = Some(live);
            }
            crate::logging::info(&format!(
                "Swarm spawn: coordinator {} agent busy/unavailable, inheriting identity from persisted session (model={:?} provider_key={:?} route={:?} canary={})",
                req_session_id,
                identity.model,
                identity.provider_key,
                identity.route_api_method,
                identity.is_canary,
            ));
            anyhow::ensure!(
                identity
                    .model
                    .as_deref()
                    .is_some_and(|m| !m.trim().is_empty()),
                "Coordinator {req_session_id} has no saved model to inherit"
            );
            Ok(identity)
        }
        Err(error)
            if resident.is_some()
                || !error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            anyhow::bail!(
                "Cannot inherit busy coordinator {req_session_id} without a session snapshot: {error}"
            )
        }
        // Independent launches have no resident or persisted coordinator.
        Err(_) => Ok(CoordinatorSpawnIdentity {
            effort: Some(super::spawn_policy::DEFAULT_SWARM_WORKER_EFFORT.to_owned()),
            ..Default::default()
        }),
    }
}

/// Split a configured swarm model that carries an explicit auth-route prefix
/// (`openai-api:`, `openai-oauth:`, `claude-api:`, `claude-oauth:`) into a
/// structured selection so spawned sessions pin the exact provider + auth
/// method instead of guessing from the bare model name.
///
/// Example: `agents.swarm_model = "openai-api:gpt-5.5"` resolves to
/// `model = gpt-5.5`, `provider_key = openai-api-key`,
/// `route_api_method = openai-api-key`, which makes every spawned agent use
/// GPT-5.5 on the OpenAI API key route regardless of the coordinator's model.
///
/// Returns `None` for models without such a prefix, or for prefixes that carry
/// no API-vs-OAuth decision (bare provider aliases, OpenRouter, Copilot, ...).
/// Those keep their prefixed model and route correctly via the existing
/// session-restore path.
pub(super) fn explicit_route_for_configured_model(model: &str) -> Option<SwarmSpawnSelection> {
    let (_, prefix, bare) = crate::provider::explicit_model_provider_prefix(model)?;
    let bare = bare.trim();
    if bare.is_empty() {
        return None;
    }
    // Only the dual-auth (Anthropic/OpenAI OAuth-vs-API) prefixes carry an
    // explicit credential decision worth pinning. The canonical parser maps the
    // prefix to its stable route id, which `ModelRouteApiMethod::parse` round-
    // trips back to the exact auth method when the spawned session is restored.
    let route_id = jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(prefix)?
        .route_api_method();
    Some(SwarmSpawnSelection {
        inherited: false,
        gateway_binding: None,
        model: Some(bare.to_string()),
        provider_key: Some(route_id.to_string()),
        route_api_method: Some(route_id.to_string()),
        allow_account_failover: false,
    })
}

/// True when a model string is one of the "inherit the coordinator" sentinels.
/// Selection for a concrete model string (optionally route-prefixed like
/// `openai-api:gpt-5.5`), reconciled against the coordinator's identity.
pub(super) fn selection_for_concrete_model(
    model: String,
    coordinator: &CoordinatorSpawnIdentity,
) -> SwarmSpawnSelection {
    // A model may pin an explicit provider + auth route via a prefix
    // (e.g. "openai-api:gpt-5.5"). Honor it directly so spawned agents do
    // NOT inherit the coordinator's model/auth and instead use the
    // requested model on the requested API route.
    if let Some(selection) = explicit_route_for_configured_model(&model) {
        return selection;
    }

    // Only the explicit choice is a selector. Store the gateway and the
    // complete runtime ID separately, just as a live provider reports them.
    if let Some((name, id)) = model.split_once(':')
        && let Some(profile) = crate::config::config().providers.get(name)
        && let Some(binding) = crate::provider_catalog::configured_gateway_binding(profile)
    {
        return SwarmSpawnSelection {
            gateway_binding: Some(binding),
            provider_key: Some(name.to_owned()),
            model: Some(id.to_owned()),
            ..Default::default()
        };
    }

    // A concrete model only inherits the coordinator's provider_key/route
    // when it targets the same model; otherwise the route would point at
    // the wrong provider/auth mode.
    if coordinator.model.as_deref() == Some(model.as_str()) {
        inherit_coordinator_selection(coordinator)
    } else {
        SwarmSpawnSelection {
            inherited: false,
            gateway_binding: None,
            provider_key: provider_key_for_spawn_model(Some(&model), None),
            model: Some(model),
            route_api_method: None,
            allow_account_failover: false,
        }
    }
}

pub(super) async fn session_swarm_model(
    req_session_id: &str,
    sessions: &SessionAgents,
    global: Option<String>,
) -> Option<String> {
    let agent = sessions.read().await.get(req_session_id).cloned();
    if let Some(agent) = agent
        && let Ok(guard) = agent.try_lock()
    {
        return guard
            .session_for_split()
            .effective_agent_model("swarm", global);
    }
    crate::server::run_blocking_io(|| Session::load_startup_stub(req_session_id))
        .map(|session| session.effective_agent_model("swarm", global.clone()))
        .unwrap_or(global)
}

pub(super) fn resolve_swarm_spawn_selection(
    requested_model: Option<String>,
    configured_swarm_model: Option<String>,
    coordinator: &CoordinatorSpawnIdentity,
) -> SwarmSpawnSelection {
    // An explicit per-worker choice overrides the configured default. The
    // inheritance sentinels bypass even a concrete configured model.
    if let Some(model) = requested_model
        .map(|model| model.trim().to_string())
        .filter(|model| !model.is_empty())
    {
        return if is_inherit_sentinel(&model) {
            inherit_coordinator_selection(coordinator)
        } else {
            selection_for_concrete_model(model, coordinator)
        };
    }
    // Treat empty strings and the explicit "inherit"/"coordinator" sentinels as
    // "no override": spawned swarm agents should inherit the coordinator's model
    // unless `agents.swarm_model` is deliberately set to a concrete model. This
    // avoids the surprising case where a stale `swarm_model` config pins every
    // spawned agent to an unrelated model/provider.
    let configured_swarm_model = configured_swarm_model
        .map(|model| model.trim().to_string())
        .filter(|model| !model.trim().is_empty() && !is_inherit_sentinel(model));

    match configured_swarm_model {
        Some(model) => selection_for_concrete_model(model, coordinator),
        None => inherit_coordinator_selection(coordinator),
    }
}
