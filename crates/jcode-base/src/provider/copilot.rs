// Purpose: Expose Copilot model defaults, recognition, premium mode and credential presence.
// Invariants: Model data comes from the Copilot crate and credential checks delegate to the base auth module.
// Outbound module/file tree:
// crates/jcode-base/src/provider/copilot.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-provider-copilot/src/lib.rs
// └── crates/jcode-provider-core/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/provider/copilot.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/native.rs
// ├── crates/jcode-base/src/provider/jcode.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/tests.rs
// └── crates/jcode-tui/src/tui/app/auth_provider_settings.rs

//! Copilot pure model-catalog data (compatibility shim).
//!
//! The GitHub Copilot provider *runtime* (`CopilotApiProvider`) now lives in
//! the downstream `jcode-provider-copilot-runtime` crate so provider edits do
//! not rebuild the base -> app-core -> tui spine. The binary's composition
//! root registers it via [`crate::provider::external`]. Base keeps only the
//! pure model-catalog data (from `jcode-provider-copilot`) that its routing
//! logic needs, plus a credentials probe that delegates to auth.

pub use jcode_provider_copilot::{DEFAULT_MODEL, FALLBACK_MODELS, is_known_display_model};
pub use jcode_provider_core::PremiumMode;

/// Whether GitHub Copilot credentials are present (GitHub OAuth token).
///
/// Kept here (not only in `auth::copilot`) because provider routing has
/// historically probed credentials through the provider module.
pub fn has_credentials() -> bool {
    crate::auth::copilot::has_copilot_credentials()
}
