// Purpose: Issue OpenAI and Claude completions with provider-specific authentication and fallback handling.
// Invariants: Keep model availability scoped to the account, respect pinned credential mode and record returned usage.
// Outbound module/file tree:
// crates/jcode-base/src/sidecar/transport.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/sidecar.rs
// ├── crates/jcode-base/src/sidecar/response_helpers.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: Anthropic Messages API [runtime]
// ├── external: OpenAI Responses API [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/sidecar/transport.rs
// ├── crates/jcode-base/src/sidecar.rs
// ├── crates/jcode-base/src/sidecar/client.rs
// └── crates/jcode-base/src/sidecar_part_01_tests.rs
use super::*;
use crate::auth;
use response_helpers::{
    anthropic_sidecar_prefers_api_key, build_claude_api_key_system_param,
    build_claude_system_param, build_openai_request, classify_openai_model_unavailable,
    collect_openai_sse_text, extract_openai_response_text, is_anthropic_oauth_forbidden,
    is_openai_model_unavailable, record_openai_sidecar_usage, resolve_openai_request_model,
};

impl Sidecar {
    /// Complete via OpenAI Responses API.
    ///
    /// - Direct API key mode: non-streaming, simple JSON response.
    /// - ChatGPT OAuth mode: streaming SSE (required by chatgpt.com endpoint).
    ///   Prefer codex-spark there too, but fall back to GPT-5.4 with low
    ///   reasoning if spark is unavailable for the current account.
    pub(super) async fn complete_openai(&self, system: &str, user_message: &str) -> Result<String> {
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
    pub(super) async fn complete_openai_with_model(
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
            let body = response.text().await.unwrap_or_else(|error| {
                crate::logging::warn(&format!(
                    "Failed to read OpenAI error body ({status}): {}",
                    error.without_url()
                ));
                String::new()
            });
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
    pub(super) async fn complete_claude(&self, system: &str, user_message: &str) -> Result<String> {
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
            let error_text = response.text().await.unwrap_or_else(|error| {
                crate::logging::warn(&format!(
                    "Failed to read Claude error body ({status}): {}",
                    error.without_url()
                ));
                String::new()
            });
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
}
