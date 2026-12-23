//! Purpose: Construct tenant providers, read revision-bound vault slots and open native inference streams.
//! Invariants: Routing state is keyed by tenant and endpoint. Only an initial OAuth rejection can trigger one renewal on the same slot.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/serverless_runtime/byok.rs
//! ├── crates/jcode-app-core/src/serverless_runtime.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/byok/completion.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/exact_route.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/native_transport.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/routing.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/turn_usage.rs
//! ├── crates/jcode-base/src/auth/codex.rs
//! ├── crates/jcode-base/src/message.rs
//! ├── crates/jcode-base/src/provider/mod.rs
//! ├── crates/jcode-provider-core/src/lib.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: futures [runtime]
//! ├── external: reqwest [runtime]
//! ├── external: serde [runtime]
//! ├── external: serde_json [runtime]
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/serverless_runtime/byok.rs
//! ├── crates/jcode-app-core/src/serverless_runtime.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/byok/completion.rs
//! ├── crates/jcode-app-core/src/serverless_runtime_part_01_tests.rs
//! └── crates/jcode-app-core/src/serverless_runtime_tests.rs
use super::{
    Arc, Provider, ProviderFactory, Result, VaultRouteError, byok_request, exact_route,
    native_transport, routing, turn_usage,
};

mod completion;

/// Per-tenant BYOK provider that resolves the caller's own credential from the
/// out-of-process `jcode-auth-proxy` on each turn and calls the upstream model
/// API directly. The shared runtime holds ZERO static provider credentials.
pub(super) struct ByokTenantProvider {
    pub(super) proxy_endpoint: String,
    pub(super) grant: String,
    pub(super) provider_name: String,
    pub(super) client: reqwest::Client,
    pub(super) native_endpoint: Option<String>,
    pub(super) routing_state: Arc<std::sync::Mutex<routing::RoutingState>>,
    pub(super) vault_sync: jcode_serverless::gateway::LiveVaultSync,
    pub(super) vault_routes: jcode_serverless::gateway::LiveVaultRoutes,
    pub(super) exact_route: std::sync::Mutex<Option<exact_route::ExactRoute>>,
    pub(super) reasoning_effort: std::sync::RwLock<Option<String>>,
    pub(super) allow_account_failover: std::sync::atomic::AtomicBool,
    pub(super) retry_recoverable_rate_limits: std::sync::atomic::AtomicBool,
    /// Account key of the vault route that served the latest request.
    pub(super) served_account: Arc<std::sync::Mutex<Option<String>>>,
}

/// Only account-specific quota/auth failures can benefit from rotating the
/// same provider. Context-size and transport errors cannot.
pub(super) fn byok_error_should_rotate(error: &anyhow::Error) -> bool {
    let detail = format!("{error:#}");
    if native_transport::is_transport_error(error)
        || crate::network_retry::hosted_turn_stop(&detail).is_some()
    {
        return false;
    }
    if let Some(status) = jcode_provider_core::transport::native_http_status(&detail)
        && !matches!(status, 401 | 402 | 403 | 429)
    {
        return false;
    }
    jcode_provider_core::classify_failover_error_message(&detail).should_mark_provider_unavailable()
}

pub(super) fn byok_failure_cooldown(error: &anyhow::Error) -> std::time::Duration {
    // Match the local account router's five-minute runtime cooldown unless
    // the provider supplied a more precise reset hint.
    jcode_provider_core::retry_after::retry_after_from_error(error)
        .unwrap_or(std::time::Duration::from_secs(5 * 60))
}

pub(super) fn require_supported_byok_provider(provider: &str) -> Result<()> {
    anyhow::ensure!(
        matches!(provider, "anthropic" | "openai"),
        "unsupported serverless BYOK provider `{provider}`"
    );
    Ok(())
}

/// Request-local vault snapshot. No refresh token is ever exposed to the
/// shared runtime; OAuth lifecycle and rotation remain in AuthProxy.
pub(super) struct TenantCredential {
    pub(super) secret: String,
    pub(super) oauth: bool,
    pub(super) account_id: Option<String>,
    pub(super) slot: String,
    pub(super) routing_revision: Option<u64>,
}

pub(super) fn initial_auth_rejection(error: &anyhow::Error) -> bool {
    let message = error.to_string();
    jcode_provider_core::transport::native_http_status(&message).is_some_and(|status| {
        jcode_provider_core::transport::should_refresh_oauth(status, &message)
    })
}

#[derive(serde::Deserialize)]
pub(super) struct RoutingSnapshot {
    pub(super) routing: Option<jcode_provider_core::VaultRoutingManifest>,
    pub(super) routing_revision: u64,
}

impl ByokTenantProvider {
    fn note_served(&self, account_key: &str) {
        *self
            .served_account
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(account_key.to_string());
    }

    pub(super) fn record_success(
        &self,
        route: &jcode_provider_core::VaultAccountRoute,
        started: u64,
    ) -> Result<()> {
        self.note_served(&route.account_key);
        let mut state = self.routing_state.lock().unwrap_or_else(|e| e.into_inner());
        state.mark_success(route, started);
        state.persist()
    }

    pub(super) fn record_failure(
        &self,
        route: &jcode_provider_core::VaultAccountRoute,
        until: u64,
        observed: u64,
    ) -> Result<()> {
        let mut state = self.routing_state.lock().unwrap_or_else(|e| e.into_inner());
        state.mark_unavailable(route, until, observed);
        state.persist()
    }

    pub(super) async fn fetch_routing(&self) -> Result<Option<RoutingSnapshot>> {
        let response = self
            .client
            .get(format!(
                "{}/v1/vault/routing",
                self.proxy_endpoint.trim_end_matches('/')
            ))
            .header(jcode_serverless::auth_proxy::GRANT_HEADER, &self.grant)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("auth proxy routing unavailable"))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None); // Legacy proxy: primary only, never guess slots.
        }
        if !response.status().is_success() {
            anyhow::bail!("auth proxy routing unavailable ({})", response.status());
        }
        response
            .json()
            .await
            .map(Some)
            .map_err(|_| anyhow::anyhow!("malformed AuthProxy routing response"))
    }

    #[cfg(test)]
    pub(super) async fn fetch_secret_slot(
        &self,
        slot: &str,
        revision: Option<u64>,
    ) -> Result<TenantCredential> {
        self.fetch_secret_slot_with(slot, revision, None, None)
            .await
    }

    async fn complete_on_snapshot(
        &self,
        snapshot: Option<&RoutingSnapshot>,
        exact: Option<exact_route::ExactRoute>,
        revision_pin: &mut Option<String>,
        messages: &[crate::message::Message],
        tools: &[crate::message::ToolDefinition],
        system: &str,
    ) -> Result<crate::provider::EventStream> {
        let allow_model_fallback = exact
            .as_ref()
            .is_none_or(|r| r.allow_model_fallback == Some(true));
        let legacy_default = exact.as_ref().is_some_and(|r| {
            r.allow_model_fallback.is_none()
                && r.oauth == Some(true)
                && r.label.is_some()
                && r.model == jcode_provider_core::DEFAULT_OPENAI_MODEL
        });
        let model = exact
            .as_ref()
            .map(|route| route.model.clone())
            .unwrap_or_else(|| self.model());
        let request = byok_request::Completion {
            model: &model,
            messages,
            tools,
            system,
        };
        let revision = snapshot.map(|snapshot| snapshot.routing_revision);
        let manifest = snapshot.and_then(|snapshot| snapshot.routing.as_ref());
        let automatic_source = if self
            .allow_account_failover
            .load(std::sync::atomic::Ordering::Acquire)
        {
            exact
                .as_ref()
                .map(|exact| {
                    let manifest = manifest.ok_or_else(|| {
                        anyhow::anyhow!("automatic routes require a fresh vault routing manifest")
                    })?;
                    exact
                        .account_with_health(&self.provider_name, manifest, false)
                        .cloned()
                })
                .transpose()?
        } else {
            None
        };
        let automatic_candidates = automatic_source.as_ref().and_then(|source| {
            manifest.and_then(|manifest| {
                self.routing_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .candidates_for_source(
                        manifest,
                        &self.provider_name,
                        &source.account_key,
                        routing::now_unix_ms(),
                    )
                    .map(|routes| routes.into_iter().cloned().collect::<Vec<_>>())
            })
        });
        if let Some(exact) = exact.filter(|_| automatic_candidates.is_none()) {
            let manifest = manifest.ok_or_else(|| {
                anyhow::anyhow!("exact routes require a fresh vault routing manifest")
            })?;
            let route = exact.account(&self.provider_name, manifest)?;
            anyhow::ensure!(
                revision_pin
                    .as_ref()
                    .is_none_or(|key| key == &route.account_key),
                VaultRouteError::RevisionChanged
            );
            *revision_pin = Some(route.account_key.clone());
            return self
                .complete_single_route(route, revision, Some(exact), &request)
                .await;
        }
        let candidates = automatic_candidates.or_else(|| {
            manifest.and_then(|manifest| {
                self.routing_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .candidates(manifest, &self.provider_name, routing::now_unix_ms())
                    .map(|routes| routes.into_iter().cloned().collect::<Vec<_>>())
            })
        });
        let Some(mut candidates) = candidates else {
            let primary = manifest
                .filter(|manifest| {
                    manifest.version == jcode_provider_core::VAULT_ROUTING_MANIFEST_VERSION
                })
                .into_iter()
                .flat_map(|manifest| {
                    manifest.routes.iter().filter(|route| {
                        route.provider == self.provider_name && route.slot == self.provider_name
                    })
                })
                .collect::<Vec<_>>();
            anyhow::ensure!(primary.len() <= 1, "ambiguous primary vault route");
            if let Some(route) = primary.first() {
                return self
                    .complete_single_route(route, revision, None, &request)
                    .await;
            }
            // Legacy snapshots have no stable identity for health or rotation.
            let secret = {
                let read = self.vault_routes.read().await?;
                let secret = self
                    .fetch_secret_slot_with(&self.provider_name, revision, None, None)
                    .await?;
                read.reserve(None)?;
                secret
            };
            let accepted = self.complete_with_secret(&secret, true, &request).await?;
            return Ok(turn_usage::observe(request.model, None, accepted));
        };
        // Pool consent depends on the named source or implicit primary,
        // even when a higher-ranked alternate is tried first.
        let source = automatic_source.as_ref().or_else(|| {
            manifest.and_then(|m| {
                m.routes
                    .iter()
                    .find(|route| route.slot == self.provider_name)
            })
        });
        let mut attempted = std::collections::BTreeSet::new();
        let mut last_error = None;
        // A concurrent upload may also reorder the preferred pool or add a
        // metered key. Revalidate consent on the new snapshot, but resume the
        // interrupted credential lookup only for its original identity.
        if let Some(key) = revision_pin.as_ref() {
            candidates.retain(|route| &route.account_key == key);
            anyhow::ensure!(!candidates.is_empty(), VaultRouteError::RevisionChanged);
        }
        while !candidates.is_empty() {
            let route = candidates.remove(0);
            attempted.insert(route.account_key.clone());
            let request_started_at = routing::now_unix_ms();
            if !self
                .routing_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ready(&route, request_started_at)
            {
                continue;
            }
            *revision_pin = Some(route.account_key.clone());
            let secret = match self.fetch_route(&route, source, revision).await {
                Ok(secret) => secret,
                Err(error) if error.is::<VaultRouteError>() => return Err(error),
                Err(error) => return Err(last_error.unwrap_or(error)),
            };
            match self
                .complete_with_secret(&secret, allow_model_fallback, &request)
                .await
            {
                Ok(accepted) => {
                    self.record_success(&route, request_started_at)?;
                    return Ok(turn_usage::observe(request.model, Some(&route), accepted));
                }
                Err(error)
                    if legacy_default
                        && error.is::<jcode_provider_core::models::ChatGptModelUnavailable>()
                        && automatic_source
                            .as_ref()
                            .is_some_and(|r| r.account_key == route.account_key)
                        && !messages
                            .iter()
                            .any(|m| m.role == crate::message::Role::Assistant) =>
                {
                    return Err(byok_request::legacy_plan_offer(&route, messages));
                }
                Err(error) if byok_error_should_rotate(&error) => {
                    let delay = byok_failure_cooldown(&error);
                    let observed_at = routing::now_unix_ms();
                    let until = observed_at
                        .saturating_add(delay.as_millis().min(u128::from(u64::MAX)) as u64);
                    let mut state = self.routing_state.lock().unwrap_or_else(|e| e.into_inner());
                    state.mark_unavailable(&route, until, observed_at);
                    state.persist()?;
                    // Shared rank-aware rotation, never numeric slot guessing.
                    if let Some(manifest) = manifest {
                        let mut ordered: Vec<_> = manifest
                            .routes
                            .iter()
                            .filter(|candidate| candidate.provider == self.provider_name)
                            .collect();
                        state.rotate_after(&mut ordered, &route.account_key);
                        let ready = state.candidates_for_source(
                            manifest,
                            &self.provider_name,
                            automatic_source
                                .as_ref()
                                .map(|source| source.account_key.as_str())
                                .unwrap_or_else(|| {
                                    manifest
                                        .routes
                                        .iter()
                                        .find(|route| route.slot == self.provider_name)
                                        .map(|route| route.account_key.as_str())
                                        .unwrap_or("")
                                }),
                            routing::now_unix_ms(),
                        );
                        candidates = ordered
                            .into_iter()
                            .filter(|candidate| {
                                !attempted.contains(&candidate.account_key)
                                    && ready
                                        .iter()
                                        .flatten()
                                        .any(|ready| ready.account_key == candidate.account_key)
                            })
                            .cloned()
                            .collect();
                    }
                    last_error = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(last_error.unwrap_or_else(|| VaultRouteError::PoolUnavailable.into()))
    }
}

/// Default multi-tenant `ProviderFactory` that executes every turn strictly
/// using the tenant's own BYOK credential from `jcode-auth-proxy`.
pub fn byok_provider_factory() -> ProviderFactory {
    let client = reqwest::Client::new();
    // Scoped by authenticated tenant AND proxy endpoint. Never use a vault slot
    // alone as a cross-request key, and never store credentials in this map.
    type TenantRoutingStates =
        std::collections::BTreeMap<(String, String), Arc<std::sync::Mutex<routing::RoutingState>>>;
    let routing_states = Arc::new(std::sync::Mutex::new(TenantRoutingStates::new()));
    Arc::new(move |ctx, provider_name| {
        require_supported_byok_provider(provider_name)?;
        let jcode_serverless::CredentialTransport::AuthProxy { endpoint, grant } = ctx.transport()
        else {
            anyhow::bail!("serverless turn missing AuthProxy transport");
        };
        let state_key = (ctx.tenant_id().as_key().to_string(), endpoint.clone());
        let routing_state = {
            let mut states = routing_states.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(state) = states.get(&state_key) {
                Arc::clone(state)
            } else {
                let state = Arc::new(std::sync::Mutex::new(routing::RoutingState::restore(
                    ctx.store().clone(),
                )?));
                states.insert(state_key, Arc::clone(&state));
                state
            }
        };
        Ok(Arc::new(ByokTenantProvider {
            proxy_endpoint: endpoint.clone(),
            grant: grant.expose().to_string(),
            provider_name: provider_name.to_string(),
            client: client.clone(),
            native_endpoint: None,
            routing_state,
            vault_sync: jcode_serverless::gateway::LiveVaultSync::capture(),
            vault_routes: ctx.vault_routes().clone(),
            exact_route: std::sync::Mutex::new(None),
            served_account: Arc::default(),
            reasoning_effort: std::sync::RwLock::new(None),
            allow_account_failover: std::sync::atomic::AtomicBool::new(false),
            retry_recoverable_rate_limits: std::sync::atomic::AtomicBool::new(false),
        }))
    })
}
