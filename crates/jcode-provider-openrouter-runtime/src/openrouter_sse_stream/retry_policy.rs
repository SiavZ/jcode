// Purpose: Classify HTTP and Azure stream failures and choose retry delays and troubleshooting hints.
// Invariants: Permanent Azure failures outrank transient markers and server hints respect the shared retry ceiling.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/retry_policy.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-core/src/transport.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/retry_policy.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_retry_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/attempt.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/tests.rs
/// Base delay for exponential backoff (in milliseconds)
const RETRY_BASE_DELAY_MS: u64 = 1000;

pub(super) const CREDIT_LIMIT_MESSAGE: &str =
    "this request requires more credits, or fewer max_tokens";

pub(super) fn local_endpoint_troubleshooting_hint(api_base: &str, _model: &str) -> &'static str {
    let lower = api_base.to_ascii_lowercase();
    if lower.contains("localhost:11434") || lower.contains("127.0.0.1:11434") {
        return "Ollama hint: make sure `ollama serve` is running, the model is installed with `ollama pull <model>`, and run jcode with an installed model, for example `jcode --provider ollama --model llama3.2 run 'hello'`. If replies ignore earlier turns, Ollama is truncating the prompt to its serving context: restart it with a larger window, e.g. `OLLAMA_CONTEXT_LENGTH=65536 ollama serve`.";
    }

    if lower.contains("localhost:1234") || lower.contains("127.0.0.1:1234") {
        return "LM Studio hint: start the Local Server in LM Studio, load a chat model, and run jcode with the exact model id shown by LM Studio's /v1/models endpoint.";
    }

    if lower.contains("localhost") || lower.contains("127.0.0.1") || lower.contains("[::1]") {
        return "Local endpoint hint: make sure the server is running, the base URL includes /v1, the selected model is loaded, and the server supports streaming POST /chat/completions.";
    }

    "Hint: check network connectivity, DNS/TLS, that the base URL includes the API version (usually /v1), and that the model exists on the provider."
}

/// Hint for an error response. Some providers send 429 for an outage of
/// their own upstream ("The model provider is temporarily unavailable"),
/// which is not the caller's rate limit: name the outage instead. A local
/// proxy relaying that outage gets the same hint, since the proxy is up.
pub(super) fn response_hint(status: u16, body: &str, api_base: &str, model: &str) -> &'static str {
    if jcode_provider_core::failover::is_content_policy_error(body) {
        return "Hint: the provider blocked this request under its content policy. Review the message and conversation context before retrying.";
    }
    let lower = body.to_lowercase();
    // Compatible endpoints disagree on the status for exhausted allowances.
    // In particular, Qwen returns 403 even when authentication succeeded.
    if matches!(status, 401 | 402 | 403 | 429) {
        if is_exhausted_quota_error(&lower) {
            return "Hint: the provider reports that your quota is exhausted. Check usage in the provider dashboard, wait for your quota to reset, or switch models or providers with /model.";
        }
        if status == 402 && lower.contains(CREDIT_LIMIT_MESSAGE) {
            return "Hint: the requested output limit exceeds the available credits. Set JCODE_OPENROUTER_MAX_TOKENS to a smaller positive value, check the provider's credit balance, or switch models with /model.";
        }
    }
    if status == 429 && is_provider_overload_message(&lower) && !lower.contains("rate limit") {
        return PROVIDER_OUTAGE_HINT;
    }
    http_status_hint(status, api_base, model)
}

pub(super) const PROVIDER_OUTAGE_HINT: &str = "Hint: the provider is overloaded or having a temporary server problem. jcode retries automatically, or switch to another provider with /model.";

/// Hint for a request the server answered with an error status. The network
/// is working (a response came back), so connectivity advice would mislead:
/// point at the key, the account balance, or the model instead.
pub(super) fn http_status_hint(status: u16, api_base: &str, model: &str) -> &'static str {
    let endpoint_hint = local_endpoint_troubleshooting_hint(api_base, model);
    let is_local = !endpoint_hint.starts_with("Hint: check network");
    match status {
        401 => {
            "Hint: authentication failed. Check that the API key or sign-in for this endpoint is present and current, or switch providers with /model."
        }
        403 => {
            "Hint: the provider denied access. Check the response and your permissions for this model."
        }
        402 => {
            "Hint: this is a billing limit, not a network problem. The key's balance or token allowance is used up: raise the limit or top up in the provider's dashboard, use another key, or switch to another provider with /model. If the key's allowance is resettable, it may recover after its reset time."
        }
        // A 429 means the server answered: the request reached the provider
        // and was rejected for quota, not connectivity. Point at the limit.
        429 => RATE_LIMIT_HINT,
        // Local servers (Ollama, LM Studio) answer 404 for a model that is
        // not installed or loaded, which their own hint already explains.
        404 if !is_local => {
            "Hint: the endpoint or model was not found. Check that the base URL includes the API version (usually /v1) and that the model exists on the provider."
        }
        // The server answered but is overloaded or failing on its side. The
        // request is retried automatically, so point at the provider, not the
        // network.
        500..=599 if !is_local => PROVIDER_OUTAGE_HINT,
        _ => endpoint_hint,
    }
}

/// An Azure protocol failure is not necessarily a transient transport failure.
/// Keep its retry decision separate from the legacy string classifier, and
/// retain the shared retry-hint error as a source for deadline extraction.
#[derive(Debug)]
pub(super) struct AzureResponseFailure {
    pub(super) retryable: bool,
    pub(super) source: anyhow::Error,
}

impl std::fmt::Display for AzureResponseFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.source, formatter)
    }
}

impl std::error::Error for AzureResponseFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

pub(super) fn retryable_stream_failure(error: &anyhow::Error) -> bool {
    let lower = format!("{error:#}").to_ascii_lowercase();
    if jcode_provider_core::recovery::turn_stop_lowercase(&lower).is_some() {
        return false;
    }
    if let Some(failure) = error.downcast_ref::<AzureResponseFailure>() {
        return failure.retryable;
    }
    // Preserve the existing classifier and full transport context for every
    // non-Azure failure, including HTTP errors and reqwest body errors.
    is_retryable_error(&lower)
}

pub(super) fn azure_response_failure(
    message: &str,
    retry_after_secs: Option<u64>,
) -> anyhow::Error {
    let lower = message.to_ascii_lowercase();
    // The shared Responses parser preserves error type/code in the message.
    // Permanent failures must win even if their prose mentions a timeout or
    // overload, or the server supplies a retry hint.
    let permanent = [
        "invalid_request",
        "invalid_argument",
        "content_filter",
        "content_policy",
        "authentication",
        "permission_denied",
        "insufficient_quota",
        "billing",
        "unauthorized",
        "forbidden",
        "model_not_found",
        "deployment_not_found",
        "tool argument snapshot differs",
    ]
    .iter()
    .any(|marker| lower.contains(marker));
    let transient = [
        "rate_limit",
        "rate limit",
        "server_error",
        "internal_error",
        "internal server error",
        "service_unavailable",
        "overloaded",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || jcode_provider_core::is_transient_transport_error(&lower);
    let retry_after = retry_after_secs.and_then(|seconds| {
        jcode_provider_core::retry_after::retry_after_body(
            &serde_json::json!({"retry_after_seconds": seconds}).to_string(),
        )
    });
    anyhow::Error::new(AzureResponseFailure {
        retryable: !permanent && (transient || retry_after.is_some()),
        source: jcode_provider_core::retry_after::error_with_retry_after(
            format!("Azure OpenAI Responses stream error: {message}"),
            retry_after,
        ),
    })
}

/// Extract the HTTP status code reported in a formatted provider error string.
///
/// Error strings produced in this module embed the status as `status: <code>`
/// (e.g. `status: 402 Payment Required`). The input may be lowercased before
/// it reaches here, so matching is case-insensitive.
pub(super) fn parsed_http_status(error_str: &str) -> Option<u16> {
    jcode_provider_core::parse_http_status_message(error_str)
}

/// Wait before retry `attempt`. A provider-requested delay (Retry-After) is
/// honored as sent, up to [`jcode_provider_core::retry_after::MAX_RETRY_AFTER`]
/// (already applied when it was parsed): resending sooner only draws another
/// rate limit. The configured backoff cap limits jcode's own exponential
/// backoff, not the provider's request.
pub(super) fn retry_wait(
    attempt: u32,
    server_hint: Option<std::time::Duration>,
    backoff_cap: std::time::Duration,
) -> std::time::Duration {
    match server_hint {
        Some(hint) => hint.min(jcode_provider_core::retry_after::MAX_RETRY_AFTER),
        None => jcode_provider_core::retry_after::retry_delay(attempt, RETRY_BASE_DELAY_MS, None)
            .min(backoff_cap),
    }
}

/// Hint for a 429. Kept next to [`retry_wait`] so the promise matches it.
pub(super) const RATE_LIMIT_HINT: &str = "Hint: the provider rate limited this request (per-minute or quota cap), not a network problem. jcode waits as long as the provider asks (up to 60s per retry) and backs off within its retry budget; if it keeps failing, wait a minute, lower request frequency, or switch to another provider with /model.";
/// Whether a lowercased response says the account's allowance is used up,
/// as opposed to asking the client to slow down.
fn is_exhausted_quota_error(error_str: &str) -> bool {
    [
        "freeusagelimiterror",
        "free usage limit",
        "insufficient_quota",
        "insufficient quota",
        "quota exhausted",
        "quota has been exhausted",
        "exceeded your current quota",
        "billing_hard_limit_reached",
    ]
    .iter()
    .any(|marker| error_str.contains(marker))
}

pub(super) fn is_retryable_error(error_str: &str) -> bool {
    // Explicit non-retryable HTTP statuses take precedence over the loose
    // substring heuristics below. These are deterministic client-side failures
    // (auth, billing, malformed request) where retrying is futile and just
    // burns time/credits. 429 (rate limit) is classified explicitly so it does
    // not depend on provider-specific body wording.
    match parsed_http_status(error_str) {
        Some(400 | 401 | 402 | 403 | 404 | 405 | 406 | 422) => return false,
        // 429 rate limit, and every 5xx: the server answered but is overloaded
        // or failing on its side. This includes non-standard codes such as the
        // 529 "overloaded" some OpenAI-compatible providers send (#1596).
        // A 429 that reports an exhausted allowance is not a rate limit: the
        // same request fails identically until the plan changes. Retrying it
        // left `jcode run` silent for minutes on a free-tier limit.
        Some(429) if is_exhausted_quota_error(error_str) || error_str.contains("billing") => {
            return false;
        }
        Some(429 | 500..=599) => return true,
        _ => {}
    }

    // A quota error embedded in a 200 SSE stream is never a cue to replay
    // output, even though the surrounding context says "stream error".
    if is_exhausted_quota_error(error_str) || error_str.contains(CREDIT_LIMIT_MESSAGE) {
        return false;
    }
    jcode_provider_core::is_transient_transport_error(error_str)
        || error_str.contains("stream error")
        || error_str.contains("eof")
        || error_str.contains("5")
            && (error_str.contains("50")
                || error_str.contains("502")
                || error_str.contains("503")
                || error_str.contains("504")
                || error_str.contains("internal server error"))
        || error_str.contains("overloaded")
        || is_provider_overload_message(error_str)
        || is_deploy_message(error_str)
        || is_interrupted_stream_message(error_str)
}

/// Wait between retries while a provider says it is deploying. Deploys take
/// minutes, so the default exponential backoff would spend the whole retry
/// budget in under a minute. With 8 attempts this covers about 3.5 minutes.
pub(super) const DEPLOY_RETRY_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(not(test))]
pub(super) fn deploy_retry_wait() -> std::time::Duration {
    DEPLOY_RETRY_WAIT
}

/// Tests exercise the real retry loop against a local server; a 30s wait
/// would only slow them down.
#[cfg(test)]
pub(super) fn deploy_retry_wait() -> std::time::Duration {
    std::time::Duration::from_millis(50)
}

/// Wording for a provider that is mid-deploy and asks to retry shortly
/// ("We're deploying an update right now ... Please try again shortly.",
/// `"code":"DEPLOYING"`). `error_str` is already lowercased by the caller.
pub(super) fn is_deploy_message(error_str: &str) -> bool {
    [
        "deploying",
        "try again shortly",
        "under maintenance",
        "maintenance mode",
    ]
    .iter()
    .any(|marker| error_str.contains(marker))
}

/// Wording for a provider that dropped its own upstream mid-response and
/// reports it as an error event inside the 200 stream (Openference: "The
/// model provider's stream was interrupted. Please retry."). The request was
/// fine, so resending it works. `error_str` is already lowercased.
pub(super) fn is_interrupted_stream_message(error_str: &str) -> bool {
    [
        "stream was interrupted",
        "stream interrupted",
        "response was interrupted",
        "connection was interrupted",
    ]
    .iter()
    .any(|marker| error_str.contains(marker))
}

/// Wording providers use for a temporary capacity problem, sometimes inside
/// a 200 SSE stream rather than as an HTTP status (e.g. Openference's
/// "We're experiencing heavy usage right now ... please try again in a
/// moment"). `error_str` is already lowercased by the caller.
fn is_provider_overload_message(error_str: &str) -> bool {
    [
        "heavy usage",
        "temporarily unavailable",
        "temporary unavailability",
        "try again in a moment",
        "server is busy",
        "at capacity",
        "capacity constraints",
        // Chinese-language gateways ("service temporarily unavailable").
        "服务暂时不可用",
    ]
    .iter()
    .any(|marker| error_str.contains(marker))
}
