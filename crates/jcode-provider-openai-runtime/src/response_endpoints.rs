// Purpose: Derive the model catalog scope and Responses URLs from the credential shape and endpoint.
// Invariants: OAuth uses the fixed Codex backend. API-key URLs follow the scoped base unless the test response override is active.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// └── crates/jcode-provider-openai-runtime/src/transport_scope.rs
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/account_binding_tests/catalog_binding.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/native_compaction.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/handshake.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/catalog_tiers.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm.rs
// └── crates/jcode-provider-openai-runtime/src/provider_setup.rs

use super::*;

impl OpenAIProvider {
    /// Model-catalog scope for the credential this runtime will actually send.
    /// ChatGPT/Codex OAuth and platform API keys expose different model lists,
    /// so validation, availability, and refresh must all use the loaded
    /// credential's own catalog instead of one shared per-account slot.
    pub(crate) fn catalog_scope_for(credentials: &CodexCredentials) -> String {
        if Self::is_chatgpt_mode(credentials)
            && let Ok(accounts) = jcode_base::auth::codex::list_accounts()
            && let Some(label) =
                jcode_base::auth::codex::account_label_for_credentials(&accounts, credentials)
        {
            return jcode_base::provider::openai_catalog_scope_for_endpoint(
                true,
                &label,
                CHATGPT_API_BASE,
            );
        }
        if !Self::is_chatgpt_mode(credentials) {
            return jcode_base::provider::openai_catalog_scope_for_endpoint(
                false,
                &credentials.access_token,
                &transport_scope::api_base(),
            );
        }
        // Unmatched legacy OAuth credentials retain the existing account fallback.
        jcode_base::provider::openai_catalog_scope_for_credential(
            Self::is_chatgpt_mode(credentials),
            &credentials.access_token,
        )
    }

    pub(super) fn responses_url(credentials: &CodexCredentials) -> String {
        #[cfg(test)]
        if let Ok(url) = jcode_env::var("JCODE_TEST_OPENAI_RESPONSES_URL") {
            return url;
        }
        let base = if Self::is_chatgpt_mode(credentials) {
            // ChatGPT/Codex OAuth backend is fixed; a custom base only applies
            // to API-key usage of the native Responses API.
            CHATGPT_API_BASE.to_string()
        } else {
            transport_scope::api_base()
        };
        format!("{}/{}", base.trim_end_matches('/'), RESPONSES_PATH)
    }

    pub(super) fn responses_ws_url(credentials: &CodexCredentials) -> String {
        let base = Self::responses_url(credentials);
        base.replace("https://", "wss://")
            .replace("http://", "ws://")
    }

    pub(super) fn responses_compact_url(credentials: &CodexCredentials) -> String {
        format!("{}/compact", Self::responses_url(credentials))
    }
}
