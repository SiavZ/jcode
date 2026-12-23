// Purpose: Describe members, tasks and hints and derive status glyphs, routing labels, colors and stable display order.
// Invariants: Rank coordinators first and keep waiting members near active workers with a stationary clock glyph.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-style/src/color.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/examples/swarm_gallery_live.rs
// ├── crates/jcode-tui-render/examples/swarm_gallery_preview.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/cards.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/dock.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/vertical.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_dock_tests.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/compact.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/vertical.rs
// ├── crates/jcode-tui-render/tests/swarm_gallery_fuzz_audit.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_inline_swarm.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// └── crates/jcode-tui/src/tui/ui/draw_frame/transcript_pane.rs
use jcode_tui_style::color::rgb;
use ratatui::prelude::Color;

/// Accent color for a member lifecycle status.
pub fn status_accent(status: &str) -> Color {
    match status {
        "spawned" => rgb(140, 140, 150),
        "ready" => rgb(120, 180, 120),
        "running" | "streaming" => rgb(255, 200, 100),
        "thinking" => rgb(140, 180, 255),
        "waiting" => rgb(255, 170, 80),
        "blocked" | "waiting_network" => rgb(255, 170, 80),
        "failed" | "crashed" => rgb(255, 100, 100),
        "completed" | "done" => rgb(100, 200, 100),
        "stopped" => rgb(140, 140, 150),
        _ => rgb(140, 140, 150),
    }
}

/// Optional glyph prefixed to a member's title based on its swarm role.
pub fn role_glyph(role: Option<&str>) -> Option<&'static str> {
    match role {
        Some("coordinator") => Some("★"),
        _ => None,
    }
}

/// Compact age formatting for member viewports (now/Ns/Nm/Nh).
pub fn humanize_age(age: u64) -> String {
    if age < 2 {
        "now".to_string()
    } else if age < 60 {
        format!("{age}s")
    } else if age < 3600 {
        format!("{}m", age / 60)
    } else {
        format!("{}h", age / 3600)
    }
}

/// Whether a status counts as "active" for the header's active-agent tally.
pub fn is_active_status(status: &str) -> bool {
    matches!(status, "running" | "streaming" | "thinking")
}

/// Cadence for active-agent spinner frames.
///
/// Keep this aligned with the TUI redraw interval. 80 ms matches the primary
/// status spinner and avoids the visibly stepped motion of the old 125 ms
/// cadence without redrawing faster than the glyph can change.
pub const STRIP_SPINNER_FRAME_MS: u64 = 80;
pub const STRIP_SPINNER_FPS: f32 = 1000.0 / STRIP_SPINNER_FRAME_MS as f32;

/// Frames for the inline status spinner used by active agents on the strip.
pub const STRIP_SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// A glyph summarizing a member's lifecycle status. Active members (running,
/// thinking, streaming) animate via the spinner frame; terminal states get a
/// fixed glyph. `spinner_frame` selects the spinner cell for active members.
pub fn status_glyph(status: &str, spinner_frame: usize) -> &'static str {
    match status {
        "running" | "streaming" | "thinking" => {
            STRIP_SPINNER_FRAMES[spinner_frame % STRIP_SPINNER_FRAMES.len()]
        }
        "completed" | "done" => "✓",
        "ready" => "•",
        "waiting" => "◷",
        "blocked" | "waiting_network" => "⏸",
        "failed" | "crashed" => "✗",
        "stopped" => "◼",
        "spawned" => "·",
        _ => "•",
    }
}

/// Calm lifecycle marker for transcript cards.
///
/// Transcript content should remain stable while users read or scroll it. The
/// dedicated swarm strip retains animated status glyphs for live motion.
pub(super) fn card_status_glyph(status: &str) -> &'static str {
    match status {
        "running" | "streaming" | "thinking" => "●",
        "completed" | "done" => "✓",
        "ready" => "•",
        "waiting" => "◷",
        "blocked" | "waiting_network" => "⏸",
        "failed" | "crashed" => "✗",
        "stopped" => "◼",
        "spawned" => "·",
        _ => "•",
    }
}

pub(super) fn card_status_label(status: &str) -> &'static str {
    match status {
        "running" | "streaming" | "thinking" => "Working",
        "completed" | "done" => "Completed",
        "ready" | "spawned" => "Ready",
        "waiting" => "Waiting",
        "blocked" | "waiting_network" => "Blocked",
        "failed" | "crashed" => "Failed",
        "stopped" => "Stopped",
        _ => "Working",
    }
}

pub(super) fn format_elapsed(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

pub(super) fn format_model(model: &str) -> String {
    let routed = model.rsplit([':', '/']).next().unwrap_or(model);
    let model = routed
        .strip_suffix("-sol")
        .or_else(|| routed.strip_suffix("-luna"))
        .unwrap_or(routed);
    if let Some(rest) = model.strip_prefix("gpt-") {
        format!("GPT-{rest}")
    } else {
        model.to_string()
    }
}

/// Combine provider display name and credential route into one metadata piece,
/// e.g. "OpenAI oauth". Returns `None` when both are blank.
pub(super) fn format_route(provider: Option<&str>, auth_method: Option<&str>) -> Option<String> {
    let provider = provider.map(str::trim).filter(|p| !p.is_empty());
    let auth_method = auth_method.map(str::trim).filter(|m| !m.is_empty());
    match (provider, auth_method) {
        (Some(provider), Some(method)) => Some(format!("{provider} {method}")),
        (Some(provider), None) => Some(provider.to_string()),
        (None, Some(method)) => Some(method.to_string()),
        (None, None) => None,
    }
}

/// Sort rank for stable placement: coordinator first, then everything else.
fn role_rank(role: Option<&str>) -> u8 {
    match role {
        Some("coordinator") => 0,
        _ => 2,
    }
}

/// Sort rank for lifecycle status within a role bucket: still-working agents
/// first, then agents needing attention, then idle ones, then finished ones.
/// This keeps active agents visible on the strip instead of letting them
/// collapse into the "+N" overflow behind completed agents.
pub(super) fn status_rank(status: &str) -> u8 {
    match status {
        s if is_active_status(s) => 0,
        "waiting" => 0,
        "blocked" | "waiting_network" | "failed" | "crashed" => 1,
        "completed" | "done" | "stopped" => 3,
        // ready/spawned/unknown: idle but not finished.
        _ => 2,
    }
}

/// A renderer-agnostic view of one swarm member, ready for layout.
///
/// Callers are responsible for building the `body` lines (e.g. choosing live
/// output tail vs. status detail); everything else about how the tile looks is
/// handled here.
#[derive(Clone, Debug)]
pub struct GalleryMember {
    /// Display title (friendly name or short id).
    pub label: String,
    /// Optional session icon (emoji) shown in place of the name on the
    /// vertical strip, e.g. "🦊" for a session named "fox".
    pub icon: Option<String>,
    /// Lifecycle status string (drives the badge text and accent color).
    pub status: String,
    /// Short label of the task this member was spawned/assigned for. Shown
    /// dimmed next to the name on the strip so the line answers "who is doing
    /// what", not just "who exists".
    pub task: Option<String>,
    /// Swarm role, if any (drives the title glyph and sort order).
    pub role: Option<String>,
    /// Pre-rendered body lines shown inside the tile.
    pub body: Vec<String>,
    /// Stable tiebreaker for sorting members with equal role rank (e.g. id).
    pub sort_key: String,
    /// Optional todo progress as (completed, total) for the agent's plan/todos.
    /// Rendered as "C/T" next to the agent on the strip when present.
    pub todo: Option<(u32, u32)>,
    /// Compact todo entries (content, status) for the focused detail view.
    /// Status is one of "pending", "in_progress", "completed".
    pub todo_items: Vec<GalleryTodo>,
    /// Provider model currently running this member, when known.
    pub model: Option<String>,
    /// Provider display name and credential route used by this member.
    pub provider: Option<String>,
    pub auth_method: Option<String>,
    /// Reasoning effort selected for this member.
    pub effort: Option<String>,
    /// Seconds since this member was spawned.
    pub elapsed_secs: Option<u64>,
    /// Tokens currently in the member's context window.
    pub context_tokens: Option<u64>,
    /// Context window size for the member's model.
    pub context_limit: Option<u64>,
    /// Cumulative output tokens produced by the member.
    pub output_tokens: Option<u64>,
}

/// One compact todo entry shown in the focused swarm detail view.
#[derive(Clone, Debug)]
pub struct GalleryTodo {
    pub content: String,
    /// "pending", "in_progress", or "completed".
    pub status: String,
    /// Up to three recent tool calls made while this item was active.
    pub tool_intents: Vec<GalleryToolIntent>,
}

#[derive(Clone, Debug)]
pub struct GalleryToolIntent {
    pub tool_name: String,
    pub intent: String,
    /// "running", "completed", or "error".
    pub status: String,
    /// Optional live progress as (current, total, unit).
    pub progress: Option<(u64, u64, Option<String>)>,
}

/// A key/label pair for the swarm strip hint line.
pub struct SwarmStripHint {
    /// The key chord to show, e.g. "alt+n" or "j/k".
    pub key: String,
    /// What it does, e.g. "select".
    pub label: String,
}

/// Indices of `members` in display order: coordinator first, then worktree
/// manager, then everything else. Within a role bucket, still-working agents
/// sort before blocked/failed ones, which sort before idle and then finished
/// ones, so active agents never hide behind completed ones in the "+N"
/// overflow. Remaining ties break by `sort_key` (stable for full ties). This
/// is the single source of truth for how the gallery, panel, and strip order
/// members; callers that need to map a displayed row back to an input member
/// (e.g. pop-out selection) must use this rather than re-implementing the
/// sort.
pub fn display_order(members: &[GalleryMember]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..members.len()).collect();
    idx.sort_by(|&a, &b| {
        let (a, b) = (&members[a], &members[b]);
        role_rank(a.role.as_deref())
            .cmp(&role_rank(b.role.as_deref()))
            .then_with(|| status_rank(&a.status).cmp(&status_rank(&b.status)))
            .then_with(|| a.sort_key.cmp(&b.sort_key))
    });
    idx
}

/// References to `members` in [`display_order`], for rendering.
pub(super) fn sort_members_for_display(members: &[GalleryMember]) -> Vec<&GalleryMember> {
    display_order(members)
        .into_iter()
        .map(|i| &members[i])
        .collect()
}

pub(super) const CHIP_TASK_MIN_W: usize = 6;
