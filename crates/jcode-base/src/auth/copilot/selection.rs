// Purpose: Rank picker-enabled catalog entries through the shared post-login model selector.
// Invariants: Return the original catalog ID after ranking normalized names and retain the fallback for an empty list.
// Outbound module/file tree:
// crates/jcode-base/src/auth/copilot/selection.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle/types.rs
// └── external: jcode_provider_core [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/copilot/selection.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests.rs
// └── crates/jcode-base/src/auth/copilot_auth_tests/models.rs
use super::CopilotModelInfo;

/// Rank only picker-enabled chat models. The shared ranker normalizes Claude
/// versions for comparison but returns the original Copilot wire ID. If the
/// entire family is new, use catalog order instead of inventing a model.
pub fn choose_default_model(available_models: &[CopilotModelInfo]) -> Option<String> {
    let candidates: Vec<_> = available_models
        .iter()
        .filter(|model| model.is_selectable())
        .map(|model| model.id.as_str())
        .collect();
    crate::auth::lifecycle::ranked_flagship_for_provider("copilot", &candidates)
        .or_else(|| candidates.first().map(|id| id.to_string()))
}
