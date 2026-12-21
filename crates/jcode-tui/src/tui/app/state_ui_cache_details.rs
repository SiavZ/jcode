// Purpose: Describe live stream counters, outstanding request fingerprints and recent misses.
// Invariants: Distinguish absent baselines from zero and show newest miss samples first.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_cache_details.rs
// ├── crates/jcode-base/src/provider/cache_retention.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// └── crates/jcode-tui/src/tui/app/state_ui_count_format.rs
use super::*;

fn push_cache_signature(
    lines: &mut Vec<String>,
    label: &str,
    signature: Option<&KvCacheRequestSignature>,
) {
    if let Some(signature) = signature {
        lines.push(format!(
            "- {}.system_static_hash: {:016x}",
            label, signature.system_static_hash
        ));
        lines.push(format!(
            "- {}.tools_hash: {:016x}",
            label, signature.tools_hash
        ));
        lines.push(format!(
            "- {}.messages_hash: {:016x}",
            label, signature.messages_hash
        ));
        lines.push(format!(
            "- {}.message_hashes_len: {}",
            label,
            signature.message_hashes.len()
        ));
        lines.push(format!(
            "- {}.message_count: {}",
            label, signature.message_count
        ));
        lines.push(format!("- {}.tool_count: {}", label, signature.tool_count));
        lines.push(format!(
            "- {}.system_static_chars: {}",
            label,
            bold_count(signature.system_static_chars as u64)
        ));
        lines.push(format!(
            "- {}.tools_json_chars: {}",
            label,
            bold_count(signature.tools_json_chars as u64)
        ));
        lines.push(format!(
            "- {}.messages_json_chars: {}",
            label,
            bold_count(signature.messages_json_chars as u64)
        ));
        lines.push(format!(
            "- {}.ephemeral_hash: {}",
            label,
            signature
                .ephemeral_hash
                .map(|hash| format!("{:016x}", hash))
                .unwrap_or_else(|| "None".to_string())
        ));
        lines.push(format!(
            "- {}.ephemeral_chars: {}",
            label,
            bold_count(signature.ephemeral_chars as u64)
        ));
        lines.push(format!(
            "- {}.ephemeral_message_count: {}",
            label, signature.ephemeral_message_count
        ));
    } else {
        lines.push(format!("- {}: None", label));
    }
}

fn push_cache_baseline(lines: &mut Vec<String>, label: &str, baseline: Option<&KvCacheBaseline>) {
    if let Some(baseline) = baseline {
        lines.push(format!(
            "- {}.input_tokens: {}",
            label,
            bold_count(baseline.input_tokens)
        ));
        lines.push(format!(
            "- {}.age_secs: {}",
            label,
            baseline.completed_at.elapsed().as_secs()
        ));
        lines.push(format!("- {}.provider: {}", label, baseline.provider));
        lines.push(format!("- {}.model: {}", label, baseline.model));
        lines.push(format!(
            "- {}.cache_ttl_secs: {:?}",
            label, baseline.cache_ttl_secs
        ));
        lines.push(format!(
            "- {}.cache_ttl_is_estimate: {}",
            label,
            crate::provider::cache_ttl_is_estimate(&baseline.provider)
        ));

        lines.push(format!(
            "- {}.upstream_provider: {}",
            label,
            opt_string(baseline.upstream_provider.as_deref())
        ));
        push_cache_signature(
            lines,
            &format!("{}.signature", label),
            baseline.signature.as_ref(),
        );
    } else {
        lines.push(format!("- {}: None", label));
    }
}

pub(super) fn push_live_cache_state(app: &App, lines: &mut Vec<String>) {
    let call = &app.cost.remote_call;
    let checked_count =
        |tokens: Option<u64>| tokens.map(bold_count).unwrap_or_else(|| "unknown".into());
    lines.push(format!(
        "- last_cache_reported_input_tokens: {}",
        opt_u64(app.token_accounting.last_cache_reported_input_tokens)
    ));
    lines.push(format!(
        "- last_cache_read_tokens: {}",
        opt_u64(app.token_accounting.last_cache_read_tokens)
    ));
    lines.push(format!(
        "- last_cache_creation_tokens: {}",
        opt_u64(app.token_accounting.last_cache_creation_tokens)
    ));
    lines.push(format!(
        "- last_cache_optimal_input_tokens: {}",
        opt_u64(app.token_accounting.last_cache_optimal_input_tokens)
    ));
    lines.push(format!(
        "- cache_next_optimal_input_tokens: {}",
        opt_u64(app.token_accounting.cache_next_optimal_input_tokens)
    ));
    lines.push(String::new());

    lines.push("Current / live stream counters".to_string());
    lines.push(format!(
        "- streaming_input_tokens: {}",
        checked_count(call.usage.input_tokens)
    ));
    lines.push(format!(
        "- streaming_output_tokens: {}",
        checked_count(call.usage.output_tokens)
    ));
    lines.push(format!(
        "- streaming_total_output_tokens: {}",
        bold_count(app.streaming.streaming_total_output_tokens)
    ));
    lines.push(format!(
        "- streaming_cache_read_tokens: {}",
        opt_u64(call.usage.cache_read_input_tokens)
    ));
    lines.push(format!(
        "- streaming_cache_creation_tokens: {}",
        opt_u64(call.usage.cache_creation_input_tokens)
    ));
    lines.push(format!(
        "- current_api_usage_recorded: {}",
        app.kv_cache.current_api_usage_recorded
    ));
    lines.push(format!("- status: {:?}", app.status));
    lines.push(format!("- is_processing: {}", app.is_processing));
    lines.push(format!(
        "- processing_started_age_secs: {}",
        app.processing_started
            .map(|instant| instant.elapsed().as_secs().to_string())
            .unwrap_or_else(|| "None".to_string())
    ));
    lines.push(format!(
        "- last_stream_activity_age_secs: {}",
        app.last_stream_activity
            .map(|instant| instant.elapsed().as_secs().to_string())
            .unwrap_or_else(|| "None".to_string())
    ));
    lines.push(format!(
        "- stream_message_ended: {}",
        app.stream_message_ended
    ));
    lines.push(format!(
        "- streaming_tool_calls_len: {}",
        app.streaming_tool_calls.len()
    ));
    lines.push(String::new());

    lines.push("KV cache tracker state".to_string());
    lines.push(format!(
        "- kv_cache_turn_number: {}",
        opt_usize(app.kv_cache.kv_cache_turn_number)
    ));
    lines.push(format!(
        "- kv_cache_turn_call_index: {}",
        app.kv_cache.kv_cache_turn_call_index
    ));
    lines.push(format!(
        "- kv_cache_miss_samples_len: {}",
        app.kv_cache.kv_cache_miss_samples.len()
    ));
    push_cache_baseline(lines, "baseline", app.kv_cache.kv_cache_baseline.as_ref());
    if let Some(request) = app.kv_cache.pending_kv_cache_request.as_ref() {
        lines.push("- pending_request: present".to_string());
        lines.push(format!(
            "- pending_request.turn_number: {}",
            request.turn_number
        ));
        lines.push(format!(
            "- pending_request.call_index: {}",
            request.call_index
        ));
        lines.push(format!("- pending_request.provider: {}", request.provider));
        lines.push(format!("- pending_request.model: {}", request.model));
        lines.push(format!(
            "- pending_request.upstream_provider: {}",
            opt_string(request.upstream_provider.as_deref())
        ));
        lines.push(format!(
            "- pending_request.baseline_messages_prefix_matches: {:?}",
            request.baseline_messages_prefix_matches
        ));
        push_cache_signature(
            lines,
            "pending_request.signature",
            request.signature.as_ref(),
        );
        push_cache_baseline(lines, "pending_request.baseline", request.baseline.as_ref());
    } else {
        lines.push("- pending_request: None".to_string());
    }
    lines.push(String::new());
}

pub(super) fn push_recent_misses(app: &App, lines: &mut Vec<String>) {
    lines.push("Recent miss attributions".to_string());
    if app.kv_cache.kv_cache_miss_samples.is_empty() {
        lines.push("- none attributed".to_string());
    } else {
        for sample in app.kv_cache.kv_cache_miss_samples.iter().rev() {
            lines.push(format!(
                "- turn={} call={} missed_tokens={} reason={}",
                sample.turn_number,
                sample.call_index,
                human_count(sample.missed_tokens),
                sample.reason.label()
            ));
        }
    }
}
