//! Lightweight sidecar client for fast, cheap model calls.
//!
//! Used for memory relevance verification and other quick tasks that don't
//! need the full Agent SDK infrastructure.
//!
//! Automatically selects the best available backend:
//! - OpenAI (gpt-5.6-luna, reasoning=none) if Codex credentials are available
//! - Claude (claude-haiku-4-5-20241022) if Claude credentials are available

use crate::auth;
use anyhow::{Context, Result};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;

/// Fast/cheap OpenAI model used when Codex credentials are available.
pub const SIDECAR_OPENAI_MODEL: &str = "gpt-5.6-luna";
const SIDECAR_OPENAI_REASONING: &str = "none";
const SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL: &str = "gpt-5.4";
const SIDECAR_OPENAI_OAUTH_FALLBACK_REASONING: &str = "low";

/// Fast/cheap Claude model used when only Claude credentials are available.
const SIDECAR_CLAUDE_MODEL: &str = "claude-haiku-4-5-20251001";

/// OpenAI Responses API
const OPENAI_API_BASE: &str = "https://api.openai.com/v1";
const CHATGPT_API_BASE: &str = "https://chatgpt.com/backend-api/codex";
const OPENAI_RESPONSES_PATH: &str = "responses";
/// See `ORIGINATOR` in jcode-provider-openai-runtime: Jcode identifies itself.
const OPENAI_ORIGINATOR: &str = "jcode";

/// Claude Messages API endpoint (with beta=true for OAuth)
const CLAUDE_API_URL: &str = "https://api.anthropic.com/v1/messages?beta=true";

/// Claude Messages API endpoint for direct API-key access (no OAuth beta flag).
const CLAUDE_API_KEY_URL: &str = "https://api.anthropic.com/v1/messages";

/// Beta headers required for OAuth. No `claude-code-*` beta, see
/// `ANTHROPIC_OAUTH_BETA_HEADERS` in jcode-provider-core.
const OAUTH_BETA_HEADERS: &str = "oauth-2025-04-20";

/// Billing attribution block that Claude subscription (OAuth) requests need.
/// Anthropic strips it before the model sees it. No identity sentence is sent,
/// see `OAUTH_BILLING_HEADER` in jcode-provider-anthropic.
const CLAUDE_OAUTH_BILLING_BLOCK: &str =
    "x-anthropic-billing-header: cc_version=2.1.280; cc_entrypoint=sdk-cli; cch=33f85;";

/// Maximum tokens for sidecar responses (keep small for speed/cost)
const DEFAULT_MAX_TOKENS: u32 = 1024;

/// Whether retrying a failed sidecar request can reasonably succeed without a
/// configuration or credential change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarErrorKind {
    Transient,
    Permanent,
}

#[derive(Debug)]
struct SidecarHttpError {
    provider: &'static str,
    status: StatusCode,
    body: String,
}

impl fmt::Display for SidecarHttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} API error ({}): {}",
            self.provider, self.status, self.body
        )
    }
}

impl std::error::Error for SidecarHttpError {}

/// Classify a sidecar failure for retry policy. HTTP client/auth/request errors
/// are permanent; throttling, server failures, and transport failures are
/// transient. Unknown provider errors retain the conservative retry behavior.
pub fn classify_error(error: &anyhow::Error) -> SidecarErrorKind {
    if let Some(error) = error.downcast_ref::<SidecarHttpError>() {
        return classify_http_status(error.status);
    }
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<reqwest::Error>() {
            if let Some(status) = error.status() {
                return classify_http_status(status);
            }
            return SidecarErrorKind::Transient;
        }
    }

    // Provider-backed sidecars may not expose a typed HTTP error yet.
    let message = error.to_string().to_ascii_lowercase();
    if [
        "400",
        "401",
        "403",
        "404",
        "bad request",
        "unauthorized",
        "forbidden",
        "not_found_error",
    ]
    .iter()
    .any(|needle| message.contains(needle))
    {
        SidecarErrorKind::Permanent
    } else {
        SidecarErrorKind::Transient
    }
}

fn classify_http_status(status: StatusCode) -> SidecarErrorKind {
    if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
        SidecarErrorKind::Transient
    } else if status.is_client_error() {
        SidecarErrorKind::Permanent
    } else {
        SidecarErrorKind::Transient
    }
}

/// Which backend the sidecar is using
#[derive(Debug, Clone, Copy, PartialEq)]
enum SidecarBackend {
    OpenAI,
    Claude,
    /// Dispatch through the live agent provider (`crate::provider::active_provider_fork`).
    /// Used when neither OpenAI nor Claude OAuth credentials are present but the
    /// user is running on another provider (Copilot, Antigravity, Gemini,
    /// Cursor, Bedrock, OpenRouter). This is what makes the memory sidecar work
    /// on ALL providers instead of only the two with dedicated HTTP clients.
    Provider,
}

/// Lightweight client for fast sidecar calls
#[derive(Clone)]
pub struct Sidecar {
    client: reqwest::Client,
    model: String,
    max_tokens: u32,
    backend: SidecarBackend,
    /// Provider snapshot selected with the model. Keeping the fork here avoids
    /// re-resolving a mutable global provider between sidecar construction and
    /// dispatch, which can lose an OpenAI-compatible profile and fall back to
    /// the OpenRouter default model.
    provider: Option<Arc<dyn crate::provider::Provider>>,
    /// Optional explicit reasoning effort override (OpenAI Responses API).
    /// When `Some`, this effort is always sent; when `None`, the default
    /// per-model behavior applies. Used by the memory benchmark to pin
    /// GPT-5.5 with no thinking.
    reasoning_override: Option<String>,
}

impl Sidecar {
    /// Create a new sidecar client, auto-selecting the best available backend.
    /// Prefers OpenAI (GPT-5.6 Luna with no reasoning) if creds exist, falls back to Claude.
    pub fn new() -> Self {
        let configured_model = crate::config::config().agents.memory_model.clone();
        Self::with_configured_model(configured_model)
    }

    pub fn for_session(session: &crate::session::Session) -> Self {
        let model = session
            .effective_agent_model("memory", crate::config::Config::load().agents.memory_model);
        let inherit = model.as_deref() == Some("inherit");
        let model = if inherit {
            session.model.clone()
        } else {
            model
        };
        if let Some(model) = model.as_deref()
            && let Some(provider) = crate::provider::active_provider_fork()
        {
            let request = if inherit {
                crate::provider::MultiProvider::model_switch_request_for_session_route(
                    model,
                    session.provider_key.as_deref(),
                    session.route_api_method.as_deref(),
                )
            } else {
                model.to_string()
            };
            if crate::provider::set_model_with_auth_refresh(provider.as_ref(), &request).is_ok() {
                return Self {
                    client: crate::provider::shared_http_client(),
                    model: provider.model(),
                    max_tokens: DEFAULT_MAX_TOKENS,
                    backend: SidecarBackend::Provider,
                    provider: Some(provider),
                    reasoning_override: None,
                };
            }
        }
        // No live routing provider: retain extraction auto-selection as fallback
        // for unsupported coordinator models and strip transport prefixes for
        // the dedicated OpenAI/Claude clients.
        let model = model.map(|model| {
            model
                .split_once(':')
                .map(|(_, id)| id.to_string())
                .unwrap_or(model)
        });
        Self::with_configured_model(model)
    }

    fn with_configured_model(configured_model: Option<String>) -> Self {
        let (backend, model, provider) = if let Some(model) = configured_model {
            match crate::provider::provider_for_model(&model) {
                Some("openai") => (SidecarBackend::OpenAI, model, None),
                Some("claude") => (SidecarBackend::Claude, model, None),
                _ => {
                    crate::logging::warn(&format!(
                        "Ignoring unsupported memory sidecar model override '{}'; expected an OpenAI or Claude model",
                        model
                    ));
                    Self::auto_select_backend()
                }
            }
        } else {
            Self::auto_select_backend()
        };

        Self {
            client: crate::provider::shared_http_client(),
            model,
            max_tokens: DEFAULT_MAX_TOKENS,
            backend,
            provider,
            reasoning_override: None,
        }
    }

    /// Pick the best available sidecar backend.
    ///
    /// Preference order:
    /// 1. OpenAI GPT-5.6 Luna at reasoning=none if Codex creds exist.
    /// 2. Claude haiku (dedicated fast/cheap OAuth path) if Claude creds exist.
    /// 3. The live agent provider (works for EVERY provider jcode supports:
    ///    Copilot, Antigravity, Gemini, Cursor, Bedrock, OpenRouter, and even
    ///    OpenAI/Claude API-key setups), dispatched via `complete_simple`.
    ///
    /// Only when no provider is registered at all do we fall back to Claude,
    /// which then fails on use with a clear credentials error.
    fn auto_select_backend() -> (
        SidecarBackend,
        String,
        Option<Arc<dyn crate::provider::Provider>>,
    ) {
        if auth::codex::load_credentials().is_ok() {
            (
                SidecarBackend::OpenAI,
                SIDECAR_OPENAI_MODEL.to_string(),
                None,
            )
        } else if auth::claude::load_credentials().is_ok() {
            (
                SidecarBackend::Claude,
                SIDECAR_CLAUDE_MODEL.to_string(),
                None,
            )
        } else if let Some(provider) = crate::provider::active_provider_fork() {
            // Dispatch through whatever provider the user is running on. The
            // model string is informational here; the provider already has the
            // user's selected model and routes accordingly.
            (SidecarBackend::Provider, provider.model(), Some(provider))
        } else {
            // No credentials and no live provider: default to Claude so the
            // eventual error message is actionable.
            (
                SidecarBackend::Claude,
                SIDECAR_CLAUDE_MODEL.to_string(),
                None,
            )
        }
    }

    /// Whether a usable LLM backend is actually reachable for the sidecar right
    /// now. Unlike [`Sidecar::auto_select_backend`] this does NOT fall back to a
    /// Claude placeholder when nothing is logged in: it returns `true` only when
    /// real Codex/Claude credentials exist or a live agent provider is
    /// registered.
    ///
    /// Re-evaluated live (reads credentials/provider state on each call) so that
    /// adding or removing a login is reflected without a restart. This is the
    /// signal the memory system uses to decide whether the LLM precision judge
    /// can run; if it returns `false`, memory's sidecar mode is treated as
    /// unavailable rather than silently degrading to the no-LLM path.
    pub fn llm_backend_available() -> bool {
        auth::codex::load_credentials().is_ok()
            || auth::claude::load_credentials().is_ok()
            || crate::provider::active_provider_fork().is_some()
    }

    /// Return the currently selected sidecar model name.
    pub fn model_name(&self) -> &str {
        &self.model
    }

    /// Construct a sidecar pinned to a specific Claude model (used by the
    /// memory recall benchmark judge so the relevance labels come from a strong,
    /// fixed model regardless of the user's configured memory model).
    pub fn with_claude_model(model: impl Into<String>) -> Self {
        Self {
            client: crate::provider::shared_http_client(),
            model: model.into(),
            max_tokens: DEFAULT_MAX_TOKENS,
            backend: SidecarBackend::Claude,
            provider: None,
            reasoning_override: None,
        }
    }

    /// Construct a sidecar pinned to a specific OpenAI model via Codex/OpenAI
    /// OAuth, with an optional explicit reasoning effort (e.g. "none"/"minimal"
    /// for no-thinking). Used by the memory recall benchmark judge.
    pub fn with_openai_model(model: impl Into<String>, reasoning_effort: Option<String>) -> Self {
        Self {
            client: crate::provider::shared_http_client(),
            model: model.into(),
            max_tokens: DEFAULT_MAX_TOKENS,
            backend: SidecarBackend::OpenAI,
            provider: None,
            reasoning_override: reasoning_effort,
        }
    }

    /// Return the currently selected backend label.
    pub fn backend_name(&self) -> &'static str {
        match self.backend {
            SidecarBackend::OpenAI => "openai",
            SidecarBackend::Claude => "claude",
            SidecarBackend::Provider => "provider",
        }
    }

    /// Simple completion - send a prompt, get a response.
    /// Routes to the correct API based on the detected backend.
    pub async fn complete(&self, system: &str, user_message: &str) -> Result<String> {
        match self.backend {
            SidecarBackend::OpenAI => self.complete_openai(system, user_message).await,
            SidecarBackend::Claude => self.complete_claude(system, user_message).await,
            SidecarBackend::Provider => self.complete_via_provider(system, user_message).await,
        }
    }

    /// Complete via the live agent provider (`complete_simple_with_usage`).
    ///
    /// This is the universal path: it works for every provider jcode supports,
    /// because `complete_simple_with_usage` is a default method on `Provider` that
    /// collects the streamed `TextDelta`s into a single string. The provider was
    /// forked at construction time, so it carries the user's selected model.
    async fn complete_via_provider(&self, system: &str, user_message: &str) -> Result<String> {
        let provider = self.provider.as_ref().context(
            "No active provider registered for sidecar; memory features require a logged-in provider",
        )?;
        let (text, usage) = provider
            .complete_simple_with_usage(user_message, system)
            .await
            .inspect_err(|error| {
                crate::telemetry::record_simple_completion_failure_usage(
                    None,
                    crate::telemetry::UsageSource::Sidecar,
                    error,
                );
            })
            .context("Sidecar completion via active provider failed")?;
        crate::telemetry::record_simple_completion_usage(
            None,
            provider.name(),
            &provider.model(),
            crate::telemetry::UsageSource::Sidecar,
            usage,
        );
        Ok(text)
    }

    /// Complete via OpenAI Responses API.
    ///
    /// - Direct API key mode: non-streaming, simple JSON response.
    /// - ChatGPT OAuth mode: streaming SSE (required by chatgpt.com endpoint).
    ///   Prefer codex-spark there too, but fall back to GPT-5.4 with low
    ///   reasoning if spark is unavailable for the current account.
    async fn complete_openai(&self, system: &str, user_message: &str) -> Result<String> {
        let creds = auth::codex::load_credentials()
            .context("Failed to load OpenAI/Codex credentials for sidecar")?;

        let is_chatgpt_mode = !creds.refresh_token.is_empty() || creds.id_token.is_some();
        let base = if is_chatgpt_mode {
            CHATGPT_API_BASE
        } else {
            OPENAI_API_BASE
        };
        let url = format!("{}/{}", base.trim_end_matches('/'), OPENAI_RESPONSES_PATH);

        let (primary_model, resolved_reasoning) =
            resolve_openai_request_model(&self.model, is_chatgpt_mode);
        // An explicit reasoning override (e.g. benchmark judge pinning GPT-5.5
        // to no-thinking) always wins over the per-model default.
        let primary_reasoning: Option<&str> =
            self.reasoning_override.as_deref().or(resolved_reasoning);

        match self
            .complete_openai_with_model(
                &url,
                creds.access_token.as_str(),
                creds.account_id.as_deref(),
                is_chatgpt_mode,
                system,
                user_message,
                primary_model,
                primary_reasoning,
            )
            .await
        {
            Ok(text) => {
                crate::provider::clear_model_unavailable_for_account(primary_model);
                Ok(text)
            }
            Err(OpenAiSidecarError::Api { status, body })
                if is_chatgpt_mode
                    && primary_model == SIDECAR_OPENAI_MODEL
                    && is_openai_model_unavailable(status, &body) =>
            {
                let reason = classify_openai_model_unavailable(status, &body)
                    .unwrap_or_else(|| format!("model denied by OpenAI API (status {})", status));
                crate::provider::record_model_unavailable_for_account(primary_model, &reason);
                crate::logging::info(&format!(
                    "Sidecar fallback: {} unavailable in ChatGPT OAuth mode; retrying {} with reasoning={} ({})",
                    primary_model,
                    SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL,
                    SIDECAR_OPENAI_OAUTH_FALLBACK_REASONING,
                    reason
                ));

                let fallback = self
                    .complete_openai_with_model(
                        &url,
                        creds.access_token.as_str(),
                        creds.account_id.as_deref(),
                        is_chatgpt_mode,
                        system,
                        user_message,
                        SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL,
                        Some(SIDECAR_OPENAI_OAUTH_FALLBACK_REASONING),
                    )
                    .await;

                match fallback {
                    Ok(text) => {
                        crate::provider::clear_model_unavailable_for_account(
                            SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL,
                        );
                        Ok(text)
                    }
                    Err(OpenAiSidecarError::Api { status, body })
                        if is_openai_model_unavailable(status, &body)
                            && auth::claude::load_credentials().is_ok() =>
                    {
                        // Both GPT-5.6 Luna and the gpt-5.4 OAuth
                        // fallback are denied for this ChatGPT account. Rather
                        // than dead-end the sidecar, fall back to Claude haiku
                        // when Claude credentials are available.
                        let reason = classify_openai_model_unavailable(status, &body)
                            .unwrap_or_else(|| {
                                format!("model denied by OpenAI API (status {})", status)
                            });
                        crate::provider::record_model_unavailable_for_account(
                            SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL,
                            &reason,
                        );
                        crate::logging::info(&format!(
                            "Sidecar fallback: {} also unavailable in ChatGPT OAuth mode; falling back to Claude {} ({})",
                            SIDECAR_OPENAI_OAUTH_FALLBACK_MODEL, SIDECAR_CLAUDE_MODEL, reason
                        ));
                        let claude = Self {
                            client: self.client.clone(),
                            model: SIDECAR_CLAUDE_MODEL.to_string(),
                            max_tokens: self.max_tokens,
                            backend: SidecarBackend::Claude,
                            provider: None,
                            reasoning_override: None,
                        };
                        claude.complete_claude(system, user_message).await
                    }
                    Err(err) => Err(err.into_anyhow()),
                }
            }
            Err(err) => Err(err.into_anyhow()),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "OpenAI sidecar call needs endpoint, auth, account, mode, prompts, model, and reasoning effort"
    )]
    async fn complete_openai_with_model(
        &self,
        url: &str,
        access_token: &str,
        account_id: Option<&str>,
        is_chatgpt_mode: bool,
        system: &str,
        user_message: &str,
        model: &str,
        reasoning_effort: Option<&str>,
    ) -> std::result::Result<String, OpenAiSidecarError> {
        let request = build_openai_request(
            model,
            system,
            user_message,
            is_chatgpt_mode,
            reasoning_effort,
        );

        let mut builder = self
            .client
            .post(url)
            .header("Authorization", format!("Bearer {}", access_token))
            .header("Content-Type", "application/json");

        if is_chatgpt_mode {
            builder = builder.header("originator", OPENAI_ORIGINATOR);
            if let Some(account_id) = account_id {
                builder = builder.header("chatgpt-account-id", account_id);
            }
        }

        // RequestBuilder owns the serialized body. Release the duplicate JSON tree
        // before waiting for the response (which can include a long SSE stream).
        let builder = builder.json(&request);
        drop(request);
        let response = builder
            .send()
            .await
            .context("Failed to send request to OpenAI API")
            .map_err(OpenAiSidecarError::other)?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(OpenAiSidecarError::Api { status, body });
        }

        if is_chatgpt_mode {
            collect_openai_sse_text(response, model)
                .await
                .map_err(OpenAiSidecarError::other)
        } else {
            let result: serde_json::Value = response
                .json()
                .await
                .context("Failed to parse OpenAI API response")
                .map_err(OpenAiSidecarError::other)?;
            record_openai_sidecar_usage(model, Some(&result), None);
            extract_openai_response_text(&result).map_err(OpenAiSidecarError::other)
        }
    }

    /// Complete via Claude Messages API
    async fn complete_claude(&self, system: &str, user_message: &str) -> Result<String> {
        // Respect the runtime's pinned Anthropic credential mode. The main agent
        // may be running in API-key mode (`claude-api`), where the org forbids
        // OAuth and Anthropic returns a 403 "OAuth authentication is currently
        // not allowed for this organization." The sidecar previously hardcoded
        // the OAuth path, so memory calls (consensus judge, extraction) failed
        // even though the main agent worked fine on the API key. Mirror the main
        // provider's resolution: use the direct API key when API-key mode is
        // pinned (or when no OAuth credentials exist but a key does), and fall
        // back to the API key if an OAuth request is rejected as forbidden.
        if anthropic_sidecar_prefers_api_key()
            && let Ok(key) = crate::provider::anthropic::load_anthropic_api_key()
        {
            return self
                .complete_claude_api_key(system, user_message, &key)
                .await;
        }

        match self.complete_claude_oauth(system, user_message).await {
            Ok(text) => Ok(text),
            Err(err) if is_anthropic_oauth_forbidden(&err) => {
                match crate::provider::anthropic::load_anthropic_api_key() {
                    Ok(key) => {
                        crate::logging::info(
                            "Sidecar Claude: OAuth forbidden for organization; falling back to API key",
                        );
                        self.complete_claude_api_key(system, user_message, &key)
                            .await
                    }
                    Err(_) => Err(err),
                }
            }
            Err(err) => Err(err),
        }
    }

    /// OAuth (Claude subscription) completion path.
    async fn complete_claude_oauth(&self, system: &str, user_message: &str) -> Result<String> {
        let creds = auth::claude::load_credentials()
            .context("Failed to load Claude credentials for sidecar")?;

        let request = ClaudeMessagesRequest {
            model: &self.model,
            max_tokens: self.max_tokens,
            system: build_claude_system_param(system),
            messages: vec![ClaudeMessage {
                role: "user",
                content: user_message,
            }],
        };

        let builder = crate::provider::anthropic::apply_oauth_attribution_headers(
            self.client
                .post(CLAUDE_API_URL)
                .header("Authorization", format!("Bearer {}", creds.access_token))
                .header(
                    "User-Agent",
                    crate::provider::anthropic::CLAUDE_CLI_USER_AGENT,
                )
                .header("anthropic-version", "2023-06-01")
                .header("anthropic-beta", OAUTH_BETA_HEADERS)
                .header("content-type", "application/json")
                .json(&request),
            &crate::provider::anthropic::new_oauth_request_id(),
        );
        drop(request);
        let response = builder
            .send()
            .await
            .context("Failed to send request to Claude API")?;

        Self::parse_claude_response(response, &self.model).await
    }

    /// Direct API-key completion path (`x-api-key`).
    ///
    /// Unlike the OAuth path this must NOT inject the "You are Claude Code"
    /// identity spoof: that block is only valid for the OAuth/subscription
    /// endpoint and a direct API key talks to the standard Messages API.
    async fn complete_claude_api_key(
        &self,
        system: &str,
        user_message: &str,
        api_key: &str,
    ) -> Result<String> {
        let request = ClaudeMessagesRequest {
            model: &self.model,
            max_tokens: self.max_tokens,
            system: build_claude_api_key_system_param(system),
            messages: vec![ClaudeMessage {
                role: "user",
                content: user_message,
            }],
        };

        let builder = self
            .client
            .post(CLAUDE_API_KEY_URL)
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .header("anthropic-beta", "prompt-caching-2024-07-31")
            .header("content-type", "application/json")
            .json(&request);
        drop(request);
        let response = builder
            .send()
            .await
            .context("Failed to send request to Claude API")?;

        Self::parse_claude_response(response, &self.model).await
    }

    /// Shared response parsing for both Claude credential paths.
    async fn parse_claude_response(response: reqwest::Response, model: &str) -> Result<String> {
        if !response.status().is_success() {
            let status = response.status();
            let error_text = response.text().await.unwrap_or_default();
            return Err(SidecarHttpError {
                provider: "Claude",
                status,
                body: error_text,
            }
            .into());
        }

        let result: ClaudeMessagesResponse = response
            .json()
            .await
            .context("Failed to parse Claude API response")?;

        if let Some(usage) = result.usage.as_ref() {
            crate::telemetry::record_provider_usage_with_model_attribution(
                None,
                "claude",
                model,
                jcode_provider_core::nonempty_response_model(result.model.as_deref()),
                crate::telemetry::UsageSource::Sidecar,
                crate::telemetry::ProviderUsage {
                    input_tokens: usage.input_tokens,
                    output_tokens: usage.output_tokens,
                    cache_read_input_tokens: usage.cache_read_input_tokens,
                    cache_creation_input_tokens: usage.cache_creation_input_tokens,
                },
            );
        }

        let text = result
            .content
            .into_iter()
            .filter_map(|block| {
                if let ClaudeContentBlock::Text { text } = block {
                    Some(text)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("");

        Ok(text)
    }

    /// Check if a memory is relevant to the current context
    /// Returns (is_relevant, explanation)
    pub async fn check_relevance(
        &self,
        memory_content: &str,
        current_context: &str,
    ) -> Result<(bool, String)> {
        let system = r#"You are a memory relevance checker. Your job is to determine if a stored memory is relevant to the current context.

Respond in this exact format:
RELEVANT: yes/no
REASON: <brief explanation>

Be conservative - only say "yes" if the memory would actually be useful for the current task."#;

        let prompt = format!(
            "## Stored Memory\n{}\n\n## Current Context\n{}\n\nIs this memory relevant to the current context?",
            memory_content, current_context
        );

        let response = self.complete(system, &prompt).await?;

        // Parse response
        let mut is_relevant = false;
        for line in response.lines() {
            let line = line.trim();
            if line.len() >= 9 && line[..9].eq_ignore_ascii_case("relevant:") {
                let value = line[9..].trim();
                is_relevant = value.eq_ignore_ascii_case("yes") || value.starts_with("yes");
                break;
            }
        }
        let reason = response
            .lines()
            .find(|line| line.to_lowercase().starts_with("reason:"))
            .map(|line| line.trim_start_matches(|c: char| !c.is_alphabetic()).trim())
            .unwrap_or(&response)
            .to_string();

        Ok((is_relevant, reason))
    }

    /// Check if new information contradicts existing information
    /// Returns true if the two statements are contradictory
    pub async fn check_contradiction(
        &self,
        new_content: &str,
        existing_content: &str,
    ) -> Result<bool> {
        let system = "You are a contradiction detector. Given two statements, determine if the new information directly contradicts the existing information. Reply with exactly YES or NO.";

        let prompt = format!(
            "## Existing Information\n{}\n\n## New Information\n{}\n\nDoes the new information contradict the existing information?",
            existing_content, new_content
        );

        let response = self.complete(system, &prompt).await?;
        let trimmed = response.trim().to_uppercase();
        Ok(trimmed.starts_with("YES"))
    }

    /// Extract memories from a session transcript
    pub async fn extract_memories(&self, transcript: &str) -> Result<Vec<ExtractedMemory>> {
        self.extract_memories_with_existing(transcript, &[]).await
    }

    /// Extract memories from a session transcript, aware of what's already stored.
    pub async fn extract_memories_with_existing(
        &self,
        transcript: &str,
        existing: &[String],
    ) -> Result<Vec<ExtractedMemory>> {
        let mut system = String::from(
            r#"You are a memory extraction assistant. Extract important NEW learnings from the conversation that should be remembered for future sessions.

Categories (use EXACTLY one of these):
- fact: Technical facts about the codebase, architecture, patterns, dependencies, tools, environment
- preference: User preferences, workflow habits, UX expectations, coding style, conventions, how they want the assistant to behave
- correction: Mistakes that were corrected, bugs found and fixed, wrong assumptions, things the user corrected
- entity: Named entities worth tracking - people, projects, services, repos, teams

Categorization rules:
- If it describes what the USER WANTS or HOW THEY LIKE THINGS, it is "preference", not "fact"
- If it describes a BUG FIX or MISTAKE, it is "correction", not "fact"
- "fact" is for objective technical information about code/systems, not user behavior

IMPORTANT - Do NOT extract:
- Transient debugging details, compile errors, or intermediate build steps
- Specific commit hashes, git operations, or "changes were committed/pushed" details
- Line-by-line code changes like "X was updated to Y in file Z" - these belong in git history, not memory
- Self-evident project context (e.g., the project name, repo URL, language) that is already in the system prompt
- Redundant variations of information already known (check the "Already known" list carefully)

Quality bar: Only extract information that would ACTUALLY BE USEFUL if recalled in a future session on a different topic. Ask: "Would a developer benefit from knowing this weeks from now?"

For each memory, output in this format (one per line):
CATEGORY|CONTENT|TRUST

Where:
- CATEGORY is one of: fact, preference, correction, entity
- CONTENT is a concise statement (1-2 sentences max, under 200 characters preferred)
- TRUST is one of: high (user stated), medium (observed), low (inferred)

Output ONLY the formatted lines, no other text. If no NEW memories worth extracting, output nothing."#,
        );

        if !existing.is_empty() {
            system.push_str("\n\nAlready known (do NOT re-extract these or close paraphrases):\n");
            for mem in existing.iter().take(80) {
                system.push_str("- ");
                system.push_str(crate::util::truncate_str(mem, 150));
                system.push('\n');
            }
        }

        let response = self.complete(&system, transcript).await?;

        let memories = response
            .lines()
            .filter(|line| line.contains('|'))
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('|').collect();
                if parts.len() >= 3 {
                    Some(ExtractedMemory {
                        category: parts[0].trim().to_lowercase(),
                        content: parts[1].trim().to_string(),
                        trust: parts[2].trim().to_lowercase(),
                    })
                } else {
                    None
                }
            })
            .collect();

        Ok(memories)
    }
}

impl Default for Sidecar {
    fn default() -> Self {
        Self::new()
    }
}

/// The public model constant for backward compatibility in tests.
#[cfg(test)]
pub const SIDECAR_FAST_MODEL: &str = SIDECAR_OPENAI_MODEL;

#[path = "sidecar/response_helpers.rs"]
mod response_helpers;
use response_helpers::{
    anthropic_sidecar_prefers_api_key, build_claude_api_key_system_param,
    build_claude_system_param, build_openai_request, classify_openai_model_unavailable,
    collect_openai_sse_text, extract_openai_response_text, is_anthropic_oauth_forbidden,
    is_openai_model_unavailable, record_openai_sidecar_usage, resolve_openai_request_model,
};
#[cfg(test)]
use response_helpers::{openai_sidecar_response_model, parse_openai_usage};
enum OpenAiSidecarError {
    Api { status: StatusCode, body: String },
    Other(anyhow::Error),
}

impl OpenAiSidecarError {
    fn other(err: anyhow::Error) -> Self {
        Self::Other(err)
    }

    fn into_anyhow(self) -> anyhow::Error {
        match self {
            Self::Api { status, body } => SidecarHttpError {
                provider: "OpenAI",
                status,
                body,
            }
            .into(),
            Self::Other(err) => err,
        }
    }
}

/// A memory extracted by the sidecar
#[derive(Debug, Clone)]
pub struct ExtractedMemory {
    pub category: String,
    pub content: String,
    pub trust: String,
}

#[derive(Deserialize)]
struct SseEvent {
    #[serde(rename = "type")]
    kind: String,
    delta: Option<String>,
    error: Option<serde_json::Value>,
    #[serde(default)]
    response: Option<serde_json::Value>,
}

// Claude API types

#[derive(Serialize)]
struct ClaudeMessagesRequest<'a> {
    model: &'a str,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<ClaudeApiSystem<'a>>,
    messages: Vec<ClaudeMessage<'a>>,
}

#[derive(Serialize)]
struct ClaudeMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ClaudeApiSystem<'a> {
    Blocks(Vec<ClaudeApiSystemBlock<'a>>),
}

#[derive(Serialize)]
struct ClaudeApiSystemBlock<'a> {
    #[serde(rename = "type")]
    block_type: &'static str,
    text: &'a str,
}

#[derive(Deserialize)]
struct ClaudeMessagesResponse {
    model: Option<String>,
    content: Vec<ClaudeContentBlock>,
    usage: Option<ClaudeUsage>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum ClaudeContentBlock {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct ClaudeUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: Option<u64>,
    #[serde(default)]
    cache_creation_input_tokens: Option<u64>,
}

#[cfg(test)]
#[path = "sidecar_tests.rs"]
mod tests;
