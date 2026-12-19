// Purpose: Check request conversion, streaming, cache placement, account changes and retry outcomes at stable test paths.
// Invariants: Retain exact test names for child-process selection and serialize shared environment changes.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/accounts.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/attachments.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/cache.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/endpoint.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/models.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/quota.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/reasoning_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/repairs.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/stream.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/thinking.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests_additional_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/error_classification.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/message_cases_1_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-anthropic-runtime/src/transport.rs
// ├── crates/jcode-provider-anthropic-runtime/src/usage_recording.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
#[path = "anthropic_tests/accounts.rs"]
mod accounts;
#[path = "anthropic_tests/attachments.rs"]
mod attachments;
#[path = "anthropic_tests/cache.rs"]
mod cache;
#[path = "anthropic_tests/endpoint.rs"]
mod endpoint;
#[path = "anthropic_tests/models.rs"]
mod models;
#[path = "anthropic_tests/quota.rs"]
mod quota;
#[path = "anthropic_tests/repairs.rs"]
mod repairs;
#[path = "anthropic_tests/stream.rs"]
mod stream;
#[path = "anthropic_tests/thinking.rs"]
mod thinking;
use cache::{build_conversation, cached_message_indices};
use endpoint::*;

#[test]
fn test_parse_sse_event() {
    let mut buffer = "event: message_start\ndata: {\"type\":\"message_start\"}\n\n".to_string();
    let event = parse_sse_event(&mut buffer).unwrap();
    assert_eq!(event.event_type, "message_start");
    assert!(buffer.is_empty());
}

#[tokio::test]
async fn test_available_models() {
    models::assert_available(&AnthropicProvider::new().available_models());
}

#[test]
fn test_effectively_1m_requires_explicit_suffix() {
    assert!(!effectively_1m("claude-opus-4-6"));
    assert!(!effectively_1m("claude-sonnet-4-6"));
    assert!(effectively_1m("claude-opus-4-6[1m]"));
    assert!(effectively_1m("claude-sonnet-4-6[1m]"));
}

#[test]
fn test_oauth_beta_headers_require_explicit_1m_suffix() {
    assert_eq!(oauth_beta_headers("claude-opus-4-6"), OAUTH_BETA_HEADERS);
    assert_eq!(
        oauth_beta_headers("claude-opus-4-6[1m]"),
        OAUTH_BETA_HEADERS_1M
    );
}

#[path = "anthropic_tests/reasoning_tests.rs"]
mod reasoning_tests;

#[test]
fn message_start_warns_when_server_substitutes_a_different_model() {
    stream::assert_substitution("claude-fable-5", "claude-opus-4-8");
}

#[test]
fn resolved_model_uses_upstream_alias_target_and_deduplicates_metadata() {
    stream::assert_resolution("claude-alias", "claude-actual-20260101");
}

#[test]
fn resolved_model_does_not_infer_missing_or_empty_metadata() {
    for message in [serde_json::json!({}), serde_json::json!({"model": " "})] {
        stream::assert_unresolved(message);
    }
}

#[test]
fn test_anthropic_thinking_sse_events() {
    let mut state = SseStreamState::default();
    let events = stream::stream_thinking(&mut state);
    assert!(matches!(events.as_slice(), [StreamEvent::ThinkingEnd]));
    assert!(!state.current_thinking_block);
}

#[test]
fn test_anthropic_signed_thinking_replayed_in_request_blocks() {
    stream::assert_signed_replay("reasoning text", "signed");
}

#[tokio::test]
#[ignore = "live smoke: requires ANTHROPIC_API_KEY, or set JCODE_LIVE_ANTHROPIC_ALLOW_OAUTH=1 to use Claude OAuth credentials"]
async fn live_anthropic_reasoning_smoke() -> Result<()> {
    let _env_lock = jcode_base::storage::lock_test_env();
    if !stream::live_enabled() {
        eprintln!(
            "skipping live Anthropic smoke: set ANTHROPIC_API_KEY or JCODE_LIVE_ANTHROPIC_ALLOW_OAUTH=1"
        );
        return Ok(());
    }
    stream::live_completion().await
}

#[tokio::test]
async fn test_dangling_tool_use_repair() {
    let found_ids = repairs::interrupted_ids(&AnthropicProvider::new());
    assert!(found_ids.contains("tool_123"));
    assert!(found_ids.contains("tool_456"));
}

#[tokio::test]
async fn test_orphaned_tool_result_is_rewritten_as_text() {
    let last = repairs::orphaned_result(&AnthropicProvider::new());
    assert!(last.content.iter().any(|b| matches!(
        b,
        ApiContentBlock::Text { text, .. } if text.contains("tool_ghost") && text.contains("no leftovers")
    )));
}

#[tokio::test]
async fn test_displaced_tool_result_still_answers_tool_use_in_place() {
    let formatted = repairs::displaced_result(&AnthropicProvider::new());
    repairs::assert_tool_uses_answered_in_next_message(&formatted);
}

#[tokio::test]
async fn test_no_repair_when_tool_results_present() {
    repairs::assert_original_output(&AnthropicProvider::new(), "file1.txt");
}

#[tokio::test]
async fn test_parallel_image_tool_results_stay_contiguous() {
    let seen = attachments::parallel_image_ids(&AnthropicProvider::new());
    attachments::assert_ids(seen, ["tool_a", "tool_b", "tool_c"]);
}

#[test]
fn test_cache_breakpoint_no_messages() {
    let mut messages: Vec<ApiMessage> = vec![];
    add_message_cache_breakpoint(&mut messages);
    // Should not panic, just return early
    assert!(messages.is_empty());
}

#[test]
fn test_cache_breakpoint_too_few_messages() {
    let mut messages = cache::two_messages();
    add_message_cache_breakpoint(&mut messages);
    cache::assert_uncached(&messages);
}

#[test]
fn test_cache_breakpoint_adds_to_assistant_message() {
    let mut messages = cache::assistant_reply();
    add_message_cache_breakpoint(&mut messages);
    cache::assert_only_assistant_cached(&messages);
}

#[test]
fn test_cache_breakpoint_finds_text_in_mixed_content() {
    let mut messages = cache::mixed_reply();
    add_message_cache_breakpoint(&mut messages);

    let has_cached_block = cache::tool_use_cached(&messages);
    assert!(
        has_cached_block,
        "Should have added cache_control to last block (ToolUse) in assistant message"
    );
}

#[test]
fn test_system_param_split_oauth() {
    let result = cache::split_system(true);
    cache::assert_oauth_system(result);
}

#[test]
fn test_system_param_split_non_oauth() {
    let result = cache::split_system(false);
    cache::assert_key_system(result);
}

#[test]
fn test_cache_one_exchange_single_marker() {
    let indices = cache::markers(1);
    assert_eq!(indices.len(), 1, "One assistant message → one cache marker");
    // The assistant message is at index 2 (identity=0, user=1, assistant=2, user=3)
    assert_eq!(indices[0], 2);
}

#[test]
fn test_cache_two_exchanges_two_markers() {
    let indices = cache::markers(2);
    cache::assert_read_write_indices(&indices);
}

#[test]
fn test_cache_many_exchanges_still_two_markers() {
    cache::assert_two_markers(10);
}

#[test]
fn test_cache_cross_turn_read_marker_preserved() {
    let turn2 = build_conversation(1);
    cache::assert_reuse(turn2);
}

#[test]
fn test_cache_non_oauth_path_gets_breakpoints() {
    let messages = cache::key_conversation();
    let result = format_messages_with_identity(messages, false);
    let indices = cached_message_indices(&result);
    cache::assert_key_marker(&indices);
}

#[test]
fn test_cache_total_breakpoints_within_api_limit() {
    for exchanges in 1..=20 {
        cache::assert_marker_limit(exchanges);
    }
}

#[tokio::test]
async fn test_sanitize_tool_ids_with_dots() {
    repairs::assert_paired_id(&AnthropicProvider::new(), "chatcmpl-BF2xX_tool_call_0");
}

#[tokio::test]
async fn test_sanitize_dangling_tool_ids_with_dots() {
    repairs::assert_dangling_id(&AnthropicProvider::new(), "call_with_dots");
}

#[test]
fn credential_mode_runtime_provider_identity_round_trips() {
    let _guard = jcode_base::storage::lock_test_env();
    accounts::assert_route_modes("claude", "claude-api");
}

#[tokio::test]
async fn auto_mode_falls_back_to_api_key_when_oauth_is_expired() {
    let _guard = jcode_base::storage::lock_test_env();
    accounts::assert_auto_fallback(tempfile::tempdir().unwrap().path()).await;
}

#[tokio::test]
async fn explicit_oauth_mode_does_not_silently_fall_back_to_api_key() {
    let _guard = jcode_base::storage::lock_test_env();
    accounts::assert_explicit_oauth(tempfile::tempdir().unwrap().path()).await;
}

#[tokio::test]
async fn rejected_refresh_preserves_access_until_real_expiry() {
    let _guard = jcode_base::storage::lock_test_env();
    accounts::assert_rejected_refresh(tempfile::tempdir().unwrap().path()).await;
}

#[test]
fn test_anthropic_fable_5_sends_reasoning_fields() {
    models::assert_fable_effort("claude-fable-5");
}

#[test]
fn detects_anthropic_reasoning_unsupported_errors() {
    // The real 400 bodies returned when Fable 5 is sent reasoning fields.
    let thinking_400 = "anthropic api error (400 bad request): {\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"adaptive thinking is not supported on this model\"}}";
    assert!(is_reasoning_unsupported_error(thinking_400));
    let effort_400 = "anthropic api error (400 bad request): {\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"this model does not support the effort parameter.\"}}";
    assert!(is_reasoning_unsupported_error(effort_400));
    models::assert_other_errors_ignored();
}

#[test]
fn detects_anthropic_model_not_found_errors() {
    // The real 404 body returned when a model id was retired (e.g. Fable 5).
    let real = "anthropic api error (404 not found): {\"type\":\"error\",\"error\":{\"type\":\"not_found_error\",\"message\":\"claude fable 5 is not available. please use opus 4.8.\"}}";
    assert!(is_model_not_found_error(real));
    models::assert_missing_model_errors();
}

#[test]
fn anthropic_fallback_prefers_best_available_and_skips_tried_and_retired() {
    let _guard = jcode_base::storage::lock_test_env();
    jcode_base::provider::models::reset_model_catalog_services_for_tests();
    let known = jcode_base::provider::known_anthropic_model_ids();
    models::assert_ranked_fallback(&known);
}

#[test]
fn anthropic_fallback_honors_server_recommendation() {
    let _guard = jcode_base::storage::lock_test_env();
    jcode_base::provider::models::reset_model_catalog_services_for_tests();
    let body = "anthropic api error (404 not found): {\"type\":\"error\",\"error\":{\"type\":\"not_found_error\",\"message\":\"claude fable 5 is not available. please use opus 4.8. learn more: https://anthropic.com\"}}";
    models::assert_recommendation(body);
}

#[test]
fn anthropic_quality_rank_orders_opus_before_haiku_and_retired_last() {
    let opus = anthropic_model_quality_rank("claude-opus-4-8");
    let sonnet = anthropic_model_quality_rank("claude-sonnet-4-6");
    let haiku = anthropic_model_quality_rank("claude-haiku-4-5");
    models::assert_quality_order(opus, sonnet, haiku);
}

#[test]
fn fable_quota_fallback_selects_the_best_available_opus() {
    let fallback = AnthropicProvider::best_available_opus_model("claude-fable-5")
        .expect("the curated Anthropic catalog should contain an Opus fallback");
    let best_rank = models::best_opus_rank(&fallback);
    assert_eq!(anthropic_model_quality_rank(&fallback), best_rank);
}

#[test]
fn model_scoped_usage_routes_only_exhausted_fable_to_opus() {
    models::assert_scoped_routing(1.0);
}

#[test]
fn detects_live_fable_scoped_limit_errors_without_misrouting_other_limits() {
    models::assert_scoped_limits("claude-fable-5", "claude-opus-5");
}

#[test]
fn ping_keepalive_emits_streaming_phase_event() {
    let mut state = SseStreamState::default();
    stream::assert_ping(&mut state);
}

#[test]
fn test_anthropic_opus_5_low_effort_reaches_the_wire() {
    let thinking = thinking::opus_request("claude-opus-5");
    // Opus 5 rejects `thinking.type.enabled`; it requires adaptive thinking.
    assert!(matches!(thinking, Some(ApiThinking::Adaptive { .. })));
}

/// A `content_block_start` carrying an unrecognized block type must still
/// deserialize. Before the `Unknown` catch-all the whole event failed to parse
/// and was dropped, so an unknown *tool* block produced a turn that reported
/// `stop_reason: tool_use` with no tool call for the agent to run.
#[test]
fn test_anthropic_unknown_content_block_start_does_not_drop_event() {
    for block_type in ["some_future_block", "code_execution_tool_result_future"] {
        stream::assert_unknown_block(block_type);
    }
}

#[test]
fn configured_swarm_root_effort_controls_adaptive_and_manual_thinking() {
    let mut provider = AnthropicProvider::new();
    provider.max_tokens_override = Some(32_768);
    thinking::assert_swarm_budgets(&provider);
}

#[test]
fn configured_swarm_root_effort_reads_real_config() {
    // Run this single test in a child process so changing config cannot race
    // other provider tests or reuse an already-initialized global config cache.
    if jcode_env::var_os("JCODE_TEST_SWARM_ROOT_CHILD").is_none() {
        thinking::assert_config_child(std::thread::current().name().unwrap());
        return;
    }
    let mut provider = AnthropicProvider::new();
    provider.max_tokens_override = Some(32_768);
    thinking::assert_config_effort(&provider);
}

#[test]
fn opus_55_request_json_supports_api_and_oauth_without_forced_tools() {
    let provider = AnthropicProvider::new();
    for model in ["claude-opus-5-5", "claude-fable-5-1"] {
        thinking::assert_request_variants(&provider, model);
    }
}

#[test]
fn opus_55_empty_signed_thinking_is_replayed_unchanged() {
    let provider = AnthropicProvider::new();
    for is_oauth in [false, true] {
        thinking::assert_empty_replay(&provider, is_oauth);
    }
}

#[tokio::test]
async fn test_tool_use_answered_later_still_gets_result_immediately_after() {
    let formatted = attachments::interleaved_calls(&AnthropicProvider::new());
    // Roles still alternate.
    assert!(formatted.windows(2).all(|w| w[0].role != w[1].role));
}

#[tokio::test]
async fn test_late_tool_result_moves_with_its_image_and_label() {
    let label = "[Attached image associated with the preceding tool result: shot.png]";
    let formatted = attachments::image_and_label(&AnthropicProvider::new(), label);
    assert!(formatted.windows(2).all(|w| w[0].role != w[1].role));
}

#[tokio::test]
async fn same_label_relogin_replaces_cached_token_in_every_live_session() {
    let _guard = jcode_base::storage::lock_test_env();
    accounts::assert_relogin_in_forks(tempfile::tempdir().unwrap().path()).await;
}

#[tokio::test]
async fn account_switch_replaces_cached_token_in_other_live_sessions() {
    let _guard = jcode_base::storage::lock_test_env();
    accounts::assert_live_switch(tempfile::tempdir().unwrap().path()).await;
}

#[tokio::test]
async fn external_claude_code_relogin_replaces_cached_token() {
    let _guard = jcode_base::storage::lock_test_env();
    accounts::assert_external_relogin(tempfile::tempdir().unwrap().path()).await;
}

#[tokio::test]
async fn held_retry_wakes_on_credential_swap_and_finishes_on_new_account() {
    let _guard = jcode_base::storage::lock_test_env();
    quota::assert_wake_on_swap(tempfile::tempdir().unwrap().path()).await;
}

#[tokio::test]
async fn far_usage_limit_reset_fails_fast_with_reset_time() {
    let _guard = jcode_base::storage::lock_test_env();
    quota::assert_far_reset(tempfile::tempdir().unwrap().path()).await;
}

#[test]
fn short_429_keeps_retry_after_and_far_usage_limit_is_terminal() {
    let now = chrono::Utc::now().timestamp();
    let headers = HeaderMap::new();
    quota::assert_retry_headers(headers, now);
}

#[test]
fn reset_duration_format_is_compact() {
    assert_eq!(format_reset_duration(30), "1m");
    assert_eq!(format_reset_duration(3 * 3600 + 17 * 60), "3h 17m");
    assert_eq!(format_reset_duration(2 * 86_400 + 3600), "2d 1h 0m");
}

#[tokio::test]
async fn claude_refresh_finishing_after_account_switch_keeps_new_login() {
    let _guard = jcode_base::storage::lock_test_env();
    accounts::assert_switch_during_refresh(tempfile::tempdir().unwrap().path()).await;
}

#[tokio::test]
async fn claude_refresh_without_account_switch_updates_cache() {
    let _guard = jcode_base::storage::lock_test_env();
    accounts::assert_refresh_commit(tempfile::tempdir().unwrap().path()).await;
}

#[tokio::test]
async fn two_anthropic_forks_with_different_pins_send_different_bearers() {
    let _guard = jcode_base::storage::lock_test_env();
    quota::assert_pinned_bearers(tempfile::tempdir().unwrap().path()).await;
}

#[tokio::test]
async fn unpinned_window_reports_serving_oauth_account_label() {
    let _guard = jcode_base::storage::lock_test_env();
    let temp_root = quota::serving_home();
    quota::assert_serving_label(&temp_root);
    let _ = std::fs::remove_dir_all(&temp_root);
}

#[path = "anthropic_tests_additional_tests.rs"]
mod additional_direct_api_url_supports_standard_and_profile_overrides;

#[path = "message_cases_1_tests.rs"]
mod message_cases_1;
