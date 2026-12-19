// Purpose: Replace the initial flagship placeholder when the caller identifies a usable catalog model.
// Invariants: Respect explicit model settings and reserve the built-in Opus route for regional resolution.
// Outbound module/file tree:
// crates/jcode-provider-bedrock/src/default_model.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// └── crates/jcode-provider-bedrock/src/models.rs
// Inbound consuming file tree:
// crates/jcode-provider-bedrock/src/default_model.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// └── crates/jcode-provider-bedrock/src/tests/inference.rs
use super::*;

impl BedrockProvider {
    /// The built-in placeholder model used when nothing was configured. Callers
    /// that know the live catalog replace it via
    /// [`Self::replace_placeholder_default_model`].
    pub const PLACEHOLDER_DEFAULT_MODEL: &'static str = DEFAULT_MODEL;

    /// Swap the stale placeholder default for `model` (chosen by the caller from
    /// this provider's usable routes). No-op when `JCODE_BEDROCK_MODEL` is set or
    /// the current model is anything other than the placeholder, so explicit
    /// user, env and session choices always win. Returns whether it switched.
    pub fn replace_placeholder_default_model(&self, model: &str) -> bool {
        if jcode_env::var_os("JCODE_BEDROCK_MODEL").is_some()
            || model.trim().is_empty()
            // Resolve the built-in flagship against the runtime client's actual
            // region, not an automatically ranked global/foreign catalog route.
            || Self::normalize_model_id(model) == DEFAULT_MODEL
        {
            return false;
        }
        match self.model.write() {
            Ok(mut current) if current.as_str() == DEFAULT_MODEL && current.as_str() != model => {
                jcode_logging::info(&format!(
                    "Bedrock default model {DEFAULT_MODEL} -> {model} (newest flagship in catalog)"
                ));
                *current = model.to_string();
                true
            }
            _ => false,
        }
    }

    /// Whether a live or cached `ListFoundationModels` catalog is loaded. Without
    /// one, only the hardcoded known list is available and its availability
    /// flags (inference-profile requirements) are unverified.
    pub fn has_catalog(&self) -> bool {
        self.fetched_models
            .read()
            .map(|models| !models.is_empty())
            .unwrap_or(false)
    }
}
