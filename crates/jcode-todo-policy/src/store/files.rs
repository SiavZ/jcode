// Purpose: Map session state kinds to file paths, validate identifiers and read optional or defaulted JSON records.
// Invariants: Only missing files count as absent in strict reads. Report tolerant failures once without logging paths or content.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/store/files.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/store/files.rs
// ├── crates/jcode-todo-policy/src/await_dependency.rs
// ├── crates/jcode-todo-policy/src/lane_dependency_tests.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-todo-policy/src/store/cancellation.rs
// └── crates/jcode-todo-policy/src/store/tests.rs
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoFile {
    Todos,
    Goals,
    Plan,
    GateObservations,
    ReviewState,
    /// Swarm lane links: which coordinator lane this worker session owns, or
    /// which workers own this coordinator's lanes.
    LaneLinks,
}

impl TodoFile {
    fn suffix(self) -> &'static str {
        match self {
            Self::Todos => "",
            Self::Goals => "-goals",
            Self::Plan => "-plan",
            Self::GateObservations => "-gate-observations",
            Self::ReviewState => "-review-state",
            Self::LaneLinks => "-lane-links",
        }
    }
}

/// Whether `session_id` is safe to interpolate into a path.
pub fn is_safe_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= 128
        && session_id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

pub fn todo_file_path(home: &Path, session_id: &str, file: TodoFile) -> PathBuf {
    home.join("todos")
        .join(format!("{session_id}{}.json", file.suffix()))
}

pub(super) fn read_or_default<T: DeserializeOwned + Default>(path: &Path) -> T {
    match read_optional(path) {
        Ok(Some(value)) => value,
        Ok(None) => T::default(),
        Err(_) => {
            warn_state_read_failure();
            T::default()
        }
    }
}

pub(super) fn read_optional<T: DeserializeOwned>(path: &Path) -> std::io::Result<Option<T>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(std::io::Error::other)
}

pub(super) fn warn_state_read_failure() {
    // Snapshot APIs are deliberately tolerant. Report real failures once per
    // process, without paths, todo content, or serde error excerpts.
    static WARNING: std::sync::Once = std::sync::Once::new();
    WARNING.call_once(|| {
        jcode_logging::warn("todo state could not be read or decoded; using an empty snapshot")
    });
}
