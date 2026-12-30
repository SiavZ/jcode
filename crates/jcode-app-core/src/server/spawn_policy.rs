// Purpose: Resolve spawn defaults, provider keys, inherited identity and the worker working directory.
// Invariants: Carry account failover with the chosen route. Prefer explicit directories and never wait for the coordinator lock.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-provider-core/src/selection/identity.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/comm_session_effort_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/selection.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/visible.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/headless/worker_model.rs
// ├── crates/jcode-app-core/src/server/spawn_model_selection.rs
// └── crates/jcode-app-core/src/server/swarm/inline.rs
use super::*;

pub(super) fn provider_key_for_spawn_model(
    model: Option<&str>,
    provider_key_override: Option<&str>,
) -> Option<String> {
    if let Some(provider_key) = provider_key_override
        .map(str::trim)
        .filter(|provider_key| !provider_key.is_empty())
    {
        return Some(provider_key.to_string());
    }

    let model = model?.trim();
    if model.is_empty() {
        return None;
    }

    if let Some((prefix, _rest)) = model.split_once(':') {
        let prefix = prefix.trim();
        if crate::provider::provider_from_model_key(prefix).is_some()
            || crate::provider_catalog::resolve_openai_compatible_profile_selection(prefix)
                .is_some()
            || crate::config::config().providers.contains_key(prefix)
        {
            return Some(prefix.to_string());
        }
    }

    crate::provider::provider_for_model(model).map(str::to_string)
}

/// The model/auth identity a spawned swarm agent should inherit from its
/// coordinator. Resolved with a persisted-session fallback so it stays correct
/// even when the coordinator agent is mid-turn (its mutex held), which is the
/// common case because spawns are issued from inside the coordinator's turn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct CoordinatorSpawnIdentity {
    pub effort: Option<String>,
    pub model: Option<String>,
    pub provider_key: Option<String>,
    pub route_api_method: Option<String>,
    pub gateway_binding: Option<String>,
    pub allow_account_failover: bool,
    pub is_canary: bool,
    /// Account pins and failover toggle the worker inherits.
    pub accounts: crate::session_accounts::AccountInheritance,
}

/// The resolved model + auth route a spawned swarm agent should be created
/// with, after reconciling `agents.swarm_model` config against the
/// coordinator's identity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::server) struct SwarmSpawnSelection {
    /// An inherited provider is authoritative. A bare override can have only
    /// a provider hint inferred from the model name.
    pub inherited: bool,
    pub model: Option<String>,
    pub provider_key: Option<String>,
    pub route_api_method: Option<String>,
    pub gateway_binding: Option<String>,
    pub allow_account_failover: bool,
}

impl SwarmSpawnSelection {
    fn check_binding(&self, binding: Option<&str>) -> anyhow::Result<()> {
        anyhow::ensure!(
            binding.is_some() && binding == self.gateway_binding.as_deref(),
            "Cannot verify the inherited gateway transport and endpoint. Select the intended route explicitly."
        );
        Ok(())
    }

    /// Check a known profile before switching, including when a malformed
    /// replacement address would otherwise appear in the switch error.
    pub(in crate::server) fn preflight_gateway(&self) -> anyhow::Result<()> {
        if (self.inherited || self.gateway_binding.is_some())
            && let Some(key) = self.provider_key.as_deref()
        {
            let name = key.strip_prefix("openai-compatible:").unwrap_or(key);
            if let Some(profile) = crate::config::config().providers.get(name) {
                let binding = crate::provider_catalog::configured_gateway_binding(profile);
                self.check_binding(binding.as_deref())?;
            }
        }
        Ok(())
    }

    /// Both the profile name and model can survive a gateway move. Require
    /// proof from the selected runtime before the child can accept input.
    pub(in crate::server) fn verify_gateway(
        &mut self,
        worker: &dyn crate::provider::Provider,
    ) -> anyhow::Result<()> {
        let binding = worker.gateway_binding();
        if self.gateway_binding.is_some() || self.inherited && worker.config_profile().is_some() {
            self.check_binding(binding.as_deref())?;
        }
        self.gateway_binding = binding;
        Ok(())
    }

    pub(in crate::server) fn apply_to(self, session: &mut Session) {
        session.model = self.model;
        session.provider_key = self.provider_key;
        session.route_api_method = self.route_api_method;
        session.gateway_binding = self.gateway_binding;
        session.allow_account_failover = self.allow_account_failover;
    }
}

pub(in crate::server) fn resolve_swarm_spawn_effort(
    requested_effort: Option<&str>,
    configured_swarm_effort: Option<&str>,
    parent: Option<&str>,
) -> Option<String> {
    let clean = |effort: Option<&str>| {
        effort
            .map(str::trim)
            .filter(|effort| !effort.is_empty())
            .map(str::to_string)
    };
    clean(requested_effort)
        .or_else(|| clean(configured_swarm_effort))
        .or_else(|| {
            clean(parent).map(|effort| {
                // Inherit the effective level, not the coordinator's swarm mode.
                jcode_base::prompt::swarm_root_reasoning_effort(&effort)
                    .map(str::to_owned)
                    .unwrap_or(effort)
            })
        })
        .or_else(|| Some(DEFAULT_SWARM_WORKER_EFFORT.to_string()))
}

/// Reasoning effort for spawned swarm workers without an override or parent effort.
pub(in crate::server) const DEFAULT_SWARM_WORKER_EFFORT: &str = "low";

/// Spawn mode for one swarm spawn. An explicit per-call mode wins, except
/// `auto`: a model passing `auto` expresses no preference, so the user's
/// configured `agents.swarm_spawn_mode` (inline by default) decides. Without
/// this, `auto` tried a visible window first and, from terminals jcode cannot
/// target (VS Code, Cursor), opened a separate terminal app instead of the
/// inline gallery the user configured. Configuring `auto` still works.
pub(in crate::server) fn resolve_swarm_spawn_mode(
    requested: Option<SwarmSpawnMode>,
    configured: SwarmSpawnMode,
) -> SwarmSpawnMode {
    match requested {
        Some(SwarmSpawnMode::Auto) | None => configured,
        Some(mode) => mode,
    }
}

pub(in crate::server) fn is_inherit_sentinel(model: &str) -> bool {
    let trimmed = model.trim();
    trimmed.eq_ignore_ascii_case("inherit") || trimmed.eq_ignore_ascii_case("coordinator")
}

/// Selection that inherits the coordinator's model, provider key, and route.
pub(super) fn inherit_coordinator_selection(
    coordinator: &CoordinatorSpawnIdentity,
) -> SwarmSpawnSelection {
    let mut key = coordinator.provider_key.clone();
    let mut method = coordinator.route_api_method.clone();
    let cli = |key: &str| key == "claude-code" || key.starts_with("claude-code:");
    // Old snapshots keep the original route across manual pin changes.
    // The effective pin (including an unpin) owns the account.
    if key.as_deref().is_some_and(cli) || key.is_none() && method.as_deref().is_some_and(cli) {
        let pin = coordinator.accounts.pins.get("claude-code");
        let route = jcode_provider_core::claude_code_api_method(pin.map(|p| p.label.as_str()));
        key = Some(route.clone());
        method = Some(route);
    } else if method.as_deref().is_some_and(cli) && key.as_deref() != Some("serverless") {
        method = None;
    }
    SwarmSpawnSelection {
        inherited: coordinator.model.is_some(),
        model: coordinator.model.clone(),
        provider_key: key
            .or_else(|| provider_key_for_spawn_model(coordinator.model.as_deref(), None)),
        route_api_method: method,
        gateway_binding: coordinator.gateway_binding.clone(),
        allow_account_failover: coordinator.allow_account_failover,
    }
}

pub(super) async fn resolve_spawn_working_dir(
    requested_working_dir: Option<String>,
    req_session_id: &str,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Option<String> {
    if requested_working_dir
        .as_deref()
        .is_some_and(|dir| !dir.trim().is_empty())
    {
        return requested_working_dir;
    }

    if let Some(agent_dir) = {
        let agent_sessions = sessions.read().await;
        agent_sessions
            .get(req_session_id)
            .and_then(|agent| match agent.try_lock() {
                Ok(agent_guard) => agent_guard.working_dir().map(str::to_string),
                // A busy agent falls back to its swarm member record below.
                Err(_) => None,
            })
    } && !agent_dir.trim().is_empty()
    {
        return Some(agent_dir);
    }

    swarm_members
        .read()
        .await
        .get(req_session_id)
        .and_then(|member| member.working_dir.as_ref())
        .map(|dir| dir.display().to_string())
        .filter(|dir| !dir.trim().is_empty())
}
