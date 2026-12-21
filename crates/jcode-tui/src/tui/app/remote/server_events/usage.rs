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
        response_only,
        prompt_tokens,
        cache_read_input,
        cache_creation_input,
        cache_write_ttls,
        pricing,
        ..
    } = event
    else {
        return false;
    };
    // Older hosted daemons converted gateway progress, including
    // text-derived estimates, into unmarked usage events. Never let
    // those provisionals enter cache, compaction or session totals.
    if !response_only && !app.is_replay && app.is_serverless_session() {
        return false;
    }
    let call = &mut app.cost.remote_call;
    if call.closed {
        return false;
    }
    // Modern daemons already merged native fragments. A correction can
    // lower either count, drop a cache bucket, or withdraw the receipt.
    // The snapshot rebuild in `replace_live_snapshot` replaces the fork's
    // positive-delta accounting; its optimal-read total moved to
    // `add_cache_counters` (session_usage.rs) and `record_completed_stream_cache_usage`.
    if app.is_replay || response_only || prompt_tokens.is_some() || pricing.is_some() {
        // Partial IPC has numeric placeholders. An explicit prompt
        // disambiguates a fully cached or genuinely empty input.
        let partial = pricing == Some(crate::protocol::UsagePricingStatus::Partial);
        call.usage = jcode_provider_core::SimpleCompletionUsage {
            input_tokens: (!partial || input != 0 || prompt_tokens.is_some()).then_some(input),
            output_tokens: (!partial || output != 0).then_some(output),
            cache_read_input_tokens: cache_read_input,
            cache_creation_input_tokens: cache_creation_input,
            ..Default::default()
        };
        call.cache_write_ttls = cache_write_ttls;
    } else {
        // Older daemons sent sparse deltas with zero placeholders.
        if !app_mod::misc_ui::observe_call_usage(
            &mut call.usage,
            (input != 0).then_some(input),
            (output != 0).then_some(output),
            cache_read_input,
            cache_creation_input,
        ) {
            return false;
        }
        call.cache_write_ttls = cache_write_ttls.or(call.cache_write_ttls);
    }
    call.missing = call.usage.input_tokens.is_none() || call.usage.output_tokens.is_none();
    call.response_only |= response_only;
    call.pricing = pricing;
    call.prompt_tokens = prompt_tokens;
    app.replace_live_snapshot(call_output_tokens_seen);
    app.broadcast_stream_usage();
    eager_stream_redraw && matches!(app.status, ProcessingStatus::Streaming)
}
