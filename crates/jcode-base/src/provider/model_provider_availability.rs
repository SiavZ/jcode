// Purpose: Record and clear account-scoped provider failures and explain current pool eligibility.
// Invariants: Expire temporary failures and apply quota recovery only to matching, sufficiently old observations.
// Outbound module/file tree:
// crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/account_failover/exhaustion.rs
// ├── crates/jcode-base/src/provider/catalog_scheduler.rs
// ├── crates/jcode-base/src/provider/model_catalog_service.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/catalog_scope.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models/quota_recovery_tests.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_selection.rs
// ├── crates/jcode-base/src/provider/catalog_routes/picker.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/credit_failover.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/quota_recovery_tests.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/multi_provider/pool.rs
// ├── crates/jcode-base/src/provider/multi_provider/retry.rs
// ├── crates/jcode-base/src/provider/startup/session_pool.rs
// ├── crates/jcode-base/src/provider/stream_start.rs
// ├── crates/jcode-base/src/provider/tests/account_exhaustion.rs
// ├── crates/jcode-base/src/provider/tests/account_failover.rs
// ├── crates/jcode-base/src/provider/tests/account_failover_api_pin.rs
// ├── crates/jcode-base/src/provider/tests/account_rotation.rs
// ├── crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/provider/tests/automatic_reset.rs
// ├── crates/jcode-base/src/provider/tests/billing_failover.rs
// ├── crates/jcode-base/src/provider/tests/billing_siblings.rs
// ├── crates/jcode-base/src/provider/tests/catalog_subscription.rs
// ├── crates/jcode-base/src/provider/tests/failover_cases_1_tests.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-base/src/provider/tests/pool_targets.rs
// ├── crates/jcode-base/src/provider/tests/quota_recheck.rs
// ├── crates/jcode-base/src/provider/tests/quota_snapshot.rs
// ├── crates/jcode-base/src/provider/tests/startup_pool.rs
// ├── crates/jcode-base/src/provider/tests/startup_pool/defaults.rs
// ├── crates/jcode-base/src/usage/account_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/cache.rs
// ├── crates/jcode-base/src/usage/flight_tests.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-base/src/usage/recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime_model_errors.rs
// └── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
use super::*;

pub(super) fn runtime_provider_unavailability(
    provider: &str,
) -> Option<RuntimeProviderUnavailability> {
    let key = current_provider_runtime_scope_key(provider);
    runtime_provider_unavailability_for_key(&key)
}

pub(super) fn runtime_provider_unavailability_for_key(
    key: &str,
) -> Option<RuntimeProviderUnavailability> {
    let mut unavailable = match ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write() {
        Ok(unavailable) => unavailable,
        Err(error) => {
            crate::logging::warn(&format!("Provider availability lock poisoned: {error}"));
            return None;
        }
    };
    if let Some(entry) = unavailable.get(key) {
        let quota_reset_passed = is_quota_failure(&entry.reason)
            && jcode_provider_core::classify_account_usage_limit(&entry.reason)
                .and_then(|limit| limit.resets_at)
                .is_some_and(|reset| {
                    let observed = entry
                        .observed_at
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .map(|elapsed| elapsed.as_secs() as i64)
                        .unwrap_or(i64::MAX);
                    reset > observed && reset <= chrono::Utc::now().timestamp()
                });
        if !quota_reset_passed && entry.recorded_at.elapsed() <= PROVIDER_RUNTIME_UNAVAILABLE_TTL {
            return Some(entry.clone());
        }
        unavailable.remove(key);
    }
    None
}

/// Snapshot a local pool identity's cooldown as a stable absolute deadline.
/// This never reads credentials, changes the active account, or exposes the
/// recorded error, which may contain account-specific diagnostic material.
pub fn provider_unavailable_until_unix_ms_for_pool_key(pool_key: &str) -> Option<u64> {
    let (provider, label) = pool_key
        .split_once(':')
        .map_or((pool_key, None), |(provider, label)| {
            (provider, Some(label))
        });
    let scope = if label.is_some() {
        provider_runtime_scope_key(provider, label)
    } else {
        current_provider_runtime_scope_key(provider)
    };
    let entry = runtime_provider_unavailability_for_key(&scope)?;
    let deadline = entry
        .observed_at
        .checked_add(PROVIDER_RUNTIME_UNAVAILABLE_TTL)?;
    // A pre-epoch clock reading cannot be advertised as an unsigned deadline.
    let Ok(elapsed) = deadline.duration_since(SystemTime::UNIX_EPOCH) else {
        return None;
    };
    let millis = elapsed.as_millis();
    Some(millis.min(u128::from(u64::MAX)) as u64)
}

pub fn record_provider_unavailable_for_account(provider: &str, reason: &str) {
    let key = current_provider_runtime_scope_key(provider);
    record_provider_unavailable_for_key(key, reason);
}

/// Record a session-bound login failure without changing global auth selection.
/// Sessions pinned to other accounts of the same provider are unaffected.
pub fn record_provider_unavailable_for_account_label(
    provider: &str,
    label: Option<&str>,
    reason: &str,
) {
    record_provider_unavailable_for_key(provider_runtime_scope_key(provider, label), reason);
}

/// Cooldown key of the OpenRouter slot, by the name its runtime shows. Every
/// `[providers.<name>]` profile runs in that slot with a login of its own, so
/// a rejection of one must not hold back the others.
pub fn openrouter_slot_cooldown_key(runtime_name: &str) -> String {
    if runtime_name.eq_ignore_ascii_case("openrouter") {
        return "openrouter".to_string();
    }
    format!("openrouter:{runtime_name}")
}

/// Cooldown key of a Claude API login. An `anthropic-compatible` profile runs in
/// the same slot with a login of its own, so it has a key of its own.
pub fn anthropic_api_cooldown_key(profile: Option<&str>) -> String {
    match profile {
        Some(name) => format!("anthropic-api:{name}"),
        None => "anthropic-api".to_string(),
    }
}

/// Clear the unavailability of `provider` for one account label.
pub fn clear_provider_unavailable_for_label(provider: &str, account_label: &str) {
    let key = provider_runtime_scope_key(provider, Some(account_label));
    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write()
        && unavailable.remove(&key).is_some()
    {
        crate::provider::bump_catalog_generation();
    }
}

pub(super) fn record_provider_unavailable_for_key(key: String, reason: &str) {
    // The local request guard already consults quota on each attempt. Echoing
    // its refusal as a runtime denial would outlive a reset or a fresh sample.
    let reason = reason.trim();
    if reason == "OAuth usage exhausted"
        || reason.ends_with(" is unavailable: OAuth usage exhausted")
    {
        return;
    }
    if key.trim().is_empty() {
        return;
    }

    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write() {
        crate::usage::record_usage_denial(&key);
        let generation = if key.starts_with("openai::") {
            crate::usage::note_openai_unavailability_observed()
        } else {
            0
        };
        unavailable.insert(
            key,
            RuntimeProviderUnavailability {
                generation,
                reason: reason.to_string(),
                recorded_at: Instant::now(),
                observed_at: SystemTime::now(),
            },
        );
        crate::provider::bump_catalog_generation();
    }
}

pub fn clear_provider_unavailable_for_account(provider: &str) {
    let key = current_provider_runtime_scope_key(provider);
    if key.trim().is_empty() {
        return;
    }

    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write()
        && unavailable.remove(&key).is_some()
    {
        crate::provider::bump_catalog_generation();
    }
}

/// An accepted request cannot erase a denial observed by another session after
/// this request started. Explicit earned resets still use unconditional clears.
pub(crate) fn clear_provider_unavailability_after_request(
    provider: &str,
    label: Option<&str>,
    started: Instant,
) {
    let key = match label {
        Some(label) => provider_runtime_scope_key(provider, Some(label)),
        None => current_provider_runtime_scope_key(provider),
    };
    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write()
        && unavailable
            .get(&key)
            .is_some_and(|entry| entry.recorded_at <= started)
    {
        unavailable.remove(&key);
        crate::provider::bump_catalog_generation();
    }
}

/// A confirmed reset or successful usage probe can supersede older quota
/// failures, while retaining authentication, billing, and transport failures.
/// The observation cutoff prevents clearing a newer completion failure.
pub(crate) fn clear_quota_unavailability_observed_before(
    provider: &str,
    label: &str,
    observed_before: Instant,
) {
    let key = provider_runtime_scope_key(provider, Some(label));
    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write()
        && unavailable.get(&key).is_some_and(|entry| {
            entry.recorded_at <= observed_before && is_quota_failure(&entry.reason)
        })
    {
        unavailable.remove(&key);
        crate::provider::bump_catalog_generation();
    }
}

fn is_quota_failure(reason: &str) -> bool {
    let lower = reason.to_ascii_lowercase();
    // Unknown and mixed failure reasons remain unavailable conservatively.
    // A reset timestamp may contain 401 or 403 without being an HTTP status.
    if reason
        .split(|c: char| !c.is_ascii_digit())
        .any(|n| matches!(n, "401" | "403"))
    {
        return false;
    }
    if [
        "auth",
        "forbidden",
        "access denied",
        "billing",
        "credit",
        "payment",
        "timeout",
        "timed out",
        "connection",
        "network",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return false;
    }
    [
        "quota",
        "usage_limit",
        "usage limit",
        "usage exhausted",
        "out of usage",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || jcode_provider_core::classify_account_usage_limit(reason).is_some()
}

/// Clear the quota cooldown for the exact OpenAI account that was reset, even
/// if the active account changed while confirmation or redemption was pending.
/// `None` refers to the default scope, not the current active account.
pub fn clear_openai_provider_unavailability_for_account_label(account_label: Option<&str>) {
    let key = provider_runtime_scope_key("openai", account_label);
    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write()
        && unavailable.remove(&key).is_some()
    {
        crate::provider::bump_catalog_generation();
    }
    if let Some(label) = account_label {
        crate::provider::account_failover::clear_account_exhausted(
            jcode_provider_core::AccountProviderKind::OpenAi,
            label,
        );
    }
}

pub(super) fn is_usage_limit_cooldown_reason(reason: &str) -> bool {
    let lower = reason.to_ascii_lowercase();
    if [
        "401",
        "403",
        "unauthorized",
        "forbidden",
        "access denied",
        "authentication",
        "credentials",
        "token exchange",
    ]
    .iter()
    .any(|term| lower.contains(term))
    {
        return false;
    }
    jcode_provider_core::classify_account_usage_limit(reason).is_some()
        || [
            "usage",
            "quota",
            "rate limit",
            "rate-limit",
            "rate_limit",
            "too many requests",
            "429",
            "limit reached",
        ]
        .iter()
        .any(|term| lower.contains(term))
}

/// Compare and remove under each owning lock. No locks are nested, and a
/// snapshot accepted before a new mark cannot remove that newer observation.
pub(crate) fn clear_openai_unavailability_through_generation<'a>(
    label: impl Into<Option<&'a str>>,
    generation: u64,
) {
    clear_openai_scope_unavailability_through_generation(label.into(), generation);
}

/// `None` is the literal default scope, not the globally selected saved login.
fn clear_openai_scope_unavailability_through_generation(label: Option<&str>, generation: u64) {
    let key = provider_runtime_scope_key("openai", label);
    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write()
        && unavailable.get(&key).is_some_and(|entry| {
            entry.generation <= generation && is_usage_limit_cooldown_reason(&entry.reason)
        })
    {
        unavailable.remove(&key);
        crate::provider::bump_catalog_generation();
    }
    if let Some(label) = label {
        crate::provider::account_failover::clear_openai_account_exhausted_through_generation(
            label, generation,
        );
    }
}

/// Clear the quota cooldown for the exact Claude login whose limits were reset.
/// `None` refers to the active (or default) login.
pub fn clear_claude_provider_unavailability_for_account_label(account_label: Option<&str>) {
    let key = provider_runtime_scope_key("claude", account_label);
    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write()
        && unavailable.remove(&key).is_some()
    {
        crate::provider::bump_catalog_generation();
    }
    if let Some(label) = account_label {
        crate::provider::account_failover::clear_account_exhausted(
            jcode_provider_core::AccountProviderKind::Claude,
            label,
        );
    }
}

/// Clear the unavailability of every `[providers.<name>]` profile.
///
/// Called when a login changed. The notice of that rarely names the profile, and
/// one more request to a profile that is still rejected does no harm.
pub fn clear_gateway_profile_unavailability() {
    // A profile name follows one colon. The slot's own login has two there.
    let is_profile = |key: &String| {
        ["openrouter:", "anthropic-api:"]
            .iter()
            .filter_map(|slot| key.strip_prefix(slot))
            .any(|rest| !rest.starts_with(':'))
    };
    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write() {
        let before = unavailable.len();
        unavailable.retain(|key, _| !is_profile(key));
        if unavailable.len() != before {
            crate::provider::bump_catalog_generation();
        }
    }
}

/// Clear all runtime model unavailability markers.
pub fn clear_all_model_unavailability_for_account() {
    let scope = current_openai_account_scope();
    OPENAI_MODEL_CATALOG_SERVICE.clear_runtime_model_unavailable_scope(&scope);
    crate::provider::bump_catalog_generation();
}

/// Clear the runtime provider unavailability markers of the active accounts.
///
/// Called on account switches and relogins. Claude markers are keyed by label,
/// and a relogin often reuses the label for a different account, so the
/// active Claude login's marker (for example an old usage-limit 429) must be
/// dropped here too, or the precheck keeps skipping Claude for the new login.
pub fn clear_all_provider_unavailability_for_account() {
    let openai_prefix = format!("openai::{}", current_openai_account_scope());
    let claude_key = provider_runtime_scope_key("claude", None);
    if let Ok(mut unavailable) = ACCOUNT_RUNTIME_UNAVAILABLE_PROVIDERS.write() {
        let before = unavailable.len();
        unavailable.retain(|key, _| !key.starts_with(&openai_prefix) && *key != claude_key);
        if unavailable.len() != before {
            crate::provider::bump_catalog_generation();
        }
    }
}

pub fn provider_unavailability_detail_for_account(provider: &str) -> Option<String> {
    let entry = runtime_provider_unavailability(provider)?;
    Some(format_provider_unavailability_detail(entry))
}

/// Read another login's cooldown without changing the process-wide active login.
pub fn provider_unavailability_detail_for_account_label(
    provider: &str,
    account_label: Option<&str>,
) -> Option<String> {
    let key = provider_runtime_scope_key(provider, account_label);
    let entry = runtime_provider_unavailability_for_key(&key)?;
    Some(format_provider_unavailability_detail(entry))
}

pub(super) fn format_provider_unavailability_detail(
    entry: RuntimeProviderUnavailability,
) -> String {
    let mut detail = entry.reason;
    if let Ok(elapsed) = SystemTime::now().duration_since(entry.observed_at) {
        detail.push_str(&format!(
            " (runtime-error, {} ago)",
            catalog_metadata::format_elapsed_duration_short(elapsed)
        ));
    }

    detail
}

#[cfg(test)]
#[path = "models/quota_recovery_tests.rs"]
mod quota_recovery_tests;

/// Whether a model-access error describes a temporary failure to verify
/// access (retry the same model) rather than a definitive denial. Such errors
/// must never be recorded as unavailability or trigger a model fallback.
/// Expects lowercase input.
pub fn is_transient_model_access_message(lower: &str) -> bool {
    const TRANSIENT_HINTS: &[&str] = &[
        "unable to verify",
        "could not verify",
        "couldn't verify",
        "failed to verify",
        "please retry",
        "try again",
        "temporarily",
        "right now",
    ];
    TRANSIENT_HINTS.iter().any(|hint| lower.contains(hint))
}
