// Purpose: Normalize provider and side-call token measurements and emit attributed spend reports.
// Invariants: Prefer the caller session and observed model metadata, skip zero usage and preserve unknown cache counts.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/activity.rs
// ├── crates/jcode-telemetry-core/src/tests/reports.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// └── crates/jcode-tui/src/tui/app/turn/events.rs
use super::*;

/// Where a provider call originated, for usage accounting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageSource {
    /// A normal agent turn (foreground, swarm worker, background, subagent).
    Agent,
    /// A compaction summary request.
    Compaction,
    /// A memory/sidecar helper request.
    Sidecar,
}

impl UsageSource {
    fn as_str(self) -> &'static str {
        match self {
            UsageSource::Agent => "agent",
            UsageSource::Compaction => "compaction",
            UsageSource::Sidecar => "sidecar",
        }
    }
}

/// Emit a `usage_report` for one provider response, attributed to the calling
/// session and supplied model label. This legacy API does not claim the label
/// was resolved by the provider. Use the attribution API for observed IDs.
///
/// This is the authoritative spend signal. Unlike `session_end`, it does not
/// depend on the session ending cleanly and does not read the process-global
/// telemetry session, so concurrent agents in one server process (swarm
/// workers, background tasks, desktop panels) are each attributed correctly.
/// Delivery persists before returning and retries in the background. A server
/// acknowledgement is required to remove the event. Token counts only, no content.
pub fn record_provider_usage(
    session_id: Option<&str>,
    provider: &str,
    model: &str,
    source: UsageSource,
    usage: ProviderUsage,
) {
    record_provider_usage_with_model_attribution(session_id, provider, model, None, source, usage);
}

/// Record request attribution separately from the actual provider response ID.
/// Only response-observed IDs belong in `resolved_model`. Unknown resolution
/// leaves the requested label effective without claiming it was resolved.
pub fn record_provider_usage_with_model_attribution(
    session_id: Option<&str>,
    provider: &str,
    requested_model: &str,
    resolved_model: Option<&str>,
    source: UsageSource,
    usage: impl Into<[Option<u64>; 4]>,
) {
    record_response_usage(
        session_id,
        provider,
        requested_model,
        resolved_model,
        source,
        usage,
        None,
    );
}

/// The request identity stays `worker` on reverse inference. Only the native
/// layout travels with its counters, not the endpoint or billing credential.
/// Pass partial counters as `[input, output, read, write]`. A `ProviderUsage`
/// supplies measured input and output, including when either is zero.
pub fn record_response_usage(
    session_id: Option<&str>,
    provider: &str,
    requested_model: &str,
    resolved_model: Option<&str>,
    source: UsageSource,
    usage: impl Into<[Option<u64>; 4]>,
    includes_cache: Option<bool>,
) {
    if !is_enabled() || provider == "serverless" {
        return;
    }
    let Some(usage) = ProviderUsage::normalized(usage.into(), provider, includes_cache) else {
        return;
    };
    // Do not enqueue a report the Worker can never acknowledge. Match
    // MAX_USAGE_TOKENS_PER_REPORT on the server.
    let Some(total_tokens) = usage
        .total_tokens()
        .filter(|n| (1..=50_000_000).contains(n))
    else {
        return;
    };
    let Some(id) = get_or_create_id() else {
        return;
    };
    let session_id = session_id
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(current_session_id)
        .unwrap_or_else(|| {
            logging::debug("recording usage without a telemetry session");
            String::new()
        });
    let cache_read = usage.cache_read_input_tokens.unwrap_or(0);
    let cache_creation = usage.cache_creation_input_tokens.unwrap_or(0);
    // Ingestion bounds model IDs by UTF-8 bytes. Never truncate an ID into
    // a different model or enqueue an event that cannot be delivered.
    let model_label = |raw: &str| {
        let label = sanitize_telemetry_label(raw);
        (!label.is_empty() && label.len() <= 120).then_some(label)
    };
    let requested_model = model_label(requested_model);
    let resolved_model = resolved_model.and_then(model_label);
    let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
    let event = UsageReportEvent {
        usage_contract_version: 2,
        occurred_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        event_id: new_event_id(),
        id,
        session_id,
        event: "usage_report",
        version: version(),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        source: source.as_str(),
        provider: sanitize_telemetry_label(provider),
        model: resolved_model
            .as_deref()
            .or(requested_model.as_deref())
            .unwrap_or("unknown")
            .to_owned(),
        requested_model,
        resolved_model,
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cache_read_input_tokens: cache_read,
        cache_creation_input_tokens: cache_creation,
        total_tokens,
        responses: 1,
        schema_version,
        build_channel,
        is_git_checkout: git_checkout,
        is_ci: ci,
        ran_from_cargo: from_cargo,
    };
    send_background_event("usage_report", serde_json::to_value(&event));
}

/// Convenience wrapper for side calls made through
/// `Provider::complete_simple_with_usage`.
pub fn record_simple_completion_usage(
    session_id: Option<&str>,
    provider: &str,
    model: &str,
    source: UsageSource,
    usage: jcode_provider_core::SimpleCompletionUsage,
) {
    record_simple_completion_attempts(session_id, provider, model, source, &usage);
    if source == UsageSource::Agent && usage.is_empty() {
        ProviderUsage::record_observation(provider, usage.counters(), usage.input_includes_cache);
    }
}

// Each response needs its own attribution and cache normalization. A rollback
// only discards the draft, not measured usage, even if the retry reports none.
fn record_simple_completion_attempts(
    session_id: Option<&str>,
    provider: &str,
    model: &str,
    source: UsageSource,
    usage: &jcode_provider_core::SimpleCompletionUsage,
) {
    for attempt in usage.measured_attempts() {
        let provider = attempt.request_provider.as_deref().unwrap_or(provider);
        let counters = attempt.counters();
        // The inline TUI owns its agent stream. Sidecar and compaction
        // reports are independent and must not become foreground turns.
        if source == UsageSource::Agent {
            ProviderUsage::record_observation(provider, counters, attempt.input_includes_cache);
        }
        record_response_usage(
            session_id,
            provider,
            attempt.requested_model.as_deref().unwrap_or(model),
            attempt.resolved_model.as_deref(),
            source,
            counters,
            attempt.input_includes_cache,
        );
    }
}

/// Record only usage actually observed before a simple completion failed.
/// Untyped failures have no authoritative usage and must not be estimated.
pub fn record_simple_completion_failure_usage(
    session_id: Option<&str>,
    source: UsageSource,
    error: &anyhow::Error,
) {
    if let Some(failure) = error.downcast_ref::<jcode_provider_core::SimpleCompletionError>() {
        record_simple_completion_attempts(
            session_id,
            &failure.provider,
            &failure.model,
            source,
            &failure.usage,
        );
    }
}
