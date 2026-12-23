// Purpose: Freeze the elapsed time for the title before the visible turn is cleared.
// Invariants: Keep the visible duration in single-precision seconds and discard invalid samples.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/terminal_title/work.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/turn_timing.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/terminal_title/work.rs
// └── crates/jcode-tui/src/tui/app/terminal_title.rs
use super::super::App;
use super::Duration;

impl App {
    pub(in crate::tui::app) fn remember_terminal_title_work(&self) {
        if let Some(secs) = self
            .visible_turn_elapsed()
            .map(|elapsed| elapsed.as_secs_f32())
            .filter(|secs| secs.is_finite() && *secs >= 0.0)
        {
            let mut state = self.terminal_title.borrow_mut();
            state.last_work = Some(Duration::from_secs_f32(secs));
            state.last_refresh = None;
        }
    }
}
