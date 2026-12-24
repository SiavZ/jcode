// Purpose: Rank eligible alternatives, check relay identity and revalidate consent when applying a provider switch.
// Invariants: Exclude attempted billing identities, honor window policy and publish rollback and model events only after a valid switch.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/provider_control/routes/source.rs
// ├── crates/jcode-app-core/src/server/turn_failover/retry.rs
// ├── crates/jcode-app-core/src/server/turn_failover/retry_tests.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests.rs
// ├── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_turn_runner.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/gateway_consent_tests.rs
// ├── crates/jcode-app-core/src/server/provider_control/routes.rs
// ├── crates/jcode-app-core/src/server/turn_failover/retry.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests.rs
// └── crates/jcode-app-core/src/server/turn_failover_instance_tests.rs
//! Server-side account router for clients that cannot run the TUI's
//! client-side countdown (Jcode Desktop and SDK clients via the harness API).
//!
//! The TUI catches a usage/rate-limit failure, picks the next pool-approved
//! route with the shared ranking, and resends after a cancellable countdown.
//! API clients only ever saw the raw error card. When a client opts in with
//! `supports_server_failover`, the server performs the same switch itself and
//! re-runs the failed turn on the new route, without duplicating the user
//! message. The same pool rules apply: the source must be in the auto-switch
//! pool, the target must be pool-approved, and `cross_provider_failover` must
//! be in countdown (automatic) mode.

use crate::agent::Agent;
use crate::protocol::ServerEvent;
use crate::provider::RouteSelection;
use jcode_provider_core::{
    FailoverDecision, ResolvedCredential, route_pool_key, route_pool_key_for_provider,
};
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc};

/// Distinct accounts to try after the first failure before giving up.
const MAX_SERVER_FAILOVERS: usize = 3;

/// Whether `error` is the kind of failure the account router should handle.
pub(super) fn error_wants_failover(error: &str) -> bool {
    if crate::network_retry::hosted_turn_stop(error).is_some()
        || crate::network_retry::is_cyber_policy_error(error)
    {
        return false;
    }
    if crate::provider::parse_failover_prompt_message(error).is_some()
        || jcode_provider_core::classify_account_usage_limit(error).is_some()
    {
        return true;
    }
    matches!(
        jcode_provider_core::classify_failover_error_message(error),
        FailoverDecision::RetryAndMarkUnavailable
    )
}

/// One planned switch: how to apply it and how to describe it.
pub(super) struct FailoverTarget {
    pub selection: Option<RouteSelection>,
    pub spec: String,
    pub label: String,
}

fn describe_route(route: &crate::provider::ModelRoute) -> String {
    let method = crate::provider::ModelRouteApiMethod::parse(&route.api_method).display_label();
    format!("{} via {} ({})", route.model, method, route.provider)
}

/// A daemon countdown must not undo a same-provider pin enforced by the
/// vault. Cross-provider offers still require their own separate consent.
pub(super) fn relay_target_allowed(agent: &Agent, spec: &str) -> bool {
    let provider = agent.provider_handle();
    if provider.name() != "serverless" {
        return true;
    }
    let family = |method: &str| {
        let prefix = method.split(['@', ':']).next()?;
        jcode_provider_core::AuthRoute::parse(prefix).map(|route| route.provider)
    };
    let Some(method) = agent.session_route_api_method() else {
        return false;
    };
    let (Some(source), Some(target)) = (family(&method), family(spec)) else {
        return false;
    };
    if target != source {
        return true;
    }
    // Never rotate back to the same billing identity, even if a stale
    // catalog or an older client presents it under another display label.
    if let Some(current) = route_pool_key(&method)
        && target_pool_key(spec, None).as_ref() == Some(&current)
    {
        return false;
    }
    // Legacy configured defaults specified OAuth but not a particular login.
    // Allow an approved sibling, not a change to metered credentials. An
    // explicitly named account still requires its own automatic policy.
    let unnamed_subscription = matches!(method.as_str(), "openai-oauth" | "claude-oauth")
        && provider.oauth_account_label().is_none()
        && spec
            .split_once(':')
            .is_some_and(|(target, _)| jcode_provider_core::oauth_account_label(target).is_some());
    (provider.automatic_account_failover() || unnamed_subscription)
        && crate::config::Config::load()
            .provider
            .same_provider_account_failover
}

fn automatic_target_allowed(agent: &Agent, spec: &str) -> bool {
    relay_target_allowed(agent, spec)
        && crate::provider::MultiProvider::is_failover_route_pool_approved(spec)
}

pub(super) fn automatic_switch_denial(agent: &Agent, spec: &str) -> Option<&'static str> {
    jcode_provider_core::AutomaticFailoverEligibility {
        automatic_consent: crate::config::Config::load()
            .provider
            .cross_provider_failover
            == crate::config::CrossProviderFailoverMode::Countdown,
        source_pool_member: super::provider_control::automatic_failover_source_is_pool_member(
            agent,
        ),
        target_pool_approved: automatic_target_allowed(agent, spec),
    }
    .denial_reason()
}

/// Match the billing identity checked by the source consent gate. Native
/// sessions can start without a route, but a relay's unnamed default must
/// never be inferred from this machine's active login.
fn failover_source_key(agent: &Agent, method: &str) -> Option<String> {
    let provider = agent.provider_handle();
    let name = provider.name().to_ascii_lowercase();
    let route_key = route_pool_key_for_provider(method, &agent.provider_name());
    match (name.as_str(), provider.active_resolved_credential()) {
        // A native model switch can leave an old session method behind.
        // The live credential, not the saved method, backs this request.
        ("openai", Some(ResolvedCredential::ApiKey)) => Some("openai-api".into()),
        ("claude" | "anthropic", Some(ResolvedCredential::ApiKey)) => Some("anthropic-api".into()),
        _ if route_key.is_some() => route_key,
        ("openai", Some(ResolvedCredential::Oauth)) => provider
            .oauth_account_label()
            .or_else(crate::auth::codex::active_account_label)
            .map(|label| format!("openai:{label}")),
        ("claude" | "anthropic", Some(ResolvedCredential::Oauth)) => provider
            .oauth_account_label()
            .or_else(crate::auth::claude::active_account_label)
            .map(|label| format!("claude:{label}")),
        ("serverless", _) => {
            let family = jcode_provider_core::AuthRoute::parse(method)?
                .provider
                .bare_model_prefix();
            Some(format!("{family}:{}", provider.oauth_account_label()?))
        }
        _ => Some(name),
    }
}

/// A catalog selection retains provider-specific methods (e.g. Antigravity
/// ACP and compatible profiles). An off-catalog prompt only has its spec.
fn target_pool_key(spec: &str, selection: Option<&RouteSelection>) -> Option<String> {
    selection
        .and_then(|route| match route.runtime_key {
            // Legacy catalog methods such as `api-key` and `openai-key`
            // resolve to the same metered keys as today's routed specs.
            jcode_provider_core::RuntimeKey::AnthropicApiKey
            | jcode_provider_core::RuntimeKey::OpenAIApiKey => {
                route_pool_key(&route.runtime_key.stable_id())
            }
            _ => route_pool_key_for_provider(&route.api_method, &route.provider_label),
        })
        .or_else(|| route_pool_key(spec.split_once(':')?.0))
}

/// Remember the failed account and pick the next pool-approved route, or
/// `None` when automatic switching is disabled or nothing eligible remains.
pub(super) fn pick_failover_target(
    agent: &Agent,
    error: &str,
    attempted_accounts: &mut HashSet<String>,
) -> Option<FailoverTarget> {
    if crate::config::Config::load()
        .provider
        .cross_provider_failover
        != crate::config::CrossProviderFailoverMode::Countdown
    {
        return None;
    }
    if !error_wants_failover(error) {
        return None;
    }
    let routes = agent.model_routes();
    // `MultiProvider` names the runtime "Claude Code"; the runtime itself "claude-code".
    if matches!(
        agent.provider_handle().name(),
        "Claude Code" | "claude-code"
    ) {
        return pick_claude_code_instance(agent, &routes, error);
    }
    if !super::provider_control::automatic_failover_source_is_pool_member(agent) {
        return None;
    }
    let current_api_method = agent.session_route_api_method().unwrap_or_default();
    attempted_accounts.extend(failover_source_key(agent, &current_api_method));
    // The window's same-provider policy, re-read on every decision so a
    // toggle made while a turn was failing still applies.
    let eligible = |spec: &str, selection: Option<&RouteSelection>| {
        window_allows_failover_to(agent, spec)
            && target_pool_key(spec, selection).is_none_or(|key| !attempted_accounts.contains(&key))
            && automatic_target_allowed(agent, spec)
    };
    let route_for_spec = |spec: &str| {
        routes
            .iter()
            .filter(|route| route.available)
            .find(|route| RouteSelection::from_model_route(route).routed_model_spec() == spec)
    };

    // A provider prompt can name an account tried earlier in this turn,
    // even if that exact model is absent from the catalog. Fall through to
    // shared ranking in that case rather than dropping a fresh backup.
    if let Some(prompt) = crate::provider::parse_failover_prompt_message(error)
        && let Some(spec) = prompt.target_route.as_deref()
    {
        let route = route_for_spec(spec);
        let selection = route.map(RouteSelection::from_model_route);
        if eligible(spec, selection.as_ref()) {
            return Some(FailoverTarget {
                selection,
                spec: spec.to_string(),
                label: route.map(describe_route).unwrap_or(prompt.to_label),
            });
        }
    }

    // Otherwise use the same shared ranking the TUI uses.
    let pool = crate::auth::account_pool::AccountPool::load();
    let ranked = jcode_provider_core::rank_fallback_routes(
        &routes,
        &agent.provider_model(),
        &agent.provider_name(),
        &current_api_method,
        crate::provider::FallbackPickOptions {
            credential_failure: true,
        },
        &pool.ordered_members(),
    );
    ranked.into_iter().find_map(|index| {
        let route = &routes[index];
        let selection = RouteSelection::from_model_route(route);
        let spec = selection.routed_model_spec();
        eligible(&spec, Some(&selection)).then(|| FailoverTarget {
            spec,
            selection: Some(selection),
            label: describe_route(route),
        })
    })
}

/// Both the client countdown and the daemon must recheck consent at dispatch.
/// An automatically chosen login is not a manual `/model` account pin.
pub(super) fn apply_automatic_switch(
    agent: &mut Agent,
    spec: &str,
    selection: Option<&RouteSelection>,
) -> anyhow::Result<()> {
    if let Some(reason) = automatic_switch_denial(agent, spec) {
        anyhow::bail!("Auto-switch canceled: {reason}.");
    }
    if agent.provider_handle().name() == "serverless"
        && let Some((method, _)) = spec.split_once(':')
        && jcode_provider_core::oauth_account_label(method).is_some()
    {
        return agent.set_inherited_model(spec, Some(method));
    }
    match selection {
        Some(selection) => agent.set_route_selection(selection),
        None => agent.set_model(spec),
    }
}

/// Claude Code accounts are CLI instances: retry the same model on the next
/// ready instance in the pool.
fn pick_claude_code_instance(
    agent: &Agent,
    routes: &[crate::provider::ModelRoute],
    error: &str,
) -> Option<FailoverTarget> {
    let current = agent
        .provider_handle()
        .resolved_account_label(crate::provider::AccountProviderKind::ClaudeCode)?;
    let model = agent.provider_model();
    let default = crate::auth::claude_code::default_instance_id();
    crate::provider::claude_code_failover_instances(&current, error, agent.account_failover())
        .into_iter()
        .find_map(|id| {
            let method =
                jcode_provider_core::claude_code_api_method((id != default).then_some(&*id));
            routes
                .iter()
                .find(|route| route.available && route.model == model && route.api_method == method)
                .map(|route| (route, id))
        })
        .map(|(route, id)| {
            let mut selection = RouteSelection::from_model_route(route);
            // Capture the configured default's identity across countdown-time configuration changes.
            selection.runtime_key =
                jcode_provider_core::RuntimeKey::ClaudeCode { instance: Some(id) };
            FailoverTarget {
                spec: selection.routed_model_spec(),
                selection: Some(selection),
                label: describe_route(route),
            }
        })
}

/// Whether this window's same-provider account policy allows an automatic
/// switch to `spec`. Manual `/model` and account choices never ask.
pub(super) fn window_allows_failover_to(agent: &Agent, spec: &str) -> bool {
    crate::provider::window_allows_automatic_switch(
        &agent.provider_name(),
        spec,
        agent.account_failover(),
    )
}

/// Apply `target` to the agent and tell every attached client. `attempt`
/// counts this turn's switches from 1.
pub(super) fn apply_failover_target(
    agent: &mut Agent,
    target: &FailoverTarget,
    attempt: usize,
    event_tx: &mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        window_allows_failover_to(agent, &target.spec),
        "Same-provider account failover is disabled for this window"
    );
    // Selection and application can be separated by other work. A user may
    // withdraw consent, exclude an account or remove its login in between.
    let claude_code_target = matches!(
        agent.provider_handle().name(),
        "Claude Code" | "claude-code"
    )
    .then(|| {
        let selection = target.selection.as_ref()?;
        let jcode_provider_core::RuntimeKey::ClaudeCode { instance } = &selection.runtime_key
        else {
            return None;
        };
        let default = crate::auth::claude_code::default_instance_id();
        let target_id = instance.as_deref().unwrap_or(&default);
        let current = agent
            .provider_handle()
            .resolved_account_label(crate::provider::AccountProviderKind::ClaudeCode)?;
        let eligible =
            crate::provider::claude_code_failover_instances(&current, "", agent.account_failover())
                .iter()
                .any(|id| id == target_id);
        let advertised = agent.model_routes().iter().any(|route| {
            let route_selection = RouteSelection::from_model_route(route);
            matches!(&route_selection.runtime_key,
                    jcode_provider_core::RuntimeKey::ClaudeCode { instance }
                    if instance.as_deref().unwrap_or(&default) == target_id)
                && route.available
                && route.model == agent.provider_model()
                && route.model == selection.model
                && route.api_method == selection.api_method
        });
        Some(eligible && advertised && target.spec == selection.routed_model_spec())
    });
    match claude_code_target {
        // Claude Code accounts are CLI instances, not pool routes.
        Some(eligible) => {
            let eligible = eligible.unwrap_or(false);
            if let Some(reason) = (jcode_provider_core::AutomaticFailoverEligibility {
                automatic_consent: crate::config::Config::load()
                    .provider
                    .cross_provider_failover
                    == crate::config::CrossProviderFailoverMode::Countdown,
                source_pool_member: eligible,
                target_pool_approved: eligible,
            })
            .denial_reason()
            {
                anyhow::bail!("Auto-switch canceled: {reason}.");
            }
            match target.selection.as_ref() {
                Some(selection) => agent.fail_over_to_route(selection)?,
                None => agent.set_model(&target.spec)?,
            }
        }
        None => apply_automatic_switch(agent, &target.spec, target.selection.as_ref())?,
    }
    agent.reset_provider_session();
    // The new account re-streams the whole reply: clients drop what the
    // failed attempt already showed, as on a network retry.
    if let Err(error) = event_tx.send(ServerEvent::RetryRollback {
        attempt: attempt as u32,
        max: MAX_SERVER_FAILOVERS as u32,
    }) {
        crate::logging::debug(&format!(
            "Client disconnected before failover rollback delivery: {error}"
        ));
    }
    crate::telemetry::record_model_switch();
    crate::logging::event_info(
        "server_account_failover",
        vec![
            ("target", target.spec.clone()),
            ("model", agent.provider_model()),
            ("provider", agent.provider_name()),
        ],
    );
    let _ = event_tx.send(ServerEvent::ModelChanged {
        route_selection: None,
        id: 0,
        model: agent.provider_model(),
        provider_name: Some(agent.provider_name()),
        context_window: Some(agent.provider_context_window() as u64),
        error: None,
        resolved_credential: agent.active_resolved_credential(),
        provider_oauth_email: super::provider_oauth_email(agent.provider_handle().as_ref()),
        provider_oauth_account_label: agent.provider_handle().serving_oauth_account_label(),
        reasoning_effort: agent.provider_reasoning_effort(),
    });
    let _ = event_tx.send(ServerEvent::ConnectionPhase {
        phase: format!("retrying on {}", target.label),
    });
    Ok(())
}

#[path = "turn_failover_helpers_01.rs"]
mod execution;
mod retry;
#[cfg(test)]
pub(super) use execution::{
    process_locked_message_with_server_failover, process_message_with_server_failover,
    process_server_initiated_message,
};
pub(super) use execution::{
    process_reserved_locked_context_with_server_failover,
    process_reserved_locked_message_with_server_failover,
    process_reserved_message_with_server_failover,
};
pub(super) use retry::{retry_turn_with_server_failover, wait_until_follow_up_can_move};

#[cfg(test)]
mod retry_tests;

#[cfg(test)]
mod tests;
