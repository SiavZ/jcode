// Purpose: Combine historical, observed, live and persisted usage for /cache.
// Invariants: Avoid double-counting recorded live calls and leave missing prompt denominators unknown.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_cache_stats.rs
// ├── crates/jcode-base/src/provider/anthropic.rs
// ├── crates/jcode-base/src/provider/cache_retention.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_cache_details.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_count_format.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app_helpers_01.rs
// └── crates/jcode-tui/src/tui/info_widget_snapshots.rs
use super::*;

pub(super) fn format_cache_stats(app: &App) -> String {
    let remote_usage = app.remote_token_usage_totals;
    let remote_cache_reported = remote_usage
        .map(|usage| usage.cache_reported_input_tokens)
        .unwrap_or(0);
    let remote_cache_read = remote_usage
        .map(|usage| usage.cache_read_input_tokens)
        .unwrap_or(0);
    let remote_cache_write = remote_usage
        .map(|usage| usage.cache_creation_input_tokens)
        .unwrap_or(0);
    let reported =
        remote_cache_reported.checked_add(app.token_accounting.total_cache_reported_input_tokens);
    let read = remote_cache_read.checked_add(app.token_accounting.total_cache_read_tokens);
    let write = remote_cache_write.checked_add(app.token_accounting.total_cache_creation_tokens);
    let optimal = app.token_accounting.total_cache_optimal_input_tokens;
    // Preserve per-request accounting across providers. Legacy history without an
    // explicit denominator remains unknown rather than guessing from aggregate writes.
    let effective_reported = remote_usage
        .map_or(Some(0), |usage| usage.cache_prompt_tokens)
        .filter(|_| !app.token_accounting.cache_prompt_incomplete)
        .and_then(|prompt| prompt.checked_add(app.token_accounting.total_cache_prompt_tokens));
    let checked_count =
        |tokens: Option<u64>| tokens.map(bold_count).unwrap_or_else(|| "unknown".into());
    let format_pct = |tokens: Option<u64>, prompt: Option<u64>| {
        prompt
            .filter(|prompt| *prompt > 0)
            .zip(tokens)
            .map(|(prompt, tokens)| format!("{}%", cache_ratio_pct(tokens, prompt)))
            .unwrap_or_else(|| "unknown (prompt accounting unavailable)".to_string())
    };
    let read_pct = format_pct(read, effective_reported);
    let write_pct = format_pct(write, effective_reported);
    // Optimal input is live-only, so compare it against live-only reads.
    let optimal_pct = (optimal > 0 && effective_reported.is_some()).then(|| {
        cache_ratio_pct(
            app.token_accounting.total_cache_optimal_read_tokens,
            optimal,
        )
    });
    let cache_totals_source = match (
        remote_usage.is_some(),
        app.token_accounting.total_cache_prompt_tokens > 0,
    ) {
        (true, true) => "remote_history+client_observed_api_calls",
        (true, false) => "remote_history",
        (false, true) => "client_observed_api_calls",
        (false, false) => "none_yet",
    };
    let live_cache_telemetry = !app.streaming.streaming_usage_call_reset_pending
        && !app.kv_cache.current_api_usage_recorded
        && (app.streaming.streaming_cache_read_tokens.is_some()
            || app.streaming.streaming_cache_creation_tokens.is_some());
    let live_reported = if live_cache_telemetry {
        app.streaming.streaming_input_tokens
    } else {
        0
    };
    let reported_including_live = reported.and_then(|n| n.checked_add(live_reported));
    let including_live = |total: Option<u64>, tokens: Option<u64>| {
        total.and_then(|n| n.checked_add(tokens.filter(|_| live_cache_telemetry).unwrap_or(0)))
    };
    let read_including_live = including_live(read, app.streaming.streaming_cache_read_tokens);
    let write_including_live = including_live(write, app.streaming.streaming_cache_creation_tokens);
    let live_prompt = if live_cache_telemetry {
        app.current_stream_context_tokens()
    } else {
        Some(0)
    };
    let prompt_including_live = effective_reported
        .zip(live_prompt)
        .and_then(|(prompt, live)| prompt.checked_add(live));
    let read_pct_including_live = format_pct(read_including_live, prompt_including_live);
    let write_pct_including_live = format_pct(write_including_live, prompt_including_live);
    let ttl = if crate::provider::anthropic::is_cache_ttl_1h() {
        "1 hour"
    } else {
        "5 minutes"
    };
    let current_provider = if app.is_remote {
        app.remote_provider_name
            .clone()
            .unwrap_or_else(|| app.provider.name().to_string())
    } else {
        app.provider.name().to_string()
    };
    let current_model = if app.is_remote {
        app.remote_provider_model
            .clone()
            .unwrap_or_else(|| app.provider.model())
    } else {
        app.provider.model()
    };

    let (persisted_source, persisted_messages_len, persisted) = match remote_usage {
        Some(usage) if app.is_remote => ("remote_history", None, usage),
        _ => (
            "local_client_session",
            Some(app.session.messages.len()),
            app.session.token_usage_totals(),
        ),
    };

    // Upstream's checked totals keep the fork's history+live sum (display_token_totals)
    // and add cache-inclusive prompts; overflow shows as unknown.
    let totals = app.checked_session_tokens();
    let history_input_tokens = totals.map(|t| t.0);
    let history_output_tokens = totals.map(|t| t.1);
    let totals_source = if !app.is_remote {
        "local_completed_turns"
    } else if app.remote_total_tokens.is_none() && remote_usage.is_none() {
        "client_observed_api_calls"
    } else if app.token_accounting.total_input_tokens > 0
        || app.token_accounting.total_output_tokens > 0
    {
        "remote_history+client_observed_api_calls"
    } else {
        "remote_history"
    };
    // Remote snapshots are already counted, as are settled inline calls.
    let pending = !app.is_remote
        && app.is_processing
        && !app.cost.remote_call.closed
        && !app.streaming.streaming_usage_call_reset_pending;
    let with_preview = |total: Option<u64>, preview: Option<u64>| {
        if pending {
            total?.checked_add(preview?)
        } else {
            total
        }
    };
    let call = &app.cost.remote_call;

    let mut lines = Vec::new();
    lines.push("KV cache stats".to_string());
    lines.push(String::new());
    lines.push("Raw session/cache diagnostic state for this client. Cache telemetry is provider-reported when available.".to_string());
    lines.push(String::new());

    lines.push("Current route / settings".to_string());
    lines.push(format!(
        "- anthropic_cache_ttl_setting: {} (subsequent requests)",
        ttl
    ));
    lines.push(format!("- is_remote: {}", app.is_remote));
    lines.push(format!("- is_replay: {}", app.is_replay));
    lines.push(format!("- current_provider: {}", current_provider));
    lines.push(format!("- current_model: {}", current_model));
    let route_provider = app.kv_cache_provider_name();
    let route_ttl = crate::tui::cache_ttl_for_provider_model(&route_provider, Some(&current_model));
    let retention = match route_ttl {
        Some(seconds) if crate::provider::cache_ttl_is_estimate(&route_provider) => format!(
            "{} minutes, provider estimate/minimum, not a guaranteed expiry",
            seconds / 60
        ),
        Some(seconds) => format!("{} minutes", seconds / 60),
        None => "unknown, provider-managed retention".to_string(),
    };
    lines.push(format!("- active_route_cache_retention: {}", retention));
    let expiry_policy =
        if route_ttl.is_none() || crate::provider::cache_ttl_is_estimate(&route_provider) {
            "disabled (retention is estimated or provider-managed)"
        } else {
            "explicit TTL only"
        };
    lines.push(format!(
        "- cache_expiry_notification_policy: {}",
        expiry_policy
    ));
    lines.push(format!(
        "- cache_expiry_notification_active: {}",
        app.cache_ttl_status()
            .is_some_and(|info| info.expiry_notification_active())
    ));

    lines.push(
        "- anthropic_cache_ttl_setting_scope: Anthropic only, does not configure OpenAI retention"
            .to_string(),
    );
    lines.push(format!(
        "- upstream_provider: {}",
        opt_string(app.upstream_provider.as_deref())
    ));
    lines.push(format!(
        "- connection_type: {}",
        opt_string(app.connection_type.as_deref())
    ));
    lines.push(format!(
        "- status_detail: {}",
        opt_string(app.status_detail.as_deref())
    ));
    lines.push(String::new());

    lines.push("Session token totals".to_string());
    lines.push(format!("- total_tokens_source: {}", totals_source));
    lines.push(format!(
        "- total_input_tokens: {}",
        checked_count(history_input_tokens)
    ));
    lines.push(format!(
        "- total_output_tokens: {}",
        checked_count(history_output_tokens)
    ));
    lines.push(format!(
        "- total_input_tokens_including_unrecorded_live: {}",
        checked_count(with_preview(history_input_tokens, call.prompt_tokens))
    ));
    lines.push(format!(
        "- total_output_tokens_including_unrecorded_live: {}",
        checked_count(with_preview(
            history_output_tokens,
            call.usage.output_tokens
        ))
    ));
    lines.push(format!(
        "- client_observed_completed_input_tokens: {}",
        bold_count(app.token_accounting.total_input_tokens)
    ));
    lines.push(format!(
        "- client_observed_completed_output_tokens: {}",
        bold_count(app.token_accounting.total_output_tokens)
    ));
    lines.push(format!(
        "- token_totals_partial: {}",
        app.session_tokens_partial()
    ));
    let price = if app.cost.priced && app.cost.price_available() {
        format!("{:.9} (API estimate)", app.cost.total_cost)
    } else {
        "unknown".to_string()
    };
    lines.push(format!("- total_cost_usd: {price}"));
    lines.push(format!(
        "- cached_prompt_price_per_1m: {}",
        app.cost
            .cached_rates
            .map(|price| format!("{:.6}", price.prompt_price))
            .unwrap_or_else(|| "None".to_string())
    ));
    lines.push(format!(
        "- cached_completion_price_per_1m: {}",
        app.cost
            .cached_rates
            .map(|price| format!("{:.6}", price.completion_price))
            .unwrap_or_else(|| "None".to_string())
    ));
    lines.push(format!(
        "- context_limit: {}",
        bold_count(app.context_limit)
    ));
    lines.push(format!(
        "- last_turn_input_tokens: {}",
        opt_u64(app.last_turn_input_tokens)
    ));
    lines.push(format!(
        "- last_api_completed_age_secs: {}",
        app.last_api_completed
            .map(|instant| instant.elapsed().as_secs().to_string())
            .unwrap_or_else(|| "None".to_string())
    ));
    lines.push(format!(
        "- last_api_completed_provider: {}",
        opt_string(app.last_api_completed_provider.as_deref())
    ));
    lines.push(format!(
        "- last_api_completed_model: {}",
        opt_string(app.last_api_completed_model.as_deref())
    ));
    lines.push(String::new());

    lines.push("Provider cache telemetry totals".to_string());
    lines.push(format!("- cache_totals_source: {}", cache_totals_source));
    lines.push(format!(
        "- total_cache_reported_input_tokens: {}",
        checked_count(reported)
    ));
    lines.push(format!(
        "- total_cache_read_tokens: {}",
        checked_count(read)
    ));
    lines.push(format!(
        "- total_cache_creation_tokens: {}",
        checked_count(write)
    ));
    lines.push(format!(
        "- total_cache_optimal_input_tokens: {}",
        bold_count(optimal)
    ));
    lines.push(format!(
        "- effective_prompt_tokens (input+read+creation for split providers): {}",
        checked_count(effective_reported)
    ));
    lines.push(format!(
        "- cache_read_pct_of_effective_prompt: {}",
        read_pct
    ));
    lines.push(format!(
        "- cache_write_pct_of_effective_prompt: {}",
        write_pct
    ));
    lines.push(format!(
        "- effective_prompt_tokens_including_unrecorded_live: {}",
        prompt_including_live
            .map(bold_count)
            .unwrap_or_else(|| "unknown".to_string())
    ));
    lines.push(format!(
        "- total_cache_reported_input_tokens_including_unrecorded_live: {}",
        checked_count(reported_including_live)
    ));
    lines.push(format!(
        "- total_cache_read_tokens_including_unrecorded_live: {}",
        checked_count(read_including_live)
    ));
    lines.push(format!(
        "- total_cache_creation_tokens_including_unrecorded_live: {}",
        checked_count(write_including_live)
    ));
    lines.push(format!(
        "- cache_read_pct_of_effective_prompt_including_unrecorded_live: {}",
        read_pct_including_live
    ));
    lines.push(format!(
        "- cache_write_pct_of_effective_prompt_including_unrecorded_live: {}",
        write_pct_including_live
    ));
    lines.push(format!(
        "- cache_read_pct_of_optimal_input: {}",
        optimal_pct
            .map(|pct| format!("{}%", pct))
            .unwrap_or_else(|| "None".to_string())
    ));
    cache_details::push_live_cache_state(app, &mut lines);
    lines.push("Persisted transcript token usage".to_string());
    lines.push(format!(
        "- persisted_token_usage_source: {}",
        persisted_source
    ));
    lines.push(format!(
        "- local_client_session.messages_len: {}",
        bold_count_usize(app.session.messages.len())
    ));
    lines.push(format!(
        "- persisted_messages_len: {}",
        persisted_messages_len
            .map(bold_count_usize)
            .unwrap_or_else(|| "None".to_string())
    ));
    lines.push(format!(
        "- messages_with_token_usage: {}",
        persisted.messages_with_token_usage
    ));
    lines.push(format!(
        "- persisted_input_tokens: {}",
        bold_count(persisted.input_tokens)
    ));
    lines.push(format!(
        "- persisted_output_tokens: {}",
        bold_count(persisted.output_tokens)
    ));
    lines.push(format!(
        "- persisted_cache_reported_input_tokens: {}",
        bold_count(persisted.cache_reported_input_tokens)
    ));
    lines.push(format!(
        "- persisted_cache_read_input_tokens: {}",
        bold_count(persisted.cache_read_input_tokens)
    ));
    lines.push(format!(
        "- persisted_cache_creation_input_tokens: {}",
        bold_count(persisted.cache_creation_input_tokens)
    ));
    lines.push(String::new());

    cache_details::push_recent_misses(app, &mut lines);
    lines.join("\n")
}
