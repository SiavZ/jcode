// Purpose: Resolve the canonical provider, display label, model and account for cache diagnostics.
// Invariants: Keep profile labels out of TTL classification and prefer the remote account label when available.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app_helpers_01.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// └── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/cycle.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_cache_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tests/kv_cache_provider_identity.rs
// ├── crates/jcode-tui/src/tui/app/tests/retained_cache_warning_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_activity.rs
// └── crates/jcode-tui/src/tui/app_kv_cache_summary.rs
use super::*;

impl App {
    /// Canonical provider identity for the KV-cache baseline and its TTL logic.
    ///
    /// Deliberately the machine id, not the rendered profile label: the TTL
    /// classifier (`cache_ttl_for_provider_model`) recognises provider families
    /// (`openrouter`, `openai`, ...), so handing it a profile label such as
    /// `NVIDIA NIM` would stop `KvCacheMissReason::Expired` from ever firing for
    /// direct OpenAI-compatible profiles. The label belongs in the log line only
    /// ([`Self::kv_cache_provider_label`], #1286).
    pub(super) fn kv_cache_provider_name(&self) -> String {
        let provider = if self.uses_server_or_replay_metadata() {
            self.remote_provider_name
                .clone()
                .unwrap_or_else(|| self.provider.name().to_string())
        } else {
            self.provider.name().to_string()
        };
        self.cache_provider_identity(&provider)
    }

    /// Human-facing profile label for KV-cache diagnostics (#1286).
    ///
    /// Kept separate from [`Self::kv_cache_provider_name`] on purpose: the
    /// baseline stores the machine id, while people reading `KV_CACHE_USAGE`
    /// want the profile the session actually talks to.
    pub(super) fn kv_cache_provider_label(&self) -> String {
        if self.uses_server_or_replay_metadata() {
            self.remote_provider_name
                .clone()
                .unwrap_or_else(|| self.provider.display_name())
        } else {
            self.provider.display_name()
        }
    }
    /// OAuth account serving requests, so an account failover (e.g. after a
    /// 429) is attributed instead of looking like an unexplained eviction.
    pub(super) fn kv_cache_account(&self) -> Option<String> {
        if self.is_serverless_session() {
            return crate::tui::TuiState::startup_oauth_account_label(self);
        }
        if self.is_remote
            && let Some(label) = self.remote_provider_oauth_account_label.as_deref()
            && !label.is_empty()
        {
            return Some(label.to_string());
        }
        let method = self.current_route_api_method()?;
        jcode_provider_core::oauth_account_label(&method).map(str::to_string)
    }
    pub(super) fn kv_cache_provider_model(&self) -> String {
        if self.uses_server_or_replay_metadata() {
            self.remote_provider_model
                .clone()
                .unwrap_or_else(|| self.provider.model())
        } else {
            self.provider.model()
        }
    }
}
