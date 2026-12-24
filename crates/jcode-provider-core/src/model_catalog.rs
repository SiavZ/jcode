// Purpose: Define serializable model capabilities, route metadata and owned provider catalog snapshots.
// Invariants: Missing optional fields remain compatible with older catalogs. Snapshot model lists and route lists are retained independently.
// Outbound module/file tree:
// crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/route_pricing.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-app-core/src/server/available_models_cache.rs
// ├── crates/jcode-app-core/src/server/available_models_dedup.rs
// ├── crates/jcode-app-core/src/tool/communicate_schema_tests.rs
// ├── crates/jcode-base/src/model_usage.rs
// ├── crates/jcode-base/src/model_usage/serving_route_tests.rs
// ├── crates/jcode-base/src/model_usage/tests.rs
// ├── crates/jcode-base/src/subscription_catalog/tests.rs
// ├── crates/jcode-base/src/usage/antigravity.rs
// ├── crates/jcode-protocol/src/protocol_tests/model_usage.rs
// ├── crates/jcode-protocol/src/wire/events/control_events.rs
// ├── crates/jcode-protocol/src/wire/events/session_events.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// ├── crates/jcode-provider-core/src/catalog_metadata.rs
// ├── crates/jcode-provider-core/src/catalog_refresh.rs
// ├── crates/jcode-provider-core/src/catalog_snapshot_tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/fallback_pick/serverless_default_account_routing_tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick/tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick/unified_rank_account_tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick/unified_rank_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/lib_tests.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/provider/catalog.rs
// ├── crates/jcode-provider-core/src/provider/settings.rs
// ├── crates/jcode-provider-core/src/route_labels.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-provider-core/src/route_tests.rs
// ├── crates/jcode-provider-core/src/saved_account_route_tests.rs
// ├── crates/jcode-provider-core/src/selection.rs
// ├── crates/jcode-provider-core/src/selection/dedupe_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-tui/src/tui/app/helpers/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/cache_signature.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/entries.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/picker_cache.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_catalog_validation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_catalog_updates.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_failures.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/provider_labels.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/credential_fallback.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/picker_providers.rs
use crate::RouteCheapnessEstimate;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelMetadata {
    pub context_window: Option<usize>,
    pub max_input_tokens: Option<usize>,
    pub max_output_tokens: Option<usize>,
    pub max_non_streaming_output_tokens: Option<usize>,
    pub supports_chat: Option<bool>,
    pub supports_thinking: Option<bool>,
    pub input_modalities: Vec<String>,
    pub output_modalities: Vec<String>,
    pub reasoning_efforts: Vec<String>,
    /// Provider labels for the selectable reasoning values, such as ChatGPT's
    /// `none` = Instant and `max` = Pro. Older catalogs omit these labels.
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub reasoning_effort_labels: HashMap<String, String>,
    pub supports_image_input: Option<bool>,
    pub supports_tool_calls: Option<bool>,
    pub supports_streaming: Option<bool>,
    pub supports_structured_outputs: Option<bool>,
    pub supports_parallel_tool_calls: Option<bool>,
    pub supports_adaptive_thinking: Option<bool>,
    pub supported_endpoints: Vec<String>,
}

/// A single route to access a model: model + provider + API method
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelRoute {
    pub model: String,
    pub provider: String,
    pub api_method: String,
    pub available: bool,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_metadata: Option<ModelMetadata>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cheapness: Option<RouteCheapnessEstimate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<jcode_usage_types::ModelUsage>,
}

/// Canonical snapshot of a provider's model catalog at a point in time.
///
/// This is the local contract shared by server-side providers, remote clients,
/// and persisted remote catalog caches. The websocket wire format may still
/// flatten these fields for backwards compatibility, but internal code should
/// pass catalog state as this single value instead of loose parallel vectors.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelCatalogSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub available_models: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_routes: Vec<ModelRoute>,
}

impl ModelCatalogSnapshot {
    pub fn new(
        provider_name: Option<String>,
        provider_model: Option<String>,
        available_models: Vec<String>,
        model_routes: Vec<ModelRoute>,
    ) -> Self {
        Self {
            provider_name,
            provider_model,
            available_models,
            model_routes,
        }
    }

    pub fn has_routes(&self) -> bool {
        !self.model_routes.is_empty()
    }
}
