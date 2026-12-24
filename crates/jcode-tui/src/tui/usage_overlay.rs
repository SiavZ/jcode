// Purpose: Expose the shared quota overlay model and action types through the TUI API.
// Invariants: Keep item, status, summary and action identities aligned with the overlay crate.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/usage_overlay.rs
// └── crates/jcode-tui-usage-overlay/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/usage_overlay.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// ├── crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// └── src/bin/tui_bench/tui_state.rs
pub use jcode_tui_usage_overlay::{
    OverlayAction, UsageOverlay, UsageOverlayItem, UsageOverlayStatus, UsageOverlaySummary,
};
