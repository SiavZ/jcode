// Purpose: Reconcile per-call token and cache reports with streaming cost and rate counters.
// Invariants: Replace reported input values and accumulate only new output tokens for the current call.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/usage.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// └── crates/jcode-tui/src/tui/render_state.rs
use super::*;

pub(super) fn handle(
    app: &mut App,
    event: ServerEvent,
    call_output_tokens_seen: &mut u64,
    eager_stream_redraw: bool,
) -> bool {
    let ServerEvent::TokenUsage {
        input,
        output,
        cache_read_input,
        cache_creation_input,
        ..
    } = event
    else {
        return false;
    };
    let previous_input = app.streaming.streaming_input_tokens;
    let previous_output = app.streaming.streaming_output_tokens;
    let previous_cache_read = app.streaming.streaming_cache_read_tokens;
    let previous_cache_creation = app.streaming.streaming_cache_creation_tokens;
    let was_recorded = app.kv_cache.current_api_usage_recorded;
    app.accumulate_streaming_output_tokens(output, call_output_tokens_seen);
    // Per-call replace semantics for input/cache counters: a stale
    // cache-read figure from a previous call must not leak into this
    // call's context accounting (issue #441).
    app.apply_stream_usage_input_report(Some(input), cache_read_input, cache_creation_input);
    app.streaming.streaming_output_tokens = output;
    if app.record_completed_stream_cache_usage() {
        app.token_accounting.total_input_tokens = app
            .token_accounting
            .total_input_tokens
            .saturating_add(input);
        app.token_accounting.total_output_tokens = app
            .token_accounting
            .total_output_tokens
            .saturating_add(output);
        app.accrue_remote_call_cost(true);
        app.last_api_completed = Some(Instant::now());
        app.last_api_completed_provider = Some(<App as TuiState>::provider_name(app));
        app.last_api_completed_model = Some(<App as TuiState>::provider_model(app));
        // Effective prompt (input + read + creation), matching the
        // local push_turn_footer path: this feeds the cache
        // countdown/cold indicators as "what gets resent".
        let effective = crate::tui::info_widget::effective_prompt_tokens(
            &app.kv_cache_provider_name(),
            input,
            app.streaming.streaming_cache_read_tokens.unwrap_or(0),
            app.streaming.streaming_cache_creation_tokens.unwrap_or(0),
        );
        app.last_turn_input_tokens = (effective > 0).then_some(effective);
    } else if was_recorded && app.kv_cache.current_api_usage_recorded {
        app.token_accounting.total_input_tokens = app
            .token_accounting
            .total_input_tokens
            .saturating_add(input.saturating_sub(previous_input));
        app.token_accounting.total_output_tokens = app
            .token_accounting
            .total_output_tokens
            .saturating_add(output.saturating_sub(previous_output));
        app.accrue_remote_call_cost(false);

        let had_cache_telemetry =
            previous_cache_read.is_some() || previous_cache_creation.is_some();
        let has_cache_telemetry = app.streaming.streaming_cache_read_tokens.is_some()
            || app.streaming.streaming_cache_creation_tokens.is_some();
        if has_cache_telemetry {
            let prompt = crate::tui::info_widget::effective_prompt_tokens(
                &app.kv_cache_provider_name(),
                input,
                app.streaming.streaming_cache_read_tokens.unwrap_or(0),
                app.streaming.streaming_cache_creation_tokens.unwrap_or(0),
            );
            let previous_prompt = if had_cache_telemetry {
                app.token_accounting.last_cache_prompt_tokens.unwrap_or(0)
            } else {
                0
            };
            app.token_accounting.total_cache_prompt_tokens = app
                .token_accounting
                .total_cache_prompt_tokens
                .saturating_sub(previous_prompt)
                .saturating_add(prompt);
            app.token_accounting.last_cache_prompt_tokens = Some(prompt);
            let reported_delta = if had_cache_telemetry {
                input.saturating_sub(previous_input)
            } else {
                input
            };
            app.token_accounting.total_cache_reported_input_tokens = app
                .token_accounting
                .total_cache_reported_input_tokens
                .saturating_add(reported_delta);
            let read_delta = app
                .streaming
                .streaming_cache_read_tokens
                .unwrap_or(0)
                .saturating_sub(previous_cache_read.unwrap_or(0));
            app.token_accounting.total_cache_read_tokens = app
                .token_accounting
                .total_cache_read_tokens
                .saturating_add(read_delta);
            if app.token_accounting.current_request_has_optimal {
                app.token_accounting.total_cache_optimal_read_tokens = app
                    .token_accounting
                    .total_cache_optimal_read_tokens
                    .saturating_add(read_delta);
            }
            app.token_accounting.total_cache_creation_tokens = app
                .token_accounting
                .total_cache_creation_tokens
                .saturating_add(
                    app.streaming
                        .streaming_cache_creation_tokens
                        .unwrap_or(0)
                        .saturating_sub(previous_cache_creation.unwrap_or(0)),
                );
            app.token_accounting.last_cache_reported_input_tokens = Some(input);
            app.token_accounting.last_cache_read_tokens = app.streaming.streaming_cache_read_tokens;
            app.token_accounting.last_cache_creation_tokens =
                app.streaming.streaming_cache_creation_tokens;
        }

        let effective_prompt_tokens = crate::tui::info_widget::effective_prompt_tokens(
            &app.kv_cache_provider_name(),
            input,
            app.streaming.streaming_cache_read_tokens.unwrap_or(0),
            app.streaming.streaming_cache_creation_tokens.unwrap_or(0),
        );
        let reusable_tokens = crate::compaction::reusable_cache_tokens_from_usage(
            &app.kv_cache_provider_name(),
            input,
            app.streaming.streaming_cache_read_tokens,
            app.streaming.streaming_cache_creation_tokens,
        );
        if let Some(baseline) = app.kv_cache.kv_cache_baseline.as_mut()
            && baseline.cache_generation == app.kv_cache.cache_generation
        {
            // Late snapshots refine the written boundary, not the
            // uncached tail. Never recreate an invalidated baseline.
            baseline.input_tokens = reusable_tokens;
            baseline.completed_at = Instant::now();
            app.token_accounting.cache_next_optimal_input_tokens = Some(reusable_tokens);
        }
        app.last_api_completed = Some(Instant::now());
        app.last_api_completed_provider = Some(<App as TuiState>::provider_name(app));
        app.last_api_completed_model = Some(<App as TuiState>::provider_model(app));
        app.last_turn_input_tokens =
            (effective_prompt_tokens > 0).then_some(effective_prompt_tokens);
    }
    eager_stream_redraw && matches!(app.status, ProcessingStatus::Streaming)
}
