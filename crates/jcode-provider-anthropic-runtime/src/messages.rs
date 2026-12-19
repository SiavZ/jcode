// Purpose: Build plain and split prompt requests with sanitized history, server tools and credential-specific metadata.
// Invariants: Preserve prompt boundaries and perform host OAuth preflight only for eligible requests.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/effort.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
// ├── crates/jcode-provider-anthropic-runtime/src/native_web_search.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_preflight.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio_stream [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/attachments.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/cache.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/repairs.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/stream.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/thinking.rs
// ├── crates/jcode-provider-anthropic-runtime/src/late_tool_result_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// └── crates/jcode-provider-anthropic-runtime/src/provider.rs
use super::*;

use crate::oauth_preflight::{ensure_oauth_preflight, oauth_request_metadata};

impl AnthropicProvider {
    fn request_metadata(&self) -> ApiMetadata {
        if let Some(spec) = &self.tenant {
            ApiMetadata { user_id: json!({
                "device_id": Uuid::new_v5(&Uuid::NAMESPACE_DNS, self.oauth_session_id.as_bytes()).simple().to_string(),
                "account_uuid": spec.account_id.as_deref().unwrap_or("unknown-account"),
                "session_id": self.oauth_session_id,
            }).to_string() }
        } else {
            oauth_request_metadata(&self.oauth_session_id)
        }
    }

    /// Convert our Message type to Anthropic API format
    /// Also repairs dangling tool_uses by injecting synthetic tool_results
    #[cfg(test)]
    pub(super) fn format_messages(
        &self,
        messages: &[Message],
        is_oauth: bool,
        api_tools: &[ApiTool],
    ) -> Vec<ApiMessage> {
        jcode_provider_anthropic::format_messages_with_tools(messages, is_oauth, api_tools)
    }

    /// Format messages, replaying stored server tool blocks verbatim when the
    /// matching server tool is attached to this request (`native_replay`).
    fn format_messages_native(
        &self,
        messages: &[Message],
        is_oauth: bool,
        api_tools: &[ApiTool],
        native_replay: bool,
    ) -> Vec<ApiMessage> {
        jcode_provider_anthropic::format_messages_with_native(
            messages,
            is_oauth,
            api_tools,
            native_replay,
        )
    }

    fn server_tools_for_request(&self, first_party: bool, tools: &[ToolDefinition]) -> Vec<Value> {
        if self.tenant.is_some() {
            if !native_web_search::session_offers_websearch(tools) {
                return Vec::new();
            }
            native_web_search::server_tools_with_config(
                &jcode_base::config::WebSearchConfig::default(),
                first_party,
            )
        } else {
            native_web_search::server_tools_for_request(first_party, tools)
        }
    }

    /// True when requests go to Anthropic's own Messages API rather than a
    /// custom gateway, which may not implement server tools.
    fn first_party_api(&self) -> bool {
        self.tenant.is_some() || self.direct_transport.api_url == API_URL
    }

    /// Convert our ContentBlock to Anthropic API format
    #[cfg(test)]
    pub(super) fn format_content_blocks(
        &self,
        blocks: &[ContentBlock],
        is_oauth: bool,
    ) -> Vec<ApiContentBlock> {
        jcode_provider_anthropic::format_content_blocks(blocks, is_oauth)
    }

    /// Convert tool definitions to Anthropic API format
    /// Adds cache_control to the last tool for prompt caching
    fn format_tools(&self, tools: &[ToolDefinition], is_oauth: bool) -> Vec<ApiTool> {
        jcode_provider_anthropic::format_tools(tools, is_oauth, is_cache_ttl_1h())
    }

    pub(super) async fn complete_messages(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        dynamic: Option<&str>,
    ) -> Result<EventStream> {
        let (token, is_oauth) = self.get_access_token().await?;
        if is_oauth && self.tenant.is_none() {
            ensure_oauth_preflight(
                &self.client,
                &token,
                &self.oauth_session_id,
                &self.oauth_preflight_done,
            )
            .await?;
        }
        let selected_model = self
            .model
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let model = self
            .model_after_oauth_quota_check(&token, is_oauth, selected_model)
            .await;
        let api_model = strip_1m_suffix(&model).to_string();

        // Format request
        let server_tools = self.server_tools_for_request(
            // OAuth always targets api.anthropic.com, regardless of a gateway
            // base URL configured for API-key use.
            is_oauth || self.first_party_api(),
            tools,
        );
        let tools = native_web_search::without_local_websearch(tools, &server_tools);
        let api_tools = self.format_tools(&tools, is_oauth);
        let api_messages =
            self.format_messages_native(messages, is_oauth, &api_tools, !server_tools.is_empty());
        let (thinking, output_config, temperature) =
            self.build_reasoning_request_parts(&model, is_oauth);

        let request = ApiRequest {
            model: api_model,
            max_tokens: self.max_tokens_for(&model),
            system: match dynamic {
                Some(part) => build_system_param_split(system, part, is_oauth),
                None => build_system_param(system, is_oauth),
            },
            messages: format_messages_with_identity(api_messages, is_oauth),
            tools: jcode_provider_anthropic::request_tools(api_tools, server_tools),
            metadata: if is_oauth {
                Some(self.request_metadata())
            } else {
                None
            },
            thinking,
            output_config,
            temperature,
            service_tier: self.current_service_tier_for_model(&model),
            stream: true,
        };

        let (format, transport) = if dynamic.is_some() {
            ("anthropic_messages_split", "HTTPS SSE split stream")
        } else {
            ("anthropic_messages", "HTTPS SSE stream")
        };
        log_anthropic_canonical_input(&model, format, &request, is_oauth, dynamic.is_some());

        jcode_base::logging::info(&format!(
            "Anthropic transport: {transport} (oauth={})",
            is_oauth
        ));

        // Create channel for streaming events
        let (tx, rx) = mpsc::channel::<Result<StreamEvent>>(100);

        // Clone what we need for the async task
        let client = self.client.clone();
        let credentials = Arc::clone(&self.credentials);
        let account_pin = self.account_pin.clone();
        let oauth_session_id = self.oauth_session_id.clone();
        let model_state = Arc::clone(&self.model);
        let direct_transport = self.direct_transport.clone();
        let retry_settings = reasoning_request::RetrySettings::from_provider(self);

        // Spawn task to handle streaming with retry logic.
        // This includes forced OAuth refresh on auth failures.
        tokio::spawn(auth::claude_cli_completion::inherit_validation_refreshes(
            async move {
                if tx
                    .send(Ok(StreamEvent::ConnectionType {
                        connection: "https/sse".to_string(),
                    }))
                    .await
                    .is_err()
                {
                    return;
                }
                run_stream_with_retries(
                    client,
                    token,
                    is_oauth,
                    request,
                    tx,
                    credentials,
                    account_pin,
                    model,
                    oauth_session_id,
                    model_state,
                    direct_transport,
                    retry_settings,
                )
                .await;
            },
        ));

        Ok(Box::pin(ReceiverStream::new(rx)))
    }
}

// ============================================================================
// API Types
// ============================================================================

fn build_system_param(system: &str, is_oauth: bool) -> Option<ApiSystem> {
    jcode_provider_anthropic::build_system_param(system, is_oauth, is_cache_ttl_1h())
}

pub(super) fn build_system_param_split(
    static_part: &str,
    dynamic_part: &str,
    is_oauth: bool,
) -> Option<ApiSystem> {
    jcode_provider_anthropic::build_system_param_split(
        static_part,
        dynamic_part,
        is_oauth,
        is_cache_ttl_1h(),
    )
}

pub(super) fn format_messages_with_identity(
    messages: Vec<ApiMessage>,
    is_oauth: bool,
) -> Vec<ApiMessage> {
    jcode_provider_anthropic::format_messages_with_identity(messages, is_oauth, is_cache_ttl_1h())
}

#[cfg(test)]
pub(super) fn add_message_cache_breakpoint(messages: &mut [ApiMessage]) {
    jcode_provider_anthropic::add_message_cache_breakpoint(messages, is_cache_ttl_1h())
}
