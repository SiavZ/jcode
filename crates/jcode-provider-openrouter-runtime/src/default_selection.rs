// Purpose: Select a catalog flagship to replace the built-in placeholder.
// Invariants: Leave an explicit selection or an unchanged best model alone.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/default_selection.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// └── crates/jcode-provider-openrouter-runtime/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/default_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// └── crates/jcode-provider-openrouter-runtime/src/placeholder_default_tests.rs
use super::*;

pub(super) fn select_promoted_default(current: &str, catalog: &[&str]) -> Option<String> {
    if current != DEFAULT_MODEL {
        return None;
    }
    jcode_base::auth::lifecycle::preferred_model_for_provider("openrouter", catalog)
        .filter(|best| best != DEFAULT_MODEL)
}
