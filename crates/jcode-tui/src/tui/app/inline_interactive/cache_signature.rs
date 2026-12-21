// Purpose: Capture the model, defaults, effort and remote catalog markers used to reuse rows.
// Invariants: Include catalog revision and route endpoints even when list lengths match.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/cache_signature.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── crates/jcode-tui/src/tui/app/pending_actions.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/cache_signature.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// └── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn model_route_cache_marker(
        route: &crate::provider::ModelRoute,
    ) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
            route.model, route.provider, route.api_method, route.available, route.detail
        )
    }

    pub(in crate::tui::app) fn model_picker_cache_signature(
        &self,
        current_model: &str,
        config_default_model: Option<String>,
        config_default_provider: Option<String>,
        current_effort: Option<String>,
        available_efforts: &[&str],
    ) -> ModelPickerCacheSignature {
        ModelPickerCacheSignature {
            is_remote: self.is_remote,
            provider_name: if self.is_remote {
                self.remote_provider_name
                    .clone()
                    .unwrap_or_else(|| "remote".to_string())
            } else {
                self.provider.name().to_string()
            },
            current_model: current_model.to_string(),
            serverless_account_key: crate::tui::TuiState::confirmed_serverless_account_key(self),
            config_default_model,
            config_default_provider,
            reasoning_effort: current_effort,
            available_efforts: available_efforts
                .iter()
                .map(|effort| (*effort).to_string())
                .collect(),
            simplified_model_picker: crate::perf::tui_policy().simplified_model_picker,
            catalog_revision: self.model_picker_catalog_revision,
            remote_provider_name: self.remote_provider_name.clone(),
            remote_available_len: self.remote_available_entries.len(),
            remote_available_first: self.remote_available_entries.first().cloned(),
            remote_available_last: self.remote_available_entries.last().cloned(),
            remote_routes_len: self.remote_model_options.len(),
            remote_routes_first: self
                .remote_model_options
                .first()
                .map(Self::model_route_cache_marker),
            remote_routes_last: self
                .remote_model_options
                .last()
                .map(Self::model_route_cache_marker),
        }
    }
}
