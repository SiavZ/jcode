// Purpose: Define synchronous Provider defaults for authentication changes, inference settings, prompt limits and tool handling.
// Invariants: Preserving the current provider delegates to the auth change hook by default. A positive input limit is capped at the context window.
// Outbound module/file tree:
// crates/jcode-provider-core/src/provider/settings.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider/catalog.rs
// ├── crates/jcode-provider-core/src/provider/runtime.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/provider/settings.rs
// └── crates/jcode-provider-core/src/provider.rs
macro_rules! settings_methods {
    () => {
        /// Called when auth credentials change (e.g., after login).
        fn on_auth_changed(&self) {}

        /// Called when auth credentials change for an already-open session that
        /// should learn about refreshed credentials without being silently moved to
        /// a newly activated provider/profile.
        fn on_auth_changed_preserve_current_provider(&self) {
            self.on_auth_changed();
        }

        /// Whether asynchronous model-catalog work started by [`Provider::on_auth_changed`]
        /// is still running. Providers that only reload credentials synchronously can
        /// keep the default `false`; orchestrators should override this so callers can
        /// finish auth without an arbitrary debounce delay.
        fn auth_model_refresh_pending(&self) -> bool {
            false
        }

        /// Get the reasoning effort level (if applicable).
        fn reasoning_effort(&self) -> Option<String> {
            None
        }

        /// Set the reasoning effort level (if applicable).
        fn set_reasoning_effort(&self, _effort: &str) -> Result<()> {
            Err(anyhow::anyhow!(
                "This provider does not support reasoning effort"
            ))
        }

        /// Get ordered list of available reasoning effort levels.
        fn available_efforts(&self) -> Vec<&'static str> {
            vec![]
        }

        /// Metadata advertised by the active provider's model catalog.
        fn model_metadata(&self, _model: &str) -> Option<ModelMetadata> {
            None
        }

        /// Prompt budget, distinct from the combined input/output context window.
        fn input_token_limit(&self) -> usize {
            self.model_metadata(&self.model())
                .and_then(|metadata| metadata.max_input_tokens)
                .filter(|limit| *limit > 0)
                .unwrap_or_else(|| self.context_window())
                .min(self.context_window())
        }

        /// Get the active service tier override (if applicable).
        fn service_tier(&self) -> Option<String> {
            None
        }

        /// Set the active service tier override (if applicable).
        fn set_service_tier(&self, _service_tier: &str) -> Result<()> {
            Err(anyhow::anyhow!(
                "This provider does not support service tier switching"
            ))
        }

        /// Get ordered list of available service tiers.
        fn available_service_tiers(&self) -> Vec<&'static str> {
            vec![]
        }

        /// Get the native compaction mode for the active provider, if any.
        fn native_compaction_mode(&self) -> Option<String> {
            None
        }

        /// Get the native compaction threshold in tokens for the active provider, if any.
        fn native_compaction_threshold_tokens(&self) -> Option<usize> {
            None
        }

        fn transport(&self) -> Option<String> {
            None
        }

        fn set_transport(&self, _transport: &str) -> Result<()> {
            Err(anyhow::anyhow!(
                "This provider does not support transport switching"
            ))
        }

        fn available_transports(&self) -> Vec<&'static str> {
            vec![]
        }

        /// Returns true if the provider executes tools internally.
        fn handles_tools_internally(&self) -> bool {
            false
        }

        /// Returns true if the provider runs its own agent loop and system prompt
        /// (Claude Code). jcode then sends only the session's custom system prompt
        /// and working directory instead of its own prompt.
        fn uses_own_system_prompt(&self) -> bool {
            false
        }
    };
}

pub(super) use settings_methods;
