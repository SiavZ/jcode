// Purpose: Expose the session's active provider and register bootstrap, pool selection and prefetch logic.
// Invariants: Read the active slot under its lock and recover the stored selection after lock poisoning.
// Outbound module/file tree:
// crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// └── crates/jcode-provider-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/catalog_memo.rs
// ├── crates/jcode-base/src/provider/catalog_refresh.rs
// ├── crates/jcode-base/src/provider/compaction.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/config_default.rs
// ├── crates/jcode-base/src/provider/credit_failover.rs
// ├── crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/request.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/runtime_catalog.rs
// ├── crates/jcode-base/src/provider/runtime_features.rs
// ├── crates/jcode-base/src/provider/runtime_identity.rs
// ├── crates/jcode-base/src/provider/runtime_options.rs
// ├── crates/jcode-base/src/provider/selection/tests.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/tests/catalog_memo.rs
// ├── crates/jcode-base/src/provider/tests/claude_code.rs
// ├── crates/jcode-base/src/provider/tests/compatible_identity.rs
// ├── crates/jcode-base/src/provider/tests/context_budget.rs
// ├── crates/jcode-base/src/provider/tests/credential_defaults.rs
// ├── crates/jcode-base/src/provider/tests/external_auth_refresh.rs
// ├── crates/jcode-base/src/provider/tests/fallback_failover.rs
// ├── crates/jcode-base/src/provider/tests/fork_identity.rs
// ├── crates/jcode-base/src/provider/tests/issue_534_profile_preservation.rs
// ├── crates/jcode-base/src/provider/tests/model_resolution.rs
// ├── crates/jcode-base/src/provider/tests/named_defaults.rs
// ├── crates/jcode-base/src/provider/tests/openai_credentials.rs
// ├── crates/jcode-base/src/provider/tests/resolution_cases_1_tests.rs
// ├── crates/jcode-base/src/provider/tests/route_transitions.rs
// ├── crates/jcode-base/src/provider/tests/session_binding.rs
// ├── crates/jcode-base/src/provider/tests/startup_pool.rs
// └── crates/jcode-base/src/provider/tests/startup_pool/defaults.rs
use super::*;

mod bootstrap;
mod refresh;
mod session_pool;

impl MultiProvider {
    pub(super) fn active_provider(&self) -> ActiveProvider {
        *self
            .active
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
