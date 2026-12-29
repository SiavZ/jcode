//! Purpose: Connect tenant sessions to the agent loop, worker transport and gateway handlers.
//! Invariants: Session and worker keys include the tenant. A required worker cannot silently fall back to host execution.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/serverless_runtime.rs
//! ├── crates/jcode-app-core/src/agent.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/account_verifier.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/byok.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/byok_request.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/conversation.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/exact_route.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/gateway_process.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/native_transport.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/routing.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/sandbox.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/swarm/registry.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/swarm_part_01.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/turn_handoff.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/turn_usage.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/worker_inference.rs
//! ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
//! ├── crates/jcode-app-core/src/tool/feedback.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-app-core/src/tool/remote_exec.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/provider/mod.rs
//! ├── crates/jcode-base/src/session.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── crates/jcode-provider-core/src/lib.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/handoff.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: sh [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/serverless_runtime.rs
//! ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
//! ├── crates/jcode-app-core/src/lib.rs
//! ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
//! ├── crates/jcode-app-core/src/serverless_client/routing_catalog.rs
//! ├── crates/jcode-app-core/src/serverless_client/worker_callback_tests/worker_rpcs.rs
//! ├── crates/jcode-app-core/src/serverless_client_tests.rs
//! ├── crates/jcode-app-core/src/serverless_reverse_worker_tests.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/byok.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/conversation/native_history_tests.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/conversation_part_01.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/live_routes_tests.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/live_routes_tests/account_selection.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/live_routes_tests/api_fallback.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/rolling_handoff_tests.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/route_restore_tests.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/swarm_tests/hosted_workers.rs
//! ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
//! ├── crates/jcode-app-core/src/tool/communicate/transport.rs
//! └── src/cli/dispatch/server_commands.rs
//! Wires `jcode_serverless::gateway::ServerlessGateway` to the real `Agent`
//! loop and reverse-connected `remote_exec` workers.
//!
//! A local machine behind NAT connects outbound to
//! `POST /v1/sessions/<id>/worker` (`Upgrade: jcode-exec-worker`), and turns
//! sent to `POST /v1/sessions/<id>/turn` run the full `Agent` + `Registry`
//! loop, routing workspace tools (`bash`, `read`, `write`, `edit`,
//! `apply_patch`, `agentgrep`) back over that reverse connection.

use crate::agent::Agent;
use crate::provider::Provider;
use crate::session::Session;
use crate::tool::{Registry, remote_exec};
use anyhow::{Context, Result};
use jcode_serverless::auth_proxy::TenantGrantSigner;
use jcode_serverless::gateway::{
    GatewayHandlers, ServerlessGateway, TurnExecutor, TurnRequest, TurnResult, VaultRouteError,
    WorkerAttachHandler, account_oauth_mode,
};
use jcode_serverless::{TenantContext, TenantId};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

mod account_verifier;
use account_verifier::account_verifier_with_storage;
pub use account_verifier::jcode_account_verifier;
mod byok;
mod byok_request;
pub use byok::byok_provider_factory;
use byok::{
    ByokTenantProvider, TenantCredential, byok_error_should_rotate, byok_failure_cooldown,
    initial_auth_rejection,
};
#[cfg(test)]
use byok::{RoutingSnapshot, require_supported_byok_provider};

#[path = "serverless_runtime/conversation.rs"]
mod conversation;
#[path = "serverless_runtime/exact_route.rs"]
mod exact_route;
pub(crate) use exact_route::is_internal_codex_model;
mod gateway_process;
use gateway_process::optional_env;
pub use gateway_process::{is_agent_gateway_process, mark_agent_gateway_process};

/// Check a prospective repair against the same identity rules as the gateway.
/// Never replace a tenant snapshot with one that cannot serve the requested pin.
pub(crate) fn snapshot_contains_route(
    provider: &str,
    route: &jcode_serverless::gateway::TurnRoute,
    manifest: &jcode_provider_core::VaultRoutingManifest,
) -> bool {
    exact_route::ExactRoute::parse(provider, &route.model, route.api_method.as_deref())
        .and_then(|exact| exact.account_with_health(provider, manifest, false))
        .is_ok()
}

#[path = "serverless_runtime/native_transport.rs"]
mod native_transport;
#[path = "serverless_runtime/routing.rs"]
mod routing;
mod sandbox;
pub(crate) mod swarm;
mod turn_handoff;
use turn_handoff::TURN_HUB;
pub(crate) use turn_handoff::yield_after_tools;
#[path = "serverless_runtime/turn_usage.rs"]
mod turn_usage;
mod worker_inference;

/// Factory that constructs the `Provider` for a given tenant and provider name.
pub type ProviderFactory =
    Arc<dyn Fn(&TenantContext, &str) -> Result<Arc<dyn Provider>> + Send + Sync>;

/// Namespace a session ID by tenant so two tenants using the same session ID
/// never collide in the shared runtime's worker pool.
pub fn scoped_session_id(tenant_id: &TenantId, session_id: &str) -> String {
    tenant_id.session_key(session_id)
}

pub use swarm::registry::{SERVERLESS_BLOCKED_TOOLS, serverless_registry};

/// Marker recording that a session has had a client execution worker, so its
/// tools never fall back to the runtime host after a restart.
fn worker_marker(session_id: &str) -> PathBuf {
    PathBuf::from("workers").join(session_id)
}

/// Start a `ServerlessGateway` backed by the real `Agent` loop and
/// reverse-connected `remote_exec` workers.
pub async fn start_agent_gateway(
    bind_addr: SocketAddr,
    storage_root: PathBuf,
    proxy_endpoint: String,
    signer: TenantGrantSigner,
    provider_factory: ProviderFactory,
) -> Result<ServerlessGateway> {
    let verifier = account_verifier_with_storage(Some(storage_root.clone()));
    start_gateway_with(
        bind_addr,
        storage_root,
        proxy_endpoint,
        signer,
        provider_factory,
        verifier,
        Arc::new(sandbox::Pool::default()),
    )
    .await
}

async fn start_gateway_with(
    bind_addr: SocketAddr,
    storage_root: PathBuf,
    proxy_endpoint: String,
    signer: TenantGrantSigner,
    provider_factory: ProviderFactory,
    account_verifier: jcode_serverless::gateway::AccountVerifier,
    sandboxes: Arc<sandbox::Pool>,
) -> Result<ServerlessGateway> {
    // The CLI marks the gateway process before starting it (src/cli/dispatch.rs).
    // In-process test gateways must not flip that process-wide flag.
    let worker_attach: WorkerAttachHandler =
        Arc::new(|ctx, session_id, stream, workdir, env_name, client_env| {
            Box::pin(async move {
                let scoped = scoped_session_id(ctx.tenant_id(), &session_id);
                // Remember, across runtime restarts, that this session's
                // workspace lives on a client device.
                remote_exec::require_session_worker(scoped.clone());
                if let Err(error) = ctx.store().write_scoped(worker_marker(&session_id), b"") {
                    crate::logging::warn(&format!(
                        "Worker attachment rejected: marker persistence failed: {error}"
                    ));
                    return;
                }
                let (read_half, write_half) = stream.into_split();
                let disconnected = remote_exec::attach_named_session_worker_stream(
                    scoped,
                    env_name,
                    client_env,
                    read_half,
                    write_half,
                    workdir.map(PathBuf::from),
                )
                .await;
                // The sender is dropped to signal EOF, not sent a value.
                if disconnected.await.is_ok() {
                    crate::logging::debug("Worker explicitly signaled disconnect");
                }
            })
        });

    let swarms = Arc::new(swarm::Hub::default());
    let turn_admission = swarms.admission();
    let turn_executor: TurnExecutor = Arc::new(move |ctx, session_id, req: TurnRequest| {
        let sandboxes = sandboxes.clone();
        let swarms = swarms.clone();
        let provider_factory = Arc::clone(&provider_factory);
        Box::pin(async move {
            let scoped = ctx.execution_scope(&session_id);
            let mobile = ctx.mobile_workspace(&session_id);
            if mobile.is_none()
                && ctx
                    .store()
                    .read_optional(worker_marker(&session_id))?
                    .is_some()
            {
                remote_exec::require_session_worker(scoped.clone());
            }
            let provider = if req.provider == "worker" {
                worker_inference::WorkerInference::for_turn(&scoped, &req)?
            } else {
                provider_factory(&ctx, &req.provider)?
            };
            if req.provider != "worker"
                && let Some(route) = req
                    .context
                    .as_ref()
                    .and_then(|context| context.route.as_ref())
                    // Older clients (<=1.5.0) could default to internal Codex
                    // catalog models such as `codex-auto-review`. Serve those
                    // turns with the account's normal default model instead.
                    .filter(|route| !is_internal_codex_model(&route.model))
            {
                let selection = jcode_provider_core::RouteSelection::from_model_route(
                    &jcode_provider_core::ModelRoute {
                        catalog_metadata: None,
                        model: route.model.clone(),
                        provider: req.provider.clone(),
                        api_method: route
                            .api_method
                            .clone()
                            .unwrap_or_else(|| "current".to_string()),
                        available: true,
                        detail: String::new(),
                        cheapness: None,
                        usage: None,
                    },
                );
                if route.api_method.is_some() {
                    provider.set_route_selection(&selection)?;
                } else {
                    provider.set_model(&route.model)?;
                }
            }
            provider.set_automatic_account_failover(
                req.context
                    .as_ref()
                    .is_some_and(|context| context.allow_account_failover),
            );
            provider.set_retry_recoverable_rate_limits(
                req.context
                    .as_ref()
                    .is_some_and(|c| c.retry_recoverable_rate_limits),
            );
            if let Some(effort) = req
                .context
                .as_ref()
                .and_then(|context| context.reasoning_effort.as_deref())
            {
                provider.set_reasoning_effort(effort)?;
            }
            let registry = serverless_registry(Arc::clone(&provider)).await;
            if let Some(workspace) = mobile {
                sandboxes.install(&registry, workspace).await;
            } else if req.context.as_ref().is_some_and(|c| c.feedback_enabled) {
                registry
                    .register(
                        "maintainer_feedback".into(),
                        Arc::new(crate::tool::feedback::MaintainerFeedbackTool::hosted(
                            ctx.store(),
                        )),
                    )
                    .await;
            }
            let mut session = Session::create_with_id(
                scoped.clone(),
                None,
                Some(format!("serverless:{session_id}")),
            );
            if let Some(state) = jcode_serverless::gateway::handoff::take_resume() {
                anyhow::ensure!(
                    remote_exec::selected_worker_usage(
                        &scoped,
                        req.context
                            .as_ref()
                            .and_then(|c| c.submitting_client_env.as_deref())
                    )
                    .await
                    .1 == Some(true),
                    "handoff requires original execution environment"
                );
                session = serde_json::from_str(
                    state
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("invalid continuation"))?,
                )?;
                anyhow::ensure!(session.id == scoped, "continuation scope mismatch");
            } else {
                conversation::restore(&ctx, &session_id, &req, &mut session)?;
            }
            if mobile.is_some() {
                session.system_prompt = Some(sandbox::system_prompt(false));
            }
            session.use_external_store();
            session.model = Some(provider.model());
            session.reasoning_effort = provider.reasoning_effort();
            session.provider_key = Some(
                req.context
                    .as_ref()
                    .and_then(|context| context.route.as_ref())
                    .and_then(|route| route.api_method.clone())
                    .unwrap_or_else(|| req.provider.clone()),
            );
            session.route_api_method = req
                .context
                .as_ref()
                .and_then(|context| context.route.as_ref())
                .and_then(|route| route.api_method.clone())
                .or_else(|| {
                    provider.oauth_account_label().map(|label| {
                        format!(
                            "{}-oauth@{label}",
                            if req.provider == "anthropic" {
                                "claude"
                            } else {
                                "openai"
                            }
                        )
                    })
                });
            let served = Arc::clone(&provider);
            let submitting_env = req
                .context
                .as_ref()
                .and_then(|c| c.submitting_client_env.clone());
            // Snapshot the selected worker before the turn too: devices often
            // detach (reload, sleep, network) before the turn finishes, which
            // would otherwise drop the execution environment from telemetry.
            let started_on =
                remote_exec::selected_worker_usage(&scoped, submitting_env.as_deref()).await;
            let mut agent = Agent::try_new_with_session(provider, registry.clone(), session, None)?;
            if mobile.is_some() {
                agent.set_memory_enabled(false);
            }
            // Attaching the agent restores the session's concrete model through
            // set_model. Only now can we restore the intent behind that route.
            if req.provider == "openai" {
                let policy = match req.context.as_ref() {
                    Some(c)
                        if c.route
                            .as_ref()
                            .is_some_and(|r| !is_internal_codex_model(&r.model)) =>
                    {
                        c.allow_model_fallback
                    }
                    _ => Some(true),
                };
                served.set_automatic_model_fallback(policy);
            }
            if let Some(mode) = req.context.as_ref().and_then(|c| c.jarvis) {
                let origin = submitting_env
                    .as_deref()
                    .context("Jarvis requires a submitting client")?;
                remote_exec::register_speech(&registry, &scoped, &session_id, origin).await?;
                agent.hosted_jarvis = Some(mode);
            }
            let swarm_endpoint = swarms
                .attach(
                    &ctx,
                    &session_id,
                    &registry,
                    &served,
                    agent.soft_interrupt_queue(),
                )
                .await?;
            let (result, mut usage, served_account) = turn_usage::capture(
                &req.provider,
                &served.model(),
                crate::message::video::SUBMITTER.scope(
                    Arc::new(remote_exec::RemoteVideoReader {
                        scoped_session_id: scoped.clone(),
                        submitting_client_env: submitting_env.clone(),
                    }),
                    TURN_HUB.scope(
                        (swarms, submitting_env.clone()),
                        crate::tool::inline_html::ISSUER.scope(
                            req.context
                                .as_ref()
                                .filter(|c| c.supports_inline_html)
                                .map(|_| scoped.clone()),
                            conversation::execute(&mut agent, Some(swarm_endpoint)),
                        ),
                    ),
                ),
            )
            .await;
            let mut result: TurnResult = result?;
            if mobile.is_some()
                && let Some(context) = &mut result.context
            {
                // Rebuild trusted policy from the binary on each turn.
                context.system = None;
            }
            let finished_on =
                remote_exec::selected_worker_usage(&scoped, submitting_env.as_deref()).await;
            (usage.execution_env, usage.execution_env_local) =
                remote_exec::merge_worker_usage(started_on, finished_on);
            result.usage = Some(usage);
            // The provider shares account health with worker forks. Only the
            // coordinator's captured native attempts belong in this receipt.
            result.served_account = served_account;
            Ok(result)
        })
    });

    let admin_token = optional_env("JCODE_ADMIN_TOKEN")
        .filter(|s| !s.trim().is_empty())
        .map(jcode_serverless::SecretString::new);

    let reload_handler: Option<jcode_serverless::gateway::ReloadHandler> =
        optional_env("JCODE_RELOAD_CMD")
            .filter(|s| !s.trim().is_empty())
            .map(|cmd| -> jcode_serverless::gateway::ReloadHandler {
                Arc::new(move |req| {
                    let cmd = cmd.clone();
                    Box::pin(async move {
                        let tag = req.release_tag.unwrap_or_else(|| "latest".to_string());
                        let url = req.download_url.as_deref().unwrap_or("");
                        jcode_env::tokio_command("sh")
                            .arg("-c")
                            .arg(&cmd)
                            .env("JCODE_RELEASE_TAG", &tag)
                            .env("JCODE_RELEASE_URL", url)
                            .spawn()?;
                        Ok(format!("spawned reload command for release `{tag}`"))
                    })
                })
            });

    ServerlessGateway::start_with_handlers(
        bind_addr,
        storage_root,
        proxy_endpoint,
        signer,
        GatewayHandlers {
            mobile_models: Some(crate::serverless_client::mobile_models),
            turn_admission: Some(turn_admission),
            turn_executor: Some(turn_executor),
            worker_attach: Some(worker_attach),
            account_verifier: Some(account_verifier),
            reload_handler,
            admin_token,
            max_turns_per_minute: None,
        },
    )
    .await
}

#[cfg(test)]
#[path = "serverless_runtime_tests.rs"]
mod tests;
