// Purpose: Publish the live verification schema, checkpoint definitions and strict coverage requirements.
// Invariants: Keep checkpoint order and version stable and treat reasoning visibility as observational.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/coverage.rs
// ├── crates/jcode-base/src/live_tests/coverage_tests.rs
// ├── crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/live_tests/issues.rs
// ├── crates/jcode-base/src/live_tests/ledger.rs
// ├── crates/jcode-base/src/live_tests/provider_report.rs
// ├── crates/jcode-base/src/live_tests/recorded_spend.rs
// ├── crates/jcode-base/src/live_tests/roster.rs
// ├── crates/jcode-base/src/live_tests/strict.rs
// ├── crates/jcode-base/src/live_tests/strict_report.rs
// ├── crates/jcode-base/src/live_tests/style.rs
// ├── crates/jcode-base/src/live_tests/tests.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/live_tests/coverage_tests.rs
// ├── crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/live_tests/ledger.rs
// ├── crates/jcode-base/src/live_tests/provider_report.rs
// ├── crates/jcode-base/src/live_tests/strict.rs
// ├── crates/jcode-base/src/live_tests/strict_report.rs
// ├── crates/jcode-base/src/live_tests/tests.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_cerebras.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_opencode.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_target.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/antigravity.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/claude.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/compatible.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/native.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/tools.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/antigravity.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/checks.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/claude.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/generic.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/report.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/tests.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
// ├── crates/jcode-tui/src/tui/app/commands/help.rs
// ├── src/cli/auth_test/live_verification.rs
// ├── src/cli/auth_test/run.rs
// └── src/cli/dispatch/provider_commands.rs
use serde::Serialize;
use serde_json::{Value, json};

mod coverage;
#[cfg(test)]
mod coverage_tests;
mod event;
mod issues;
mod ledger;
mod provider_report;
mod recorded_spend;
mod roster;
mod strict;
mod strict_report;
mod style;
#[cfg(test)]
mod tests;

pub use coverage::{
    IssueDrivenLiveProviderTargetSummary, LiveCoverageCheckpointDefinition,
    LiveProviderCoverageSummary, LiveProviderModelCoveragePair, LiveProviderModelCoverageSummary,
    ProviderMonitorEntry,
};
pub use event::{
    LiveVerificationAuth, LiveVerificationBuild, LiveVerificationEvent, LiveVerificationResult,
    LiveVerificationStage, LiveVerificationStageStatus, concise_model_sample, fingerprint_secret,
};
pub use ledger::{
    LiveVerificationCoverage, LiveVerificationCoverageEntry, LiveVerificationPaths, append_event,
    load_coverage,
};
pub use provider_report::format_provider_test_coverage_report;
pub use recorded_spend::LiveCoverageRecordedSpend;
pub use strict::strict_live_provider_model_coverage_summary;
pub use strict_report::format_strict_live_provider_model_coverage_summary;
pub use style::{
    CoverageLineStyle, classify_provider_test_coverage_line, colorize_provider_test_coverage_output,
};

const SCHEMA_VERSION: u32 = 2;
pub const CHECKPOINT_TAXONOMY_VERSION: u32 = 3;

pub mod checkpoints {
    pub const AUTH_UX_KEY_ENTRY: &str = "auth_ux_key_entry";
    pub const AUTH_CREDENTIAL_LOADED: &str = "auth_credential_loaded";
    pub const CREDENTIAL_PERSISTENCE: &str = "credential_persistence";
    pub const MODEL_CATALOG_LIVE_ENDPOINT: &str = "model_catalog_live_endpoint";
    pub const CATALOG_HOT_RELOAD_CURRENT_SESSION: &str = "catalog_hot_reload_current_session";
    pub const PICKER_LIVE_MODELS: &str = "picker_live_models";
    pub const PICKER_FALLBACK_LABELING: &str = "picker_fallback_labeling";
    pub const MODEL_SWITCH_ROUTE: &str = "model_switch_route";
    pub const NON_STREAMING_CHAT_COMPLETION: &str = "non_streaming_chat_completion";
    pub const STREAMING_CHAT_COMPLETION: &str = "streaming_chat_completion";
    pub const TOOL_CALL_PARSE: &str = "tool_call_parse";
    pub const TOOL_EXECUTION_LOOP: &str = "tool_execution_loop";
    pub const TOOL_RESULT_FOLLOWUP: &str = "tool_result_followup";
    pub const REAL_JCODE_TOOL_SMOKE: &str = "real_jcode_tool_smoke";
    /// Observe-only: did the model expose its reasoning (`streamed`), hide it
    /// behind an opaque signal (`opaque`, e.g. Gemini-3 / OpenAI), or emit none
    /// (`none`)? Never required for user-readiness; hiding reasoning is a pass.
    pub const REASONING_CAPABILITY: &str = "reasoning_capability";
    pub const RESTART_PERSISTENCE: &str = "restart_persistence";
    pub const NEGATIVE_ERROR_UX: &str = "negative_error_ux";
    pub const MODEL_CAPABILITY_MATRIX: &str = "model_capability_matrix";
    pub const COST_QUOTA_SAFETY: &str = "cost_quota_safety";
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct LiveVerificationCheckpointDefinition {
    pub id: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub required_for_user_ready: bool,
    pub spends_balance: bool,
    pub description: &'static str,
}

const END_TO_END_CHECKPOINTS: &[LiveVerificationCheckpointDefinition] = &[
    LiveVerificationCheckpointDefinition {
        id: checkpoints::AUTH_UX_KEY_ENTRY,
        label: "Auth UX key entry",
        category: "auth",
        required_for_user_ready: true,
        spends_balance: false,
        description: "The user-facing auth path accepts a key, saves it, and does not crash or exit.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::AUTH_CREDENTIAL_LOADED,
        label: "Credential loaded",
        category: "auth",
        required_for_user_ready: true,
        spends_balance: false,
        description: "Jcode can load the credential from the expected env/config source and records only a fingerprint.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::CREDENTIAL_PERSISTENCE,
        label: "Credential persistence",
        category: "auth",
        required_for_user_ready: true,
        spends_balance: false,
        description: "Saved credentials persist in the expected config location and can be read back.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
        label: "Live model catalog endpoint",
        category: "catalog",
        required_for_user_ready: true,
        spends_balance: false,
        description: "Authenticated GET /models succeeds and returns selectable chat models.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::CATALOG_HOT_RELOAD_CURRENT_SESSION,
        label: "Catalog hot reload in current session",
        category: "catalog",
        required_for_user_ready: true,
        spends_balance: false,
        description: "The active session refreshes provider routes immediately after auth changes.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::PICKER_LIVE_MODELS,
        label: "Picker shows live models",
        category: "picker",
        required_for_user_ready: true,
        spends_balance: false,
        description: "The model picker entries come from the live catalog and include the selected model.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::PICKER_FALLBACK_LABELING,
        label: "Picker fallback labeling",
        category: "picker",
        required_for_user_ready: true,
        spends_balance: false,
        description: "Static or fallback routes are either absent from the picker or visibly labeled as fallback.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::MODEL_SWITCH_ROUTE,
        label: "Model switch route",
        category: "routing",
        required_for_user_ready: true,
        spends_balance: false,
        description: "Switch requests route to the authenticated provider namespace and model API method.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::NON_STREAMING_CHAT_COMPLETION,
        label: "Non-streaming chat completion",
        category: "chat",
        required_for_user_ready: true,
        spends_balance: true,
        description: "POST /chat/completions returns an expected assistant response without streaming.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::STREAMING_CHAT_COMPLETION,
        label: "Streaming chat completion",
        category: "chat",
        required_for_user_ready: true,
        spends_balance: true,
        description: "Streaming deltas, finish reasons, and provider-specific chunks parse correctly.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::TOOL_CALL_PARSE,
        label: "Tool-call parse",
        category: "tools",
        required_for_user_ready: true,
        spends_balance: true,
        description: "The model emits a tool call whose name and arguments parse into a JSON object.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::TOOL_EXECUTION_LOOP,
        label: "Tool execution loop",
        category: "tools",
        required_for_user_ready: true,
        spends_balance: true,
        description: "A full Jcode turn executes a harmless local tool requested by the model.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::TOOL_RESULT_FOLLOWUP,
        label: "Tool-result followup",
        category: "tools",
        required_for_user_ready: true,
        spends_balance: true,
        description: "The provider accepts tool results and the model completes the final assistant response.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::REAL_JCODE_TOOL_SMOKE,
        label: "Real Jcode tool smoke",
        category: "tools",
        required_for_user_ready: true,
        spends_balance: true,
        description: "A normal Jcode agent turn uses the real streamed parser, advertised tool schema, registry execution, tool-result followup, and transcript validation without malformed tool calls.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::REASONING_CAPABILITY,
        label: "Reasoning capability",
        category: "reasoning",
        // Observe-only: a provider that hides its reasoning (opaque) or emits
        // none is still fully user-ready, so this must never gate readiness.
        required_for_user_ready: false,
        spends_balance: true,
        description: "Records whether the model streams reasoning text, hides it behind an opaque signal (thought_signature/reasoning item/reasoning tokens), or emits none. Passes as long as the reasoning turn completes cleanly; absence of reasoning is recorded, not failed.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::RESTART_PERSISTENCE,
        label: "Restart persistence",
        category: "persistence",
        required_for_user_ready: true,
        spends_balance: false,
        description: "After restart, credentials, catalog cache, and active model recover or safely auto-switch.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::NEGATIVE_ERROR_UX,
        label: "Negative/error UX",
        category: "errors",
        required_for_user_ready: true,
        spends_balance: false,
        description: "Bad keys, no balance, rate limits, missing models, provider 5xx, and network blocks produce actionable errors, not crashes.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::MODEL_CAPABILITY_MATRIX,
        label: "Model capability matrix",
        category: "models",
        required_for_user_ready: true,
        spends_balance: true,
        description: "Each live catalog model has tracked chat, streaming, forced/unforced tool, and followup capability results.",
    },
    LiveVerificationCheckpointDefinition {
        id: checkpoints::COST_QUOTA_SAFETY,
        label: "Cost/quota safety",
        category: "safety",
        required_for_user_ready: true,
        spends_balance: false,
        description: "Usage, cost, retry-after, balance/rate-limit status, and retest timing are logged without leaking secrets.",
    },
];

pub fn end_to_end_checkpoint_definitions() -> &'static [LiveVerificationCheckpointDefinition] {
    END_TO_END_CHECKPOINTS
}

pub fn end_to_end_checkpoint_ids() -> impl Iterator<Item = &'static str> {
    END_TO_END_CHECKPOINTS
        .iter()
        .map(|definition| definition.id)
}

pub const STRICT_PROVIDER_MODEL_COVERAGE_CHECKPOINTS: &[&str] = &[
    checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
    checkpoints::CATALOG_HOT_RELOAD_CURRENT_SESSION,
    checkpoints::PICKER_LIVE_MODELS,
    checkpoints::PICKER_FALLBACK_LABELING,
    checkpoints::MODEL_SWITCH_ROUTE,
    checkpoints::NON_STREAMING_CHAT_COMPLETION,
    checkpoints::STREAMING_CHAT_COMPLETION,
    checkpoints::TOOL_CALL_PARSE,
    checkpoints::TOOL_EXECUTION_LOOP,
    checkpoints::TOOL_RESULT_FOLLOWUP,
    checkpoints::REAL_JCODE_TOOL_SMOKE,
];

pub fn strict_provider_model_coverage_checkpoint_ids() -> impl Iterator<Item = &'static str> {
    STRICT_PROVIDER_MODEL_COVERAGE_CHECKPOINTS.iter().copied()
}

pub fn checkpoint_catalog_metadata() -> Value {
    json!({
        "version": CHECKPOINT_TAXONOMY_VERSION,
        "checkpoints": END_TO_END_CHECKPOINTS,
    })
}
