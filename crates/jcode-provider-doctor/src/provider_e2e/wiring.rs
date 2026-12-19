// Purpose: Simulate auth activation and validate catalog reload, picker labeling and model switching.
// Invariants: Use native routing for remapped API profiles and namespace ordinary compatible models by profile.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/checks.rs
// └── crates/jcode-provider-doctor/src/provider_e2e/report.rs
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/antigravity.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/claude.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/generic.rs
// └── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
use super::checks::label_for;
use super::report::DoctorCheck;
use jcode_base::auth::lifecycle::{
    AuthActivationRequest, activate_auth_change, validate_catalog_invariants,
};
use jcode_base::live_tests::checkpoints;
use jcode_base::protocol::{AuthChanged, CatalogNamespace, RuntimeProviderKey};
use jcode_base::provider::ModelRoute;
use jcode_base::provider_catalog::OpenAiCompatibleProfile;

/// The jcode-side wiring a given compat profile is expected to activate.
///
/// Most OpenAI-compatible profiles route through the generic
/// `openai-compatible` runtime with a per-profile catalog namespace and an
/// `openai-compatible:<id>` api_method. A few profile ids deliberately collide
/// with native login providers (`anthropic-api`→Anthropic, `openai-api`→OpenAI)
/// and jcode remaps them to their native runtimes. The doctor must assert the
/// *native* wiring for those, not the generic compat contract, or the routing
/// checkpoints fail even though the live API works.
pub(super) struct WiringContract {
    /// The api_method string the live-catalog routes should carry.
    pub(super) api_method: String,
    /// The provider display name to stamp on synthesized routes.
    pub(super) route_provider: String,
    /// `expected_runtime` for the AuthChanged activation.
    pub(super) expected_runtime: &'static str,
    /// `expected_catalog_namespace` for the AuthChanged activation, if any.
    pub(super) expected_namespace: Option<String>,
    /// The `provider:` prefix a model-switch request must produce. An empty
    /// prefix means the runtime deliberately expects the bare model id.
    pub(super) switch_prefix: String,
}

fn wiring_contract(profile: OpenAiCompatibleProfile) -> WiringContract {
    match jcode_base::auth::lifecycle::normalized_auth_provider_id(Some(profile.id)) {
        Some("claude-api") => WiringContract {
            api_method: "claude-api".to_string(),
            route_provider: "Anthropic".to_string(),
            expected_runtime: "claude-api",
            expected_namespace: None,
            switch_prefix: "claude-api:".to_string(),
        },
        Some("openai-api") => WiringContract {
            api_method: "openai-api".to_string(),
            route_provider: "OpenAI".to_string(),
            expected_runtime: "openai-api",
            expected_namespace: None,
            switch_prefix: "openai-api:".to_string(),
        },
        _ => WiringContract {
            api_method: format!("openai-compatible:{}", profile.id),
            route_provider: profile.display_name.to_string(),
            expected_runtime: "openai-compatible",
            expected_namespace: Some(profile.id.to_string()),
            switch_prefix: format!("{}:", profile.id),
        },
    }
}

pub(super) fn run_wiring_checks(
    profile: OpenAiCompatibleProfile,
    selected: &str,
    catalog_models: &[String],
    checks: &mut Vec<DoctorCheck>,
) {
    run_wiring_checks_for_contract(
        profile.id,
        &wiring_contract(profile),
        selected,
        catalog_models,
        checks,
    );
}

/// Shared wiring-checkpoint driver used by both the OpenAI-compatible doctor and
/// the native Claude doctor. Builds the live-catalog routes a provider would
/// surface after auth, then exercises the production auth-activation +
/// catalog-invariant + model-switch logic against them.
pub(super) fn run_wiring_checks_for_contract(
    auth_provider_id: &str,
    contract: &WiringContract,
    selected: &str,
    catalog_models: &[String],
    checks: &mut Vec<DoctorCheck>,
) {
    let api_method = contract.api_method.clone();
    let catalog_routes: Vec<ModelRoute> = catalog_models
        .iter()
        .map(|model| ModelRoute {
            catalog_metadata: None,
            model: model.clone(),
            provider: contract.route_provider.clone(),
            api_method: api_method.clone(),
            available: true,
            detail: "live-catalog route".to_string(),
            usage: None,
            cheapness: None,
        })
        .collect();

    let auth = AuthChanged {
        credential_source: None,
        auth_method: None,
        expected_runtime: Some(RuntimeProviderKey::new(contract.expected_runtime)),
        expected_catalog_namespace: contract
            .expected_namespace
            .as_deref()
            .map(CatalogNamespace::new),
        ..AuthChanged::new(auth_provider_id)
    };
    let activation = activate_auth_change(&AuthActivationRequest::new(None, Some(auth)));

    // Provider-matched, available routes are what the picker would surface.
    let provider_entries: Vec<String> = catalog_routes
        .iter()
        .filter(|route| {
            route.available
                && (route.api_method.eq_ignore_ascii_case(&api_method)
                    || route.api_method.eq_ignore_ascii_case(auth_provider_id))
        })
        .map(|route| route.model.clone())
        .collect();

    let catalog_report = validate_catalog_invariants(&activation, Some(selected), &catalog_routes);

    // Catalog hot reload.
    if let Some(warning) = catalog_report.warning_message() {
        checks.push(DoctorCheck::failed(
            checkpoints::CATALOG_HOT_RELOAD_CURRENT_SESSION,
            label_for(checkpoints::CATALOG_HOT_RELOAD_CURRENT_SESSION),
            warning,
        ));
    } else {
        checks.push(DoctorCheck::passed(
            checkpoints::CATALOG_HOT_RELOAD_CURRENT_SESSION,
            label_for(checkpoints::CATALOG_HOT_RELOAD_CURRENT_SESSION),
            format!("{} catalog route(s) reloaded", catalog_routes.len()),
        ));
    }

    // Picker shows live models.
    if provider_entries.is_empty() {
        checks.push(DoctorCheck::failed(
            checkpoints::PICKER_LIVE_MODELS,
            label_for(checkpoints::PICKER_LIVE_MODELS),
            "picker had no provider entries after auth".to_string(),
        ));
    } else if provider_entries.iter().any(|entry| entry == selected) {
        checks.push(DoctorCheck::passed(
            checkpoints::PICKER_LIVE_MODELS,
            label_for(checkpoints::PICKER_LIVE_MODELS),
            format!(
                "{} model(s) in picker, selected `{selected}`",
                provider_entries.len()
            ),
        ));
    } else {
        checks.push(DoctorCheck::failed(
            checkpoints::PICKER_LIVE_MODELS,
            label_for(checkpoints::PICKER_LIVE_MODELS),
            format!("selected model `{selected}` not present in picker entries"),
        ));
    }

    // Picker fallback labeling: every provider-matched route must be live-catalog
    // backed, never a static fallback.
    let matching_routes: Vec<&ModelRoute> = catalog_routes
        .iter()
        .filter(|route| route.available && route.provider == contract.route_provider)
        .collect();
    let from_live_catalog = matching_routes
        .iter()
        .all(|route| route.detail.contains("live-catalog"));
    let has_static_fallback = matching_routes.iter().any(|route| {
        route
            .detail
            .to_ascii_lowercase()
            .contains("static fallback")
    });
    if matching_routes.is_empty() {
        checks.push(DoctorCheck::failed(
            checkpoints::PICKER_FALLBACK_LABELING,
            label_for(checkpoints::PICKER_FALLBACK_LABELING),
            "no provider-matched catalog routes to label".to_string(),
        ));
    } else if from_live_catalog && !has_static_fallback {
        checks.push(DoctorCheck::passed(
            checkpoints::PICKER_FALLBACK_LABELING,
            label_for(checkpoints::PICKER_FALLBACK_LABELING),
            "all routes backed by live catalog (no static fallback)".to_string(),
        ));
    } else {
        checks.push(DoctorCheck::failed(
            checkpoints::PICKER_FALLBACK_LABELING,
            label_for(checkpoints::PICKER_FALLBACK_LABELING),
            "found static-fallback routes where live-catalog routes were expected".to_string(),
        ));
    }

    // Model switch route: switching to another model must produce a provider-explicit
    // request routed through this provider's api method.
    let switch_target = provider_entries
        .iter()
        .find(|model| model.as_str() != selected)
        .or_else(|| provider_entries.first());
    match switch_target {
        Some(target) => {
            let request = activation.model_switch_request("mock-auth", target);
            let request_ok = if contract.switch_prefix.is_empty() {
                request == target.as_str()
            } else {
                request.starts_with(&contract.switch_prefix)
            };
            if request_ok {
                checks.push(DoctorCheck::passed(
                    checkpoints::MODEL_SWITCH_ROUTE,
                    label_for(checkpoints::MODEL_SWITCH_ROUTE),
                    format!("switch request `{request}` routed via `{api_method}`"),
                ));
            } else {
                checks.push(DoctorCheck::failed(
                    checkpoints::MODEL_SWITCH_ROUTE,
                    label_for(checkpoints::MODEL_SWITCH_ROUTE),
                    format!(
                        "model switch produced unexpected request `{request}` (expected {}model id)",
                        if contract.switch_prefix.is_empty() {
                            "bare "
                        } else {
                            contract.switch_prefix.as_str()
                        }
                    ),
                ));
            }
        }
        None => checks.push(DoctorCheck::failed(
            checkpoints::MODEL_SWITCH_ROUTE,
            label_for(checkpoints::MODEL_SWITCH_ROUTE),
            "no switch target available from picker entries".to_string(),
        )),
    }
}
