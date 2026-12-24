// Purpose: Define the benchmark flags and modes.
// Invariants: Sizes and frame counts have defaults.
// Outbound module/file tree:
// src/bin/tui_bench/bench_args.rs
// ├── crates/jcode-app-core/src/perf.rs
// └── external: clap [runtime]
use clap::{Parser, ValueEnum};
use jcode::perf::SyntheticSystemProfile;

#[derive(Parser, Debug)]
#[command(name = "tui_bench")]
#[command(about = "Autonomous TUI render benchmark")]
pub(super) struct Args {
    /// Number of frames to render
    #[arg(long, default_value = "300")]
    pub(super) frames: usize,

    /// Terminal width
    #[arg(long, default_value = "120")]
    pub(super) width: u16,

    /// Terminal height
    #[arg(long, default_value = "40")]
    pub(super) height: u16,

    /// Number of user/assistant turns to generate
    #[arg(long, default_value = "200")]
    pub(super) turns: usize,

    /// User message length (chars)
    #[arg(long, default_value = "120")]
    pub(super) user_len: usize,

    /// Assistant message length (chars)
    #[arg(long, default_value = "600")]
    pub(super) assistant_len: usize,

    /// Streaming chunk size (chars)
    #[arg(long, default_value = "80")]
    pub(super) stream_chunk: usize,

    /// Scroll cycle length (frames)
    #[arg(long, default_value = "80")]
    pub(super) scroll_cycle: usize,

    /// Benchmark mode
    #[arg(long, value_enum, default_value = "idle")]
    pub(super) mode: BenchMode,

    /// Side panel content source (used with --mode side-panel)
    #[arg(long, value_enum, default_value = "managed")]
    pub(super) side_panel_source: SidePanelSource,

    /// Number of mermaid blocks to generate in side panel content
    #[arg(long, default_value = "4")]
    pub(super) side_panel_mermaids: usize,

    /// Load realistic benchmark content from a saved session id or path
    #[arg(long)]
    pub(super) session: Option<String>,

    /// Focus a specific side-panel page when loading from a session
    #[arg(long)]
    pub(super) side_panel_page: Option<String>,

    /// Max historical session messages to import into the benchmark chat column
    #[arg(long, default_value = "120")]
    pub(super) session_max_messages: usize,

    /// For synthetic linked-file side-panel benches, rewrite the file every N frames
    #[arg(long, default_value = "0")]
    pub(super) linked_refresh_every: usize,

    /// Exclude the first N frames when reporting steady-state metrics
    #[arg(long, default_value = "1")]
    pub(super) warmup_frames: usize,

    /// Emit machine-readable JSON benchmark output
    #[arg(long, default_value_t = false)]
    pub(super) json: bool,

    /// Skip proactive side-panel prewarming before the benchmark loop
    #[arg(long, default_value_t = false)]
    pub(super) no_side_panel_prewarm: bool,

    /// Report policy as if running under a synthetic environment profile
    #[arg(long, value_enum)]
    pub(super) synthetic_profile: Option<BenchSyntheticProfile>,

    /// Keep any existing mermaid cache instead of forcing a cold-cache benchmark start
    #[arg(long, default_value_t = false)]
    pub(super) keep_mermaid_cache: bool,

    /// Number of inline images in the simulated transcript (--mode image-scroll)
    #[arg(long, default_value = "60")]
    pub(super) images: usize,

    /// Number of inline images visible per frame (--mode image-scroll)
    #[arg(long, default_value = "3")]
    pub(super) images_visible: usize,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub(super) enum BenchMode {
    Idle,
    Streaming,
    FileDiff,
    SidePanel,
    CopySelection,
    MermaidUi,
    MermaidFlicker,
    ImageScroll,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub(super) enum SidePanelSource {
    Managed,
    LinkedFile,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(super) enum BenchSyntheticProfile {
    Native,
    Wsl,
    WslWindowsTerminal,
}

impl BenchSyntheticProfile {
    pub(super) fn to_system_profile(self) -> SyntheticSystemProfile {
        match self {
            Self::Native => SyntheticSystemProfile::Native,
            Self::Wsl => SyntheticSystemProfile::Wsl,
            Self::WslWindowsTerminal => SyntheticSystemProfile::WslWindowsTerminal,
        }
    }
}
