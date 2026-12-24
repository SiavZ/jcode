// Purpose: Print the result of a run as text or JSON.
// Invariants: JSON output is one object on standard output.
// Outbound module/file tree:
// src/bin/tui_bench/report.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── src/bin/tui_bench/bench_args.rs
// ├── src/bin/tui_bench/bench_state.rs
// ├── src/bin/tui_bench/frame_run.rs
// └── src/bin/tui_bench/summaries.rs
use super::bench_args::{Args, BenchMode};
use super::bench_state::BenchState;
use super::frame_run::FrameRun;
use super::summaries::{summarize_mermaid_ui, summarize_policy, summarize_timing};
use anyhow::Result;
use jcode::perf::tui_policy_for;
use serde_json::json;

/// Print the text or JSON report of a finished run.
pub(super) fn print_report(
    args: &Args,
    state: &BenchState,
    run: FrameRun,
    profile_side_panel: bool,
) -> Result<()> {
    let FrameRun {
        elapsed,
        frame_times_ms,
        copy_extract_times_ms,
        copy_extract_bytes,
        side_panel_profiles,
    } = run;
    let profile_mermaid_ui = matches!(args.mode, BenchMode::MermaidUi);
    let total_ms = elapsed.as_secs_f64() * 1000.0;
    let avg_ms = total_ms / args.frames.max(1) as f64;
    let fps = if elapsed.as_secs_f64() > 0.0 {
        args.frames as f64 / elapsed.as_secs_f64()
    } else {
        0.0
    };
    let total_summary = summarize_timing(&frame_times_ms);
    let warm_start = args.warmup_frames.min(frame_times_ms.len());
    let warm_summary = summarize_timing(&frame_times_ms[warm_start..]);
    let first_frame_ms = frame_times_ms.first().copied().unwrap_or(0.0);
    let side_panel_final_stats = profile_side_panel.then(jcode::tui::side_panel_debug_stats);
    let markdown_final_stats = profile_side_panel.then(jcode::tui::markdown::debug_stats);
    let mermaid_final_stats = profile_side_panel.then(jcode::tui::mermaid::debug_stats);
    let mermaid_ui_summary = if profile_mermaid_ui {
        Some(summarize_mermaid_ui(
            &side_panel_profiles,
            jcode::tui::mermaid::protocol_type().is_some(),
            jcode::tui::mermaid::protocol_type().map(|p| format!("{:?}", p)),
        ))
    } else {
        None
    };
    let actual_policy = summarize_policy("detected", jcode::perf::tui_policy());
    let synthetic_policy = args.synthetic_profile.map(|kind| {
        let synthetic = jcode::perf::synthetic_profile(kind.to_system_profile());
        summarize_policy(
            kind.to_system_profile().label(),
            tui_policy_for(&synthetic, &jcode::config::config().display),
        )
    });
    let cold_frame_count = side_panel_profiles
        .iter()
        .filter(|frame| {
            frame.markdown_renders > 0
                || frame.mermaid_cache_misses > 0
                || frame.mermaid_render_success > 0
                || frame.side_panel_markdown_misses > 0
                || frame.side_panel_render_misses > 0
        })
        .count();

    if args.json {
        let report = json!({
            "mode": format!("{:?}", args.mode),
            "width": args.width,
            "height": args.height,
            "frames": args.frames,
            "warmup_frames": args.warmup_frames,
            "prewarm_side_panel": profile_side_panel && !args.no_side_panel_prewarm,
            "keep_mermaid_cache": args.keep_mermaid_cache,
            "session": state.session_source,
            "session_messages": if !state.messages.is_empty() { Some(state.messages.len()) } else { None },
            "tui_policy": {
                "detected": actual_policy,
                "synthetic": synthetic_policy,
            },
            "side_panel": if profile_side_panel {
                Some(json!({
                    "pages": state.side_panel.pages.len(),
                    "focused_page": state.side_panel.focused_page_id,
                    "final_cache_stats": side_panel_final_stats,
                    "markdown_stats": markdown_final_stats,
                    "mermaid_stats": mermaid_final_stats,
                    "mermaid_ui_summary": mermaid_ui_summary,
                    "cold_frame_count": cold_frame_count,
                    "frame_profiles": side_panel_profiles,
                }))
            } else {
                None
            },
            "timing": {
                "first_frame_ms": first_frame_ms,
                "total": total_summary,
                "warm": warm_summary,
                "fps": fps,
                "avg_total_ms": avg_ms,
            },
            "copy_selection": if matches!(args.mode, BenchMode::CopySelection) {
                Some(json!({
                    "extract_every_n_frames": 8,
                    "extract_samples": copy_extract_times_ms.len(),
                    "extract_bytes": copy_extract_bytes,
                    "extract_timing": summarize_timing(&copy_extract_times_ms),
                }))
            } else { None }
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    println!("mode: {:?}", args.mode);
    println!("tui_policy_source: {}", actual_policy.source);
    println!("tui_policy_tier: {}", actual_policy.tier);
    println!("tui_policy_redraw_fps: {}", actual_policy.redraw_fps);
    println!("tui_policy_animation_fps: {}", actual_policy.animation_fps);
    println!(
        "tui_policy_decorative_animations: {}",
        actual_policy.enable_decorative_animations
    );
    println!(
        "tui_policy_focus_change: {}",
        actual_policy.enable_focus_change
    );
    println!(
        "tui_policy_keyboard_enhancement: {}",
        actual_policy.enable_keyboard_enhancement
    );
    println!(
        "tui_policy_simplified_model_picker: {}",
        actual_policy.simplified_model_picker
    );
    println!(
        "tui_policy_linked_refresh_ms: {}",
        actual_policy.linked_side_panel_refresh_ms
    );
    if let Some(synthetic_policy) = &synthetic_policy {
        println!("synthetic_tui_policy_source: {}", synthetic_policy.source);
        println!("synthetic_tui_policy_tier: {}", synthetic_policy.tier);
        println!(
            "synthetic_tui_policy_redraw_fps: {}",
            synthetic_policy.redraw_fps
        );
        println!(
            "synthetic_tui_policy_animation_fps: {}",
            synthetic_policy.animation_fps
        );
        println!(
            "synthetic_tui_policy_decorative_animations: {}",
            synthetic_policy.enable_decorative_animations
        );
        println!(
            "synthetic_tui_policy_focus_change: {}",
            synthetic_policy.enable_focus_change
        );
        println!(
            "synthetic_tui_policy_keyboard_enhancement: {}",
            synthetic_policy.enable_keyboard_enhancement
        );
        println!(
            "synthetic_tui_policy_simplified_model_picker: {}",
            synthetic_policy.simplified_model_picker
        );
        println!(
            "synthetic_tui_policy_linked_refresh_ms: {}",
            synthetic_policy.linked_side_panel_refresh_ms
        );
    }
    if let Some(session_source) = &state.session_source {
        println!("session: {}", session_source);
        println!("session_messages: {}", state.messages.len());
    }
    if matches!(args.mode, BenchMode::SidePanel | BenchMode::MermaidUi) {
        println!("side_panel_source: {:?}", args.side_panel_source);
        println!("side_panel_mermaids: {}", args.side_panel_mermaids);
        println!("side_panel_pages: {}", state.side_panel.pages.len());
        println!(
            "focused_side_panel_page: {}",
            state
                .side_panel
                .focused_page_id
                .as_deref()
                .unwrap_or("none")
        );
        println!("side_panel_prewarm: {}", !args.no_side_panel_prewarm);
        println!("mermaid_cache_cold_start: {}", !args.keep_mermaid_cache);
        if let Some(summary) = &mermaid_ui_summary {
            println!("protocol_supported: {}", summary.protocol_supported);
            if let Some(protocol) = &summary.protocol {
                println!("protocol: {}", protocol);
            }
        }
    }
    println!("frames: {}", args.frames);
    println!("warmup_frames: {}", args.warmup_frames);
    println!("total_ms: {:.2}", total_ms);
    println!("avg_ms: {:.2}", avg_ms);
    println!("first_frame_ms: {:.2}", first_frame_ms);
    println!("p50_ms: {:.2}", total_summary.p50_ms);
    println!("p95_ms: {:.2}", total_summary.p95_ms);
    println!("p99_ms: {:.2}", total_summary.p99_ms);
    println!("max_ms: {:.2}", total_summary.max_ms);
    println!("warm_avg_ms: {:.2}", warm_summary.avg_ms);
    println!("warm_p95_ms: {:.2}", warm_summary.p95_ms);
    println!("warm_p99_ms: {:.2}", warm_summary.p99_ms);
    println!("fps: {:.1}", fps);
    if profile_side_panel {
        let markdown_frames = side_panel_profiles
            .iter()
            .filter(|frame| frame.markdown_renders > 0)
            .count();
        let mermaid_miss_frames = side_panel_profiles
            .iter()
            .filter(|frame| frame.mermaid_cache_misses > 0)
            .count();
        let render_miss_frames = side_panel_profiles
            .iter()
            .filter(|frame| frame.side_panel_render_misses > 0)
            .count();
        println!("cold_frames: {}", cold_frame_count);
        println!("frames_with_markdown_render: {}", markdown_frames);
        println!("frames_with_mermaid_cache_miss: {}", mermaid_miss_frames);
        println!("frames_with_render_cache_miss: {}", render_miss_frames);
        if let Some(stats) = side_panel_final_stats {
            println!(
                "side_panel_markdown_cache_hits: {}",
                stats.markdown_cache_hits
            );
            println!(
                "side_panel_markdown_cache_misses: {}",
                stats.markdown_cache_misses
            );
            println!("side_panel_render_cache_hits: {}", stats.render_cache_hits);
            println!(
                "side_panel_render_cache_misses: {}",
                stats.render_cache_misses
            );
            println!(
                "side_panel_markdown_cache_entries: {}",
                stats.markdown_cache_entries
            );
            println!(
                "side_panel_render_cache_entries: {}",
                stats.render_cache_entries
            );
        }
        if let Some(stats) = markdown_final_stats {
            println!("markdown_total_renders: {}", stats.total_renders);
        }
        if let Some(stats) = mermaid_final_stats {
            println!("mermaid_total_requests: {}", stats.total_requests);
            println!("mermaid_cache_hits: {}", stats.cache_hits);
            println!("mermaid_cache_misses: {}", stats.cache_misses);
            println!("mermaid_render_success: {}", stats.render_success);
            println!("mermaid_deferred_enqueued: {}", stats.deferred_enqueued);
            println!("mermaid_deferred_deduped: {}", stats.deferred_deduped);
            println!(
                "mermaid_deferred_worker_renders: {}",
                stats.deferred_worker_renders
            );
            println!("mermaid_image_state_hits: {}", stats.image_state_hits);
            println!("mermaid_image_state_misses: {}", stats.image_state_misses);
            println!(
                "mermaid_fit_protocol_rebuilds: {}",
                stats.fit_protocol_rebuilds
            );
            println!(
                "mermaid_viewport_protocol_rebuilds: {}",
                stats.viewport_protocol_rebuilds
            );
        }
        if let Some(summary) = mermaid_ui_summary {
            println!("mermaid_pending_frames: {}", summary.pending_frames);
            println!(
                "mermaid_protocol_render_frames: {}",
                summary.protocol_render_frames
            );
            println!(
                "mermaid_protocol_rebuild_frames: {}",
                summary.protocol_rebuild_frames
            );
            if let Some(frame) = summary.first_worker_render_frame {
                println!("mermaid_first_worker_render_frame: {}", frame);
            }
            if let Some(ms) = summary.time_to_first_worker_render_ms {
                println!("mermaid_time_to_first_worker_render_ms: {:.2}", ms);
            }
            if let Some(frame) = summary.first_protocol_render_frame {
                println!("mermaid_first_protocol_render_frame: {}", frame);
            }
            if let Some(ms) = summary.time_to_first_protocol_render_ms {
                println!("mermaid_time_to_first_protocol_render_ms: {:.2}", ms);
            }
            if let Some(frame) = summary.first_deferred_idle_frame {
                println!("mermaid_first_deferred_idle_frame: {}", frame);
            }
            if let Some(ms) = summary.time_to_deferred_idle_ms {
                println!("mermaid_time_to_deferred_idle_ms: {:.2}", ms);
            }
        }
    }

    Ok(())
}
