// Purpose: Expose the message API, stream stable hashes over serialized messages and project provider cache keys.
// Invariants: Keep stable hashes sensitive to metadata. Exclude timestamps, tool duration, history-only traces and text breakpoints from cache projections.
// Outbound module/file tree:
// crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/ask_user.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/cache.rs
// ├── crates/jcode-message-types/src/content_capacity.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/lib_tests.rs
// ├── crates/jcode-message-types/src/message_hash_tests.rs
// ├── crates/jcode-message-types/src/message_metadata.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-message-types/src/shared_content.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-message-types/src/tool_use_block_tests.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-message-types/src/lib.rs
// ├── ./crates/jcode-app-core/examples/{search_projection_probe.rs, tool_projection_probe.rs}
// ├── ./crates/jcode-app-core/src/agent/{inline_tail.rs, response_recovery.rs, status.rs, streaming.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_streaming_mpsc.rs}
// ├── ./crates/jcode-app-core/src/agent/response_recovery/{continuation.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{events.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{interrupt_delivery.rs, response_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/tool_streaming/{usage.rs} ./crates/jcode-app-core/src/{message_notifications.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions.rs, client_lifecycle_catalog_retry_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_daemon_continuation_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_01_tests.rs, client_lifecycle_part_03_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_05_tests.rs, client_lifecycle_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_tests.rs, client_lifecycle_turns.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_wake_tests.rs, client_processing.rs, client_session.rs}
// ├── ./crates/jcode-app-core/src/server/{client_session_tests.rs, client_state.rs, client_state_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_turn_controls.rs, turn_failover_helpers_01.rs, turn_stop_log.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_race_tests.rs, usage_limit_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{agent_task.rs, continuations.rs, control_requests.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{sdk_callbacks.rs, shutdown_recovery.rs, stream_coalescing.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{system_prompt.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{readiness.rs, reload.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{busy_existing_attach.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{account_pins.rs, discovery.rs, history_delta.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{history_snapshot.rs, recovery.rs}
// ├── ./crates/jcode-app-core/src/server/headless_live_turn_tests/{wake_delivery.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{retry.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{message_turns.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{inference_routing_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{load_tools.rs, mod.rs, remote_exec.rs, sdk.rs}
// ├── ./crates/jcode-app-core/src/tool/policy/{guard_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{searchable_text_fixtures.rs} ./crates/jcode-base/src/{cache_tracker.rs}
// ├── ./crates/jcode-base/src/{message.rs, mobile_runner.rs, mobile_sync.rs, mobile_sync_backoff_tests.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_byte_count_tests.rs, mobile_sync_incremental_cache.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_incremental_cache_tests.rs, mobile_sync_tests.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_tests_additional_tests.rs, mobile_sync_thumbnail_cache.rs}
// ├── ./crates/jcode-base/src/{sidecar_part_02_tests.rs, soft_interrupt_store.rs} ./crates/jcode-base/src/message/{tests.rs}
// ├── ./crates/jcode-base/src/message/tests/{tools.rs} ./crates/jcode-base/src/mobile_runner/{tests.rs}
// ├── ./crates/jcode-base/src/mobile_sync/{background_tests.rs, tools.rs, wire_payload.rs}
// ├── ./crates/jcode-base/src/mobile_sync/background_tests/{sidecar_refresh.rs}
// ├── ./crates/jcode-base/src/mobile_sync_tests/{bounded_wire_tests.rs, images.rs, notifications.rs, structured.rs}
// ├── ./crates/jcode-base/src/provider/{image_clamp.rs, runtime_features.rs}
// ├── ./crates/jcode-base/src/provider/image_clamp/{tests.rs} ./crates/jcode-base/src/session/{prewarm.rs, profile.rs}
// ├── ./crates/jcode-base/src/session/{render.rs} ./crates/jcode-base/src/session/render/{final_text_original.rs}
// ├── ./crates/jcode-base/src/session/render/{image_context_original.rs} ./crates/jcode-batch-types/src/{lib.rs}
// ├── ./crates/jcode-compaction-core/src/{image_rejection_tests.rs, lib.rs, prompt.rs, recovery.rs, tests.rs}
// ├── ./crates/jcode-compaction-core/src/tests/{prompt.rs} ./crates/jcode-message-types/src/{lib_tests.rs}
// ├── ./crates/jcode-message-types/src/{message_hash_tests.rs, message_metadata_tests.rs}
// ├── ./crates/jcode-message-types/src/shared_content/{tests.rs} ./crates/jcode-protocol/src/{history.rs, lib.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{account_failover_tests.rs, anthropic_tests.rs, late_tool_result_tests.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{lib_stream_retries.rs, messages.rs, native_web_search.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{native_web_search_sse_tests.rs, provider.rs, sse_event_processing.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{tenant_native_tests.rs, tenant_tests.rs, transport.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/{usage_recording.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/account_failover_tests/{wire.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/anthropic_tests/{attachments.rs, cache.rs, endpoint.rs, repairs.rs}
// ├── ./crates/jcode-provider-anthropic-runtime/src/anthropic_tests/{stream.rs, thinking.rs}
// ├── ./crates/jcode-provider-anthropic/src/{cache_prefix_invariant_tests.rs, content.rs, deferred_tools_tests.rs}
// ├── ./crates/jcode-provider-anthropic/src/{duplicate_tool_result_tests.rs, history_repair.rs, lib.rs, lib_tool_schema.rs}
// ├── ./crates/jcode-provider-anthropic/src/{messages.rs, native_display_accepted.rs, native_display_legacy.rs}
// ├── ./crates/jcode-provider-anthropic/src/{native_display_probe.rs, native_web_search_repair_tests.rs}
// ├── ./crates/jcode-provider-anthropic/src/{oauth_tool_schema_tests.rs, repair_cow_probe.rs, repair_cow_tests.rs}
// ├── ./crates/jcode-provider-anthropic/src/{repair_cpu_probe.rs, repair_efficiency_tests.rs, tool_results.rs}
// ├── ./crates/jcode-provider-anthropic/src/{trailing_assistant_repair_tests.rs, wedge_fixture_check.rs}
// ├── ./crates/jcode-provider-antigravity-runtime/src/{antigravity_tests.rs, lib.rs, rpc.rs, session_restore_tests.rs}
// ├── ./crates/jcode-provider-antigravity-runtime/src/{transport.rs} ./crates/jcode-provider-bedrock/src/{lib.rs, provider.rs}
// ├── ./crates/jcode-provider-bedrock/src/{request.rs} ./crates/jcode-provider-bedrock/src/tests/{inference.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/{control.rs, control_tests.rs, exit.rs, file_tool_routing.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/{history_tests.rs, lifecycle.rs, process.rs, prompt.rs, provider.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/{self_turn.rs, session_turn.rs, tasks_process_tests.rs, translate.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/{translate_tests.rs, turn.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/process/{launch.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/src/translate/{events.rs, limits.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{account_refresh.rs, agent_hook.rs, catalog.rs, file_routing.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{follow_up.rs, harness.rs, native_cases_1_tests.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{native_cases_2_tests.rs, profile_sources.rs, replay.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/cases/{rewind.rs, unfinished.rs, usage_lifecycle.rs}
// ├── ./crates/jcode-provider-claude-code-runtime/tests/history_continuity/{mod.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{canonical_payload_tests.rs, copilot_tests.rs, enterprise_tests.rs, lib.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/{lib_provider_impl.rs, transport.rs}
// ├── ./crates/jcode-provider-copilot-runtime/src/copilot_tests/{messages.rs} ./crates/jcode-provider-copilot/src/{lib.rs}
// ├── ./crates/jcode-provider-core/src/{attempt_tracker.rs, catalog_snapshot_tests.rs, chat_tool_calls.rs, lib_tests.rs}
// ├── ./crates/jcode-provider-core/src/{provider.rs} ./crates/jcode-provider-core/src/attempt_tracker/{tests.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/{agent_transport.rs, command.rs, cursor_tests.rs, lib.rs, prompt.rs, wire.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/agent_transport/{exec.rs, request.rs, tests.rs, turn_tests.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/agent_transport/turn_tests/{lifetime.rs}
// ├── ./crates/jcode-provider-cursor-runtime/src/cursor_tests/{mcp.rs}
// ├── ./crates/jcode-provider-gemini-runtime/src/{developer_api_tests.rs, generate.rs, interactions.rs, lib.rs}
// ├── ./crates/jcode-provider-gemini-runtime/src/{lib_provider_impl.rs, wire_tests.rs}
// ├── ./crates/jcode-provider-gemini-runtime/tests/{every_provider_sends_clean_schemas.rs, mcp_schema_end_to_end.rs}
// ├── ./crates/jcode-provider-gemini/src/{contents.rs, gemini_tests.rs, interactions.rs, interactions_tests.rs, lib.rs}
// ├── ./crates/jcode-provider-gemini/src/{stream.rs} ./crates/jcode-provider-gemini/src/stream/{tests.rs}
// ├── ./crates/jcode-provider-grok-build-runtime/src/{lib.rs, tests.rs}
// ├── ./crates/jcode-provider-grok-build-runtime/src/tests/{chat_proxy.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{chatgpt_web.rs, lib.rs, native_compaction.rs, native_web_search.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_prewarm_request.rs, openai_provider_impl.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_stream_cancellation.rs, openai_stream_diagnostics.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_stream_http.rs, openai_stream_runtime.rs, openai_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_usage_recording.rs, response_request.rs, tenant.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{tenant_native_tests.rs, tenant_persistent_tests.rs, tenant_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/chatgpt_web/{network.rs, page.rs, protocol.rs, tests.rs, turn.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_provider_impl/{completion.rs, provider.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_http/{events.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_runtime/{continuation.rs, continuation_response.rs, fresh.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_runtime/{handshake.rs, http_recovery.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{cancelled_replay.rs, http_idle.rs, opaque_recovery.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{overload_retry.rs, parsing_tools.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{persistent_budget_payloads.rs, persistent_cancellation.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{persistent_prefix.rs, persistent_prefix_fixture.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{responses_input.rs, socket_identity.rs, terminal_recovery.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{tool_schemas.rs, transport_activity.rs, websocket_prewarm.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm/{tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/tenant_persistent_tests/{rejection.rs}
// ├── ./crates/jcode-provider-openai-runtime/tests/{chatgpt_web_live.rs, tenant_wire.rs}
// ├── ./crates/jcode-provider-openai/src/{request.rs, resolved_model_tests.rs, stream.rs, stream_benchmarks.rs}
// ├── ./crates/jcode-provider-openai/src/{stream_citation_tests.rs, stream_tests.rs, stream_tool_tests.rs}
// ├── ./crates/jcode-provider-openai/src/{text_framing_tests.rs, websocket_health.rs}
// ├── ./crates/jcode-provider-openai/src/request/{tests.rs, tools.rs} ./crates/jcode-provider-openai/src/stream/{events.rs}
// ├── ./crates/jcode-provider-openai/src/stream/{metadata.rs, output.rs, tools.rs}
// ├── ./crates/jcode-provider-openai/src/stream_tests/{usage.rs}
// ├── ./crates/jcode-provider-openai/src/stream_tool_tests/{identity.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{azure_responses.rs, azure_retry_tests.rs, chat_completion.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{issue_1056_tests.rs, lib.rs, lib_cache_breakpoints.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{muse_native_tests.rs, opencode_go_request.rs, opencode_go_responses.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_provider_impl.rs, openrouter_retry_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_sse_stream.rs, openrouter_stream_options_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{openrouter_tests_additional_tests.rs, openrouter_wire_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{wire_cases_1_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/opencode_go_responses/{tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/{attempt.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{azure_wire.rs, effort_requests.rs, image_input.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{model_switching.rs, reasoning_history.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/openrouter_tests/{reasoning_wire.rs, stream_recovery.rs}
// ├── ./crates/jcode-provider-openrouter/src/{request.rs, stream.rs, stream_tests.rs}
// ├── ./crates/jcode-provider-openrouter/src/request/{request_tests.rs}
// ├── ./crates/jcode-provider-openrouter/src/stream/{usage.rs}
// ├── ./crates/jcode-provider-openrouter/src/stream_tests/{reasoning.rs, tool_calls.rs, usage.rs}
// ├── ./crates/jcode-session-types/src/{lib.rs} ./crates/jcode-tool-core/src/{lib.rs}
// ├── ./crates/jcode-tui-messages/src/{message.rs} ./crates/jcode-tui-messages/src/message/{tests.rs}
// ├── ./crates/jcode-tui-session-picker/src/{lib.rs} ./crates/jcode-tui/src/tui/app/{cache_fingerprints.rs, cache_request.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_tests.rs, input.rs, input_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{drop_tests.rs, submission.rs, terminal_control_sequence_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{benchmark_io.rs, benchmark_matrix.rs, live_chrome_parity_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_telemetry_tests.rs, session_view.rs}
// ├── ./crates/jcode-tui/src/tui/{session_picker_scope_tests.rs} ./crates/jcode-tui/src/tui/session_picker_tests/{ranking.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{resume_canvas.rs, scrolling.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{prepare.rs} ./crates/jcode-tui/src/tui/ui_tests/prepare/{batch_tools.rs}
// └── ./crates/jcode-tui/src/tui/ui_tests/prepare/{frame_layout.rs, swarm.rs, thinking.rs}
#![cfg_attr(not(test), deny(unsafe_code))]
pub mod ask_user;
pub mod cache;
pub use cache::{CacheControl, CacheWriteTtls};
pub mod content_capacity;
pub mod provider_native;
mod shared_content;
pub use shared_content::{SharedContent, WeakSharedContent};

mod blocks;
mod conversation;
mod stream;
mod tool_prompt_size;
pub use blocks::*;
pub use conversation::*;
pub use stream::*;
pub use tool_prompt_size::ToolDefinition;

pub const TOOL_OUTPUT_MISSING_TEXT: &str =
    "Tool output missing (session interrupted before tool execution completed)";

const STABLE_HASH_SEED: u64 = 0xcbf29ce484222325;
const STABLE_HASH_PRIME: u64 = 0x100000001b3;

fn stable_hash_bytes(bytes: &[u8]) -> u64 {
    let mut hash = STABLE_HASH_SEED;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(STABLE_HASH_PRIME);
    }
    hash
}

pub fn extend_stable_hash(acc: u64, next: u64) -> u64 {
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&acc.to_le_bytes());
    bytes[8..].copy_from_slice(&next.to_le_bytes());
    stable_hash_bytes(&bytes)
}

impl Message {
    fn metadata_only(&self) -> impl serde::Serialize + '_ {
        message_metadata::Metadata::new(self)
    }

    /// Exact JSON length without rescanning a shared immutable payload.
    pub fn serialized_json_bytes(&self) -> usize {
        message_metadata::json_bytes(&self.metadata_only())
            .map(|metadata| metadata.saturating_sub(2) + self.content.serialized_json_bytes())
            .unwrap_or(0)
    }
}

mod message_metadata;

/// Streaming FNV-1a sink. JSON is consumed in serializer order without retaining
/// an allocation proportional to the message payload.
struct MessageHashWriter {
    hash: u64,
    len: usize,
}

impl std::io::Write for MessageHashWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut hash = self.hash;
        for &byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(STABLE_HASH_PRIME);
        }
        self.hash = hash;
        self.len += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod message_hash_tests;

pub fn stable_message_hash(message: &Message) -> u64 {
    let metadata = match serde_json::to_vec(&message.metadata_only()) {
        Ok(metadata) => metadata,
        Err(_) => return stable_hash_bytes(format!("{:?}", message).as_bytes()),
    };
    message.content.cached_message_hash(&metadata, || {
        let mut writer = MessageHashWriter {
            hash: STABLE_HASH_SEED,
            len: 0,
        };
        match serde_json::to_writer(&mut writer, message) {
            Ok(()) => {
                // Metadata contains the same envelope with an empty [] array.
                // Populate the length cache from work already needed for the
                // first hash, rather than scanning the content a second time.
                message
                    .content
                    .record_serialized_json_bytes(writer.len.saturating_sub(metadata.len()) + 2);
                writer.hash
            }
            Err(_) => stable_hash_bytes(format!("{:?}", message).as_bytes()),
        }
    })
}

/// Project a message down to the fields that actually influence a provider's
/// KV-cache key, dropping harness-only / volatile metadata.
///
/// Providers never receive `Message.timestamp`, `Message.tool_duration_ms`,
/// history-only `ReasoningTrace` blocks, or the positional `cache_control`
/// ephemeral breakpoint markers. Hashing the raw `Message` therefore reports
/// spurious `harness:_prefix_changed` cache misses whenever one of those
/// fields differs on an already-sent boundary message even though the bytes
/// sent upstream are unchanged. A confirmed production instance: persisted
/// memory-injection messages are stored with a slightly later timestamp than
/// the in-flight copy hashed for the request signature, so the raw hash of
/// the same message differed across turns and falsely flagged a prefix edit.
///
/// For user messages the human-readable timestamp is already baked into the
/// text by `Message::with_timestamps` before this projection runs (and
/// system-reminder messages skip timestamp injection entirely), so removing
/// the struct-level `timestamp` field cannot hide a real content change.
pub fn cache_relevant_message_value(message: &Message) -> serde_json::Value {
    let mut value = serde_json::to_value(message).unwrap_or(serde_json::Value::Null);
    if let serde_json::Value::Object(map) = &mut value {
        // Struct-level metadata that is never part of the prompt token stream.
        map.remove("timestamp");
        map.remove("tool_duration_ms");
        if let Some(serde_json::Value::Array(blocks)) = map.get_mut("content") {
            // `ReasoningTrace` is documented as history-only and is never
            // replayed to any provider, so it must not affect the cache key.
            blocks.retain(|block| {
                block.get("type").and_then(|kind| kind.as_str()) != Some("reasoning_trace")
            });
            for block in blocks.iter_mut() {
                if let serde_json::Value::Object(block) = block
                    && block.get("type").and_then(|kind| kind.as_str()) == Some("text")
                {
                    // The ephemeral cache breakpoint marker hops to the newest
                    // message each turn; it marks where caching ends, not the
                    // cached content itself.
                    block.remove("cache_control");
                }
            }
        }
    }
    value
}

/// Cache-relevant projections for a whole message list (see
/// [`cache_relevant_message_value`]).
pub fn cache_relevant_messages(messages: &[Message]) -> Vec<serde_json::Value> {
    messages.iter().map(cache_relevant_message_value).collect()
}

/// Per-message hashes over the cache-relevant projection. These are the
/// hashes compared across turns to decide whether the conversation prefix was
/// mutated (a harness bug) or merely appended to (normal growth). Both the
/// local TUI path and the server event path must use this same projection so
/// prefix-change detection never keys off non-transmitted metadata.
pub fn cache_relevant_message_hashes(messages: &[Message]) -> Vec<u64> {
    messages
        .iter()
        .map(|message| {
            let encoded =
                serde_json::to_string(&cache_relevant_message_value(message)).unwrap_or_default();
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&encoded, &mut hasher);
            std::hash::Hasher::finish(&hasher)
        })
        .collect()
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tool_use_block_tests.rs"]
mod tool_use_block_tests;
