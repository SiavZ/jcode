// Purpose: Hold provider state and select the exact upstream model and uploaded account.
// Invariants: Reject conflicting methods and retain saved OAuth labels independently of vault slot order.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker_part_01.rs
// ├── crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/resume_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/vault_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog_part_01.rs
// ├── crates/jcode-app-core/src/serverless_client/worker_callback_tests.rs
// └── crates/jcode-app-core/src/serverless_client_helpers_02.rs
//! Exact model/account selection for the gateway relay. Never infer account
//! identity from a numeric vault slot or discard a saved OAuth label.

use anyhow::{Result, bail, ensure};
use jcode_serverless::gateway::TurnRoute;

use super::{
    SERVERLESS_VAULT_KEYS_ENV, credential_lifecycle, exec_worker, live_relay,
    optional_serverless_env,
};

/// Provider backed by the remote multi-tenant `ServerlessGateway` so the full
/// local Jcode TUI can run turns seamlessly over HTTPS using `X-Jcode-Tenant-Grant`.
/// Catalogs retain the credential routes uploaded to this gateway.
pub struct ServerlessGatewayProvider {
    pub(super) inference: Option<std::sync::Arc<dyn crate::provider::Provider>>,
    pub(super) gateway_url: String,
    pub(super) grant: String,
    pub(super) grant_lifecycle: Option<credential_lifecycle::GrantLifecycle>,
    /// The upstream model and credential route are one atomic session-local selection.
    pub(super) selection: std::sync::Mutex<Selection>,
    pub(super) execution: std::sync::Arc<exec_worker::ExecutionWorker>,
    /// Display-only identity of the latest inference. Never used to select a route.
    pub(super) serving: std::sync::Arc<std::sync::Mutex<live_relay::ServingState>>,
    /// The agent's soft interrupt queue, drained into the running remote turn.
    pub(super) interrupts: std::sync::Mutex<Option<jcode_agent_runtime::SoftInterruptQueue>>,
}

impl ServerlessGatewayProvider {
    /// Return the uploaded provider keys for this session from the environment.
    /// Each entry is a pool key like `claude`, `claude:label`, `openai`,
    /// `openai:label`, `anthropic-api`, `openai-api`, `openrouter`, `gemini`.
    pub(crate) fn vault_provider_keys() -> Vec<String> {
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
    pub(super) fn pool_key_to_api_method(key: &str) -> String {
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
    pub(super) fn pool_key_display(key: &str) -> String {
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

#[derive(Clone)]
pub(super) struct Selection {
    pub provider: String,
    pub route: Option<TurnRoute>,
    pub allow_account_failover: bool,
    pub allow_model_fallback: bool,
    pub reasoning_effort: Option<String>,
}

/// Native vault routes are not arbitrary OpenAI-compatible endpoints. Reject
/// known mismatches without turning the offline catalog into an allowlist.
pub(super) fn compatible(provider: &str, method: Option<&str>, model: &str) -> bool {
    if model == jcode_provider_core::CHATGPT_WEB_MODEL
        || jcode_provider_core::is_model_picker_placeholder(model)
    {
        return false;
    }
    if matches!(
        (
            provider,
            jcode_provider_core::core_provider_for_model(model)
        ),
        ("openai", Some("claude" | "gemini")) | ("anthropic", Some("openai" | "gemini"))
    ) {
        return false;
    }
    !(method.is_some_and(|m| {
        matches!(
            jcode_provider_core::ModelRouteApiMethod::parse(m),
            jcode_provider_core::ModelRouteApiMethod::OpenAIOAuth
        )
    }) && jcode_provider_core::is_openai_api_only_pro_model(model))
}

impl ServerlessGatewayProvider {
    pub(super) fn lock_selection(&self) -> std::sync::MutexGuard<'_, Selection> {
        self.selection.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Selection {
    pub(super) fn available_efforts(&self) -> Vec<&'static str> {
        jcode_provider_core::inferred_reasoning_efforts(
            Some(&self.provider),
            self.route.as_ref().map(|route| route.model.as_str()),
        )
    }

    pub(super) fn effective_effort(&self) -> Option<String> {
        self.reasoning_effort.clone().or_else(|| {
            self.available_efforts()
                .contains(&"persistent")
                .then(|| "persistent".into())
        })
    }

    pub fn new(provider: String) -> Self {
        Self {
            provider,
            route: None,
            allow_account_failover: false,
            allow_model_fallback: true,
            reasoning_effort: None,
        }
    }

    pub fn select(&self, request: &str, gateway_url: &str) -> Result<Self> {
        let request = request.trim();
        ensure!(!request.is_empty(), "Serverless model must not be empty");
        let host = gateway_url
            .strip_prefix("https://")
            .or_else(|| gateway_url.strip_prefix("http://"))
            .unwrap_or(gateway_url);
        // Old serverless sessions saved the relay's display name as a model.
        // It is a provider default, not an upstream model identifier.
        let mut selected = self.select_spec(
            request
                .strip_suffix(&format!(" ({host})"))
                .unwrap_or(request),
        )?;
        // Old sessions persisted the credential but not its implicit account.
        // Restore them against this upload, not an unrelated machine login.
        selected.bind_implicit_subscription(&ServerlessGatewayProvider::vault_provider_keys());
        Ok(selected)
    }

    /// Choosing OAuth specifies the billing method, not a particular login.
    /// The uploaded primary comes first. Never skip an unidentified primary to
    /// guess another login, or turn a named pin into a pooled selection.
    pub(super) fn bind_implicit_subscription(&mut self, keys: &[String]) {
        let Some(route) = self.route.as_mut() else {
            return;
        };
        let family = match route.api_method.as_deref() {
            Some("openai-oauth") => "openai",
            Some("claude-oauth") => "claude",
            _ => return,
        };
        if let Some(key) = keys
            .iter()
            .find(|key| key.split(':').next() == Some(family))
        {
            let method = ServerlessGatewayProvider::pool_key_to_api_method(key);
            if jcode_provider_core::oauth_account_label(&method).is_some() {
                route.api_method = Some(method);
                self.allow_account_failover = true;
            }
        }
    }

    pub(super) fn select_spec(&self, request: &str) -> Result<Self> {
        if matches!(request, "anthropic" | "claude" | "openai") {
            return Ok(Self::new(
                if request == "claude" {
                    "anthropic"
                } else {
                    request
                }
                .into(),
            ));
        }
        let model_only = !request.contains(':');
        let (provider, model, method) = if let Some((prefix, model)) = request.split_once(':') {
            ensure!(
                !model.trim().is_empty(),
                "Serverless model must not be empty"
            );
            let base = prefix.split_once('@').map_or(prefix, |(base, _)| base);
            if prefix.contains('@') {
                ensure!(
                    jcode_provider_core::oauth_account_label(prefix).is_some(),
                    "Invalid saved-account route '{prefix}'"
                );
            }
            let provider = match base {
                "claude" | "anthropic" | "claude-oauth" | "claude-api" | "anthropic-api"
                | "anthropic-api-key" => "anthropic",
                "openai" | "openai-oauth" | "openai-api" | "openai-api-key" => "openai",
                _ => bail!("Unsupported serverless model route '{prefix}'"),
            };
            let method = if prefix.contains('@') {
                Some(prefix.to_string())
            } else {
                jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(prefix)
                    .map(|route| route.route_api_method().to_string())
            };
            (provider.to_string(), model.trim().to_string(), method)
        } else {
            // Bare model switches stay on this provider and credential route.
            // Restoring a persisted session uses the qualified request helper.
            (
                self.provider.clone(),
                request.to_string(),
                self.route
                    .as_ref()
                    .and_then(|route| route.api_method.clone()),
            )
        };
        ensure!(
            !model.chars().any(char::is_control),
            "Invalid serverless model"
        );
        ensure!(
            compatible(&provider, method.as_deref(), &model),
            "Model '{model}' cannot use this {provider} route. Choose a compatible model and account with /model. No request was sent."
        );
        let mut next = Self {
            provider,
            route: Some(TurnRoute {
                model,
                api_method: method,
            }),
            // A model-only change retains the current account policy as well
            // as its credential. Only an explicit route selection pins it.
            allow_account_failover: model_only && self.allow_account_failover,
            // Even selecting the same model by name is an explicit pin.
            allow_model_fallback: false,
            reasoning_effort: None,
        };
        next.reasoning_effort = self.reasoning_effort.clone().filter(|effort| {
            let levels = next.available_efforts();
            // Preserve ordinary effort on unknown aliases, never carry Astra mode across routes.
            levels.contains(&effort.as_str()) || (levels.is_empty() && effort != "persistent")
        });
        Ok(next)
    }

    pub fn account_label(&self) -> Option<String> {
        self.route
            .as_ref()?
            .api_method
            .as_deref()
            .and_then(jcode_provider_core::oauth_account_label)
            .map(str::to_string)
    }

    pub fn explicit_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        use jcode_provider_core::{ModelRouteApiMethod, ResolvedCredential};
        let method = self.route.as_ref()?.api_method.as_deref()?;
        match ModelRouteApiMethod::parse(method) {
            ModelRouteApiMethod::ClaudeOAuth | ModelRouteApiMethod::OpenAIOAuth => {
                Some(ResolvedCredential::Oauth)
            }
            ModelRouteApiMethod::AnthropicApiKey | ModelRouteApiMethod::OpenAIApiKey => {
                Some(ResolvedCredential::ApiKey)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
