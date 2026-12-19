// Purpose: Consume one merged provider usage snapshot and update streaming, token, cache and cost state.
// Invariants: Take the pending snapshot exactly once and count output-only calls even without cache evidence.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/local/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// └── crates/jcode-tui/src/tui/app/turn_fields.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/local/usage.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// └── crates/jcode-tui/src/tui/app/turn/events.rs
use super::App;

/// Consume the merged provider snapshot once, before a tool or queued prompt
/// starts another call. A footer is optional and may follow accounting.
pub(in crate::tui::app) fn finish_call_usage(
    app: &mut App,
    pending: &mut jcode_provider_core::SimpleCompletionUsage,
) -> jcode_provider_core::SimpleCompletionUsage {
    let usage = std::mem::take(pending);
    if usage.is_empty() {
        return usage;
    }
    let input = usage.input_tokens.unwrap_or(0);
    let output = usage.output_tokens.unwrap_or(0);
    app.streaming.streaming_input_tokens = input;
    app.streaming.streaming_output_tokens = output;
    app.streaming.streaming_cache_read_tokens = usage.cache_read_input_tokens;
    app.streaming.streaming_cache_creation_tokens = usage.cache_creation_input_tokens;
    app.streaming.streaming_usage_call_reset_pending = false;
    let totals = &mut app.token_accounting;
    totals.total_input_tokens = totals.total_input_tokens.saturating_add(input);
    totals.total_output_tokens = totals.total_output_tokens.saturating_add(output);
    if !app.record_completed_stream_cache_usage() {
        // Output-only calls have no cache baseline but are already counted.
        app.kv_cache.current_api_usage_recorded = true;
        app.kv_cache.pending_kv_cache_request = None;
    }
    app.update_cost_impl();
    usage
}
