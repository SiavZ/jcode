// Purpose: Measure Mermaid frame timing and run a bounded matrix of scroll cases.
// Invariants: Limit suite cases and restore diagrams, app state and prior capture settings.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app/debug/scroll_state.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/latency.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/scroll.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/widgets.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench_fixture.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench_scroll_content.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// ├── external: ratatui [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// └── crates/jcode-tui/src/tui/app/debug_cmds/automation.rs
use super::*;
#[path = "debug_bench_fixture.rs"]
mod fixture;

#[path = "debug_bench/latency.rs"]
mod latency;
#[path = "debug_bench/scroll.rs"]
mod scroll;
#[path = "debug_bench_scroll_content.rs"]
mod scroll_content;
#[path = "debug_bench/widgets.rs"]
mod widgets;
impl App {
    pub(in crate::tui::app) fn run_mermaid_ui_bench(&mut self, raw: Option<&str>) -> String {
        let cfg: MermaidUiBenchConfig = if let Some(raw) = raw {
            if raw.trim().is_empty() {
                MermaidUiBenchConfig {
                    width: None,
                    height: None,
                    frames: None,
                    warmup_frames: None,
                    padding: None,
                    diagrams: None,
                    include_samples: None,
                    keep_mermaid_cache: None,
                    sleep_between_frames_ms: None,
                }
            } else {
                match serde_json::from_str(raw) {
                    Ok(cfg) => cfg,
                    Err(e) => return format!("mermaid:ui-bench parse error: {}", e),
                }
            }
        } else {
            MermaidUiBenchConfig {
                width: None,
                height: None,
                frames: None,
                warmup_frames: None,
                padding: None,
                diagrams: None,
                include_samples: None,
                keep_mermaid_cache: None,
                sleep_between_frames_ms: None,
            }
        };

        let width = cfg.width.unwrap_or(100).max(40);
        let height = cfg.height.unwrap_or(40).max(20);
        let frames = cfg.frames.unwrap_or(24).clamp(4, 240);
        let warmup_frames = cfg.warmup_frames.unwrap_or(0).min(frames.saturating_sub(1));
        let padding = cfg.padding.unwrap_or(24).max(8);
        let diagrams = cfg.diagrams.unwrap_or(2).clamp(1, 4);
        let include_samples = cfg.include_samples.unwrap_or(true);
        let keep_mermaid_cache = cfg.keep_mermaid_cache.unwrap_or(false);
        let sleep_between_frames_ms = cfg.sleep_between_frames_ms.unwrap_or(0).min(1_000);

        let _live_geometry = crate::tui::ui::interactive_state::preserve_interactive_render_state();
        let saved_state = ScrollTestState::capture(self);
        let saved_diagram_override = crate::tui::markdown::get_diagram_mode_override();
        let saved_active_diagrams = crate::tui::mermaid::snapshot_active_diagrams();
        let was_visual_debug = crate::tui::visual_debug::is_enabled();
        crate::tui::visual_debug::enable();
        crate::tui::mermaid::init_picker();

        self.display_messages = vec![
            DisplayMessage {
                role: "user".to_string(),
                content: "Live Mermaid UI benchmark".to_string(),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            },
            DisplayMessage {
                role: "assistant".to_string(),
                content: "Benchmarking deferred Mermaid render and image protocol reuse."
                    .to_string(),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            },
        ];
        self.bump_display_messages_version();
        self.side_panel = Self::build_side_panel_latency_snapshot(diagrams, padding);
        self.diff_mode = crate::config::DiffDisplayMode::Off;
        self.diff_pane_scroll = 0;
        self.diff_pane_scroll_x = 0;
        self.diff_pane_focus = false;
        self.diff_pane_auto_scroll = false;
        self.follow_chat_bottom();
        self.is_processing = false;
        self.clear_streaming_render_state();
        self.queued_messages.clear();
        self.queued_message_images.clear();
        self.interleave_message = None;
        self.interleave_images.clear();
        self.pending_soft_interrupts.clear();
        self.status = ProcessingStatus::Idle;
        self.processing_started = None;
        self.status_notice = None;
        crate::tui::markdown::set_diagram_mode_override(Some(self.diagram_mode));
        crate::tui::clear_side_panel_render_caches();
        crate::tui::reset_side_panel_debug_stats();
        crate::tui::markdown::reset_debug_stats();
        crate::tui::mermaid::reset_debug_stats();
        crate::tui::mermaid::clear_active_diagrams();
        crate::tui::mermaid::clear_streaming_preview_diagram();
        if !keep_mermaid_cache {
            let _ = crate::tui::mermaid::clear_cache();
        }

        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let result = (|| -> Result<serde_json::Value, String> {
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend)
                .map_err(|e| format!("mermaid:ui-bench terminal error: {}", e))?;

            let protocol = crate::tui::mermaid::protocol_type().map(|p| format!("{:?}", p));
            let protocol_supported = protocol.is_some();

            let mut samples = Vec::with_capacity(frames.saturating_sub(warmup_frames));
            let mut frame_times = Vec::with_capacity(frames);
            let mut render_values = Vec::with_capacity(frames.saturating_sub(warmup_frames));

            for frame_idx in 0..frames {
                let before_stats = crate::tui::mermaid::debug_stats();
                let frame_started = Instant::now();
                terminal
                    .draw(|f| crate::tui::ui::draw(f, self))
                    .map_err(|e| format!("mermaid:ui-bench draw error: {}", e))?;
                let frame_ms = frame_started.elapsed().as_secs_f64() * 1000.0;
                frame_times.push(frame_ms);

                let after_stats = crate::tui::mermaid::debug_stats();
                let latest_frame = crate::tui::visual_debug::latest_frame();
                let render_ms = latest_frame
                    .as_ref()
                    .and_then(|frame| frame.render_timing.as_ref().map(|timing| timing.total_ms));
                let image_regions = latest_frame
                    .as_ref()
                    .map(|frame| frame.image_regions.len())
                    .unwrap_or(0);

                if frame_idx >= warmup_frames {
                    if let Some(render_ms) = render_ms {
                        render_values.push(render_ms as f64);
                    }
                    samples.push(MermaidUiBenchSample {
                        frame: frame_idx - warmup_frames,
                        frame_ms,
                        render_ms,
                        image_regions,
                        deferred_pending_after: after_stats.deferred_pending,
                        deferred_enqueued: after_stats
                            .deferred_enqueued
                            .saturating_sub(before_stats.deferred_enqueued),
                        deferred_deduped: after_stats
                            .deferred_deduped
                            .saturating_sub(before_stats.deferred_deduped),
                        deferred_worker_renders: after_stats
                            .deferred_worker_renders
                            .saturating_sub(before_stats.deferred_worker_renders),
                        image_state_hits: after_stats
                            .image_state_hits
                            .saturating_sub(before_stats.image_state_hits),
                        image_state_misses: after_stats
                            .image_state_misses
                            .saturating_sub(before_stats.image_state_misses),
                        fit_state_reuse_hits: after_stats
                            .fit_state_reuse_hits
                            .saturating_sub(before_stats.fit_state_reuse_hits),
                        fit_protocol_rebuilds: after_stats
                            .fit_protocol_rebuilds
                            .saturating_sub(before_stats.fit_protocol_rebuilds),
                        viewport_state_reuse_hits: after_stats
                            .viewport_state_reuse_hits
                            .saturating_sub(before_stats.viewport_state_reuse_hits),
                        viewport_protocol_rebuilds: after_stats
                            .viewport_protocol_rebuilds
                            .saturating_sub(before_stats.viewport_protocol_rebuilds),
                    });
                }

                if sleep_between_frames_ms > 0 && frame_idx + 1 < frames {
                    std::thread::sleep(std::time::Duration::from_millis(sleep_between_frames_ms));
                }
            }

            let summary = summarize_mermaid_ui_bench(&samples, protocol_supported, protocol);
            let mut sorted_frames = frame_times.clone();
            sorted_frames.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let mut sorted_render = render_values.clone();
            sorted_render.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

            Ok(serde_json::json!({
                "ok": true,
                "config": {
                    "width": width,
                    "height": height,
                    "frames": frames,
                    "warmup_frames": warmup_frames,
                    "padding": padding,
                    "diagrams": diagrams,
                    "keep_mermaid_cache": keep_mermaid_cache,
                    "sleep_between_frames_ms": sleep_between_frames_ms,
                },
                "summary": summary,
                "timing": {
                    "frame_ms": {
                        "p50": percentile_ms(&sorted_frames, 0.50),
                        "p95": percentile_ms(&sorted_frames, 0.95),
                        "p99": percentile_ms(&sorted_frames, 0.99),
                        "max": sorted_frames.last().copied().unwrap_or(0.0),
                        "avg": if frame_times.is_empty() { 0.0 } else { frame_times.iter().sum::<f64>() / frame_times.len() as f64 },
                    },
                    "render_ms": {
                        "p50": percentile_ms(&sorted_render, 0.50),
                        "p95": percentile_ms(&sorted_render, 0.95),
                        "p99": percentile_ms(&sorted_render, 0.99),
                        "max": sorted_render.last().copied().unwrap_or(0.0),
                        "avg": if render_values.is_empty() { 0.0 } else { render_values.iter().sum::<f64>() / render_values.len() as f64 },
                    }
                },
                "final_mermaid_stats": crate::tui::mermaid::debug_stats(),
                "samples": if include_samples { serde_json::to_value(&samples).unwrap_or(serde_json::Value::Null) } else { serde_json::Value::Null },
                "notes": [
                    "Runs inside the live TUI client process, so Mermaid protocol capability comes from the attached terminal session.",
                    "Uses an offscreen TestBackend for repeatable frame timing while still exercising the app's real Mermaid markdown, cache, deferred render, and image protocol paths."
                ]
            }))
        })();

        saved_state.restore(self);
        crate::tui::markdown::set_diagram_mode_override(saved_diagram_override);
        crate::tui::mermaid::restore_active_diagrams(saved_active_diagrams);
        if !was_visual_debug {
            crate::tui::visual_debug::disable();
        }

        match result {
            Ok(value) => serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string()),
            Err(e) => e,
        }
    }
    pub(in crate::tui::app) fn run_scroll_suite(&mut self, raw: Option<&str>) -> String {
        let cfg: ScrollSuiteConfig = if let Some(raw) = raw {
            if raw.trim().is_empty() {
                ScrollSuiteConfig {
                    widths: None,
                    heights: None,
                    diagram_modes: None,
                    diagrams: None,
                    step: None,
                    max_steps: None,
                    padding: None,
                    include_frames: None,
                    include_paused: None,
                    diagram: None,
                    require_no_anomalies: None,
                }
            } else {
                match serde_json::from_str(raw) {
                    Ok(cfg) => cfg,
                    Err(e) => return format!("scroll-suite parse error: {}", e),
                }
            }
        } else {
            ScrollSuiteConfig {
                widths: None,
                heights: None,
                diagram_modes: None,
                diagrams: None,
                step: None,
                max_steps: None,
                padding: None,
                include_frames: None,
                include_paused: None,
                diagram: None,
                require_no_anomalies: None,
            }
        };

        let widths = cfg.widths.unwrap_or_else(|| vec![80, 100, 120]);
        let heights = cfg.heights.unwrap_or_else(|| vec![24, 40]);
        let diagram_modes = cfg.diagram_modes.unwrap_or_else(|| vec![self.diagram_mode]);
        let diagrams = cfg.diagrams.unwrap_or(2).clamp(1, 3);
        let step = cfg.step.unwrap_or(5).max(1);
        let max_steps = cfg.max_steps.unwrap_or(12).clamp(4, 100);
        let padding = cfg.padding.unwrap_or(12).max(4);
        let include_frames = cfg.include_frames.unwrap_or(false);
        let include_paused = cfg.include_paused.unwrap_or(true);
        let diagram_override = cfg.diagram.as_deref();
        let require_no_anomalies = cfg.require_no_anomalies.unwrap_or(true);

        let mut results: Vec<serde_json::Value> = Vec::new();
        let mut failures: Vec<String> = Vec::new();
        let mut total = 0usize;
        let max_cases = 12usize;

        for mode in &diagram_modes {
            for width in &widths {
                for height in &heights {
                    if total >= max_cases {
                        break;
                    }
                    total += 1;
                    let mode_str = match mode {
                        crate::config::DiagramDisplayMode::None => "none",
                        crate::config::DiagramDisplayMode::Margin => "margin",
                        crate::config::DiagramDisplayMode::Pinned => "pinned",
                    };
                    let case_label = format!("{}x{}_{}", width, height, mode_str);
                    let cfg_json = serde_json::json!({
                        "width": width,
                        "height": height,
                        "step": step,
                        "max_steps": max_steps,
                        "padding": padding,
                        "diagrams": diagrams,
                        "include_frames": include_frames,
                        "include_paused": include_paused,
                        "diagram": diagram_override,
                        "diagram_mode": mode_str,
                        "require_no_anomalies": require_no_anomalies,
                    });
                    let cfg_str = cfg_json.to_string();
                    let report_str = self.run_scroll_test(Some(&cfg_str));
                    let report_value: serde_json::Value = serde_json::from_str(&report_str)
                        .unwrap_or_else(
                            |_| serde_json::json!({"ok": false, "error": "invalid report json"}),
                        );
                    let ok = report_value
                        .get("ok")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if !ok {
                        failures.push(case_label.clone());
                    }
                    results.push(serde_json::json!({
                        "name": case_label,
                        "config": cfg_json,
                        "report": report_value,
                    }));
                }
                if total >= max_cases {
                    break;
                }
            }
            if total >= max_cases {
                break;
            }
        }

        let report = serde_json::json!({
            "ok": failures.is_empty(),
            "summary": {
                "total": total,
                "failed": failures.len(),
                "failures": failures,
                "max_cases": max_cases,
            },
            "cases": results,
        });

        serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string())
    }
}
