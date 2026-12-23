// Purpose: Hold idle state, bound retained frame memory and format measured savings.
// Invariants: Reject empty or oversized frames and omit savings estimates without both measurements.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/tests.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/wake.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/tests.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/wake.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// └── crates/jcode-tui/src/tui/app/window_fields.rs
//! Conservative TUI hibernation: retain source data, release derived data.
//!
//! Remote GetHistory is not a lossless UI snapshot: it replaces the transcript
//! and cannot restore local-only messages, expanded regions or a reading anchor.
//! Keep those authoritative values (including drafts and attachments) untouched.
//! A bounded copy of the last terminal frame lets us drop expensive prepared
//! transcripts and decoded images without rebuilding them on every idle tick.

use super::*;
use ratatui::buffer::Buffer;

// Terminal cells can contain image-protocol strings, not just graphemes. Bound
// both the cell storage and the variable-length symbols before cloning a frame.
const MAX_FROZEN_CELLS: usize = 128 * 1024;
const MAX_FROZEN_SYMBOL_BYTES: usize = 8 * 1024 * 1024;

pub(super) struct IdleHibernation {
    last_busy: Instant,
    pending: bool,
    pub(super) frame: Option<Buffer>,
    pub(super) notice: String,
    rss_before: Option<u64>,
    rss_after: Option<u64>,
    measure_after_frame: bool,
    notice_dirty: bool,
    /// Transcript mode released the transcript; it must be refetched on wake.
    transcript_dropped: bool,
    pub(super) history_reload_needed: bool,
    wake_count: u64,
    hibernation_count: u64,
    last_wake_reason: Option<String>,
}

impl Default for IdleHibernation {
    fn default() -> Self {
        Self {
            last_busy: Instant::now(),
            pending: false,
            frame: None,
            notice: String::new(),
            rss_before: None,
            rss_after: None,
            measure_after_frame: false,
            notice_dirty: false,
            transcript_dropped: false,
            history_reload_needed: false,
            wake_count: 0,
            hibernation_count: 0,
            last_wake_reason: None,
        }
    }
}

mod lifecycle;
mod wake;

fn frame_can_be_frozen(frame: &Buffer) -> bool {
    !frame.content.is_empty()
        && frame.content.len() <= MAX_FROZEN_CELLS
        && frame
            .content
            .iter()
            .try_fold(0usize, |bytes, cell| bytes.checked_add(cell.symbol().len()))
            .is_some_and(|bytes| bytes <= MAX_FROZEN_SYMBOL_BYTES)
}

/// Memory owned by this process alone. RSS also counts the executable and
/// shared libraries, which every jcode client maps once and shares, so RSS
/// changes overstate (and hide) what hibernation actually frees.
fn private_memory_bytes() -> Option<u64> {
    let snapshot = crate::process_memory::snapshot();
    snapshot
        .os
        .as_ref()
        .and_then(|os| os.pss_anon_bytes)
        .or(snapshot.rss_bytes)
}

fn hibernation_notice(before: Option<u64>, after: Option<u64>) -> String {
    match (before, after) {
        (Some(before), Some(after)) => {
            let change = if before > after {
                format!("-{:.1} MiB", (before - after) as f64 / 1_048_576.0)
            } else if after > before {
                format!("+{:.1} MiB", (after - before) as f64 / 1_048_576.0)
            } else {
                "unchanged".to_string()
            };
            format!(
                "💤 Hibernated · private mem {change} ({:.0} MiB) · type to resume",
                after as f64 / 1_048_576.0,
            )
        }
        _ => "💤 Hibernated · type to resume".to_string(),
    }
}

#[cfg(test)]
mod tests;
