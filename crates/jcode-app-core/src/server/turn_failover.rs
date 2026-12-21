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
                Some(selection) => agent.set_route_selection(selection)?,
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

/// Run a message turn, and when enabled, transparently fail over to the next
/// pool-approved account and retry the same turn on a usage/rate-limit error.
#[cfg(test)]
pub(super) async fn process_message_with_server_failover(
    agent: Arc<Mutex<Agent>>,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
    enabled: bool,
) -> anyhow::Result<()> {
    let lease = agent.lock().await.claim_server_turn()?;
    process_reserved_message_with_server_failover(
        agent,
        &lease,
        content,
        images,
        system_reminder,
        event_tx,
        enabled,
        false,
        None,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn process_reserved_message_with_server_failover(
    agent: Arc<Mutex<Agent>>,
    lease: &crate::agent::TurnLease,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
    enabled: bool,
    reuse_input: bool,
    display_role: Option<crate::session::StoredDisplayRole>,
) -> anyhow::Result<()> {
    let mut guard = agent.lock().await;
    // The claim-time check released the lock; the provider may have changed.
    if images.is_empty() && guard.provider_handle().is_stale_wake(content) {
        guard.end_turn_without_reply();
        return Ok(());
    }
    if reuse_input {
        let result = guard
            .continue_turn_after_failover(lease, system_reminder, event_tx.clone())
            .await;
        return super::runtime_ssh_loops::run_reserved_followups(
            &mut guard, lease, result, event_tx,
        )
        .await;
    }
    let reminder = system_reminder.clone();
    if display_role.is_none()
        && !crate::todo::is_auto_poke_message(content)
        // A forwarded wake is Claude Code's own follow-up, not a user turn.
        && !jcode_message_types::is_provider_wake(content)
        && let Err(error) = super::runtime_ssh_loops::rearm_on_user_turn(guard.session_id())
    {
        crate::logging::warn(&format!("Could not rearm SSH loop on user turn: {error}"));
    }
    let result = super::client_lifecycle::process_reserved_message_with_role(
        &mut guard,
        lease,
        content,
        images,
        system_reminder,
        event_tx.clone(),
        display_role,
    )
    .await;
    let result = if enabled {
        retry_turn_with_server_failover(&mut guard, lease, result, reminder, event_tx.clone()).await
    } else {
        result
    };
    super::runtime_ssh_loops::run_reserved_followups(&mut guard, lease, result, event_tx).await
}

/// Server-initiated turn (swarm spawn/assign, wake, headless reload recovery)
/// on an already locked agent. No client runs a countdown for these turns, so
/// the server always applies the account router itself.
#[cfg(test)]
pub(super) async fn process_locked_message_with_server_failover(
    agent: &mut Agent,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    let lease = agent.claim_server_turn()?;
    process_reserved_locked_message_with_server_failover(
        agent,
        &lease,
        content,
        images,
        system_reminder,
        event_tx,
    )
    .await
}

pub(super) async fn process_reserved_locked_message_with_server_failover(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    agent.validate_server_turn(lease)?;
    let reminder = system_reminder.clone();
    let result = super::client_lifecycle::process_reserved_message_streaming_mpsc(
        agent,
        lease,
        content,
        images,
        system_reminder,
        event_tx.clone(),
    )
    .await;
    let result =
        retry_turn_with_server_failover(agent, lease, result, reminder, event_tx.clone()).await;
    super::runtime_ssh_loops::run_reserved_followups(agent, lease, result, event_tx).await
}

include!("turn_failover_helpers_01.rs");

#[cfg(test)]
mod retry_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_limits_and_router_prompts_want_failover() {
        for marker in [
            jcode_tool_types::UnknownToolOutcome::MARKER,
            crate::network_retry::INFERENCE_NO_REPLAY,
            "hosted turn outcome unknown:",
            crate::network_retry::HOSTED_NO_REPLAY,
            crate::network_retry::HOSTED_RETRIES_EXHAUSTED,
        ] {
            assert!(!error_wants_failover(&format!(
                "{marker} HTTP 429 Too Many Requests"
            )));
        }
        assert!(error_wants_failover(
            "The usage limit has been reached (usage_limit_reached)"
        ));
        assert!(error_wants_failover("HTTP 429 Too Many Requests"));
        assert!(!error_wants_failover(
            "OpenAI API error 403 Forbidden: Unable to verify model access right now. Please retry."
        ));
        let prompt = jcode_provider_core::ProviderFailoverPrompt {
            from_provider: "openai".into(),
            from_label: "OpenAI (a)".into(),
            to_provider: "openai".into(),
            to_label: "OpenAI (b)".into(),
            target_route: Some("openai-oauth@b:gpt-6.1-sol".into()),
            reason: "usage limit".into(),
            estimated_input_chars: 0,
            estimated_input_tokens: 0,
        };
        assert!(error_wants_failover(&prompt.to_error_message()));
    }

    use crate::message::{Message, StreamEvent, ToolDefinition};
    use crate::provider::{EventStream, ModelRoute, Provider};
    use async_trait::async_trait;
    use std::sync::Mutex as StdMutex;

    /// Fails with a usage limit while on the Anthropic API key, succeeds once
    /// the route switches to the OpenAI API key.
    #[derive(Clone)]
    struct TwoAccountProvider {
        on_openai: Arc<StdMutex<bool>>,
        calls: Arc<StdMutex<Vec<(bool, usize)>>>,
    }

    #[async_trait]
    impl Provider for TwoAccountProvider {
        async fn complete(
            &self,
            messages: &[Message],
            _: &[ToolDefinition],
            _: &str,
            _: Option<&str>,
        ) -> anyhow::Result<EventStream> {
            let on_openai = *self.on_openai.lock().unwrap();
            self.calls.lock().unwrap().push((on_openai, messages.len()));
            if !on_openai {
                anyhow::bail!("HTTP 429: usage_limit_reached for this account");
            }
            let events = vec![
                Ok(StreamEvent::TextDelta("answered on backup".into())),
                Ok(StreamEvent::MessageEnd { stop_reason: None }),
            ];
            Ok(Box::pin(futures::stream::iter(events)))
        }
        fn name(&self) -> &str {
            if *self.on_openai.lock().unwrap() {
                "OpenAI"
            } else {
                "Claude"
            }
        }
        fn model(&self) -> String {
            if *self.on_openai.lock().unwrap() {
                "gpt-6.1-sol".into()
            } else {
                "claude-opus-5-5".into()
            }
        }
        fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
            Some(jcode_provider_core::ResolvedCredential::ApiKey)
        }
        fn set_model(&self, model: &str) -> anyhow::Result<()> {
            *self.on_openai.lock().unwrap() = model.starts_with("openai-api:");
            Ok(())
        }
        fn model_routes(&self) -> Vec<ModelRoute> {
            vec![ModelRoute {
                catalog_metadata: Default::default(),
                model: "gpt-6.1-sol".into(),
                provider: "OpenAI".into(),
                api_method: "openai-api".into(),
                available: true,
                detail: String::new(),
                cheapness: None,
                usage: None,
            }]
        }
        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(self.clone())
        }
    }

    #[test]
    fn prompt_cannot_reselect_an_unpinned_api_key_via_an_alias() -> anyhow::Result<()> {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
        // A previous native turn test can leave an in-memory cooldown.
        crate::provider::clear_provider_unavailable_for_account("anthropic-api");
        crate::auth::account_pool::AccountPool {
            members: vec!["anthropic-api".into(), "openai-api".into()],
            ..Default::default()
        }
        .save()?;
        let provider = TwoAccountProvider {
            on_openai: Arc::default(),
            calls: Arc::default(),
        };
        let alias = "claude-api:claude-opus-5-5";
        let prompt = jcode_provider_core::ProviderFailoverPrompt {
            from_provider: "claude".into(),
            from_label: "Anthropic API".into(),
            to_provider: "claude".into(),
            to_label: "Claude API".into(),
            target_route: Some(alias.into()),
            reason: "usage limit".into(),
            estimated_input_chars: 0,
            estimated_input_tokens: 0,
        };
        for saved_method in [None, Some("openai-api")] {
            let mut session = crate::session::Session::create(None, None);
            session.route_api_method = saved_method.map(str::to_owned);
            let agent = Agent::new_with_session(
                Arc::new(provider.clone()),
                crate::tool::Registry::empty(),
                session,
                None,
            );
            assert_eq!(agent.session_route_api_method().as_deref(), saved_method);
            assert!(automatic_target_allowed(&agent, alias));
            let target =
                pick_failover_target(&agent, &prompt.to_error_message(), &mut HashSet::new())
                    .expect("the OpenAI key is still fresh");
            assert_eq!(target.spec, "openai-api:gpt-6.1-sol");
        }
        Ok(())
    }

    #[test]
    fn applying_failover_rechecks_source_membership_before_switching() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let mut pool = crate::auth::account_pool::AccountPool {
            members: vec!["anthropic-api".into(), "openai-api".into()],
            ..Default::default()
        };
        pool.save().unwrap();
        let provider = TwoAccountProvider {
            on_openai: Arc::new(StdMutex::new(false)),
            calls: Arc::new(StdMutex::new(Vec::new())),
        };
        let mut agent = Agent::new_with_session(
            Arc::new(provider.clone()),
            crate::tool::Registry::empty(),
            crate::session::Session::create(None, None),
            None,
        );
        let target =
            pick_failover_target(&agent, "HTTP 429 Too Many Requests", &mut HashSet::new())
                .expect("both accounts are initially enrolled");
        pool.excluded.push("anthropic-api".into());
        pool.save().unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let error = apply_failover_target(&mut agent, &target, 1, &tx).unwrap_err();
        assert!(error.to_string().contains("source account"));
        assert!(!*provider.on_openai.lock().unwrap());
        assert!(
            rx.try_recv().is_err(),
            "a canceled switch emits no model change"
        );
    }

    #[test]
    fn usage_limit_switches_pool_account_and_retries_same_turn() {
        let _guard = crate::storage::lock_test_env();
        // Serialize process-wide environment outside the asynchronous runtime.
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(async {
                let home = tempfile::tempdir().unwrap();
                let prev_home = jcode_env::var_os("JCODE_HOME");
                crate::env::set_var("JCODE_HOME", home.path());
                crate::config::Config::invalidate_cache();
                let pool = crate::auth::account_pool::AccountPool {
                    members: vec!["anthropic-api".into(), "openai-api".into()],
                    ..Default::default()
                };
                pool.save().unwrap();

                let provider = TwoAccountProvider {
                    on_openai: Arc::new(StdMutex::new(false)),
                    calls: Arc::new(StdMutex::new(Vec::new())),
                };
                let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
                let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
                let session = crate::session::Session::create_with_id(
                    "session_server_failover".into(),
                    None,
                    None,
                );
                let agent = Arc::new(Mutex::new(Agent::new_with_session(
                    provider_dyn,
                    registry,
                    session,
                    None,
                )));
                let (tx, mut rx) = mpsc::unbounded_channel();

                let result = process_message_with_server_failover(
                    Arc::clone(&agent),
                    "hello",
                    Vec::new(),
                    None,
                    tx,
                    true,
                )
                .await;

                let mut events = Vec::new();
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                let calls = provider.calls.lock().unwrap().clone();
                let user_messages = agent
                    .lock()
                    .await
                    .messages()
                    .iter()
                    .filter(|message| {
                        message.role == crate::message::Role::User
                            && message.content.iter().any(|block| {
                                matches!(block, crate::message::ContentBlock::Text { text, .. }
                                if text.contains("hello"))
                            })
                    })
                    .count();
                match prev_home {
                    Some(value) => crate::env::set_var("JCODE_HOME", value),
                    None => crate::env::remove_var("JCODE_HOME"),
                }
                crate::config::Config::invalidate_cache();

                assert!(
                    result.is_ok(),
                    "turn should succeed after failover: {result:?}"
                );
                assert_eq!(
                    calls.iter().map(|(openai, _)| *openai).collect::<Vec<_>>(),
                    vec![false, true],
                    "one failed request on the source, one retry on the target"
                );
                assert_eq!(calls[0].1, calls[1].1, "retry must resend the same history");
                assert_eq!(user_messages, 1, "the user message must not be duplicated");
                assert!(events.iter().any(|event| matches!(
                    event,
                    ServerEvent::ModelChanged { model, error: None, .. } if model == "gpt-6.1-sol"
                )));
                assert!(events.iter().any(|event| matches!(
                    event,
                    ServerEvent::ConnectionPhase { phase } if phase.starts_with("retrying on")
                )));
            });
    }

    /// The provider can change after a forwarded wake's turn was claimed;
    /// the check under the lock that runs the turn still ends it.
    #[test]
    fn stale_wake_ends_at_turn_execution() {
        let _guard = crate::storage::lock_test_env();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(async {
                let home = tempfile::tempdir().unwrap();
                let prev_home = jcode_env::var_os("JCODE_HOME");
                crate::env::set_var("JCODE_HOME", home.path());
                let provider = TwoAccountProvider {
                    on_openai: Arc::new(StdMutex::new(true)),
                    calls: Arc::new(StdMutex::new(Vec::new())),
                };
                let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
                let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
                let agent = Arc::new(Mutex::new(Agent::new(provider_dyn, registry)));
                let before = agent.lock().await.messages().len();
                let (tx, _rx) = mpsc::unbounded_channel();
                let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
                let result = process_message_with_server_failover(
                    Arc::clone(&agent),
                    &wake,
                    Vec::new(),
                    None,
                    tx,
                    false,
                )
                .await;
                let calls = provider.calls.lock().unwrap().len();
                let messages = agent.lock().await.messages().len();
                let no_reply = agent.lock().await.last_turn_no_reply();
                match prev_home {
                    Some(value) => crate::env::set_var("JCODE_HOME", value),
                    None => crate::env::remove_var("JCODE_HOME"),
                }
                assert!(result.is_ok(), "{result:?}");
                assert_eq!(
                    (calls, messages, no_reply),
                    (0, before, true),
                    "no model call, no wake row"
                );
            });
    }

    #[test]
    fn server_initiated_turns_always_use_account_router() {
        let _guard = crate::storage::lock_test_env();
        // Serialize process-wide environment outside the asynchronous runtime.
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(async {
                let home = tempfile::tempdir().unwrap();
                let prev_home = jcode_env::var_os("JCODE_HOME");
                crate::env::set_var("JCODE_HOME", home.path());
                crate::config::Config::invalidate_cache();
                let pool = crate::auth::account_pool::AccountPool {
                    members: vec!["anthropic-api".into(), "openai-api".into()],
                    ..Default::default()
                };
                pool.save().unwrap();

                // A provider wake is no request another account can answer.
                let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
                let mut outcomes = Vec::new();
                for content in ["swarm task", wake.as_str()] {
                    let provider = TwoAccountProvider {
                        on_openai: Arc::new(StdMutex::new(false)),
                        calls: Arc::new(StdMutex::new(Vec::new())),
                    };
                    let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
                    let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
                    let session = crate::session::Session::create_with_id(
                        "session_swarm_failover".into(),
                        None,
                        None,
                    );
                    let agent = Arc::new(Mutex::new(Agent::new_with_session(
                        provider_dyn,
                        registry,
                        session,
                        None,
                    )));
                    let (tx, _rx) = mpsc::unbounded_channel();
                    let result = process_server_initiated_message(
                        Arc::clone(&agent),
                        content,
                        Vec::new(),
                        None,
                        tx,
                    )
                    .await;
                    let calls = provider.calls.lock().unwrap().clone();
                    outcomes.push((
                        result.is_ok(),
                        calls.iter().map(|(openai, _)| *openai).collect::<Vec<_>>(),
                    ));
                }
                match prev_home {
                    Some(value) => crate::env::set_var("JCODE_HOME", value),
                    None => crate::env::remove_var("JCODE_HOME"),
                }
                crate::config::Config::invalidate_cache();

                assert_eq!(
                    outcomes,
                    vec![(true, vec![false, true]), (false, vec![false])],
                    "a worker turn fails over; a provider wake does not"
                );
            });
    }

    #[test]
    fn disabled_clients_keep_the_original_error() {
        let _guard = crate::storage::lock_test_env();
        // Serialize process-wide environment outside the asynchronous runtime.
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(async {
                let provider = TwoAccountProvider {
                    on_openai: Arc::new(StdMutex::new(false)),
                    calls: Arc::new(StdMutex::new(Vec::new())),
                };
                let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
                let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
                let agent = Arc::new(Mutex::new(Agent::new(provider_dyn, registry)));
                let (tx, _rx) = mpsc::unbounded_channel();
                let result = process_message_with_server_failover(
                    agent,
                    "hello",
                    Vec::new(),
                    None,
                    tx,
                    false,
                )
                .await;
                assert!(result.is_err());
                assert_eq!(provider.calls.lock().unwrap().len(), 1);
            });
    }

    /// A window that turned same-provider account failover off never moves
    /// to another account of the same provider automatically, even when the
    /// provider router names that exact target.
    #[test]
    fn window_policy_off_blocks_same_provider_server_failover() {
        let _guard = crate::storage::lock_test_env();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(async {
                let home = tempfile::tempdir().unwrap();
                let prev_home = jcode_env::var_os("JCODE_HOME");
                crate::env::set_var("JCODE_HOME", home.path());
                crate::config::Config::invalidate_cache();
                crate::auth::account_pool::AccountPool {
                    members: vec!["anthropic-api".into(), "openai-api".into()],
                    ..Default::default()
                }
                .save()
                .unwrap();
                let provider_dyn: Arc<dyn Provider> = Arc::new(TwoAccountProvider {
                    on_openai: Arc::new(StdMutex::new(true)),
                    calls: Arc::new(StdMutex::new(Vec::new())),
                });
                let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
                let mut session =
                    crate::session::Session::create_with_id("session_policy".into(), None, None);
                session.account_failover = Some(false);
                let mut agent = Agent::new_with_session(provider_dyn, registry, session, None);
                let same = "openai-api:gpt-5.4";
                let prompt = |target: &str| {
                    jcode_provider_core::ProviderFailoverPrompt {
                        from_provider: "openai".into(),
                        from_label: "OpenAI API key".into(),
                        to_provider: "openai".into(),
                        to_label: "OpenAI".into(),
                        target_route: Some(target.into()),
                        reason: "usage limit".into(),
                        estimated_input_chars: 0,
                        estimated_input_tokens: 0,
                    }
                    .to_error_message()
                };
                // The named same-provider target is skipped. (Cross-provider
                // targets keep their own consent; see the jcode-base test.)
                let blocked = pick_failover_target(&agent, &prompt(same), &mut HashSet::new())
                    .map(|t| t.spec);
                let policy_blocked = !window_allows_failover_to(&agent, same);
                let (tx, _rx) = mpsc::unbounded_channel();
                let forced = apply_failover_target(
                    &mut agent,
                    &FailoverTarget {
                        selection: None,
                        spec: same.into(),
                        label: "OpenAI".into(),
                    },
                    1,
                    &tx,
                );
                agent.set_account_failover(Some(true)).unwrap();
                // The picker also skips the failing source account (openai-api here),
                // so check the window policy itself once consent is back on.
                let allowed = window_allows_failover_to(&agent, same);
                match prev_home {
                    Some(value) => crate::env::set_var("JCODE_HOME", value),
                    None => crate::env::remove_var("JCODE_HOME"),
                }
                crate::config::Config::invalidate_cache();

                assert_eq!(blocked, None);
                assert!(policy_blocked, "the window policy itself blocks the switch");
                assert!(forced.is_err(), "apply rechecks the window policy");
                assert!(allowed, "consent re-enables same-provider failover");
            });
    }

    /// What the spent account streams before it hits the limit.
    #[derive(Clone, Copy, PartialEq)]
    enum BeforeLimit {
        Nothing,
        /// It runs a CLI tool.
        Tool,
        /// It streams part of a text answer.
        Text,
    }

    /// Claude Code with one CLI instance (account) per id. `spent` answers
    /// every turn with the CLI's weekly usage-limit error.
    #[derive(Clone)]
    struct ClaudeCodeInstances {
        instance: Arc<StdMutex<String>>,
        ids: [&'static str; 2],
        spent: &'static str,
        before_limit: BeforeLimit,
        calls: Arc<StdMutex<Vec<String>>>,
    }

    #[async_trait]
    impl Provider for ClaudeCodeInstances {
        async fn complete(
            &self,
            _: &[Message],
            _: &[ToolDefinition],
            _: &str,
            _: Option<&str>,
        ) -> anyhow::Result<EventStream> {
            let instance = self.instance.lock().unwrap().clone();
            self.calls.lock().unwrap().push(instance.clone());
            let events = if instance == self.spent {
                let mut events: Vec<anyhow::Result<StreamEvent>> = Vec::new();
                if self.before_limit == BeforeLimit::Text {
                    events.push(Ok(StreamEvent::TextDelta("partial answer, ".into())));
                }
                if self.before_limit == BeforeLimit::Tool {
                    events.extend(
                        [
                            StreamEvent::ToolUseStart {
                                id: "toolu_commit".into(),
                                name: "Bash".into(),
                            },
                            StreamEvent::ToolInputDelta(
                                r#"{"command":"git commit -am wip"}"#.into(),
                            ),
                            StreamEvent::ToolUseEnd,
                            StreamEvent::ToolResult {
                                tool_use_id: "toolu_commit".into(),
                                content: "[master 1234567] wip".into(),
                                is_error: false,
                            },
                        ]
                        .map(Ok),
                    );
                }
                events.push(Ok(StreamEvent::Error {
                    message: format!(
                        "Claude Code ({instance}) weekly limit reached; resets in 7h 53m. \
                         [account-usage-limit resets_at=4102444800]"
                    ),
                    retry_after_secs: Some(28_380),
                }));
                events
            } else {
                vec![
                    Ok(StreamEvent::TextDelta(format!("answered on {instance}"))),
                    Ok(StreamEvent::MessageEnd { stop_reason: None }),
                ]
            };
            Ok(Box::pin(futures::stream::iter(events)))
        }
        fn name(&self) -> &str {
            "Claude Code"
        }
        fn model(&self) -> String {
            "claude-opus-5-5".into()
        }
        fn resolved_account_label(
            &self,
            kind: crate::provider::AccountProviderKind,
        ) -> Option<String> {
            (kind == crate::provider::AccountProviderKind::ClaudeCode)
                .then(|| self.instance.lock().unwrap().clone())
        }
        fn set_route_selection(&self, selection: &RouteSelection) -> anyhow::Result<()> {
            if let jcode_provider_core::RuntimeKey::ClaudeCode {
                instance: Some(instance),
            } = &selection.runtime_key
            {
                *self.instance.lock().unwrap() = instance.clone();
            }
            Ok(())
        }
        fn model_routes(&self) -> Vec<ModelRoute> {
            let settings = crate::auth::claude_code::settings();
            crate::provider::claude_code_routes_for(&settings, |_| vec!["claude-opus-5-5".into()])
                .into_iter()
                .filter(
                    |route| match RouteSelection::from_model_route(route).runtime_key {
                        jcode_provider_core::RuntimeKey::ClaudeCode { instance } => self
                            .ids
                            .contains(&instance.as_deref().unwrap_or(&settings.default_instance)),
                        _ => false,
                    },
                )
                .collect()
        }
        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(self.clone())
        }
    }

    /// The turn result, the instances asked, the session's final pin, the
    /// events clients received, and the session history.
    type SpentAccountTurn = (
        anyhow::Result<()>,
        Vec<String>,
        Option<String>,
        Vec<ServerEvent>,
        Vec<crate::session::StoredMessage>,
    );

    /// One ACP (server-failover) turn on a session whose route bound it to
    /// Claude Code instance `ids[0]`, which is out of weekly usage.
    fn claude_code_spent_account_turn(
        ids: [&'static str; 2],
        pool: crate::auth::account_pool::AccountPool,
        before_limit: BeforeLimit,
    ) -> SpentAccountTurn {
        let _guard = crate::storage::lock_test_env();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime")
            .block_on(async {
                let home = tempfile::tempdir().unwrap();
                let prev_home = jcode_env::var_os("JCODE_HOME");
                crate::env::set_var("JCODE_HOME", home.path());
                std::fs::write(
                    home.path().join("config.toml"),
                    format!(
                        "[provider.claude_code]\ndefault_instance = \"default\"\n\
                         [[provider.claude_code.instances]]\nid = \"default\"\n\
                         [[provider.claude_code.instances]]\nid = \"{}\"\n\
                         [[provider.claude_code.instances]]\nid = \"{}\"\n",
                        ids[0], ids[1]
                    ),
                )
                .unwrap();
                crate::config::Config::invalidate_cache();
                pool.save().unwrap();

                let provider = ClaudeCodeInstances {
                    instance: Arc::new(StdMutex::new(ids[0].to_string())),
                    ids,
                    spent: ids[0],
                    before_limit,
                    calls: Arc::new(StdMutex::new(Vec::new())),
                };
                let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
                let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
                let session = crate::session::Session::create_with_id(
                    format!("session_{}", ids[0]),
                    None,
                    None,
                );
                let agent = Arc::new(Mutex::new(Agent::new_with_session(
                    provider_dyn,
                    registry,
                    session,
                    None,
                )));
                let (tx, mut rx) = mpsc::unbounded_channel();
                let result = process_message_with_server_failover(
                    Arc::clone(&agent),
                    "hello",
                    Vec::new(),
                    None,
                    tx,
                    true,
                )
                .await;
                let mut events = Vec::new();
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                let history = agent.lock().await.messages().to_vec();
                let calls = provider.calls.lock().unwrap().clone();
                let pin = provider
                    .resolved_account_label(crate::provider::AccountProviderKind::ClaudeCode);
                match prev_home {
                    Some(value) => crate::env::set_var("JCODE_HOME", value),
                    None => crate::env::remove_var("JCODE_HOME"),
                }
                crate::config::Config::invalidate_cache();
                (result, calls, pin, events, history)
            })
    }

    /// The Claude Code account a session's route bound it to ran out of
    /// weekly usage. The same session retries the turn on another account.
    #[test]
    fn auth_never_again_claude_code_usage_limit_fails_over_to_another_account() {
        let (result, calls, pin, ..) = claude_code_spent_account_turn(
            ["cc-spent-a", "cc-ready-a"],
            Default::default(),
            BeforeLimit::Nothing,
        );
        assert!(
            result.is_ok(),
            "turn should succeed after failover: {result:?}"
        );
        assert_eq!(calls, vec!["cc-spent-a", "cc-ready-a"]);
        assert_eq!(pin.as_deref(), Some("cc-ready-a"));
    }

    /// An account taken out of the automatic pool is a manual choice: the
    /// turn keeps its error, and the error names that account.
    #[test]
    fn auth_never_again_claude_code_manual_account_keeps_its_named_error() {
        let pool = crate::auth::account_pool::AccountPool {
            excluded: vec!["claude-code:cc-spent-b".into()],
            ..Default::default()
        };
        let (result, calls, pin, ..) = claude_code_spent_account_turn(
            ["cc-spent-b", "cc-ready-b"],
            pool,
            BeforeLimit::Nothing,
        );
        let error = crate::util::format_error_chain(&result.expect_err("no failover"));
        assert!(
            error.contains("Claude Code (cc-spent-b) weekly limit reached"),
            "{error}"
        );
        assert_eq!(calls, vec!["cc-spent-b"]);
        assert_eq!(pin.as_deref(), Some("cc-spent-b"));
    }

    /// The CLI already ran a tool (a `git commit`) when its next API call hit
    /// the weekly limit. Nothing of that stream was saved, so a retry on
    /// another account would replay the prompt and run the tool again.
    #[test]
    fn auth_never_again_claude_code_limit_after_a_tool_ran_is_not_replayed() {
        let (result, calls, pin, ..) = claude_code_spent_account_turn(
            ["cc-spent-c", "cc-ready-c"],
            Default::default(),
            BeforeLimit::Tool,
        );
        let error = crate::util::format_error_chain(&result.expect_err("no failover"));
        assert!(
            error.contains("Claude Code (cc-spent-c) weekly limit reached"),
            "{error}"
        );
        assert_eq!(calls, vec!["cc-spent-c"], "the prompt is not replayed");
        assert_eq!(pin.as_deref(), Some("cc-spent-c"));
    }

    /// The spent account streamed part of an answer before the limit. The
    /// new account replays the turn from the top, so clients are told to
    /// drop the partial text first, and history keeps only the new answer.
    #[test]
    fn auth_never_again_claude_code_partial_reply_is_rolled_back_on_failover() {
        let (result, calls, _, events, history) = claude_code_spent_account_turn(
            ["cc-spent-d", "cc-ready-d"],
            Default::default(),
            BeforeLimit::Text,
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(calls, vec!["cc-spent-d", "cc-ready-d"]);

        // What a client shows: deltas append, a rollback clears.
        let mut shown = String::new();
        let mut order = Vec::new();
        for event in &events {
            match event {
                ServerEvent::TextDelta { text } => {
                    shown.push_str(text);
                    order.push(text.clone());
                }
                ServerEvent::RetryRollback { .. } => {
                    shown.clear();
                    order.push("<rollback>".into());
                }
                _ => {}
            }
        }
        assert_eq!(
            order,
            vec!["partial answer, ", "<rollback>", "answered on cc-ready-d"],
            "the rollback comes between the partial text and the replay"
        );
        assert_eq!(shown, "answered on cc-ready-d");

        let texts: Vec<String> = history
            .iter()
            .filter(|message| message.role == crate::message::Role::Assistant)
            .flat_map(|message| &message.content)
            .filter_map(|block| match block {
                crate::message::ContentBlock::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            texts,
            vec!["answered on cc-ready-d"],
            "the partial text is never saved"
        );
    }

    #[test]
    fn prepared_switch_rechecks_source_membership_before_mutation() {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        crate::config::Config::invalidate_cache();
        let provider = TwoAccountProvider {
            on_openai: Arc::new(StdMutex::new(false)),
            calls: Arc::new(StdMutex::new(Vec::new())),
        };
        let mut agent = Agent::new(Arc::new(provider.clone()), crate::tool::Registry::empty());
        // This could have been prepared while both accounts were enrolled.
        let target = FailoverTarget {
            selection: None,
            spec: "openai-api:gpt-6.1-sol".into(),
            label: "backup".into(),
        };
        crate::auth::account_pool::AccountPool {
            members: vec!["anthropic-api".into(), "openai-api".into()],
            excluded: vec!["anthropic-api".into()],
            ..Default::default()
        }
        .save()
        .unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let error = apply_failover_target(&mut agent, &target, 1, &tx).unwrap_err();
        assert!(error.to_string().contains("source account"), "{error}");
        assert!(!*provider.on_openai.lock().unwrap());
        assert!(rx.try_recv().is_err(), "no model change may be published");
        crate::config::Config::invalidate_cache();
    }

    include!("turn_failover_instance_tests.rs");

    #[test]
    fn context_and_generic_errors_do_not_switch_accounts() {
        // Context overflows are handled by compaction, not account switching.
        assert!(!error_wants_failover("context length exceeded"));
        assert!(!error_wants_failover("stream closed unexpectedly"));
    }
}
