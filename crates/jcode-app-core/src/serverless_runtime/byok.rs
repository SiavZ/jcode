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
//! └── crates/jcode-app-core/src/serverless_runtime/byok/completion.rs
use super::{
    Arc, Provider, ProviderFactory, Result, exact_route, native_transport, routing, turn_usage,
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
    pub(super) exact_route: std::sync::Mutex<Option<exact_route::ExactRoute>>,
    pub(super) reasoning_effort: std::sync::RwLock<Option<String>>,
    pub(super) allow_account_failover: std::sync::atomic::AtomicBool,
    /// Account key of the vault route that served the latest request.
    pub(super) served_account: Arc<std::sync::Mutex<Option<String>>>,
}

/// Only account-specific quota/auth failures can benefit from rotating the
/// same provider. Context-size and transport errors cannot.
pub(super) fn byok_error_should_rotate(error: &anyhow::Error) -> bool {
    if native_transport::is_transport_error(error) {
        return false;
    }
    jcode_provider_core::classify_failover_error_message(&format!("{error:#}"))
        .should_mark_provider_unavailable()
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
    slot: String,
    routing_revision: Option<u64>,
}

/// The manifest's stable identity is authoritative, including old OAuth
/// imports that predate expiry/id-token metadata in the vault.
pub(super) fn account_oauth_mode(provider: &str, account_key: &str) -> Result<bool> {
    if account_key == format!("{provider}-api") {
        return Ok(false);
    }
    let prefix = if provider == "anthropic" {
        "claude"
    } else {
        "openai"
    };
    anyhow::ensure!(
        account_key == prefix || account_key.starts_with(&format!("{prefix}:")),
        "unsupported credential identity in vault routing manifest"
    );
    Ok(true)
}

pub(super) fn initial_auth_rejection(error: &anyhow::Error) -> bool {
    let message = format!("{error:#}").to_ascii_lowercase();
    // Inspect the native transport's HTTP status prefix, not arbitrary error
    // bodies (a model/request error may itself quote the number 401).
    [
        "openai api error 401 ",
        "openai api error 401:",
        "anthropic api error (401 ",
        "anthropic api error (401)",
    ]
    .iter()
    .any(|prefix| message.contains(prefix))
}

#[derive(serde::Deserialize)]
struct RoutingSnapshot {
    routing: Option<jcode_provider_core::VaultRoutingManifest>,
    routing_revision: u64,
}

#[derive(Debug)]
pub(super) struct RoutingRevisionChanged;

impl std::fmt::Display for RoutingRevisionChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AuthProxy routing revision changed, retry the turn with a fresh snapshot")
    }
}

impl std::error::Error for RoutingRevisionChanged {}

impl ByokTenantProvider {
    fn note_served(&self, account_key: &str) {
        *self
            .served_account
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(account_key.to_string());
    }

    fn record_success(
        &self,
        route: &jcode_provider_core::VaultAccountRoute,
        started: u64,
    ) -> Result<()> {
        self.note_served(&route.account_key);
        let mut state = self.routing_state.lock().unwrap_or_else(|e| e.into_inner());
        state.mark_success(route, started);
        state.persist()
    }

    fn record_failure(
        &self,
        route: &jcode_provider_core::VaultAccountRoute,
        until: u64,
        observed: u64,
    ) -> Result<()> {
        let mut state = self.routing_state.lock().unwrap_or_else(|e| e.into_inner());
        state.mark_unavailable(route, until, observed);
        state.persist()
    }

    async fn fetch_routing(&self) -> Result<Option<RoutingSnapshot>> {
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

    async fn fetch_secret_slot_with(
        &self,
        slot: &str,
        revision: Option<u64>,
        oauth_hint: Option<bool>,
        rejected_secret: Option<&str>,
    ) -> Result<TenantCredential> {
        let url = format!(
            "{}/v1/vault/credential{}",
            self.proxy_endpoint.trim_end_matches('/'),
            if rejected_secret.is_some() {
                "/refresh"
            } else {
                ""
            },
        );
        let request = if let Some(rejected_secret) = rejected_secret {
            self.client
                .post(&url)
                .json(&serde_json::json!({"rejected_secret": rejected_secret}))
        } else {
            self.client.get(&url)
        };
        let resp = request
            .header(jcode_serverless::auth_proxy::GRANT_HEADER, &self.grant)
            .header(jcode_serverless::auth_proxy::PROVIDER_HEADER, slot)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("auth proxy credential unavailable"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            anyhow::bail!("no BYOK credential in AuthProxy for provider `{slot}` ({status})");
        }
        let val: serde_json::Value = resp
            .json()
            .await
            .map_err(|_| anyhow::anyhow!("malformed AuthProxy credential response"))?;
        if revision.is_some_and(|revision| val["routing_revision"].as_u64() != Some(revision)) {
            return Err(RoutingRevisionChanged.into());
        }
        let secret = val["secret"]
            .as_str()
            .filter(|secret| !secret.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("malformed AuthProxy credential response"))?
            .to_owned();
        let jwt_account = (self.provider_name == "openai")
            .then(|| crate::auth::codex::extract_account_id(&secret))
            .flatten();
        let oauth = oauth_hint.unwrap_or_else(|| {
            secret.starts_with("sk-ant-oat")
                || val["expires_at_unix_ms"].as_i64().is_some()
                || val["id_token"].as_str().is_some()
                || jwt_account.is_some()
        });
        anyhow::ensure!(
            self.provider_name != "openai"
                || oauth_hint.is_some()
                || oauth
                || secret.starts_with("sk-"),
            "OpenAI credential authentication type requires vault routing metadata"
        );
        Ok(TenantCredential {
            secret,
            oauth,
            account_id: val["account_id"]
                .as_str()
                .map(str::to_owned)
                .or(jwt_account),
            slot: slot.to_owned(),
            routing_revision: revision,
        })
    }
}

impl ByokTenantProvider {
    async fn complete_with_secret(
        &self,
        credential: &TenantCredential,
        model: &str,
        messages: &[crate::message::Message],
        tools: &[crate::message::ToolDefinition],
        system: &str,
    ) -> Result<crate::provider::EventStream> {
        let initial = self
            .complete_native(credential, model, messages, tools, system)
            .await;
        let error = match initial {
            Err(error) if credential.oauth && initial_auth_rejection(&error) => error,
            result => return result,
        };
        // Native preflight returns errors only before substantive output. Once
        // a stream is returned, neither refresh nor account failover may replay
        // its messages/tools. Refresh tokens remain exclusively in AuthProxy.
        let renewed = match self
            .fetch_secret_slot_with(
                &credential.slot,
                credential.routing_revision,
                Some(true),
                Some(&credential.secret),
            )
            .await
        {
            Ok(renewed) => renewed,
            Err(error) if error.is::<RoutingRevisionChanged>() => return Err(error),
            Err(_) => return Err(error.context("auth proxy OAuth renewal unavailable")),
        };
        if renewed.secret == credential.secret {
            return Err(error.context("auth proxy did not replace rejected credential"));
        }
        let redact_error = |error: anyhow::Error| {
            native_transport::sanitized_error(error, &|message| {
                message.replace(&credential.secret, "[REDACTED]")
            })
        };
        let stream = self
            .complete_native(&renewed, model, messages, tools, system)
            .await
            .map_err(redact_error)?;
        let rejected_secret = credential.secret.clone();
        use futures::StreamExt;
        Ok(Box::pin(stream.map(move |event| match event {
            Err(error) => Err(native_transport::sanitized_error(error, &|message| {
                message.replace(&rejected_secret, "[REDACTED]")
            })),
            Ok(crate::message::StreamEvent::Error {
                message,
                retry_after_secs,
            }) => Ok(crate::message::StreamEvent::Error {
                message: message.replace(&rejected_secret, "[REDACTED]"),
                retry_after_secs,
            }),
            event => event,
        })))
    }

    async fn complete_native(
        &self,
        credential: &TenantCredential,
        model: &str,
        messages: &[crate::message::Message],
        tools: &[crate::message::ToolDefinition],
        system: &str,
    ) -> Result<crate::provider::EventStream> {
        let provider = native_transport::instantiate(
            &self.provider_name,
            model,
            &credential.secret,
            credential.oauth,
            credential.account_id.clone(),
            self.native_endpoint.clone(),
        )?;
        if let Some(effort) = self.reasoning_effort() {
            provider.set_reasoning_effort(&effort)?;
        }
        native_transport::complete(
            provider,
            messages,
            tools,
            system,
            &credential.secret,
            &self.grant,
        )
        .await
        .map(|stream| turn_usage::observe(model, stream))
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
        let jcode_serverless::CredentialTransport::AuthProxy { endpoint, grant } = &ctx.transport
        else {
            anyhow::bail!("serverless turn missing AuthProxy transport");
        };
        let state_key = (ctx.tenant_id.as_key().to_string(), endpoint.clone());
        let routing_state = {
            let mut states = routing_states.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(state) = states.get(&state_key) {
                Arc::clone(state)
            } else {
                let state = Arc::new(std::sync::Mutex::new(routing::RoutingState::restore(
                    ctx.store.clone(),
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
            exact_route: std::sync::Mutex::new(None),
            served_account: Arc::default(),
            reasoning_effort: std::sync::RwLock::new(None),
            allow_account_failover: std::sync::atomic::AtomicBool::new(false),
        }))
    })
}
