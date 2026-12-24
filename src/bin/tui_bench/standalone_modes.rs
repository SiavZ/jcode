// Purpose: Run the Mermaid flicker and image scroll measurements.
// Invariants: These modes render no chat frames.
// Outbound module/file tree:
// src/bin/tui_bench/standalone_modes.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── src/bin/tui_bench/bench_args.rs
use super::bench_args::Args;
use anyhow::Result;

pub(super) fn report_mermaid_flicker(args: &Args) {
    let result = jcode::tui::mermaid::debug_flicker_benchmark(args.frames.max(4));
    println!("mode: {:?}", args.mode);
    println!("steps: {}", result.steps);
    println!("protocol_supported: {}", result.protocol_supported);
    if let Some(protocol) = &result.protocol {
        println!("protocol: {}", protocol);
    }
    println!("fit_avg_ms: {:.2}", result.fit_timing.avg_ms);
    println!("fit_p95_ms: {:.2}", result.fit_timing.p95_ms);
    println!("viewport_avg_ms: {:.2}", result.viewport_timing.avg_ms);
    println!("viewport_p95_ms: {:.2}", result.viewport_timing.p95_ms);
    println!(
        "viewport_protocol_rebuilds: {}",
        result.deltas.viewport_protocol_rebuilds
    );
    println!(
        "viewport_state_reuse_hits: {}",
        result.deltas.viewport_state_reuse_hits
    );
    println!(
        "fit_protocol_rebuilds: {}",
        result.deltas.fit_protocol_rebuilds
    );
    println!(
        "fit_state_reuse_hits: {}",
        result.deltas.fit_state_reuse_hits
    );
    println!("clear_operations: {}", result.deltas.clear_operations);
    println!(
        "viewport_protocol_rebuild_rate: {:.4}",
        result.viewport_protocol_rebuild_rate
    );
    println!(
        "fit_protocol_rebuild_rate: {:.4}",
        result.fit_protocol_rebuild_rate
    );
}

pub(super) fn report_image_scroll(args: &Args) -> Result<()> {
    let result = jcode::tui::mermaid::debug_image_scroll_benchmark(
        args.images,
        args.frames.max(4),
        args.images_visible,
    );
    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    println!("mode: {:?}", args.mode);
    println!("protocol: {}", result.protocol.as_deref().unwrap_or("none"));
    println!("images: {}", result.images);
    println!("frames: {}", result.frames);
    println!("visible_per_frame: {}", result.visible_per_frame);
    println!("frame_avg_ms: {:.4}", result.frame_timing.avg_ms);
    println!("frame_p95_ms: {:.4}", result.frame_timing.p95_ms);
    println!("frame_p99_ms: {:.4}", result.frame_timing.p99_ms);
    println!("frame_max_ms: {:.4}", result.frame_timing.max_ms);
    println!("cache_stat_syscalls: {}", result.cache_stat_syscalls);
    println!(
        "cache_stat_syscalls_per_frame: {:.4}",
        result.cache_stat_syscalls_per_frame
    );
    println!("visible_draw_skips: {}", result.visible_draw_skips);
    println!("fit_protocol_rebuilds: {}", result.fit_protocol_rebuilds);
    println!("fit_state_reuse_hits: {}", result.fit_state_reuse_hits);
    println!(
        "retained_image_state_source_bytes: {}",
        result.retained_image_state_source_bytes
    );
    println!(
        "retained_source_cache_decoded_bytes: {}",
        result.retained_source_cache_decoded_bytes
    );
    println!(
        "retained_fitted_source_decoded_bytes: {}",
        result.retained_fitted_source_decoded_bytes
    );
    println!(
        "retained_working_set_estimate_bytes: {}",
        result.retained_working_set_estimate_bytes
    );
    Ok(())
}
