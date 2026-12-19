// Purpose: Join known login and compatible providers with observed coverage, doctor support and credential availability.
// Invariants: Keep providers without observations visible and separate credential presence from verified model results.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/roster.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/doctor.rs
// ├── crates/jcode-base/src/live_tests/coverage.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/live_tests/roster.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/strict.rs
// └── crates/jcode-base/src/live_tests/strict_report.rs
use super::{LiveProviderCoverageSummary, ProviderMonitorEntry};
use std::collections::BTreeSet;

pub(super) fn canonical_live_provider_identity(
    provider_id: &str,
    provider_label: &str,
) -> (String, String) {
    let trimmed = provider_id.trim();
    if let Some(provider) = crate::provider_catalog::resolve_login_provider(trimmed) {
        return (provider.id.to_string(), provider.display_name.to_string());
    }

    let id = if trimmed.is_empty() {
        provider_label.trim().to_ascii_lowercase()
    } else {
        trimmed.to_ascii_lowercase()
    };
    let label = if provider_label.trim().is_empty() {
        id.clone()
    } else {
        provider_label.to_string()
    };
    (id, label)
}

pub(super) fn known_live_model_provider_ids() -> Vec<String> {
    let mut ids = BTreeSet::new();
    for provider in crate::provider_catalog::login_providers() {
        if !matches!(
            provider.target,
            crate::provider_catalog::LoginProviderTarget::AutoImport
                | crate::provider_catalog::LoginProviderTarget::Google
        ) {
            ids.insert(provider.id.to_string());
        }
    }
    ids.into_iter().collect()
}

/// True when `provider-doctor` can drive `provider_id` end-to-end, either via
/// the generic OpenAI-compatible driver (any compat profile) or a native-runtime
/// driver (Claude OAuth, Antigravity). Used to annotate the monitoring roster so
/// native providers are not perpetually marked "needs native suite".
pub(super) fn doctor_supports_provider(provider_id: &str) -> bool {
    crate::provider_catalog::openai_compatible_profile_by_id(provider_id).is_some()
        || crate::auth::doctor::native_doctor_supports_provider(provider_id)
}

/// True when a credential for `provider_id` is reachable, either via an
/// OpenAI-compatible profile's env var/`.env` file or (for native login
/// providers) a best-effort env-var probe. Used only to annotate the monitoring
/// roster; never logs or surfaces the key itself.
fn provider_has_credential(provider_id: &str) -> bool {
    if let Some(profile) = crate::provider_catalog::openai_compatible_profile_by_id(provider_id) {
        let resolved = crate::provider_catalog::resolve_openai_compatible_profile(profile);
        return crate::provider_catalog::load_api_key_from_env_or_config(
            &resolved.api_key_env,
            &resolved.env_file,
        )
        .is_some();
    }
    // Native login providers: probe their conventional env var names.
    let env_candidates: &[&str] = match provider_id {
        "claude" | "anthropic" | "anthropic-api" | "claude-api" => {
            &["ANTHROPIC_API_KEY", "CLAUDE_API_KEY"]
        }
        "openai" | "openai-api" => &["OPENAI_API_KEY"],
        "openrouter" => &["OPENROUTER_API_KEY"],
        "gemini" | "google" => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        // Antigravity authenticates only via cached Google OAuth tokens, not an
        // env var; report a credential when those tokens are present on disk.
        "antigravity" => return crate::auth::antigravity::official_cli_available(),
        _ => &[],
    };
    env_candidates.iter().any(|key| {
        jcode_env::var(key)
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
    })
}

/// Build the full provider-monitoring roster: union of every OpenAI-compatible
/// profile id and every login-provider id, annotated with doctor-drivability,
/// credential presence, and the READY/observed pair tallies already computed for
/// the report. Lets `provider-test-coverage` enumerate *every* provider jcode
/// knows about, not just ones that already have ledger evidence.
pub(super) fn build_provider_roster(
    providers: &[LiveProviderCoverageSummary],
) -> Vec<ProviderMonitorEntry> {
    use std::collections::BTreeMap;

    // Tally ledger evidence per provider id.
    let mut ready: BTreeMap<String, usize> = BTreeMap::new();
    let mut observed: BTreeMap<String, usize> = BTreeMap::new();
    for provider in providers {
        ready.insert(provider.provider_id.clone(), provider.covered_model_pairs);
        observed.insert(provider.provider_id.clone(), provider.total_model_pairs);
    }

    // Union of provider ids and display labels.
    let mut labels: BTreeMap<String, String> = BTreeMap::new();
    for profile in crate::provider_catalog::openai_compatible_profiles() {
        labels
            .entry(profile.id.to_string())
            .or_insert_with(|| profile.display_name.to_string());
    }
    for provider in crate::provider_catalog::login_providers() {
        // Skip non-model login providers: `AutoImport` is a credential-import
        // pseudo-provider, and `Google`/Gmail is an email-account OAuth
        // integration with no LLM catalog, so neither belongs in the
        // provider+model coverage roster.
        if matches!(
            provider.target,
            crate::provider_catalog::LoginProviderTarget::AutoImport
                | crate::provider_catalog::LoginProviderTarget::Google
        ) {
            continue;
        }
        labels
            .entry(provider.id.to_string())
            .or_insert_with(|| provider.display_name.to_string());
    }
    // Include any ledger-observed provider ids not in either static catalog.
    for provider in providers {
        labels
            .entry(provider.provider_id.clone())
            .or_insert_with(|| provider.provider_label.clone());
    }

    labels
        .into_iter()
        .map(|(provider_id, display_name)| {
            let doctor_drivable = doctor_supports_provider(&provider_id);
            let has_credential = provider_has_credential(&provider_id);
            let auth_method = provider_auth_method_label(&provider_id);
            let ready_pairs = ready.get(&provider_id).copied().unwrap_or(0);
            let observed_pairs = observed.get(&provider_id).copied().unwrap_or(0);
            let status = if ready_pairs > 0 {
                "READY"
            } else if observed_pairs > 0 {
                "in progress"
            } else if !doctor_drivable {
                "needs native suite"
            } else if !has_credential {
                "no key"
            } else {
                "untested"
            }
            .to_string();
            ProviderMonitorEntry {
                provider_id,
                display_name,
                auth_method,
                doctor_drivable,
                has_credential,
                ready_pairs,
                observed_pairs,
                status,
            }
        })
        .collect()
}

/// Human-readable label for how a provider authenticates, used to disambiguate
/// sibling providers that share a backend but differ by credential path. Falls
/// back to the login-provider catalog's `auth_kind`, and finally to a generic
/// "API key" for OpenAI-compatible profiles (which are all key-based).
fn provider_auth_method_label(provider_id: &str) -> String {
    if let Some(provider) = crate::provider_catalog::resolve_login_provider(provider_id) {
        return provider.auth_kind.label().to_string();
    }
    if crate::provider_catalog::openai_compatible_profile_by_id(provider_id).is_some() {
        return crate::provider_catalog::LoginProviderAuthKind::ApiKey
            .label()
            .to_string();
    }
    String::new()
}
