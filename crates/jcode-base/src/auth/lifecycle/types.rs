// Purpose: Carry the selected provider, model and expected runtime and namespace between activation and route selection.
// Invariants: Preserve optional fields independently so missing expectations do not invent a runtime or namespace.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle/types.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/lifecycle/types.rs
// ├── crates/jcode-base/src/auth/copilot/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/frontier.rs
// ├── crates/jcode-base/src/auth/lifecycle/preferences.rs
// ├── crates/jcode-base/src/auth/lifecycle/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/activation_matrix.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking.rs
// └── crates/jcode-base/src/auth/lifecycle_tests/selection.rs
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthActivationResult {
    pub provider_id: Option<String>,
    pub provider_label: Option<String>,
    pub activated_model: Option<String>,
    pub expected_runtime: Option<String>,
    pub expected_catalog_namespace: Option<String>,
}
