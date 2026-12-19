// Purpose: Summarize a memory profile payload into ranked app-owned buckets, process buckets and PSS coverage ratios.
// Invariants: Missing payload fields count as zero, and explained bytes are clamped to process PSS so coverage never exceeds one.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug_profile/summary.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// └── external: serde_json [runtime]
pub(super) fn nested_usize(value: &serde_json::Value, path: &[&str]) -> usize {
    let mut cursor = value;
    for key in path {
        let Some(next) = cursor.get(*key) else {
            return 0;
        };
        cursor = next;
    }
    cursor
        .as_u64()
        .map_or(0, |value| usize::try_from(value).unwrap_or(0))
}

/// Like [`nested_usize`] but preserves absence, for estimators that need to
/// distinguish "missing" from zero.
fn nested_opt_u64(value: &serde_json::Value, path: &[&str]) -> Option<u64> {
    let mut cursor = value;
    for key in path {
        cursor = cursor.get(*key)?;
    }
    cursor.as_u64()
}

pub(super) fn build_debug_summary(payload: &serde_json::Value) -> serde_json::Value {
    let process_pss_bytes = nested_usize(payload, &["process", "os", "pss_bytes"]);
    let mut buckets = vec![
        (
            "session_json_bytes".to_string(),
            nested_usize(payload, &["session", "totals", "json_bytes"]),
        ),
        (
            "resident_provider_messages_json_bytes".to_string(),
            nested_usize(payload, &["ui", "provider_messages", "json_bytes"]),
        ),
        (
            "display_messages_estimate_bytes".to_string(),
            nested_usize(payload, &["ui", "display_messages", "estimate_bytes"]),
        ),
        (
            "side_panel_estimate_bytes".to_string(),
            nested_usize(
                payload,
                &["ui", "transcript_memory", "side_panel", "estimate_bytes"],
            ),
        ),
        (
            "streaming_text_bytes".to_string(),
            nested_usize(payload, &["ui", "streaming", "streaming_text_bytes"]),
        ),
        (
            "thinking_buffer_bytes".to_string(),
            nested_usize(payload, &["ui", "streaming", "thinking_buffer_bytes"]),
        ),
        (
            "stream_buffered_text_bytes".to_string(),
            nested_usize(
                payload,
                &["ui", "streaming", "stream_buffer", "buffered_text_bytes"],
            ),
        ),
        (
            "streaming_tool_calls_json_bytes".to_string(),
            nested_usize(
                payload,
                &["ui", "streaming", "streaming_tool_calls_json_bytes"],
            ),
        ),
        (
            "queued_messages_visible_bytes".to_string(),
            nested_usize(payload, &["ui", "queued_messages", "visible_text_bytes"]),
        ),
        (
            "queued_messages_hidden_bytes".to_string(),
            nested_usize(payload, &["ui", "queued_messages", "hidden_text_bytes"]),
        ),
        (
            "pasted_contents_bytes".to_string(),
            nested_usize(
                payload,
                &["ui", "clipboard_and_input_media", "pasted_contents_bytes"],
            ),
        ),
        (
            "pending_images_bytes".to_string(),
            nested_usize(
                payload,
                &["ui", "clipboard_and_input_media", "pending_images_bytes"],
            ),
        ),
        (
            "remote_state_bytes".to_string(),
            nested_usize(payload, &["ui", "remote_state", "available_entries_bytes"])
                + nested_usize(payload, &["ui", "remote_state", "model_options_json_bytes"])
                + nested_usize(payload, &["ui", "remote_state", "skills_bytes"])
                + nested_usize(payload, &["ui", "remote_state", "mcp_servers_bytes"])
                + nested_usize(payload, &["ui", "remote_state", "mcp_server_names_bytes"])
                + nested_usize(
                    payload,
                    &["ui", "remote_state", "remote_total_tokens_json_bytes"],
                ),
        ),
        (
            "markdown_cache_estimate_bytes".to_string(),
            nested_usize(payload, &["markdown", "highlight_cache_estimate_bytes"]),
        ),
        (
            "mermaid_working_set_estimate_bytes".to_string(),
            nested_usize(payload, &["mermaid", "mermaid_working_set_estimate_bytes"]),
        ),
        (
            "mermaid_render_cache_metadata_estimate_bytes".to_string(),
            nested_usize(
                payload,
                &["mermaid", "render_cache_metadata_estimate_bytes"],
            ),
        ),
        (
            "visual_debug_frame_estimate_bytes".to_string(),
            nested_usize(payload, &["visual_debug", "frame_json_estimate_bytes"]),
        ),
        (
            "mcp_estimate_bytes".to_string(),
            nested_usize(payload, &["ui", "mcp", "configured_json_bytes"])
                + nested_usize(payload, &["ui", "mcp", "tool_schema_estimate_bytes"]),
        ),
        (
            "app_owned_extra_bytes".to_string(),
            nested_usize(payload, &["app_owned", "total_estimate_bytes"]),
        ),
        (
            "ui_render_cache_bytes".to_string(),
            nested_usize(payload, &["ui_render", "total_estimate_bytes"]),
        ),
        (
            "side_panel_render_cache_bytes".to_string(),
            nested_usize(payload, &["side_panel_render", "total_estimate_bytes"]),
        ),
        (
            "streaming_markdown_renderer_bytes".to_string(),
            nested_usize(
                payload,
                &[
                    "app_owned",
                    "streaming_markdown_renderer",
                    "total_estimate_bytes",
                ],
            ),
        ),
        (
            "inline_view_bytes".to_string(),
            nested_usize(
                payload,
                &["app_owned", "inline", "view", "total_estimate_bytes"],
            ),
        ),
        (
            "inline_interactive_bytes".to_string(),
            nested_usize(
                payload,
                &["app_owned", "inline", "interactive", "total_estimate_bytes"],
            ),
        ),
    ];

    buckets.retain(|(_, value)| *value > 0);
    buckets.sort_by(|left, right| right.1.cmp(&left.1));
    let total_app_owned_estimate_bytes: usize = buckets.iter().map(|(_, value)| *value).sum();
    let unattributed_process_pss_bytes =
        process_pss_bytes.saturating_sub(total_app_owned_estimate_bytes);
    let app_owned_coverage_ratio = ratio(total_app_owned_estimate_bytes, process_pss_bytes);

    // Explain the unattributed remainder with allocator-level stats: split it
    // into heap the app still holds (unlabeled live) vs freed-but-retained
    // allocator slack. This does not attribute per-structure, but it tells you
    // whether growth is an app leak or allocator retention.
    let allocator_live_bytes = nested_usize(
        payload,
        &["process", "allocator", "stats", "allocated_bytes"],
    );
    let allocator_retained_bytes = nested_usize(
        payload,
        &["process", "allocator", "stats", "retained_bytes"],
    );
    let allocator_breakdown = if allocator_live_bytes > 0 || allocator_retained_bytes > 0 {
        let unlabeled_live_heap_bytes =
            allocator_live_bytes.saturating_sub(total_app_owned_estimate_bytes);
        serde_json::json!({
            "heap_live_bytes": allocator_live_bytes,
            "heap_retained_bytes": allocator_retained_bytes,
            "unlabeled_live_heap_bytes": unlabeled_live_heap_bytes,
        })
    } else {
        serde_json::Value::Null
    };

    // Process-level buckets that app-owned estimators can never see: freed
    // heap the allocator retains, file-backed mappings (binary text/rodata),
    // thread stacks, and shmem. Together with the app-owned estimates these
    // explain most of PSS, so the coverage ratio measures estimator quality
    // instead of allocator behavior.
    let pss_anon_bytes = nested_opt_u64(payload, &["process", "os", "pss_anon_bytes"])
        .or_else(|| nested_opt_u64(payload, &["process", "os", "rss_anon_bytes"]));
    let allocator_retained_estimate_bytes =
        crate::runtime_memory_log::allocator_retained_resident_estimate(
            nested_opt_u64(
                payload,
                &["process", "allocator", "stats", "retained_bytes"],
            ),
            nested_opt_u64(
                payload,
                &["process", "allocator", "stats", "allocated_bytes"],
            ),
            pss_anon_bytes,
        )
        .unwrap_or(0) as usize;
    let thread_stack_estimate_bytes = crate::runtime_memory_log::thread_stack_estimate(
        nested_opt_u64(payload, &["process", "thread_count"]),
        nested_opt_u64(payload, &["process", "main_stack_bytes"]),
    )
    .unwrap_or(0) as usize;
    let file_backed_pss_bytes = nested_usize(payload, &["process", "os", "pss_file_bytes"]);
    let shmem_pss_bytes = nested_usize(payload, &["process", "os", "pss_shmem_bytes"]);
    let mut process_buckets = vec![
        (
            "allocator_retained_estimate_bytes",
            allocator_retained_estimate_bytes,
        ),
        ("file_backed_pss_bytes", file_backed_pss_bytes),
        ("thread_stack_estimate_bytes", thread_stack_estimate_bytes),
        ("shmem_pss_bytes", shmem_pss_bytes),
    ];
    process_buckets.retain(|(_, value)| *value > 0);
    process_buckets.sort_by(|left, right| right.1.cmp(&left.1));
    let total_process_bucket_bytes: usize = process_buckets.iter().map(|(_, value)| *value).sum();
    let total_explained_bytes = process_pss_bytes
        .min(total_app_owned_estimate_bytes.saturating_add(total_process_bucket_bytes));
    let coverage_ratio = ratio(total_explained_bytes, process_pss_bytes);
    let live_heap_coverage_ratio = ratio(total_app_owned_estimate_bytes, allocator_live_bytes);

    serde_json::json!({
        "process_pss_bytes": process_pss_bytes,
        "total_app_owned_estimate_bytes": total_app_owned_estimate_bytes,
        "unattributed_process_pss_bytes": unattributed_process_pss_bytes,
        "total_explained_bytes": total_explained_bytes,
        "unexplained_process_pss_bytes": process_pss_bytes.saturating_sub(total_explained_bytes),
        "coverage_ratio": coverage_ratio,
        "app_owned_coverage_ratio": app_owned_coverage_ratio,
        "live_heap_coverage_ratio": live_heap_coverage_ratio,
        "allocator_breakdown": allocator_breakdown,
        "process_buckets": process_buckets
            .into_iter()
            .map(|(name, bytes)| serde_json::json!({"name": name, "bytes": bytes}))
            .collect::<Vec<_>>(),
        "top_buckets": buckets
            .into_iter()
            .take(16)
            .map(|(name, bytes)| serde_json::json!({"name": name, "bytes": bytes}))
            .collect::<Vec<_>>(),
    })
}

fn ratio(numerator: usize, denominator: usize) -> f64 {
    if denominator == 0 {
        0.0
    } else {
        numerator as f64 / denominator as f64
    }
}

#[cfg(test)]
mod debug_summary_tests {
    use super::build_debug_summary;

    #[test]
    fn summary_explains_pss_with_process_buckets() {
        // Numbers mirror a real client capture: 146MB PSS with 22MB live heap,
        // 110MB allocator retention, 11MB file-backed PSS, 10 threads.
        let mb = 1024 * 1024_u64;
        let payload = serde_json::json!({
            "process": {
                "thread_count": 10,
                "main_stack_bytes": 132 * 1024,
                "os": {
                    "pss_bytes": 146 * mb,
                    "pss_anon_bytes": 127 * mb,
                    "pss_file_bytes": 11 * mb,
                    "pss_shmem_bytes": 0,
                },
                "allocator": {
                    "stats": {
                        "allocated_bytes": 22 * mb,
                        "retained_bytes": 110 * mb,
                    },
                },
            },
            "session": { "totals": { "json_bytes": 5 * mb } },
        });

        let summary = build_debug_summary(&payload);

        assert_eq!(summary["process_pss_bytes"], 146 * mb);
        assert_eq!(summary["total_app_owned_estimate_bytes"], 5 * mb);
        // Retention capped at pss_anon - allocated = 105MB.
        let process_buckets = summary["process_buckets"].as_array().unwrap();
        assert_eq!(
            process_buckets[0]["name"],
            "allocator_retained_estimate_bytes"
        );
        assert_eq!(process_buckets[0]["bytes"], 105 * mb);
        assert_eq!(process_buckets[1]["name"], "file_backed_pss_bytes");
        assert_eq!(process_buckets[1]["bytes"], 11 * mb);
        // Explained = 5 (app) + 105 (retained) + 11 (file) + ~0.7MB stacks.
        let explained = summary["total_explained_bytes"].as_u64().unwrap();
        assert!(explained >= 121 * mb, "explained={explained}");
        let coverage = summary["coverage_ratio"].as_f64().unwrap();
        assert!(coverage > 0.8, "coverage_ratio={coverage}");
        let app_owned = summary["app_owned_coverage_ratio"].as_f64().unwrap();
        assert!(app_owned < 0.05, "app_owned_coverage_ratio={app_owned}");
        // Live-heap coverage: 5MB attributed of 22MB live heap.
        let live = summary["live_heap_coverage_ratio"].as_f64().unwrap();
        assert!(
            (live - 5.0 / 22.0).abs() < 0.01,
            "live_heap_coverage_ratio={live}"
        );
    }

    #[test]
    fn summary_coverage_never_exceeds_one() {
        // Overlapping estimates (app-owned + retention) must clamp at PSS.
        let payload = serde_json::json!({
            "process": {
                "os": { "pss_bytes": 100_u64, "pss_anon_bytes": 100_u64, "pss_file_bytes": 50_u64 },
                "allocator": { "stats": { "allocated_bytes": 10_u64, "retained_bytes": 90_u64 } },
            },
            "session": { "totals": { "json_bytes": 80_u64 } },
        });
        let summary = build_debug_summary(&payload);
        assert_eq!(summary["total_explained_bytes"], 100);
        assert_eq!(summary["coverage_ratio"].as_f64().unwrap(), 1.0);
        assert_eq!(summary["unexplained_process_pss_bytes"], 0);
    }
}
