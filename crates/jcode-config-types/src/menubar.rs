// Purpose: Represent the session indicator switch in the menubar configuration section.
// Invariants: Default the indicator to enabled while retaining an explicit false value.
// Outbound module/file tree:
// crates/jcode-config-types/src/menubar.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-config-types/src/menubar.rs
// └── crates/jcode-config-types/src/lib.rs
//! `[menubar]` section of the config: the macOS menu bar session indicator.

use serde::{Deserialize, Serialize};

/// macOS menu bar session indicator configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct MenubarConfig {
    /// Show the jcode session count in the macOS menu bar. When false, jcode
    /// never starts the menu bar helper and a running helper exits on its next
    /// refresh. The `JCODE_NO_MENUBAR` environment variable also disables it.
    /// Default: true.
    pub enabled: bool,
}

impl Default for MenubarConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}
