// Purpose: HTTPS client that exchanges a Jcode account token and local BYOK credentials for a tenant grant and sends turns to the serverless gateway.
//! SSH-free HTTPS client for connecting any Jcode account user to the shared
//! multi-tenant `ServerlessGateway` (`jcode --serverless`).
//!
//! Flow:
//! 1. Load the user's Jcode account token (`jcode-subscription.env` / `JCODE_API_KEY`).
//! 2. Collect the user's own local BYOK provider credentials (never platform inference).
//! 3. Call `POST /v1/auth/exchange` to verify the Jcode account, import BYOK
//!    credentials into the out-of-process `AuthProxy` vault, and receive a 1-hour
//!    signed `X-Jcode-Tenant-Grant`.
//! 4. Send turns to `POST /v1/sessions/<id>/turn` authenticated with that grant.

use anyhow::{Context, Result};
use jcode_serverless::auth_proxy::GRANT_HEADER;
use std::collections::HashMap;
use std::io::{self, Write};
use std::time::Duration;

mod cancellation;
pub mod conversation;
mod credential_lifecycle;
mod exact_route;
mod routing_capability;
mod routing_catalog;
mod routing_consent;
mod routing_manifest;
mod usage_notice;

pub const DEFAULT_SERVERLESS_URL: &str = "https://runtime.jcode.sh";
pub const SERVERLESS_URL_ENV: &str = "JCODE_SERVERLESS_URL";

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct GrantExchange {
    pub tenant_id: String,
    pub provider: String,
    pub grant: String,
    pub expires_in: u64,
    #[serde(default)]
    pub imported_providers: usize,
    #[serde(default)]
    pub stored_providers: Vec<String>,
}

pub const SERVERLESS_GRANT_ENV: &str = "JCODE_SERVERLESS_GRANT";
pub const SERVERLESS_PROVIDER_ENV: &str = "JCODE_SERVERLESS_PROVIDER";
pub const SERVERLESS_TENANT_ENV: &str = "JCODE_SERVERLESS_TENANT";
pub const SERVERLESS_STORED_PROVIDERS_ENV: &str = "JCODE_SERVERLESS_STORED_PROVIDERS";
/// Comma list of account-pool keys uploaded to the runtime vault, in slot
/// order: `claude:<label>` / `openai:<label>` for OAuth accounts,
/// `anthropic-api` / `openai-api` for API keys, else the bare provider name.
pub const SERVERLESS_VAULT_KEYS_ENV: &str = "JCODE_SERVERLESS_VAULT_KEYS";
/// Marks the running process as serverless-backed. `Session::create` reads it
/// to label new sessions, so it decides serverless-ness for whichever process
/// *creates* the session — the daemon, not the client that asked for it.
pub const SERVERLESS_RUNTIME_ENV: &str = "JCODE_SERVERLESS_RUNTIME";

// Missing optional configuration is normal. Never log malformed environment values.
fn optional_serverless_env(key: &str) -> Option<String> {
    match jcode_env::var(key) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            crate::logging::warn(&format!("Ignoring non-Unicode {key}"));
            None
        }
    }
}

/// Pin a replacement client to the current runtime instead of reapplying the
/// user's startup default. In particular, `--no-serverless` is not persisted
/// in the environment, so merely inheriting it loses the opt-out on reload.
pub fn reexec_runtime_arg() -> &'static str {
    runtime_arg_for(optional_serverless_env(SERVERLESS_RUNTIME_ENV).as_deref())
}

fn runtime_arg_for(runtime: Option<&str>) -> &'static str {
    crate::session_policy::reexec_runtime_arg(runtime.is_some_and(|value| !value.trim().is_empty()))
}

/// Every environment variable that makes a process serverless-backed.
///
/// These are process-global and inherited by children, so they have to be
/// cleared deliberately: a client that opts out, and the shared daemon it may
/// spawn, must not pick up serverless state from whatever launched them.
pub const SERVERLESS_SESSION_ENV: &[&str] = &[
    SERVERLESS_RUNTIME_ENV,
    SERVERLESS_GRANT_ENV,
    SERVERLESS_PROVIDER_ENV,
    SERVERLESS_TENANT_ENV,
    SERVERLESS_STORED_PROVIDERS_ENV,
    SERVERLESS_VAULT_KEYS_ENV,
    SERVERLESS_URL_ENV,
];

/// Drop inherited serverless state from this process, so sessions it creates
/// (and children it spawns) are plain local sessions.
pub fn clear_serverless_env() {
    for key in SERVERLESS_SESSION_ENV {
        crate::env::remove_var(key);
    }
}

/// Exchange the user's Jcode account token + local BYOK auths and populate the
/// process environment so the full Jcode TUI launches directly against the
/// serverless runtime.
pub async fn bootstrap_serverless_tui_env(
    gateway_url: &str,
    provider_arg: &str,
) -> Result<GrantExchange> {
    let account_token = crate::subscription_catalog::configured_api_key().ok_or_else(|| {
        anyhow::anyhow!(
            "No Jcode account token found. Sign in with `jcode login jcode` (or set JCODE_API_KEY) first."
        )
    })?;
    refresh_local_oauth_accounts().await;
    let (creds, vault_keys, api_slots) = collect_local_byok_upload();
    let norm = provider_arg.trim().to_ascii_lowercase();
    let provider = inference::bootstrap_provider(&norm, &creds);
    // Worker-backed inference never uploads credentials, even on renewal.
    if provider == "worker" {
        conversation::require_context_support(gateway_url, false, false, true).await?;
        let ex = exchange_grant(gateway_url, &account_token, provider, HashMap::new()).await?;
        install_grant(gateway_url, &ex, &[]);
        return Ok(ex);
    }
    jcode_serverless::gateway::validate_byok_snapshot(&creds)?;
    let routing = routing_manifest::collect(&creds, &vault_keys, &api_slots);
    let fingerprint =
        routing_manifest::fingerprint(gateway_url, &account_token, provider, &creds, &routing)?;
    let ex = match load_cached_grant(&fingerprint, now_unix_s()) {
        Some(ex) => {
            // A downgrade or load-balanced legacy gateway must not revive an
            // otherwise fresh grant with unsafe account-routing semantics.
            routing_capability::require_routing_capability(
                &build_http_client(gateway_url)?,
                gateway_url,
            )
            .await?;
            ex
        }
        None => {
            let ex = exchange_grant_with_routing(
                gateway_url,
                &account_token,
                provider,
                creds,
                Some(routing),
            )
            .await?;
            store_cached_grant(&fingerprint, &ex, now_unix_s());
            ex
        }
    };
    install_grant(gateway_url, &ex, &vault_keys);
    Ok(ex)
}

fn install_grant(gateway_url: &str, ex: &GrantExchange, vault_keys: &[String]) {
    crate::env::set_var(SERVERLESS_URL_ENV, gateway_url);
    crate::env::set_var(SERVERLESS_GRANT_ENV, &ex.grant);
    crate::env::set_var(SERVERLESS_PROVIDER_ENV, &ex.provider);
    crate::env::set_var(SERVERLESS_TENANT_ENV, &ex.tenant_id);
    crate::env::set_var(SERVERLESS_RUNTIME_ENV, "serverless");
    crate::env::set_var(
        SERVERLESS_STORED_PROVIDERS_ENV,
        ex.stored_providers.join(","),
    );
    crate::env::set_var(SERVERLESS_VAULT_KEYS_ENV, vault_keys.join(","));
}

/// Reuse a cached grant only while it has at least this long left, so a
/// session never starts on a grant about to expire.
const GRANT_CACHE_MIN_REMAINING_S: u64 = 15 * 60;

#[derive(serde::Deserialize, serde::Serialize)]
struct CachedGrant {
    fingerprint: String,
    expires_at: u64,
    exchange: GrantExchange,
}

fn now_unix_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn grant_cache_path() -> Option<std::path::PathBuf> {
    match crate::storage::jcode_dir() {
        Ok(dir) => Some(dir.join("cloud").join("serverless-grant.json")),
        Err(_) => {
            crate::logging::warn("Serverless grant cache directory unavailable");
            None
        }
    }
}

/// Hash of everything the exchange depends on. Any change (other gateway,
/// account, provider, or a refreshed BYOK credential that must be re-imported
/// into the vault) misses the cache and forces a fresh exchange.
fn grant_cache_fingerprint(
    gateway_url: &str,
    account_token: &str,
    provider: &str,
    creds: &HashMap<String, String>,
) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for part in [gateway_url.trim_end_matches('/'), account_token, provider] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    let mut keys: Vec<_> = creds.keys().collect();
    keys.sort();
    for k in keys {
        h.update(k.as_bytes());
        h.update([0]);
        h.update(creds[k].as_bytes());
        h.update([0]);
    }
    format!("{:x}", h.finalize())
}

fn cached_grant_if_fresh(
    cached: CachedGrant,
    fingerprint: &str,
    now: u64,
) -> Option<GrantExchange> {
    (cached.fingerprint == fingerprint
        && cached.expires_at > now.saturating_add(GRANT_CACHE_MIN_REMAINING_S))
    .then_some(cached.exchange)
}

fn load_cached_grant(fingerprint: &str, now: u64) -> Option<GrantExchange> {
    let bytes = match std::fs::read(grant_cache_path()?) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => {
            crate::logging::warn("Could not read serverless grant cache");
            return None;
        }
    };
    let Ok(cached) = serde_json::from_slice(&bytes) else {
        crate::logging::warn("Invalid serverless grant cache; requesting a fresh grant");
        return None;
    };
    cached_grant_if_fresh(cached, fingerprint, now)
}

fn store_cached_grant(fingerprint: &str, ex: &GrantExchange, now: u64) {
    let Some(path) = grant_cache_path() else {
        return;
    };
    let cached = CachedGrant {
        fingerprint: fingerprint.to_string(),
        expires_at: now.saturating_add(ex.expires_in),
        exchange: ex.clone(),
    };
    if let Err(e) = crate::storage::write_json_secret(&path, &cached) {
        crate::logging::warn(&format!("could not cache serverless grant: {e}"));
    }
}

#[cfg(test)]
#[path = "grant_cache_tests.rs"]
mod grant_cache_tests;

mod exec_worker;
mod handoff;
use handoff::{NativeTurn, Progress, ProgressSender, TurnOutcome};
mod inference;
pub(crate) use inference::bound_inference_provider;

/// Provider backed by the remote multi-tenant `ServerlessGateway` so the full
/// local Jcode TUI can run turns seamlessly over HTTPS using `X-Jcode-Tenant-Grant`.
/// Catalogs retain the credential routes uploaded to this gateway.
pub struct ServerlessGatewayProvider {
    inference: Option<std::sync::Arc<dyn crate::provider::Provider>>,
    gateway_url: String,
    grant: String,
    grant_lifecycle: Option<credential_lifecycle::GrantLifecycle>,
    /// The upstream model and credential route are one atomic session-local selection.
    selection: std::sync::Mutex<exact_route::Selection>,
    execution: std::sync::Arc<exec_worker::ExecutionWorker>,
    /// Vault account key the gateway reported for the latest turn.
    served_account: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// The agent's soft interrupt queue, drained into the running remote turn.
    interrupts: std::sync::Mutex<Option<jcode_agent_runtime::SoftInterruptQueue>>,
}

impl ServerlessGatewayProvider {
    pub fn from_env() -> Result<Self> {
        let gateway_url = jcode_env::var(SERVERLESS_URL_ENV)
            .unwrap_or_else(|_| DEFAULT_SERVERLESS_URL.to_string());
        let grant =
            jcode_env::var(SERVERLESS_GRANT_ENV).context("JCODE_SERVERLESS_GRANT is not set")?;
        anyhow::ensure!(
            !grant.trim().is_empty(),
            "Serverless gateway grant is empty"
        );
        let provider_name =
            jcode_env::var(SERVERLESS_PROVIDER_ENV).unwrap_or_else(|_| "anthropic".to_string());
        Ok(Self {
            inference: None,
            grant_lifecycle: Some(credential_lifecycle::GrantLifecycle::new(
                gateway_url.clone(),
                grant.clone(),
                provider_name.clone(),
                jcode_env::var(SERVERLESS_TENANT_ENV)
                    .context("JCODE_SERVERLESS_TENANT is not set")?,
            )),
            gateway_url,
            grant,
            selection: std::sync::Mutex::new(routing_catalog::initial_selection(
                &provider_name,
                &Self::vault_provider_keys(),
            )),
            served_account: Default::default(),
            interrupts: Default::default(),
            execution: exec_worker::ExecutionWorker::new(
                std::env::current_dir().context("cannot determine execution workspace")?,
            ),
        })
    }

    /// Return the uploaded provider keys for this session from the environment.
    /// Each entry is a pool key like `claude`, `claude:label`, `openai`,
    /// `openai:label`, `anthropic-api`, `openai-api`, `openrouter`, `gemini`.
    fn vault_provider_keys() -> Vec<String> {
        optional_serverless_env(SERVERLESS_VAULT_KEYS_ENV)
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Map a vault pool key to the api_method string used in model routes.
    fn pool_key_to_api_method(key: &str) -> String {
        let (base, label) = key
            .split_once(':')
            .map_or((key, None), |(base, label)| (base, Some(label)));
        match base {
            "claude" => label.map_or_else(
                || "claude-oauth".to_string(),
                |label| format!("claude-oauth@{label}"),
            ),
            "anthropic-api" => "anthropic-api-key".to_string(),
            "openai" => label.map_or_else(
                || "openai-oauth".to_string(),
                |label| format!("openai-oauth@{label}"),
            ),
            "openai-api" => "openai-api-key".to_string(),
            "openrouter" => "openrouter".to_string(),
            "gemini" => "gemini".to_string(),
            other => other.to_string(),
        }
    }

    /// A display-friendly label for a vault pool key.
    fn pool_key_display(key: &str) -> String {
        let base = key.split(':').next().unwrap_or(key);
        match base {
            "claude" => {
                if let Some(label) = key.split(':').nth(1) {
                    format!("Claude ({})", label)
                } else {
                    "Claude".to_string()
                }
            }
            "openai" => {
                if let Some(label) = key.split(':').nth(1) {
                    format!("OpenAI ({})", label)
                } else {
                    "OpenAI".to_string()
                }
            }
            "anthropic-api" => "Claude (API key)".to_string(),
            "openai-api" => "OpenAI (API key)".to_string(),
            "openrouter" => "OpenRouter".to_string(),
            "gemini" => "Gemini".to_string(),
            other => other.to_string(),
        }
    }
}

#[async_trait::async_trait]
impl crate::provider::Provider for ServerlessGatewayProvider {
    /// A login added or replaced a local account: push the new snapshot to the
    /// cloud vault now so the next turn does not hit a stale vault.
    fn on_auth_changed(&self) {
        if let Some(local) = &self.inference {
            return local.on_auth_changed();
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let gateway_url = self.gateway_url.clone();
        let provider = self
            .selection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .provider
            .clone();
        handle.spawn(async move {
            if let Err(error) = reupload_local_vault(&gateway_url, &provider).await {
                crate::logging::warn(&format!(
                    "serverless: vault re-upload after login failed: {error:#}"
                ));
            }
        });
    }

    async fn complete(
        &self,
        messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        use crate::message::StreamEvent;
        let selection = self
            .selection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let (prompt, mut context) = conversation::prepare_turn(messages, _system)?;
        context.submitting_client_env = Some(self.execution.client_env.to_string());
        context.worker_owns_loop = self.inference.as_ref().is_some_and(|p| p.owns_agent_loop());
        context.route = match &self.inference {
            Some(local) => Some(jcode_serverless::gateway::TurnRoute {
                model: local.model(),
                api_method: local.active_route_api_method(),
            }),
            None => selection.route,
        };
        context.allow_account_failover = selection.allow_account_failover;
        context.reasoning_effort = selection.reasoning_effort;
        let grant = match &self.grant_lifecycle {
            Some(lifecycle) => lifecycle.grant().await?,
            None => self.grant.clone(),
        };
        // Application affinity is bound by set_session_id. A provider resume token
        // is not a local session id and must never select an execution workspace.
        let execution = self.execution.clone();
        let generation = execution.generation();
        let sid = execution
            .ensure_ready_for_turn(&self.gateway_url, &grant)
            .await?;
        let binding = self
            .inference
            .as_ref()
            .map(|local| inference::Binding::new(&sid, local));
        context.inference_binding = binding.as_ref().map(|b| b.0.clone());
        // The gateway replies once the whole turn finishes. Stream live token
        // counters polled from the gateway meanwhile, then the final reply.
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<StreamEvent>>();
        let gateway_url = self.gateway_url.clone();
        let served_account_slot = std::sync::Arc::clone(&self.served_account);
        let interleaves = self
            .interrupts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .map(InterleaveForwarder::new);
        tokio::spawn(async move {
            let _binding = binding;
            let interleaves_fwd = interleaves.clone();
            let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel();
            let forward_tx = tx.clone();
            let streamed = std::sync::Arc::new(std::sync::Mutex::new(LiveRelay::default()));
            let streamed_fwd = std::sync::Arc::clone(&streamed);
            let local_session = sid.clone();
            let forward = tokio::spawn(async move {
                while let Some(p) = progress_rx.recv().await {
                    let Progress::Snapshot(p) = p else {
                        // Ordered behind all snapshots from the previous stream.
                        *streamed_fwd.lock().unwrap_or_else(|e| e.into_inner()) =
                            LiveRelay::default();
                        continue;
                    };
                    let events = streamed_fwd
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .advance(&p, &local_session);
                    for event in events {
                        if let (Some(fwd), StreamEvent::SoftInterruptRelayed { content, .. }) =
                            (&interleaves_fwd, &event)
                        {
                            fwd.confirm(content);
                        }
                        if forward_tx.send(Ok(event)).is_err() {
                            return;
                        }
                    }
                    if p.input_tokens.is_none() && p.output_tokens.is_none() {
                        continue;
                    }
                    let event = StreamEvent::TokenUsage {
                        input_tokens: p.input_tokens,
                        output_tokens: p.output_tokens,
                        cache_read_input_tokens: None,
                        cache_creation_input_tokens: None,
                    };
                    if forward_tx.send(Ok(event)).is_err() {
                        return;
                    }
                }
            });
            let outcome = async {
                let native = NativeTurn {
                    execution: &execution,
                    generation,
                    progress: &progress_tx,
                    interleaves: interleaves.as_ref(),
                };
                let first = send_turn_detailed(
                    &gateway_url,
                    &sid,
                    &grant,
                    &selection.provider,
                    &prompt,
                    Some(context.clone()),
                    Some(&native),
                )
                .await;
                match first {
                    // Another client of the same account replaced the tenant's vault
                    // snapshot. Re-upload this machine's current accounts once and retry,
                    // instead of asking the user to restart `jcode --serverless`.
                    Err(error) if is_missing_vault_account(&error) => {
                        crate::logging::warn(
                            "serverless: selected account missing from vault; re-uploading local accounts",
                        );
                        reupload_local_vault(&gateway_url, &selection.provider)
                            .await
                            .map_err(|reupload| {
                                if reupload.to_string() == NO_LOCAL_PROVIDER_ACCOUNT {
                                    return reupload;
                                }
                                error.context(format!(
                                    "automatic vault re-upload failed: {reupload:#}"
                                ))
                            })?;
                        send_turn_detailed(
                            &gateway_url,
                            &sid,
                            &grant,
                            &selection.provider,
                            &prompt,
                            Some(context),
                            Some(&native),
                        )
                        .await
                    }
                    other => other,
                }
            };
            // Dropping the stream (Stop, shutdown) abandons the request, as
            // dropping the old awaited future did.
            let outcome = tokio::select! {
                outcome = outcome => outcome,
                _ = tx.closed() => {
                    forward.abort();
                    if let Some(fwd) = &interleaves {
                        fwd.restore_unconfirmed();
                    }
                    return;
                }
            };
            drop(progress_tx);
            if let Err(error) = forward.await {
                crate::logging::warn(&format!("Gateway interleave forwarder stopped: {error}"));
            }
            // Interleaves the remote loop never reached go back to the local
            // queue and run as the next turn, as before forwarding existed.
            if let Some(fwd) = &interleaves {
                fwd.restore_unconfirmed();
            }
            match outcome {
                Ok((reply, served_account)) => {
                    *served_account_slot
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = served_account;
                    let rest = streamed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .final_rest(reply);
                    if !rest.is_empty() && tx.send(Ok(StreamEvent::TextDelta(rest))).is_err() {
                        return;
                    }
                    if tx
                        .send(Ok(StreamEvent::MessageEnd {
                            stop_reason: Some("end_turn".to_string()),
                        }))
                        .is_err()
                    {
                        crate::logging::debug(
                            "Remote turn consumer disconnected before terminal publication",
                        );
                    }
                }
                Err(error) => {
                    if tx.send(Err(error)).is_err() {
                        crate::logging::debug(
                            "Remote turn consumer disconnected before error publication",
                        );
                    }
                }
            }
        });
        Ok(Box::pin(
            tokio_stream::wrappers::UnboundedReceiverStream::new(rx),
        ))
    }

    fn set_session_id(&self, session_id: &str) {
        if let Some(local) = &self.inference {
            local.set_session_id(session_id);
        }
        self.execution.set_session_id(session_id);
    }

    fn set_soft_interrupt_queue(&self, queue: jcode_agent_runtime::SoftInterruptQueue) {
        *self.interrupts.lock().unwrap_or_else(|e| e.into_inner()) = Some(queue);
    }

    fn set_working_dir(&self, dir: &std::path::Path) {
        if let Some(local) = &self.inference {
            local.set_working_dir(dir);
        }
        self.execution.set_working_dir(dir);
    }

    fn owns_agent_loop(&self) -> bool {
        true
    }

    fn relays_remote_agent_activity(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "serverless"
    }

    fn model(&self) -> String {
        if let Some(local) = &self.inference {
            return local.model();
        }
        let host = self
            .gateway_url
            .strip_prefix("https://")
            .or_else(|| self.gateway_url.strip_prefix("http://"))
            .unwrap_or(&self.gateway_url);
        let selection = self.selection.lock().unwrap_or_else(|e| e.into_inner());
        selection
            .route
            .as_ref()
            .map(|route| route.model.clone())
            .unwrap_or_else(|| format!("{} ({host})", selection.provider))
    }

    fn set_model(&self, model: &str) -> anyhow::Result<()> {
        if let Some(local) = &self.inference {
            return local.set_model(model);
        }
        let mut selection = self.selection.lock().unwrap_or_else(|e| e.into_inner());
        let next = selection.select(model, &self.gateway_url)?;
        if selection.provider != next.provider
            || selection.route != next.route
            || selection.allow_account_failover != next.allow_account_failover
        {
            *self
                .served_account
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = None;
        }
        *selection = next;
        Ok(())
    }

    fn set_route_selection(&self, route: &crate::provider::RouteSelection) -> Result<()> {
        if let Some(local) = &self.inference {
            return local.set_route_selection(route);
        }
        anyhow::ensure!(
            matches!(
                route.runtime_key,
                jcode_provider_core::RuntimeKey::ClaudeOAuth
                    | jcode_provider_core::RuntimeKey::AnthropicApiKey
                    | jcode_provider_core::RuntimeKey::OpenAIOAuth
                    | jcode_provider_core::RuntimeKey::OpenAIApiKey
            ),
            "Unsupported serverless runtime route"
        );
        self.set_model(&route.routed_model_spec())
    }

    fn credential_mode(&self) -> jcode_provider_core::CredentialMode {
        self.inference
            .as_ref()
            .map_or(jcode_provider_core::CredentialMode::Auto, |p| {
                p.credential_mode()
            })
    }

    fn set_credential_mode(&self, mode: jcode_provider_core::CredentialMode) -> Result<()> {
        self.inference
            .as_ref()
            .context("Select a cloud credential through an explicit model route")?
            .set_credential_mode(mode)
    }

    fn reload_credentials(&self) {
        if let Some(local) = &self.inference {
            local.reload_credentials();
        }
    }

    fn account_pin(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<jcode_provider_core::AccountPin> {
        self.inference.as_ref().and_then(|p| p.account_pin(kind))
    }

    fn set_account_pin(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
        pin: Option<jcode_provider_core::AccountPin>,
    ) -> Result<()> {
        self.inference
            .as_ref()
            .context("Select a cloud account through an explicit model route")?
            .set_account_pin(kind, pin)
    }

    fn resolved_account_label(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<String> {
        self.inference
            .as_ref()
            .and_then(|p| p.resolved_account_label(kind))
    }

    fn set_account_failover(&self, enabled: Option<bool>) {
        if let Some(local) = &self.inference {
            local.set_account_failover(enabled);
        } else if let Some(enabled) = enabled {
            self.selection
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .allow_account_failover = enabled;
        }
    }

    fn account_failover_home(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<jcode_provider_core::AccountPin> {
        self.inference
            .as_ref()
            .and_then(|p| p.account_failover_home(kind))
    }

    fn set_account_failover_home(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
        home: Option<jcode_provider_core::AccountPin>,
    ) {
        if let Some(local) = &self.inference {
            local.set_account_failover_home(kind, home);
        }
    }

    fn return_account_home_if_reset(&self) -> Vec<jcode_provider_core::AccountProviderKind> {
        self.inference
            .as_ref()
            .map_or_else(Vec::new, |p| p.return_account_home_if_reset())
    }

    fn oauth_account_label(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.oauth_account_label();
        }
        self.selection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .account_label()
    }

    fn serving_account_key(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.serving_account_key();
        }
        self.served_account
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The cloud may fail over to another vault account, so report the one
    /// that actually served the last turn rather than the local active login.
    fn serving_oauth_account_label(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.serving_oauth_account_label();
        }
        let served = self.serving_account_key();
        match served.as_deref().and_then(served_oauth_label) {
            Some(label) => Some(label),
            None if served.is_some() => None,
            None => self.oauth_account_label(),
        }
    }

    fn active_route_api_method(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.active_route_api_method();
        }
        self.selection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .route
            .as_ref()
            .and_then(|route| route.api_method.clone())
    }

    fn reasoning_effort(&self) -> Option<String> {
        if let Some(local) = &self.inference {
            return local.reasoning_effort();
        }
        self.selection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reasoning_effort
            .clone()
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        if let Some(local) = &self.inference {
            return local.set_reasoning_effort(effort);
        }
        let normalized = effort.trim().to_ascii_lowercase();
        let mut selection = self.selection.lock().unwrap_or_else(|e| e.into_inner());
        let levels = selection.available_efforts();
        anyhow::ensure!(
            levels.contains(&normalized.as_str()),
            "Invalid reasoning effort '{effort}'. Available: {}",
            levels.join(", ")
        );
        selection.reasoning_effort = Some(normalized);
        Ok(())
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        if let Some(local) = &self.inference {
            return local.available_efforts();
        }
        self.selection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .available_efforts()
    }

    fn active_explicit_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        if let Some(local) = &self.inference {
            return local.active_explicit_credential();
        }
        self.selection
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .explicit_credential()
    }

    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        if let Some(local) = &self.inference {
            return local.active_resolved_credential();
        }
        use jcode_provider_core::ResolvedCredential;
        match self.serving_account_key().as_deref() {
            Some("anthropic-api" | "openai-api") => Some(ResolvedCredential::ApiKey),
            Some(key) if matches!(key.split(':').next(), Some("claude" | "openai")) => {
                Some(ResolvedCredential::Oauth)
            }
            Some(_) => None,
            None => self.active_explicit_credential(),
        }
    }

    fn available_models_display(&self) -> Vec<String> {
        if let Some(local) = &self.inference {
            return local.available_models_display();
        }
        let mut seen = std::collections::HashSet::new();
        self.model_routes()
            .into_iter()
            .map(|route| route.model)
            .filter(|model| seen.insert(model.clone()))
            .collect()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        if let Some(local) = &self.inference {
            return local.model_routes();
        }
        routing_catalog::routes(&Self::vault_provider_keys())
    }

    async fn prefetch_models(&self) -> Result<()> {
        if let Some(local) = &self.inference {
            return local.prefetch_models().await;
        }
        routing_catalog::refresh(&Self::vault_provider_keys(), false).await
    }

    async fn refresh_model_catalog(&self) -> Result<crate::provider::ModelCatalogRefreshSummary> {
        if let Some(local) = &self.inference {
            return local.refresh_model_catalog().await;
        }
        let before_models = self.available_models_display();
        let before_routes = self.model_routes();
        routing_catalog::refresh(&Self::vault_provider_keys(), true).await?;
        Ok(crate::provider::summarize_model_catalog_refresh(
            before_models,
            self.available_models_display(),
            before_routes,
            self.model_routes(),
        ))
    }

    fn fork(&self) -> std::sync::Arc<dyn crate::provider::Provider> {
        std::sync::Arc::new(Self {
            gateway_url: self.gateway_url.clone(),
            grant: self.grant.clone(),
            inference: self.inference.as_ref().map(|p| p.fork()),
            grant_lifecycle: self.grant_lifecycle.clone(),
            selection: std::sync::Mutex::new(
                self.selection
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
            ),
            served_account: Default::default(),
            interrupts: Default::default(),
            execution: self.execution.fork(),
        })
    }
}

/// Turns gateway live progress into local stream events, rendering the remote
/// agent loop (text, reasoning, tool calls, tool results) like a local turn.
#[derive(Default)]
struct LiveRelay {
    /// Text forwarded from the legacy `text` field, before any event arrived.
    legacy_text: String,
    /// Live events already handled.
    events_seen: usize,
    /// Text received through events, including text already shown via `legacy_text`.
    event_text_len: usize,
    /// Assistant text shown since the last tool call. The gateway's final
    /// reply is the last assistant message, so it must extend this segment.
    segment: String,
    /// Whether any text was shown at all.
    shown_any: bool,
}

impl LiveRelay {
    fn advance(
        &mut self,
        p: &jcode_serverless::gateway::LiveTurnProgress,
        local_session: &str,
    ) -> Vec<crate::message::StreamEvent> {
        use crate::message::StreamEvent;
        use jcode_serverless::gateway::LiveTurnEvent as L;
        let mut out = Vec::new();
        if self.events_seen == 0 && p.events.is_empty() {
            // Older gateway: only cumulative text is available.
            if p.text.len() > self.legacy_text.len()
                && p.text.starts_with(self.legacy_text.as_str())
                && p.text.is_char_boundary(self.legacy_text.len())
            {
                let delta = p.text[self.legacy_text.len()..].to_string();
                self.legacy_text.push_str(&delta);
                self.push_text(delta, &mut out);
            }
            return out;
        }
        for event in p.events.iter().skip(self.events_seen) {
            self.events_seen += 1;
            match event.clone() {
                L::Text { text } => {
                    // Drop the part already shown through the legacy field.
                    let start = self.event_text_len;
                    self.event_text_len += text.len();
                    let skip = self.legacy_text.len().saturating_sub(start).min(text.len());
                    if let Some(delta) = text.get(skip..)
                        && !delta.is_empty()
                    {
                        self.push_text(delta.to_string(), &mut out);
                    }
                }
                L::Reasoning { text } => out.push(StreamEvent::ThinkingDelta(text)),
                L::ReasoningDone { duration_secs } => out.push(StreamEvent::ThinkingDone {
                    duration_secs: duration_secs.unwrap_or(0.0),
                }),
                L::ToolStart { id, name } => {
                    self.segment.clear();
                    out.push(StreamEvent::ToolUseStart { id, name });
                }
                L::ToolInput {
                    id: Some(id),
                    delta,
                } => out.push(StreamEvent::ToolInputDeltaFor { id, delta }),
                L::ToolInput { id: None, delta } => out.push(StreamEvent::ToolInputDelta(delta)),
                L::ToolExec { id } => out.push(StreamEvent::ToolUseEndFor { id }),
                L::ToolDone {
                    id,
                    output,
                    is_error,
                } => out.push(StreamEvent::ToolResult {
                    tool_use_id: id,
                    content: output,
                    is_error,
                }),
                L::Todos { payload } => {
                    if let Err(error) = crate::serverless_todos::apply(local_session, &payload) {
                        crate::logging::warn(&format!("Cannot mirror gateway todos: {error}"));
                    }
                }
                L::Interleaved {
                    content,
                    client_ids,
                } => {
                    self.segment.clear();
                    out.push(StreamEvent::SoftInterruptRelayed {
                        content,
                        client_ids,
                    });
                }
            }
        }
        out
    }

    fn push_text(&mut self, delta: String, out: &mut Vec<crate::message::StreamEvent>) {
        self.segment.push_str(&delta);
        self.shown_any = true;
        out.push(crate::message::StreamEvent::TextDelta(delta));
    }
}

fn build_http_client(gateway_url: &str) -> Result<reqwest::Client> {
    build_client(gateway_url, Some(Duration::from_secs(120)))
}

// Refresh before taking the upload snapshot, including inactive saved accounts.
// The high-level OAuth API serializes per account, reloads rotated tokens under
// its lock, guards permanent rejections, and persists successful refreshes.
const CLAUDE_BOOTSTRAP_REFRESH_MARGIN_MS: i64 = 300_000;
const CLAUDE_BOOTSTRAP_REFRESH_TIMEOUT: Duration = Duration::from_secs(20);

fn claude_bootstrap_refresh_needed(expires: i64, refresh: &str, now_ms: i64) -> bool {
    expires <= now_ms.saturating_add(CLAUDE_BOOTSTRAP_REFRESH_MARGIN_MS)
        && !refresh.trim().is_empty()
}

fn oauth_upload_is_live(expires_at: Option<i64>, now_ms: i64) -> bool {
    expires_at.is_none_or(|expires_at| expires_at > now_ms)
}

#[cfg(test)]
#[path = "account_slot_tests.rs"]
mod account_slot_tests;

/// Per-process count of hosted turns in flight, keyed by session.
mod in_flight {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    fn map() -> &'static Mutex<HashMap<String, usize>> {
        static MAP: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
        MAP.get_or_init(Default::default)
    }

    pub(super) struct Guard(String);
    impl Drop for Guard {
        fn drop(&mut self) {
            let mut map = map().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(count) = map.get_mut(&self.0) {
                *count -= 1;
                if *count == 0 {
                    map.remove(&self.0);
                }
            }
        }
    }

    /// Returns the guard and whether this is the only in-flight turn.
    pub(super) fn enter(session_id: &str) -> (Guard, bool) {
        let mut map = map().lock().unwrap_or_else(|e| e.into_inner());
        let count = map.entry(session_id.to_string()).or_default();
        *count += 1;
        (Guard(session_id.to_string()), *count == 1)
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn only_sole_in_flight_turn_may_supersede() {
            let (first, sole) = super::enter("in-flight-test");
            assert!(sole);
            let (_second, sole) = super::enter("in-flight-test");
            assert!(!sole);
            drop(first);
            drop(_second);
            assert!(super::enter("in-flight-test").1);
        }
    }
}

// Only explicit plan titles belong in turn metadata. Picker titles can fall
// back to a lane name or other session content.

fn bounded_plan_title(title: Option<&str>) -> Option<String> {
    let title = title?.trim();
    (!title.is_empty()).then(|| title[..title.floor_char_boundary(256)].to_owned())
}

const MISSING_VAULT_ACCOUNT: &str = "The selected account is missing from the cloud vault.";

/// Shown when a turn needs a provider credential but this machine has none.
/// Serverless turns run on the user's own Claude/ChatGPT login, so the only
/// fix is to sign in; "missing from the cloud vault" alone sent new users in
/// circles (some typed `jcode login` as a prompt).
const NO_LOCAL_PROVIDER_ACCOUNT: &str = "No AI provider account is signed in on this machine. Jcode serverless runs turns with your own Claude, ChatGPT, or API-key login: run `/login` (or `jcode login` in a terminal), then send your message again.";

fn is_missing_vault_account(error: &anyhow::Error) -> bool {
    error.to_string().starts_with(MISSING_VAULT_ACCOUNT)
}

/// Forwards user messages queued locally during a remote turn to the gateway,
/// which injects them at the remote agent's next safe point. Messages the
/// remote loop never confirms are restored to the local queue at turn end.
#[derive(Clone)]
struct InterleaveForwarder {
    queue: jcode_agent_runtime::SoftInterruptQueue,
    sent: std::sync::Arc<std::sync::Mutex<Vec<jcode_agent_runtime::SoftInterruptMessage>>>,
}

impl InterleaveForwarder {
    fn restore_unconfirmed(&self) {
        let pending = std::mem::take(&mut *self.sent.lock().unwrap_or_else(|e| e.into_inner()));
        self.requeue(pending);
    }
}

#[path = "serverless_client/interactive.rs"]
mod interactive;
pub use interactive::run_interactive_session;

#[cfg(test)]
#[path = "serverless_client_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "served_account_tests.rs"]
mod served_account_tests;

include!("serverless_client_helpers_01.rs");
include!("serverless_client_helpers_02.rs");
