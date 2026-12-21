// Purpose: Rank scoped model candidates using curated preferences and frontier promotion.
// Invariants: Resolve aliases through static metadata and return no ranked choice for unrecognized candidates without loading a catalog.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle/frontier.rs
// ├── crates/jcode-base/src/auth/lifecycle/identity.rs
// ├── crates/jcode-base/src/auth/lifecycle/preferences.rs
// ├── crates/jcode-base/src/auth/lifecycle/types.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/lifecycle/ranking.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/provider_catalog/model_ranking.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog/tests.rs
// ├── verification/model_routing/catalogs.rs
// ├── verification/model_routing/check.py
// └── verification/model_routing/test_check.py
use super::frontier::newest_frontier_release;
use super::identity::normalized_auth_provider_id;
use super::preferences::{preferred_model_rank, provider_preferred_model_orders};
use super::types::AuthActivationResult;
use crate::provider::copilot::selectable_route;
use jcode_provider_core::ModelRoute;

/// Curated-order part of [`super::preferred_model_for_provider`]: new-release
/// promotion, then flagship rank. `None` for providers without a curated
/// order or when nothing in `models` is recognized. Never consults catalogs,
/// so catalog code can call it without recursing.
pub fn ranked_flagship_for_provider(provider_id: &str, models: &[&str]) -> Option<String> {
    let provider_id = normalized_auth_provider_id(Some(provider_id))
        .map(str::to_string)
        .unwrap_or_else(|| provider_id.trim().to_ascii_lowercase());
    let activation = AuthActivationResult {
        provider_id: Some(provider_id.clone()),
        ..Default::default()
    };
    let routes: Vec<ModelRoute> = models
        .iter()
        .map(|model| ModelRoute {
            catalog_metadata: None,
            model: (*model).to_string(),
            provider: String::new(),
            api_method: provider_id.clone(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        })
        .filter(selectable_route)
        .collect();
    let route_refs: Vec<&ModelRoute> = routes.iter().collect();
    if let Some(newer) = newest_frontier_release(&activation, &route_refs) {
        return Some(newer);
    }
    let orders = provider_preferred_model_orders(&activation);
    if !orders.is_empty() {
        return routes
            .iter()
            .filter(|route| preferred_model_rank(orders, &route.model) != usize::MAX)
            .min_by_key(|route| preferred_model_rank(orders, &route.model))
            .map(|route| route.model.clone());
    }
    None
}
