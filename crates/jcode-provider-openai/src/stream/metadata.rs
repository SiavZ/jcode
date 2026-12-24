// Purpose: Extract retry and quota errors, sanitized cache diagnostics, tier, stop reason and token usage.
// Invariants: Allowlist diagnostics, hash response IDs and preserve inclusive input counts with optional cache details.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/stream/metadata.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-core/src/usage_limit.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/stream/metadata.rs
// ├── crates/jcode-provider-openai/src/stream.rs
// ├── crates/jcode-provider-openai/src/stream/events.rs
// ├── crates/jcode-provider-openai/src/stream_tests.rs
// └── crates/jcode-provider-openai/src/stream_tests/usage.rs
use jcode_message_types::StreamEvent;
use serde_json::Value;

/// Only for `error` / `response.failed` envelopes. Preserve sibling causes
/// before selecting the human-readable message and retry hint.
pub fn extract_error_with_retry(frame: &Value) -> (String, Option<u64>) {
    let response = &frame["response"];
    let error = [&response["error"], &frame["error"]]
        .into_iter()
        .find(|error| !error.is_null())
        .unwrap_or(frame);
    let (message, hint) = format_stream_error(response, error);
    match jcode_provider_core::recovery::error_envelope_stop(frame) {
        Some(stop) => (format!("{} {message}", stop.marker()), None),
        None => (message, hint),
    }
}

fn format_stream_error(response: &Value, error: &Value) -> (String, Option<u64>) {
    let message = error
        .get("message")
        .and_then(|v| v.as_str())
        .or_else(|| error.as_str())
        .or_else(|| response["status_message"].as_str())
        .or_else(|| response["message"].as_str())
        .unwrap_or("OpenAI response stream error (unknown)")
        .to_string();
    let error_type = error
        .get("type")
        .and_then(Value::as_str)
        .filter(|kind| !matches!(*kind, "error" | "response.failed" | "response.error"));
    let code = error.get("code").and_then(|v| v.as_str());

    let message_lower = message.to_lowercase();
    let message = match (error_type, code) {
        (Some(error_type), Some(code))
            if !message_lower.contains(&error_type.to_lowercase())
                && !message_lower.contains(&code.to_lowercase()) =>
        {
            format!("{} ({}): {}", error_type, code, message)
        }
        (Some(error_type), _) if !message_lower.contains(&error_type.to_lowercase()) => {
            format!("{}: {}", error_type, message)
        }
        (_, Some(code)) if !message_lower.contains(&code.to_lowercase()) => {
            format!("{}: {}", code, message)
        }
        _ => message,
    };

    let retry_after = error
        .get("retry_after")
        .and_then(|v| v.as_u64())
        .or_else(|| response["retry_after"].as_u64());

    // Codex subscription exhaustion delivered as a stream error event (the
    // WebSocket transport): add the stable account-usage-limit marker so
    // account failover can react, unless the reset is only moments away.
    let message = if error_type == Some("usage_limit_reached") {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let number = |key: &str| {
            error.get(key).and_then(|v| {
                v.as_i64()
                    .or_else(|| match v.as_str()?.trim().parse::<i64>() {
                        Ok(value) => Some(value),
                        Err(error) => {
                            jcode_logging::debug(&format!("Invalid OpenAI quota {key}: {error}"));
                            None
                        }
                    })
            })
        };
        let resets_at = number("resets_at")
            .or_else(|| number("resets_in_seconds").and_then(|s| now.checked_add(s)));
        if jcode_provider_core::usage_limit::is_far_usage_limit_reset(
            resets_at.map(|at| at.saturating_sub(now)),
        ) {
            format!(
                "{message} {}",
                jcode_provider_core::account_usage_limit_marker(resets_at)
            )
        } else {
            message
        }
    } else {
        message
    };

    (message, retry_after)
}
// Keep this explicitly allowlisted. Never log the response body: it can contain
// user text, tool arguments, encrypted reasoning, and provider-private fields.
pub(super) fn cache_response_evidence(response: &Value) -> Value {
    let identifier = |field: &str| {
        response.get(field).and_then(Value::as_str).filter(|value| {
            !value.is_empty()
                && value.len() <= 128
                && value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-._/".contains(&c))
        })
    };
    let usage = response.get("usage");
    let diagnostic = response.get("prompt_cache_diagnostics");
    let allowed_diagnostic = |field: &str, allowed: &[&str]| {
        diagnostic
            .and_then(|value| value.get(field))
            .and_then(Value::as_str)
            .filter(|value| allowed.contains(value))
            .map(str::to_owned)
    };
    serde_json::json!({
        "response_id_hash": response.get("id").and_then(Value::as_str)
            .map(|id| jcode_provider_core::fingerprint::stable_hash_json(&Value::String(id.to_owned()))),
        "model": identifier("model"),
        "service_tier": identifier("service_tier"),
        "input_tokens": usage.and_then(|value| value.get("input_tokens")).and_then(Value::as_u64),
        "cached_tokens": usage.and_then(|value| extract_input_token_detail(value, "cached_tokens")),
        "cache_write_tokens": usage.and_then(|value| extract_input_token_detail(value, "cache_write_tokens")),
        "diagnostic_type": allowed_diagnostic("type", &["cache_hit", "cache_miss", "comparison_response_not_found", "unavailable"]),
        "diagnostic_reason": allowed_diagnostic("reason", &[
            "model_changed", "prompt_cache_key_changed", "service_tier_changed", "tools_changed",
            "text_format_changed", "reasoning_effort_changed", "verbosity_changed", "context_compacted", "input_changed",
        ]),
        "comparison_reusable_tokens": diagnostic.and_then(|value| value.get("comparison_reusable_tokens")).and_then(Value::as_u64),
        "cache_missed_tokens": diagnostic.and_then(|value| value.get("cache_missed_tokens")).and_then(Value::as_u64),
    })
}

pub(super) fn extract_service_tier(response: &Value) -> Option<StreamEvent> {
    let tier = response.get("service_tier")?.as_str()?.trim();
    (!tier.is_empty()).then(|| StreamEvent::ServiceTier {
        tier: tier.to_string(),
        requested: None,
    })
}

fn extract_last_assistant_message_phase(response: &Value) -> Option<String> {
    let output = response.get("output")?.as_array()?;
    output.iter().rev().find_map(|item| {
        if item.get("type").and_then(|v| v.as_str()) != Some("message") {
            return None;
        }
        if item.get("role").and_then(|v| v.as_str()) != Some("assistant") {
            return None;
        }
        item.get("phase")
            .and_then(|v| v.as_str())
            .map(|phase| phase.to_string())
    })
}

pub(super) fn extract_stop_reason_from_response(
    response: &Value,
    tools_complete: bool,
) -> Option<String> {
    let status = response.get("status").and_then(|v| v.as_str());
    if status == Some("completed") {
        if !tools_complete
            && extract_last_assistant_message_phase(response).as_deref() == Some("commentary")
        {
            return Some("commentary".to_string());
        }
        return None;
    }

    let incomplete_reason = response
        .get("incomplete_details")
        .and_then(|v| v.get("reason"))
        .and_then(|v| v.as_str());

    if let Some(reason) = incomplete_reason {
        return Some(reason.to_string());
    }

    status
        .filter(|value| !value.is_empty())
        .map(|value| value.to_string())
}

fn extract_input_token_detail(usage: &Value, field: &str) -> Option<u64> {
    // Fall back per field: an empty/null Responses detail object should not
    // hide a value reported under the compatibility prompt_tokens_details key.
    ["input_tokens_details", "prompt_tokens_details"]
        .iter()
        .find_map(|key| usage.get(key)?.get(field)?.as_u64())
}

/// Extract provider counters without converting inclusive OpenAI input totals.
pub fn extract_usage_from_response(response: &Value) -> Option<StreamEvent> {
    let usage = response.get("usage")?;
    let input_tokens = usage.get("input_tokens").and_then(|v| v.as_u64());
    let output_tokens = usage.get("output_tokens").and_then(|v| v.as_u64());
    // OpenAI input_tokens is the total, including both cache-read and
    // cache-write subsets. Do not add these details to it or infer writes from
    // an uncached remainder: missing details mean unknown, not zero.
    let cache_read_input_tokens = extract_input_token_detail(usage, "cached_tokens");
    let cache_creation_input_tokens = extract_input_token_detail(usage, "cache_write_tokens");
    if input_tokens.is_some()
        || output_tokens.is_some()
        || cache_read_input_tokens.is_some()
        || cache_creation_input_tokens.is_some()
    {
        Some(StreamEvent::TokenUsage {
            input_tokens,
            output_tokens,
            cache_read_input_tokens,
            cache_creation_input_tokens,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod account_usage_limit_tests {
    use super::*;

    #[test]
    fn malformed_reset_timestamp_falls_back_to_relative_seconds() {
        let error = serde_json::json!({
            "type": "usage_limit_reached",
            "message": "limit",
            "resets_at": "unknown",
            "resets_in_seconds": " 20 "
        });
        let (message, _) = extract_error_with_retry(&serde_json::json!({ "error": error }));
        assert_eq!(
            jcode_provider_core::classify_account_usage_limit(&message),
            None
        );
    }

    #[test]
    fn usage_limit_reached_stream_error_carries_account_marker() {
        let error = serde_json::json!({
            "type": "usage_limit_reached",
            "message": "The usage limit has been reached",
            "resets_in_seconds": 7200
        });
        let (message, _) = extract_error_with_retry(&serde_json::json!({ "error": error }));
        let limit = jcode_provider_core::classify_account_usage_limit(&message)
            .unwrap_or_else(|| panic!("marker missing: {message}"));
        assert!(limit.resets_at.is_some());

        let short = serde_json::json!({
            "type": "usage_limit_reached",
            "message": "limit",
            "resets_in_seconds": 20
        });
        let (message, _) = extract_error_with_retry(&serde_json::json!({ "error": short }));
        assert_eq!(
            jcode_provider_core::classify_account_usage_limit(&message),
            None
        );
    }
}
