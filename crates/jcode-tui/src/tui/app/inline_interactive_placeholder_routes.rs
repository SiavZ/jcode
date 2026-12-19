// Purpose: Recognize current-model and remote catalog placeholder transports.
// Invariants: Use parsed API methods so real provider routes remain distinct.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive_placeholder_routes.rs
// ├── crates/jcode-base/src/provider/mod.rs
// └── crates/jcode-provider-core/src/route_method.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive_placeholder_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
//! Placeholder-route helpers for the remote model catalog (issue: poisoned
//! "remote-catalog"/"current" rows pinning models to useless routes).
//!
//! "remote-catalog"/"current" are placeholder methods from names-only catalog
//! downgrades, not real provider routes. A model covered only by placeholders
//! still needs its actual routes (OpenAI OAuth/API key, OpenRouter, ...)
//! synthesized, and placeholder routes must never be persisted to the catalog
//! cache: they describe a catalog that is still refreshing, and persisting
//! them would resurrect useless rows on the next cold start.

/// Whether `method` is a placeholder api-method rather than a real route.
pub(super) fn is_placeholder_route_method(method: &str) -> bool {
    matches!(
        crate::provider::ModelRouteApiMethod::parse(method),
        crate::provider::ModelRouteApiMethod::RemoteCatalog
            | crate::provider::ModelRouteApiMethod::Current
    )
}
