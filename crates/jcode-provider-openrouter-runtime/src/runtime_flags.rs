// Purpose: Parse compatible endpoint feature flags consistently at runtime construction.
// Invariants: Invalid settings warn and fall back to endpoint or catalog defaults.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/runtime_flags.rs
// ├── crates/jcode-base/src/logging.rs
// └── crates/jcode-env/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/runtime_flags.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// └── crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
//! Parse compatible endpoint feature flags consistently at runtime construction.
pub(super) fn parse_env_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub(super) fn provider_features_enabled(api_base: &str) -> bool {
    if let Ok(raw) = jcode_env::var("JCODE_OPENROUTER_PROVIDER_FEATURES") {
        if let Some(value) = parse_env_bool(&raw) {
            return value;
        }
        jcode_base::logging::warn(&format!(
            "Ignoring invalid JCODE_OPENROUTER_PROVIDER_FEATURES '{}'; expected true/false",
            raw
        ));
    }
    api_base.contains("openrouter.ai")
}

pub(super) fn model_catalog_enabled() -> bool {
    if let Ok(raw) = jcode_env::var("JCODE_OPENROUTER_MODEL_CATALOG") {
        if let Some(value) = parse_env_bool(&raw) {
            return value;
        }
        jcode_base::logging::warn(&format!(
            "Ignoring invalid JCODE_OPENROUTER_MODEL_CATALOG '{}'; expected true/false",
            raw
        ));
    }
    true
}
