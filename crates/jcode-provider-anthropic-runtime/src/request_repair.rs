// Purpose: Choose host model substitutions and repair unsupported reasoning or tenant search replay after rejection.
// Invariants: Keep tenant credentials and explicit model pins intact. Never expose a tenant error body in a status message or log.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/request_repair.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/error_classification.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/request_repair.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// └── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
use super::*;

/// Repair only a rejected HTTP request. Each repair removes an unsupported
/// field or replay block, or uses the single allowed replacement model. Never
/// put an upstream error body in a status message or the host's logs.
pub(super) fn repair_tenant_request(
    error: &anyhow::Error,
    request: &mut ApiRequest,
    model: &mut String,
    is_oauth: bool,
    allow_model_fallback: bool,
    settings: &reasoning_request::RetrySettings,
) -> Option<String> {
    let message = error.to_string().to_ascii_lowercase();
    let status = jcode_provider_core::transport::native_http_status(&message)?;
    if is_oauth_auth_error(&message) || (status != 429 && is_account_limit_error(&message)) {
        return None;
    }
    if status == 400 {
        if is_reasoning_unsupported_error(&message)
            && reasoning_request::recover_rejected_reasoning(request, model, is_oauth)
        {
            return Some(
                "Anthropic rejected optional reasoning fields, retrying without them".into(),
            );
        }
        if jcode_provider_anthropic::is_invalid_native_replay_error(&message)
            && jcode_provider_anthropic::downgrade_native_replay(&mut request.messages)
        {
            return Some("Anthropic rejected search history, retrying with text summaries".into());
        }
    }
    if !allow_model_fallback {
        return None;
    }
    let fallback = tenant_model_replacement(model, status, &message, is_oauth)?;
    settings.reshape(request, &fallback, is_oauth);
    *model = fallback;
    Some(format!(
        "Anthropic default model unavailable, trying {model}"
    ))
}

pub(super) fn host_model_fallback(
    model_name: &str,
    tried_models: &[String],
    is_oauth: bool,
    error_str: &str,
    e: &anyhow::Error,
) -> Option<(String, String)> {
    // Model not found (e.g. a retired or renamed model id): the
    // server rejects the request up front with a 404 before any
    // output streams. Transparently fall back to the *best* available
    // model so the in-flight request still completes instead of
    // hard-failing, and persist the switch so later turns reuse the
    // working model. The fallback honors any server "Please use X"
    // recommendation, then the curated flagship-first quality order,
    // and never downgrades to a cheaper tier when a stronger model is
    // available (see `anthropic_fallback_model`).
    if is_model_not_found_error(error_str)
        && let Some(fallback) = anthropic_fallback_model(tried_models, error_str)
    {
        jcode_base::logging::warn(&format!(
            "Anthropic model '{}' is not available ({}); retrying with fallback '{}'",
            model_name, e, fallback
        ));
        // Surface the substitution so the user is not silently moved
        // to a different model than they selected.
        let detail = format!(
            "⚠ '{}' is unavailable; falling back to '{}'",
            strip_1m_suffix(model_name),
            strip_1m_suffix(&fallback)
        );
        return Some((fallback, detail));
    }

    // Anthropic OAuth can reject Fable with a model-scoped weekly
    // quota error before the usage cache observes the exhausted
    // window. This is terminal for Fable, not a transient 429.
    if is_oauth
        && is_fable_scoped_limit_error(model_name, error_str)
        && let Some(fallback) = AnthropicProvider::best_available_opus_model(model_name)
    {
        jcode_base::logging::warn(&format!(
            "Anthropic Fable weekly quota is exhausted ({}); retrying with '{}'",
            e, fallback
        ));
        let detail = format!(
            "⚠ '{}' weekly limit reached; switching to '{}'",
            strip_1m_suffix(model_name),
            strip_1m_suffix(&fallback)
        );
        return Some((fallback, detail));
    }
    None
}

// Reasoning request rejected (e.g. a model listed with effort or
// thinking capabilities that the live API does not actually
// accept: "adaptive thinking is not supported on this model" or
// "This model does not support the effort parameter."). Self-heal
// once by stripping optional reasoning fields. Always-on models
// only drop effort, preserving summarized adaptive thinking and
// binding controls. If those fields are rejected too, surface
// the error rather than silently changing conversation semantics.
pub(super) fn repair_host_reasoning(
    request: &mut ApiRequest,
    model_name: &str,
    is_oauth: bool,
    error_str: &str,
) -> bool {
    (request.thinking.is_some() || request.output_config.is_some())
        && is_reasoning_unsupported_error(error_str)
        && reasoning_request::recover_rejected_reasoning(request, model_name, is_oauth)
}
