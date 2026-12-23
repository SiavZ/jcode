// Purpose: Track the start and current stage of the non-destructive update preview.
// Invariants: Use a monotonic clock and advance only through the preview driver.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/update_sim.rs
// ├── crates/jcode-tui/src/tui/app/update_sim/playback.rs
// ├── crates/jcode-tui/src/tui/app/update_sim/progress.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/update_sim.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_dev.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/update_sim/playback.rs
// └── crates/jcode-tui/src/tui/app/update_sim/progress.rs
//! Non-destructive, time-based preview of receiving and installing an update.

use std::time::Instant;

pub(super) struct UpdateSimulator {
    started_at: Instant,
    stage: u8,
}

mod playback;
mod progress;
