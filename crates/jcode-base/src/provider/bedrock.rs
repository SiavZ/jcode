// Purpose: Expose the Bedrock runtime and its credential and region settings to the base crate.
// Invariants: The provider implementation and environment names come from jcode-provider-bedrock.
// Outbound module/file tree:
// crates/jcode-base/src/provider/bedrock.rs
// └── crates/jcode-provider-bedrock/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_detail.rs
// ├── crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/auth_change.rs
// ├── crates/jcode-base/src/provider/bedrock_placeholder_default_tests.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_picker_routes.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models_helpers_01.rs
// ├── crates/jcode-base/src/provider/provider_defaults.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_route_priority.rs

pub use jcode_provider_bedrock::{API_KEY_ENV, BedrockProvider, ENV_FILE, REGION_ENV};
