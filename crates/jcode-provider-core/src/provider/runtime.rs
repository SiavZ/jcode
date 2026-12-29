// Purpose: Define Provider hooks for credential and account selection, endpoint discovery, compaction, context limits and session binding.
// Invariants: Account hooks retain no state by default. New sessions delegate to fork and unknown models use the default context limit.
// Outbound module/file tree:
// crates/jcode-provider-core/src/provider/runtime.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/models/context.rs
// ├── crates/jcode-provider-core/src/provider/catalog.rs
// ├── crates/jcode-provider-core/src/session_launch.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/provider/runtime.rs
// ├── crates/jcode-provider-core/src/provider.rs
// └── crates/jcode-provider-core/src/provider/settings.rs
macro_rules! runtime_methods {
    () => {
        /// Set Copilot premium request conservation mode.
        fn set_premium_mode(&self, _mode: PremiumMode) {}

        /// Get the current Copilot premium mode.
        fn premium_mode(&self) -> PremiumMode {
            PremiumMode::Normal
        }

        /// Current OAuth-vs-API-key credential pin for dual-auth providers.
        /// Non-dual-auth providers report `Auto`.
        fn credential_mode(&self) -> CredentialMode {
            CredentialMode::Auto
        }

        /// Pin the OAuth-vs-API-key credential route for dual-auth providers.
        fn set_credential_mode(&self, _mode: CredentialMode) -> Result<()> {
            Ok(())
        }

        /// Re-read credentials from disk immediately (e.g. after an OAuth refresh
        /// by another process). Providers with in-memory credential caches override
        /// this; the default is a no-op.
        fn reload_credentials(&self) {}

        /// Account pin for this provider instance (one per session fork).
        /// `None` means the instance follows the default account.
        fn account_pin(&self, _kind: AccountProviderKind) -> Option<AccountPin> {
            None
        }

        /// Pin (or unpin with `None`) this instance to one stored account. Affects
        /// only this instance, never other sessions or the stored default.
        fn set_account_pin(
            &self,
            _kind: AccountProviderKind,
            _pin: Option<AccountPin>,
        ) -> Result<()> {
            Ok(())
        }

        /// Account label the last request used (the pin, or the default account).
        fn resolved_account_label(&self, _kind: AccountProviderKind) -> Option<String> {
            None
        }

        /// Per-session same-provider account failover toggle. None = config default.
        fn set_account_failover(&self, _enabled: Option<bool>) {}

        /// Preferred pin to return to after an automatic failover move.
        fn account_failover_home(&self, _kind: AccountProviderKind) -> Option<AccountPin> {
            None
        }

        /// Restore the home pin (from the session on resume, or None to clear it).
        fn set_account_failover_home(&self, _kind: AccountProviderKind, _home: Option<AccountPin>) {
        }

        /// Called by the agent at turn start. When a home account's recorded reset
        /// has passed (local check, config account_failover_return_home), re-pin
        /// it, clear the home, and return the kinds that moved.
        fn return_account_home_if_reset(&self) -> Vec<AccountProviderKind> {
            Vec::new()
        }

        /// Human-facing label for the runtime backing this provider instance.
        /// Unlike `display_name`, this reflects instance state (e.g. which
        /// OpenAI-compatible profile an aggregator runtime currently serves).
        fn runtime_display_name(&self) -> String {
            self.display_name()
        }

        /// The `[providers.<name>]` profile this runtime serves in the slot of
        /// another provider. Its login is not the login of that provider.
        fn config_profile(&self) -> Option<String> {
            None
        }

        /// Opaque identity of a named gateway's bound transport and endpoint.
        /// Never derive this from the current configuration or credentials.
        fn gateway_binding(&self) -> Option<String> {
            None
        }

        /// Whether this runtime speaks the real OpenRouter aggregator API with
        /// provider-routing features (provider pins, per-provider endpoints), as
        /// opposed to a plain OpenAI-compatible endpoint.
        fn supports_provider_routing_features(&self) -> bool {
            false
        }

        /// For direct OpenAI-compatible endpoints: the (provider label,
        /// api_method, detail) triple used to build the route entry. `None` for
        /// everything else (including the real OpenRouter aggregator).
        fn direct_openai_compatible_route_parts(&self) -> Option<(String, String, String)> {
            None
        }

        /// The explicit upstream-provider pin for the current model, when the
        /// user pinned one on an aggregator runtime.
        fn explicit_provider_pin_for_current_model(&self) -> Option<String> {
            None
        }

        /// Give aggregator runtimes a chance to refresh per-model endpoint data
        /// used by display surfaces. Returns true when a refresh was scheduled.
        fn maybe_schedule_endpoint_refresh_for_display(
            &self,
            _model: &str,
            _cache_age_secs: Option<u64>,
            _context: &'static str,
        ) -> bool {
            false
        }

        /// Human-readable freshness note for this provider's model catalog, shown
        /// as route detail in the model picker (e.g. "cached live catalog" or
        /// "catalog still loading"). Empty when the catalog is live/authoritative.
        fn model_catalog_detail(&self) -> String {
            String::new()
        }

        /// Returns true if jcode should use its own compaction for this provider.
        fn supports_compaction(&self) -> bool {
            false
        }

        /// Returns true if jcode should proactively run its own summary-based compaction.
        fn uses_jcode_compaction(&self) -> bool {
            self.supports_compaction()
        }
    };
}

pub(super) use runtime_methods;

macro_rules! session_methods {
    () => {
        /// Return the context window size (in tokens) for the current model.
        fn context_window(&self) -> usize {
            context_limit_for_model_with_provider(&self.model(), Some(self.name()))
                .unwrap_or(DEFAULT_CONTEXT_LIMIT)
        }

        /// Create a new provider instance with independent mutable state.
        fn fork(&self) -> Arc<dyn Provider>;

        /// Create an independent provider for a brand-new user session.
        ///
        /// The default preserves the current runtime selection, matching [`Self::fork`].
        /// Provider orchestrators backed by reloadable configuration may override this
        /// to reapply the latest persisted defaults without changing ordinary forks
        /// used by compaction, resumed sessions, and other in-flight work.
        fn fork_for_new_session(&self) -> Arc<dyn Provider> {
            self.fork()
        }

        /// Tell the provider which jcode session it serves, before each turn.
        /// Providers that report activity outside a turn (Claude Code background
        /// tasks) need it to address the session; the default ignores it.
        fn bind_session(&self, _session_id: &str) {}

        /// Session-scoped launch context (client MCP servers, tool env), before
        /// each turn. Only providers that run their own tool processes (Claude
        /// Code) use it; the default ignores it.
        fn bind_session_context(&self, _context: &SessionLaunchContext) {}

        /// Approval and planning state for tools the provider runs itself, before
        /// each turn. Providers whose tools all run through jcode ignore it.
        fn bind_tool_approval(&self, _binding: ToolApprovalBinding) {}

        /// Whether the provider enforces planning mode on the tools it runs itself.
        fn enforces_planning_mode(&self) -> bool {
            false
        }

        /// Whether the model can call jcode's `todo` tool. False when the provider
        /// withholds it as a duplicate of its own (Claude Code's TodoWrite).
        fn offers_todo_tool(&self) -> bool {
            true
        }
    };
}

pub(super) use session_methods;
