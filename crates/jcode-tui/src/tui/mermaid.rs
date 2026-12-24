// Purpose: Expose Mermaid rendering and attach client logging, memory and completion hooks.
// Invariants: Publish completed renders through the shared bus and use the client memory snapshot source.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_memory.rs
// └── crates/jcode-tui-mermaid/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/controls.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/latency.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/scroll.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/debug_render_stats.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui/src/tui/app/navigation_diagram_fit.rs
// ├── crates/jcode-tui/src/tui/app/remote/debug.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/history_previews.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_clicks.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_draw.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/diagram_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/panel_image_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/wheel_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_margin.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_registry.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_replacement.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/streaming_commit.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_reset_tests.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/debug_snapshot.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/fit_plan.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/sizing.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/anchored_items.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/geometry.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/payloads.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/prewarm.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/sections.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/draw.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/image_paths.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_layout.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_mermaid_debug.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_tests.rs
// ├── crates/jcode-tui/src/video_export.rs
// ├── crates/jcode-tui/src/video_export/svg.rs
// ├── src/bin/tui_bench.rs
// ├── src/bin/tui_bench/bench_state.rs
// ├── src/bin/tui_bench/frame_run.rs
// ├── src/bin/tui_bench/report.rs
// ├── src/bin/tui_bench/standalone_modes.rs
// └── src/cli/terminal.rs
pub use jcode_tui_mermaid::{
    DiagramBlock, DiagramCacheKey, DiagramId, DiagramInfo, DiagramOrigin, DiagramRenderProfile,
    DiagramRenderRequest, ImageStateInfo, InlineFitReadiness, MermaidCacheEntry, MermaidContent,
    MermaidDebugStats, MermaidDebugStatsDelta, MermaidFlickerBenchmark, MermaidMemoryBenchmark,
    MermaidMemoryProfile, MermaidTheme, MermaidTimingSummary, ProcessMemorySnapshot,
    RenderArtifact, RenderError, RenderMode, RenderPriority, RenderResult, RenderStatus,
    RenderTarget, ScrollFrameInfo, ScrollTestResult, TERMINAL_IMAGE_FALLBACK_NOTE,
    TestRenderResult, active_diagram_count, begin_terminal_image_frame, clear_active_diagrams,
    clear_cache, clear_image_state, clear_streaming_preview_diagram,
    current_preferred_aspect_ratio_bucket, debug_cache, debug_flicker_benchmark,
    debug_image_scroll_benchmark, debug_image_state, debug_memory_benchmark, debug_memory_profile,
    debug_render, debug_stats, debug_stats_json, debug_test_render, debug_test_resize_stability,
    debug_test_scroll, deferred_render_epoch, diagram_placeholder_lines, error_lines_for,
    error_to_lines, estimate_image_height, evict_old_cache, evict_render_cache_for_content,
    finish_terminal_image_frame, get_active_diagrams, get_cached_path, get_cached_png,
    get_font_size, image_protocol_available, image_widget_placeholder_markdown, init_picker,
    inline_fit_geometry, inline_fit_geometry_upscaled, inline_fit_readiness, inline_image_dims,
    inline_image_id, inline_image_is_materialized, inline_image_placeholder_lines,
    inline_transcript_aspect_goal, inline_transcript_aspect_goal_with_font,
    invalidate_render_state, is_mermaid_lang, is_video_export_mode, materialize_inline_image,
    materialize_inline_image_by_id, mermaid_inline_expand_epoch, mermaid_source_for_hash,
    next_distinct_mermaid_inline_level, normalize_aspect_ratio, parse_image_placeholder,
    parse_inline_image_placeholder, preferred_aspect_ratio_bucket, prewarm_inline_fit_state,
    protocol_type, rediscover_external_image, rediscover_inline_image, register_active_diagram,
    register_external_image, register_inline_image, register_inline_level_geometries,
    register_markdown_image, render_image_widget, render_image_widget_fit,
    render_image_widget_fit_stable, render_image_widget_scale, render_image_widget_viewport,
    render_image_widget_viewport_precise, render_mermaid, render_mermaid_deferred,
    render_mermaid_deferred_with_registration, render_mermaid_deferred_with_stream_scope,
    render_mermaid_sized, render_mermaid_untracked, render_pending_terminal_image_cleanup,
    reset_debug_stats, restore_active_diagrams, result_to_content, result_to_lines, set_log_hooks,
    set_memory_snapshot_hook, set_mermaid_inline_expand_level, set_render_completed_hook,
    set_streaming_preview_diagram, set_video_export_mode, snapshot_active_diagrams,
    step_distinct_mermaid_inline_level, take_terminal_image_cleanup_payload,
    text_image_fallback_note_line, transcript_preferred_aspect_ratio,
    transcript_preferred_aspect_ratio_with_font, uses_text_image_fallback,
    with_image_protocol_override, with_preferred_aspect_ratio, write_video_export_marker,
};
pub use jcode_tui_mermaid::{ImageScrollBenchmark, cache_stat_syscalls};

#[cfg(feature = "mmdr-size-api")]
pub use jcode_tui_mermaid::terminal_theme;

pub fn install_jcode_mermaid_hooks() {
    jcode_tui_mermaid::set_log_hooks(crate::logging::info, crate::logging::warn);
    jcode_tui_mermaid::set_render_completed_hook(|| {
        crate::bus::Bus::global().publish(crate::bus::BusEvent::MermaidRenderCompleted);
    });
    jcode_tui_mermaid::set_memory_snapshot_hook(|| {
        let snapshot = crate::process_memory::snapshot_with_source("client:mermaid:memory");
        jcode_tui_mermaid::ProcessMemorySnapshot {
            rss_bytes: snapshot.rss_bytes,
            peak_rss_bytes: snapshot.peak_rss_bytes,
            virtual_bytes: snapshot.virtual_bytes,
        }
    });
}
