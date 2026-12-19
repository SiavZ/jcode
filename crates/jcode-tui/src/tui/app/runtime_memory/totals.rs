// Purpose: Project nested UI, session and remote profile counters into client memory totals.
// Invariants: Default absent numeric fields to zero and include retained render and image state in attribution.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/runtime_memory/totals.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/runtime_memory/totals.rs
// └── crates/jcode-tui/src/tui/app/runtime_memory.rs
pub(super) fn client_runtime_totals_from_profile(
    profile: &serde_json::Value,
) -> crate::runtime_memory_log::ClientRuntimeMemoryTotals {
    let mcp_estimate_bytes = nested_u64(profile, &["ui", "mcp", "configured_json_bytes"])
        + nested_u64(profile, &["ui", "mcp", "tool_schema_estimate_bytes"]);
    let remote_state_bytes =
        nested_u64(profile, &["ui", "remote_state", "available_entries_bytes"])
            + nested_u64(profile, &["ui", "remote_state", "model_options_json_bytes"])
            + nested_u64(profile, &["ui", "remote_state", "skills_bytes"])
            + nested_u64(profile, &["ui", "remote_state", "mcp_servers_bytes"])
            + nested_u64(profile, &["ui", "remote_state", "mcp_server_names_bytes"])
            + nested_u64(
                profile,
                &["ui", "remote_state", "remote_total_tokens_json_bytes"],
            );
    let markdown_cache_estimate_bytes =
        nested_u64(profile, &["markdown", "highlight_cache_estimate_bytes"]);
    let ui_body_cache_estimate_bytes = nested_u64(
        profile,
        &["ui_render", "body_cache", "unique_prepared_bytes"],
    );
    let ui_full_prep_cache_estimate_bytes = nested_u64(
        profile,
        &["ui_render", "full_prep_cache", "unique_prepared_bytes"],
    );
    let ui_visible_copy_targets_estimate_bytes = nested_u64(
        profile,
        &["ui_render", "visible_copy_targets", "estimate_bytes"],
    );
    let ui_render_total_estimate_bytes =
        nested_u64(profile, &["ui_render", "total_estimate_bytes"]);
    let side_panel_pinned_cache_estimate_bytes = nested_u64(
        profile,
        &["side_panel_render", "pinned_cache", "entries_bytes"],
    ) + nested_u64(
        profile,
        &["side_panel_render", "pinned_cache", "rendered_lines_bytes"],
    );
    let side_panel_markdown_cache_estimate_bytes = nested_u64(
        profile,
        &[
            "side_panel_render",
            "side_panel_markdown_cache",
            "entries_bytes",
        ],
    ) + nested_u64(
        profile,
        &[
            "side_panel_render",
            "side_panel_markdown_cache",
            "key_bytes",
        ],
    );
    let side_panel_render_cache_estimate_bytes = nested_u64(
        profile,
        &[
            "side_panel_render",
            "side_panel_render_cache",
            "entries_bytes",
        ],
    ) + nested_u64(
        profile,
        &["side_panel_render", "side_panel_render_cache", "key_bytes"],
    );
    let side_panel_render_total_estimate_bytes =
        nested_u64(profile, &["side_panel_render", "total_estimate_bytes"]);
    let mermaid_working_set_estimate_bytes =
        nested_u64(profile, &["mermaid", "mermaid_working_set_estimate_bytes"]);
    let mermaid_cache_metadata_estimate_bytes = nested_u64(
        profile,
        &["mermaid", "render_cache_metadata_estimate_bytes"],
    ) + nested_u64(
        profile,
        &["mermaid", "image_state_protocol_min_estimate_bytes"],
    );
    let visual_debug_frame_estimate_bytes =
        nested_u64(profile, &["visual_debug", "frame_json_estimate_bytes"]);

    let mut totals = crate::runtime_memory_log::ClientRuntimeMemoryTotals {
        session_json_bytes: nested_u64(profile, &["session", "totals", "json_bytes"]),
        canonical_transcript_json_bytes: nested_u64(
            profile,
            &[
                "ui",
                "transcript_memory",
                "totals",
                "canonical_transcript_json_bytes",
            ],
        ),
        provider_cache_json_bytes: nested_u64(
            profile,
            &[
                "ui",
                "transcript_memory",
                "totals",
                "session_provider_cache_json_bytes",
            ],
        ),
        provider_messages_json_bytes: nested_u64(
            profile,
            &["ui", "provider_messages", "json_bytes"],
        ),
        provider_view_json_bytes: nested_u64(
            profile,
            &[
                "ui",
                "transcript_memory",
                "totals",
                "provider_view_json_bytes",
            ],
        ),
        transient_provider_materialization_json_bytes: nested_u64(
            profile,
            &[
                "ui",
                "transcript_memory",
                "totals",
                "transient_provider_materialization_json_bytes",
            ],
        ),
        display_messages_estimate_bytes: nested_u64(
            profile,
            &["ui", "display_messages", "estimate_bytes"],
        ),
        display_content_bytes: nested_u64(
            profile,
            &["ui", "transcript_memory", "totals", "display_content_bytes"],
        ),
        display_tool_metadata_json_bytes: nested_u64(
            profile,
            &[
                "ui",
                "transcript_memory",
                "totals",
                "display_tool_metadata_json_bytes",
            ],
        ),
        display_large_tool_output_bytes: nested_u64(
            profile,
            &[
                "ui",
                "transcript_memory",
                "totals",
                "display_large_tool_output_bytes",
            ],
        ),
        side_panel_estimate_bytes: nested_u64(
            profile,
            &["ui", "transcript_memory", "side_panel", "estimate_bytes"],
        ),
        side_panel_content_bytes: nested_u64(
            profile,
            &[
                "ui",
                "transcript_memory",
                "totals",
                "side_panel_content_bytes",
            ],
        ),
        remote_side_pane_images_bytes: nested_u64(
            profile,
            &["ui", "images_and_views", "remote_side_pane_images_bytes"],
        ),
        input_text_bytes: nested_u64(profile, &["ui", "input", "text_bytes"]),
        streaming_text_bytes: nested_u64(profile, &["ui", "streaming", "streaming_text_bytes"]),
        thinking_buffer_bytes: nested_u64(profile, &["ui", "streaming", "thinking_buffer_bytes"]),
        stream_buffered_text_bytes: nested_u64(
            profile,
            &["ui", "streaming", "stream_buffer", "buffered_text_bytes"],
        ),
        streaming_tool_calls_json_bytes: nested_u64(
            profile,
            &["ui", "streaming", "streaming_tool_calls_json_bytes"],
        ),
        pasted_contents_bytes: nested_u64(
            profile,
            &["ui", "clipboard_and_input_media", "pasted_contents_bytes"],
        ),
        pending_images_bytes: nested_u64(
            profile,
            &["ui", "clipboard_and_input_media", "pending_images_bytes"],
        ),
        remote_state_bytes,
        mcp_estimate_bytes,
        markdown_cache_estimate_bytes,
        ui_render_total_estimate_bytes,
        ui_body_cache_estimate_bytes,
        ui_full_prep_cache_estimate_bytes,
        ui_visible_copy_targets_estimate_bytes,
        side_panel_render_total_estimate_bytes,
        side_panel_pinned_cache_estimate_bytes,
        side_panel_markdown_cache_estimate_bytes,
        side_panel_render_cache_estimate_bytes,
        mermaid_working_set_estimate_bytes,
        mermaid_cache_metadata_estimate_bytes,
        visual_debug_frame_estimate_bytes,
        total_attributed_bytes: 0,
    };

    totals.total_attributed_bytes = totals.session_json_bytes
        + totals.provider_messages_json_bytes
        + totals.display_messages_estimate_bytes
        + totals.side_panel_estimate_bytes
        + totals.remote_side_pane_images_bytes
        + totals.input_text_bytes
        + totals.streaming_text_bytes
        + totals.thinking_buffer_bytes
        + totals.stream_buffered_text_bytes
        + totals.streaming_tool_calls_json_bytes
        + totals.pasted_contents_bytes
        + totals.pending_images_bytes
        + totals.remote_state_bytes
        + totals.mcp_estimate_bytes
        + totals.markdown_cache_estimate_bytes
        + totals.ui_render_total_estimate_bytes
        + totals.side_panel_render_total_estimate_bytes
        + totals.mermaid_working_set_estimate_bytes
        + totals.visual_debug_frame_estimate_bytes;
    totals
}

fn nested_u64(value: &serde_json::Value, path: &[&str]) -> u64 {
    let mut cursor = value;
    for key in path {
        let Some(next) = cursor.get(*key) else {
            return 0;
        };
        cursor = next;
    }
    cursor.as_u64().unwrap_or(0)
}
