// Purpose: Define the persisted hotkey usage counters that App stores as a field.
// Invariants: Serde defaults keep older usage files readable; reading and writing the file stay in hotkey_feedback.rs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/hotkey_feedback/usage.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Per-action persisted usage counters.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(in crate::tui::app) struct UsageStat {
    #[serde(default)]
    pub(super) uses: u32,
    #[serde(default)]
    pub(super) last_used_unix: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(in crate::tui::app) struct HotkeyUsageState {
    #[serde(default)]
    pub(super) version: u8,
    #[serde(default)]
    pub(super) actions: HashMap<String, UsageStat>,
}
