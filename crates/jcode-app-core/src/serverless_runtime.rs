//! Purpose: Connect tenant sessions to the agent loop, worker transport and gateway handlers.
//! Invariants: Session and worker keys include the tenant. A required worker cannot silently fall back to host execution.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/serverless_runtime.rs
//! ├── crates/jcode-app-core/src/agent.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/byok.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/byok_request.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/conversation.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/exact_route.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/native_transport.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/routing.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/sandbox.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/turn_usage.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/worker_inference.rs
//! ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
//! ├── crates/jcode-app-core/src/tool/env.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-app-core/src/tool/remote_exec.rs
//! ├── crates/jcode-base/src/background.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/provider/mod.rs
//! ├── crates/jcode-base/src/session.rs
//! ├── crates/jcode-base/src/subscription_api.rs
//! ├── crates/jcode-base/src/subscription_catalog.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── crates/jcode-provider-core/src/lib.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/handoff.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: reqwest [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: sh [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/serverless_runtime.rs
//! ├── crates/jcode-app-core/src/lib.rs
//! └── crates/jcode-app-core/src/serverless_runtime/byok.rs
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
#[path = "serverless_runtime/turn_usage.rs"]
mod turn_usage;
mod worker_inference;

tokio::task_local! { static TURN_HUB: (Arc<swarm::Hub>,Option<String>); }

/// Only an explicitly negotiated gateway turn may cross an upgrade boundary.
/// No host credentials, transports or active tool futures are serialized.
pub(crate) async fn yield_after_tools(agent: &Agent) -> bool {
    use jcode_serverless::gateway::handoff;
    if !handoff::requested() {
        return false;
    }
    let session = agent.session_for_history();
    let Ok(Some(origin)) =
        TURN_HUB.try_with(|(hub, origin)| origin.clone().filter(|_| hub.can_move(&session.id)))
    else {
        return false;
    };
    if remote_exec::selected_worker_usage(&session.id, Some(&origin))
        .await
        .1
        != Some(true)
        || crate::background::global()
            .has_live_session_tasks(&session.id)
            .await
        || !agent
            .soft_interrupt_queue()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    {
        return false;
    }
    // Use the same typed session format as local reload, including compaction,
    // message IDs, tool results and input turn identity. Round-trip before yielding.
    let Ok(raw) = serde_json::to_string(session) else {
        return false;
    };
    if raw.len() > 64 * 1024 * 1024 || serde_json::from_str::<Session>(&raw).is_err() {
        return false;
    }
    handoff::yield_state(serde_json::Value::String(raw))
}

/// Missing optional configuration is normal, invalid Unicode is a configuration error.
fn optional_env(key: &str) -> Option<String> {
    match jcode_env::var(key) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            crate::logging::warn(&format!(
                "Invalid serverless configuration {key}: value is not Unicode"
            ));
            None
        }
    }
}

/// Factory that constructs the `Provider` for a given tenant and provider name.
pub type ProviderFactory =
    Arc<dyn Fn(&TenantContext, &str) -> Result<Arc<dyn Provider>> + Send + Sync>;

/// Namespace a session ID by tenant so two tenants using the same session ID
/// never collide in the shared runtime's worker pool.
pub fn scoped_session_id(tenant_id: &TenantId, session_id: &str) -> String {
    tenant_id.session_key(session_id)
}

/// Verifies a user's Jcode account token against `https://api.jcode.sh/v1/me`
/// (or `JCODE_API_BASE` if configured) and returns their canonical `TenantId`.
/// Any valid Jcode account (including free tier) is accepted; inference uses
/// the user's own BYOK credentials imported into `jcode-auth-proxy`.
pub fn jcode_account_verifier() -> jcode_serverless::gateway::AccountVerifier {
    account_verifier_with_storage(None)
}

fn account_verifier_with_storage(
    storage_root: Option<PathBuf>,
) -> jcode_serverless::gateway::AccountVerifier {
    let client = reqwest::Client::new();
    let api_base = optional_env(crate::subscription_catalog::JCODE_API_BASE_ENV)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::subscription_catalog::DEFAULT_JCODE_API_BASE.to_string());
    Arc::new(move |account_token| {
        let client = client.clone();
        let api_base = api_base.clone();
        let storage_root = storage_root.clone();
        Box::pin(async move {
            let me = crate::subscription_api::fetch_subscription_me_with(
                &client,
                &api_base,
                &account_token,
            )
            .await
            .map_err(|e| anyhow::anyhow!("Jcode account verification failed: {e}"))?;
            let tenant = TenantId::remote(me.account_id)?;
            if let Some(root) = storage_root {
                let store = jcode_serverless::TenantStore::for_tenant(&root, tenant.clone())?;
                let limit = me.serverless.map(|allowance| allowance.limit_seconds);
                tokio::task::spawn_blocking(move || {
                    jcode_serverless::gateway::set_verified_account(
                        &store,
                        limit,
                        &me.tier,
                        me.status.eq_ignore_ascii_case("active"),
                        me.account_created_at_unix_s,
                    )
                })
                .await??;
            }
            Ok(tenant)
        })
    })
}

/// Host-privileged tools that must never be exposed to multi-tenant serverless sessions.
pub const SERVERLESS_BLOCKED_TOOLS: &[&str] = &["selfdev", "desktop_selfdev", "debug_socket"];

/// Build a `Registry` safe for multi-tenant serverless execution (strips host-privileged
/// tools such as `selfdev`, `desktop_selfdev`, and `debug_socket`).
pub async fn serverless_registry(provider: Arc<dyn Provider>) -> Registry {
    let registry = Registry::new(provider).await;
    // Never use the gateway process's own feedback identity for tenant sessions.
    registry.unregister("maintainer_feedback").await;
    for tool in SERVERLESS_BLOCKED_TOOLS {
        registry.unregister(tool).await;
    }
    registry
        .register(
            "env".to_string(),
            Arc::new(crate::tool::env::EnvTool::new()),
        )
        .await;
    registry
}

/// Marker recording that a session has had a client execution worker, so its
/// tools never fall back to the runtime host after a restart.
fn worker_marker(session_id: &str) -> PathBuf {
    PathBuf::from("workers").join(session_id)
}

/// Start a `ServerlessGateway` backed by the real `Agent` loop and
/// reverse-connected `remote_exec` workers.
static AGENT_GATEWAY_PROCESS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Record that this process hosts gateway agent loops. Such agents have no
/// local jcode server, so daemon-backed tools must say so instead of telling
/// the model to start a server it can never reach.
pub fn mark_agent_gateway_process() {
    AGENT_GATEWAY_PROCESS.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// True inside the serverless agent gateway process.
pub fn is_agent_gateway_process() -> bool {
    AGENT_GATEWAY_PROCESS.load(std::sync::atomic::Ordering::SeqCst)
}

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
            let mut agent = Agent::new_with_session(provider, registry.clone(), session, None);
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

/// Internal Codex catalog entries that are not general agent models.
pub(crate) fn is_internal_codex_model(model: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    model.starts_with("codex-auto-review")
}

#[test]
fn internal_codex_models_are_not_served_as_routes() {
    assert!(is_internal_codex_model("codex-auto-review"));
    assert!(!is_internal_codex_model("gpt-6.2-astra"));
}
