// Purpose: Parse the benchmark arguments, prepare the state and run the selected mode.
// Invariants: Frames render to a test backend.
// Outbound module/file tree:
// src/bin/tui_bench.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// ├── external: clap [runtime]
// ├── src/bin/tui_bench/bench_args.rs
// ├── src/bin/tui_bench/bench_state.rs
// ├── src/bin/tui_bench/frame_run.rs
// ├── src/bin/tui_bench/report.rs
// ├── src/bin/tui_bench/session_import.rs
// ├── src/bin/tui_bench/side_panel.rs
// ├── src/bin/tui_bench/standalone_modes.rs
// ├── src/bin/tui_bench/summaries.rs
// └── src/bin/tui_bench/tui_state.rs
use anyhow::Result;
use clap::Parser;

#[path = "tui_bench/bench_args.rs"]
mod bench_args;
#[path = "tui_bench/bench_state.rs"]
mod bench_state;
#[path = "tui_bench/frame_run.rs"]
mod frame_run;
#[path = "tui_bench/report.rs"]
mod report;
#[path = "tui_bench/session_import.rs"]
mod session_import;
#[path = "tui_bench/standalone_modes.rs"]
mod standalone_modes;
#[path = "tui_bench/summaries.rs"]
mod summaries;
#[path = "tui_bench/side_panel.rs"]
mod tui_bench_side_panel;
#[path = "tui_bench/tui_state.rs"]
mod tui_state;

use bench_args::{Args, BenchMode, SidePanelSource};
use bench_state::BenchState;
use frame_run::run_frames;
use report::print_report;
use standalone_modes::{report_image_scroll, report_mermaid_flicker};

fn make_text(len: usize) -> String {
    let base = "lorem ipsum dolor sit amet consectetur adipiscing elit";
    let mut out = String::with_capacity(len + base.len());
    while out.len() < len {
        out.push_str(base);
        out.push(' ');
    }
    out.truncate(len);
    out
}

fn main() -> Result<()> {
    if jcode_env::var("JCODE_TUI_PROFILE").is_ok() {
        jcode::logging::init();
        if let Some(path) = jcode::logging::log_path() {
            println!("profile_log: {}", path.display());
        }
    }
    let args = Args::parse();
    let mut state = if let Some(session) = args.session.as_deref() {
        BenchState::from_session(
            session,
            args.mode,
            args.side_panel_page.as_deref(),
            args.session_max_messages,
        )?
    } else {
        BenchState::new(
            args.turns,
            args.user_len,
            args.assistant_len,
            args.mode,
            args.side_panel_source,
            args.side_panel_mermaids,
        )?
    };
    let stream_text = make_text(args.assistant_len.max(args.stream_chunk));

    if matches!(args.mode, BenchMode::MermaidFlicker) {
        report_mermaid_flicker(&args);
        return Ok(());
    }

    if matches!(args.mode, BenchMode::ImageScroll) {
        return report_image_scroll(&args);
    }

    if matches!(args.mode, BenchMode::FileDiff) {
        state.diff_mode = jcode::config::DiffDisplayMode::File;
    }

    let profile_side_panel = matches!(args.mode, BenchMode::SidePanel | BenchMode::MermaidUi);
    if profile_side_panel {
        jcode::tui::mermaid::init_picker();
        jcode::tui::mermaid::clear_active_diagrams();
        jcode::tui::mermaid::clear_streaming_preview_diagram();
        jcode::tui::clear_side_panel_render_caches();
        jcode::tui::reset_side_panel_debug_stats();
        jcode::tui::markdown::reset_debug_stats();
        jcode::tui::mermaid::reset_debug_stats();
        if !args.keep_mermaid_cache {
            let _ = jcode::tui::mermaid::clear_cache();
        }
        if !args.no_side_panel_prewarm {
            let _ = state.prewarm_side_panel(args.width, args.height);
        }
    }

    let run = run_frames(&args, &mut state, &stream_text, profile_side_panel)?;
    print_report(&args, &state, run, profile_side_panel)
}
