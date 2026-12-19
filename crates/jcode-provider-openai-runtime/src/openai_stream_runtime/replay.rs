// Purpose: Build and fingerprint incremental and full-replay WebSocket requests.
// Invariants: Full replay discards previous_response_id and replaces input. Keep delta and replay cache namespaces distinct and release fingerprint copies before sending.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/replay.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_input.rs
// ├── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_runtime/replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_full_replay_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// └── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
use super::*;

pub(super) fn persistent_ws_delta_request(
    request: &Value,
    incremental_items: &[Value],
    previous_response_id: &str,
) -> Value {
    let mut continuation_request = serde_json::json!({
        "type": "response.create",
        "previous_response_id": previous_response_id,
        "input": incremental_items,
    });
    if let Some(model) = request.get("model") {
        continuation_request["model"] = model.clone();
    }
    if let Some(tools) = request.get("tools") {
        continuation_request["tools"] = tools.clone();
    }
    if let Some(tool_choice) = request.get("tool_choice") {
        continuation_request["tool_choice"] = tool_choice.clone();
    }
    if let Some(instructions) = request.get("instructions") {
        continuation_request["instructions"] = instructions.clone();
    }
    if let Some(max_output_tokens) = request.get("max_output_tokens") {
        continuation_request["max_output_tokens"] = max_output_tokens.clone();
    }
    if let Some(reasoning) = request.get("reasoning") {
        continuation_request["reasoning"] = reasoning.clone();
    }
    if let Some(context_management) = request.get("context_management") {
        continuation_request["context_management"] = context_management.clone();
    }
    if let Some(include) = request.get("include") {
        continuation_request["include"] = include.clone();
    }
    if let Some(service_tier) = request.get("service_tier") {
        continuation_request["service_tier"] = service_tier.clone();
    }
    if let Some(prompt_cache_key) = request.get("prompt_cache_key") {
        continuation_request["prompt_cache_key"] = prompt_cache_key.clone();
    }
    if let Some(prompt_cache_retention) = request.get("prompt_cache_retention") {
        continuation_request["prompt_cache_retention"] = prompt_cache_retention.clone();
    }
    if let Some(options) = request.get("prompt_cache_options") {
        continuation_request["prompt_cache_options"] = options.clone();
    }
    continuation_request
}

/// Clone a full replay once, without constructing a discarded delta request.
pub(super) fn persistent_ws_full_replay_request(request: &Value, input: &[Value]) -> Option<Value> {
    let original = request.as_object()?;
    // Clone only fields that survive on the wire. In particular, cloning the
    // old input before replacing it duplicates the largest part of a replay.
    let mut replay: serde_json::Map<String, Value> = original
        .iter()
        .filter(|(key, _)| {
            !matches!(
                key.as_str(),
                "input" | "type" | "previous_response_id" | "stream" | "background"
            )
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    replay.insert("type".into(), Value::String("response.create".into()));
    replay.insert("input".into(), Value::Array(input.to_vec()));
    Some(Value::Object(replay))
}

pub(super) fn log_reuse_start(
    request: &Value,
    state: &PersistentWsState,
    input_item_count: usize,
    incremental_stats: WsInputStats,
    previous_response_id: &str,
    full_replay: bool,
    usage_diag: &str,
) {
    let request_model = openai_request_model(request);

    let request_prompt_cache_key_hash = request
        .get("prompt_cache_key")
        .map(jcode_provider_core::fingerprint::stable_hash_json);
    jcode_base::logging::info(&format!(
        "OpenAI limit diag: attempting persistent WS reuse previous_response_id_present={} usage=({}) state=({})",
        !previous_response_id.is_empty(),
        usage_diag,
        state.diag_snapshot().log_fields()
    ));
    jcode_base::logging::info(&format!(
        "Persistent WS continuation: previous_response_id={} {} tool_callback={} (was {} now {})",
        previous_response_id,
        incremental_stats.log_fields(),
        incremental_stats.tool_callback_count() > 0,
        state.last_input_item_count,
        input_item_count,
    ));
    log_openai_stream_lifecycle(
        jcode_base::logging::LogLevel::Info,
        "persistent_reuse_start",
        vec![
            ("model", request_model.clone()),
            ("transport", "websocket".to_string()),
            ("input_item_count", input_item_count.to_string()),
            (
                "last_input_item_count",
                state.last_input_item_count.to_string(),
            ),
            (
                "incremental_item_count",
                incremental_stats.total_items.to_string(),
            ),
            (
                "previous_response_id_present",
                (!previous_response_id.is_empty()).to_string(),
            ),
            (
                "tool_callback",
                (incremental_stats.tool_callback_count() > 0).to_string(),
            ),
            (
                "request_kind",
                if full_replay {
                    "ws_cancel_full_replay"
                } else {
                    "ws_delta"
                }
                .to_string(),
            ),
            (
                "cache_namespace",
                if full_replay {
                    "full_request"
                } else {
                    "previous_response_delta"
                }
                .to_string(),
            ),
            (
                "prompt_cache_key_present",
                request.get("prompt_cache_key").is_some().to_string(),
            ),
            (
                "prompt_cache_key_hash",
                format!("{:?}", request_prompt_cache_key_hash),
            ),
            (
                "prompt_cache_retention",
                request
                    .get("prompt_cache_retention")
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "null".to_string()),
            ),
            (
                "service_tier",
                request
                    .get("service_tier")
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "null".to_string()),
            ),
        ],
    );
}

pub(super) fn log_continuation_input(
    continuation_request: &Value,
    incremental_items: &[Value],
    previous_response_id: &str,
    input_item_count: usize,
    state: &PersistentWsState,
    full_replay: bool,
) {
    let empty_tools = serde_json::json!([]);
    let continuation_tools = continuation_request.get("tools").unwrap_or(&empty_tools);
    let continuation_instructions = continuation_request.get("instructions");
    let continuation_tool_count = continuation_tools
        .as_array()
        .map(|tools| tools.len())
        .unwrap_or(0);
    let prompt_cache_key_hash = continuation_request
        .get("prompt_cache_key")
        .map(jcode_provider_core::fingerprint::stable_hash_json);
    let model_for_fingerprint = continuation_request
        .get("model")
        .and_then(|value| value.as_str())
        .unwrap_or("unknown");
    let continuation_payload = serde_json::json!({
        "type": continuation_request.get("type"),
        "previous_response_id_hash": jcode_provider_core::fingerprint::stable_hash_str(previous_response_id),
        "model": continuation_request.get("model"),
        "instructions": continuation_request.get("instructions"),
        "input": incremental_items,
        "tools": continuation_request.get("tools"),
        "tool_choice": continuation_request.get("tool_choice"),
        "parallel_tool_calls": continuation_request.get("parallel_tool_calls"),
        "reasoning": continuation_request.get("reasoning"),
        "context_management": continuation_request.get("context_management"),
        "include": continuation_request.get("include"),
        "service_tier": continuation_request.get("service_tier"),
        "prompt_cache_key": continuation_request.get("prompt_cache_key"),
        "prompt_cache_retention": continuation_request.get("prompt_cache_retention"),
    });
    jcode_provider_core::fingerprint::log_provider_canonical_input(
        "openai",
        model_for_fingerprint,
        if full_replay {
            "openai_responses_ws_cancel_full_replay"
        } else {
            "openai_responses_ws_delta"
        },
        &continuation_payload,
        incremental_items,
        continuation_instructions,
        Some(continuation_tools),
        Some(continuation_tool_count),
        &[
            (
                "previous_response_id_present",
                (!previous_response_id.is_empty()).to_string(),
            ),
            ("input_item_count", input_item_count.to_string()),
            (
                "last_input_item_count",
                state.last_input_item_count.to_string(),
            ),
            (
                "incremental_item_count",
                incremental_items.len().to_string(),
            ),
            (
                "request_kind",
                if full_replay {
                    "ws_cancel_full_replay"
                } else {
                    "ws_delta"
                }
                .to_string(),
            ),
            (
                "cache_namespace",
                if full_replay {
                    "full_request"
                } else {
                    "previous_response_delta"
                }
                .to_string(),
            ),
            ("transport_mode", "websocket".to_string()),
            (
                "prompt_cache_key_present",
                continuation_request
                    .get("prompt_cache_key")
                    .is_some()
                    .to_string(),
            ),
            (
                "prompt_cache_key_hash",
                format!("{:?}", prompt_cache_key_hash),
            ),
            (
                "prompt_cache_retention",
                continuation_request
                    .get("prompt_cache_retention")
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "null".to_string()),
            ),
            (
                "service_tier",
                continuation_request
                    .get("service_tier")
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "null".to_string()),
            ),
        ],
    );

    // These duplicate JSON trees exist only for synchronous fingerprinting.
    // The actual continuation request owns the input needed for serialization.
    drop(continuation_payload);
}
