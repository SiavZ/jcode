// Purpose: Expose the Bedrock runtime and its credential and region settings to the base crate.
// Invariants: The provider implementation and environment names come from jcode-provider-bedrock.
// Outbound module/file tree:
// crates/jcode-base/src/provider/bedrock.rs
// └── crates/jcode-provider-bedrock/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/bedrock_placeholder_default_tests.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/model_picker_routes.rs
// └── crates/jcode-base/src/provider/models_helpers_01.rs

pub use jcode_provider_bedrock::{API_KEY_ENV, BedrockProvider, ENV_FILE, REGION_ENV};
