// Purpose: Describe client update, rebuild and reload progress notifications.
// Invariants: Session-scoped maintenance statuses carry their session ID and every in-session status except NoUpdate names its action.
// Outbound module/file tree:
// crates/jcode-base/src/bus/payloads/maintenance.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/bus/payloads/maintenance.rs
// └── crates/jcode-base/src/bus/payloads.rs
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub enum UpdateStatus {
    Checking,
    Available {
        current: String,
        latest: String,
    },
    Downloading {
        version: String,
        /// Bytes downloaded so far (0 before the transfer starts).
        downloaded: u64,
        /// Total asset size when known, for progress-bar rendering.
        total: Option<u64>,
    },
    Installing {
        version: String,
    },
    Installed {
        version: String,
    },
    UpToDate,
    /// Automatic checks are not applicable, e.g. a local untracked checkout.
    Skipped {
        reason: String,
    },
    Error(String),
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClientMaintenanceAction {
    Update,
    Rebuild,
}

impl ClientMaintenanceAction {
    pub fn noun(&self) -> &'static str {
        match self {
            Self::Update => "update",
            Self::Rebuild => "rebuild",
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Update => "Update",
            Self::Rebuild => "Rebuild",
        }
    }
}

#[derive(Clone, Debug)]
pub enum SessionUpdateStatus {
    Status {
        session_id: String,
        action: ClientMaintenanceAction,
        message: String,
    },
    NoUpdate {
        session_id: String,
        current: String,
    },
    ReadyToReload {
        session_id: String,
        action: ClientMaintenanceAction,
        version: String,
    },
    Error {
        session_id: String,
        action: ClientMaintenanceAction,
        message: String,
    },
}
