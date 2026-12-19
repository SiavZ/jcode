// Purpose: Prepare an empty-input request for a compatible idle WebSocket without waiting for credential or socket locks.
// Invariants: Skip browser and HTTPS routes, active chains, incompatible persistent budgets and automatic transport cooldowns.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/websocket_prewarm.rs

use super::*;

impl OpenAIProvider {
    pub(super) async fn prewarm_request(&self, tools: &[ToolDefinition], system: &str) {
        if self.is_browser_only()
            || is_chatgpt_web_model(&self.current_model())
            || jcode_env::var("JCODE_OPENAI_PREWARM").is_ok_and(|value| {
                matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "0" | "false" | "off"
                )
            })
        {
            return;
        }
        {
            let (Ok(mode), Ok(mut cached)) = (
                self.credential_mode.try_read(),
                self.credentials.try_write(),
            ) else {
                return;
            };
            if super::openai_stream_runtime::sync_locked(*mode, &self.account_pin, &mut cached)
                .is_err()
            {
                return;
            }
        }
        self.reload_cached_reasoning_efforts();
        let mode = self
            .transport_mode
            .try_read()
            .map(|mode| *mode)
            .unwrap_or(OpenAITransportMode::HTTPS);
        if matches!(mode, OpenAITransportMode::HTTPS) {
            return;
        }
        // An existing response chain is more useful than a speculative prefix.
        // Never contend with active generation or keepalive for its socket.
        match self.persistent_ws.try_lock() {
            Ok(guard) if guard.is_none() => {}
            _ => return,
        }
        // Unlike foreground completion, preparation must not wait for model
        // discovery or OAuth refresh. A changed/fallback model simply makes
        // this speculative request incompatible at adoption time.
        let model = self.current_model();
        let model = model.strip_suffix("[1m]").unwrap_or(&model);
        let Ok(credentials) = self.credentials.try_read() else {
            return;
        };
        let request = self.response_request_for_model(
            model,
            &[],
            tools,
            system,
            Self::is_chatgpt_mode(&credentials),
        );
        drop(credentials);
        if matches!(mode.for_request(&request), OpenAITransportMode::HTTPS) {
            return;
        }
        if matches!(mode, OpenAITransportMode::Auto)
            && websocket_cooldown_remaining(
                &self.websocket_cooldowns,
                &openai_request_model(&request),
            )
            .await
            .is_some()
        {
            return;
        }
        self.prewarm.start_at_endpoint(
            Arc::clone(&self.credentials),
            &request,
            self.api_base.clone(),
        );
    }
}
