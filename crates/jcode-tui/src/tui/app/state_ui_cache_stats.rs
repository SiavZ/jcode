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
    let reported = remote_cache_reported
        .saturating_add(app.token_accounting.total_cache_reported_input_tokens);
    let read = remote_cache_read.saturating_add(app.token_accounting.total_cache_read_tokens);
    let write = remote_cache_write.saturating_add(app.token_accounting.total_cache_creation_tokens);
    let optimal = app.token_accounting.total_cache_optimal_input_tokens;
    // Preserve per-request accounting across providers. Legacy history without an
    // explicit denominator remains unknown rather than guessing from aggregate writes.
    let effective_reported = remote_usage
        .map_or(Some(0), |usage| usage.cache_prompt_tokens)
        .map(|prompt| prompt.saturating_add(app.token_accounting.total_cache_prompt_tokens));
    let format_pct = |tokens, prompt: Option<u64>| {
        prompt
            .filter(|prompt| *prompt > 0)
            .map(|prompt| format!("{}%", cache_ratio_pct(tokens, prompt)))
            .unwrap_or_else(|| "unknown (prompt accounting unavailable)".to_string())
    };
    let read_pct = format_pct(read, effective_reported);
    let write_pct = format_pct(write, effective_reported);
    // Optimal input is live-only, so compare it against live-only reads.
    let optimal_pct = (optimal > 0).then(|| {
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
    let live_cache_telemetry = !app.kv_cache.current_api_usage_recorded
        && (app.streaming.streaming_cache_read_tokens.is_some()
            || app.streaming.streaming_cache_creation_tokens.is_some());
    let live_reported = if live_cache_telemetry {
        app.streaming.streaming_input_tokens
    } else {
        0
    };
    let reported_including_live = reported.saturating_add(live_reported);
    let read_including_live = read.saturating_add(if live_cache_telemetry {
        app.streaming.streaming_cache_read_tokens.unwrap_or(0)
    } else {
        0
    });
    let write_including_live = write.saturating_add(if live_cache_telemetry {
        app.streaming.streaming_cache_creation_tokens.unwrap_or(0)
    } else {
        0
    });
    let live_prompt = if live_cache_telemetry {
        crate::tui::info_widget::effective_prompt_tokens(
            &app.kv_cache_provider_name(),
            live_reported,
            app.streaming.streaming_cache_read_tokens.unwrap_or(0),
            app.streaming.streaming_cache_creation_tokens.unwrap_or(0),
        )
    } else {
        0
    };
    let prompt_including_live = effective_reported.map(|prompt| prompt.saturating_add(live_prompt));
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

    let local_persisted_usage = app
        .session
        .messages
        .iter()
        .filter_map(|message| message.token_usage.as_ref())
        .fold(
            (0_u64, 0_u64, 0_u64, 0_u64, 0_u64, 0_usize),
            |acc, usage| {
                (
                    acc.0.saturating_add(usage.input_tokens),
                    acc.1.saturating_add(usage.output_tokens),
                    acc.2.saturating_add(
                        if usage.cache_read_input_tokens.is_some()
                            || usage.cache_creation_input_tokens.is_some()
                        {
                            usage.input_tokens
                        } else {
                            0
                        },
                    ),
                    acc.3
                        .saturating_add(usage.cache_read_input_tokens.unwrap_or(0)),
                    acc.4
                        .saturating_add(usage.cache_creation_input_tokens.unwrap_or(0)),
                    acc.5.saturating_add(1),
                )
            },
        );

    let (
        persisted_source,
        persisted_messages_len,
        persisted_messages_with_usage,
        persisted_input_tokens,
        persisted_output_tokens,
        persisted_cache_reported_input_tokens,
        persisted_cache_read_input_tokens,
        persisted_cache_creation_input_tokens,
    ) = if let Some(usage) = remote_usage {
        (
            "remote_history",
            None,
            usage.messages_with_token_usage,
            usage.input_tokens,
            usage.output_tokens,
            usage.cache_reported_input_tokens,
            usage.cache_read_input_tokens,
            usage.cache_creation_input_tokens,
        )
    } else {
        (
            "local_client_session",
            Some(app.session.messages.len()),
            local_persisted_usage.5,
            local_persisted_usage.0,
            local_persisted_usage.1,
            local_persisted_usage.2,
            local_persisted_usage.3,
            local_persisted_usage.4,
        )
    };

    let (history_input_tokens, history_output_tokens) =
        app.display_token_totals().unwrap_or((0, 0));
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
    let live_unrecorded_input_tokens =
        if app.streaming.streaming_input_tokens > 0 && !app.kv_cache.current_api_usage_recorded {
            app.streaming.streaming_input_tokens
        } else {
            0
        };
    let live_unrecorded_output_tokens =
        if app.streaming.streaming_output_tokens > 0 && !app.kv_cache.current_api_usage_recorded {
            app.streaming.streaming_output_tokens
        } else {
            0
        };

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
        bold_count(history_input_tokens)
    ));
    lines.push(format!(
        "- total_output_tokens: {}",
        bold_count(history_output_tokens)
    ));
    lines.push(format!(
        "- total_input_tokens_including_unrecorded_live: {}",
        bold_count(history_input_tokens.saturating_add(live_unrecorded_input_tokens))
    ));
    lines.push(format!(
        "- total_output_tokens_including_unrecorded_live: {}",
        bold_count(history_output_tokens.saturating_add(live_unrecorded_output_tokens))
    ));
    lines.push(format!(
        "- client_observed_completed_input_tokens: {}",
        bold_count(app.token_accounting.total_input_tokens)
    ));
    lines.push(format!(
        "- client_observed_completed_output_tokens: {}",
        bold_count(app.token_accounting.total_output_tokens)
    ));
    lines.push(format!("- total_cost_usd: {:.6}", app.cost.total_cost));
    lines.push(format!(
        "- cached_prompt_price_per_1m: {}",
        app.cost
            .cached_prompt_price
            .map(|price| format!("{:.6}", price))
            .unwrap_or_else(|| "None".to_string())
    ));
    lines.push(format!(
        "- cached_completion_price_per_1m: {}",
        app.cost
            .cached_completion_price
            .map(|price| format!("{:.6}", price))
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
        bold_count(reported)
    ));
    lines.push(format!("- total_cache_read_tokens: {}", bold_count(read)));
    lines.push(format!(
        "- total_cache_creation_tokens: {}",
        bold_count(write)
    ));
    lines.push(format!(
        "- total_cache_optimal_input_tokens: {}",
        bold_count(optimal)
    ));
    lines.push(format!(
        "- effective_prompt_tokens (input+read+creation for split providers): {}",
        effective_reported
            .map(bold_count)
            .unwrap_or_else(|| "unknown (legacy history lacks per-request accounting)".to_string())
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
        bold_count(reported_including_live)
    ));
    lines.push(format!(
        "- total_cache_read_tokens_including_unrecorded_live: {}",
        bold_count(read_including_live)
    ));
    lines.push(format!(
        "- total_cache_creation_tokens_including_unrecorded_live: {}",
        bold_count(write_including_live)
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
        persisted_messages_with_usage
    ));
    lines.push(format!(
        "- persisted_input_tokens: {}",
        bold_count(persisted_input_tokens)
    ));
    lines.push(format!(
        "- persisted_output_tokens: {}",
        bold_count(persisted_output_tokens)
    ));
    lines.push(format!(
        "- persisted_cache_reported_input_tokens: {}",
        bold_count(persisted_cache_reported_input_tokens)
    ));
    lines.push(format!(
        "- persisted_cache_read_input_tokens: {}",
        bold_count(persisted_cache_read_input_tokens)
    ));
    lines.push(format!(
        "- persisted_cache_creation_input_tokens: {}",
        bold_count(persisted_cache_creation_input_tokens)
    ));
    lines.push(String::new());

    cache_details::push_recent_misses(app, &mut lines);
    lines.join("\n")
}
