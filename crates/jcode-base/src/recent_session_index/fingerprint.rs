// Purpose: Capture the snapshot and optional journal stamps carried in resume index entries.
// Invariants: A missing journal is valid. Missing snapshots or unreadable metadata cannot produce a trusted fingerprint.
// Outbound module/file tree:
// crates/jcode-base/src/recent_session_index/fingerprint.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/recent_session_index/fingerprint.rs
// ├── crates/jcode-base/src/recent_session_index.rs
// ├── crates/jcode-base/src/recent_session_index/resume_tests.rs
// └── crates/jcode-base/src/session/resume_cache.rs
use std::path::Path;
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FileFingerprint {
    len: u64,
    modified: SystemTime,
}

fn fingerprint(path: &Path) -> std::io::Result<Option<FileFingerprint>> {
    match std::fs::metadata(path) {
        Ok(meta) => Ok(Some(FileFingerprint {
            len: meta.len(),
            modified: meta.modified()?,
        })),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SessionFingerprint {
    snapshot: FileFingerprint,
    journal: Option<FileFingerprint>,
}

impl SessionFingerprint {
    pub(crate) fn read(path: &Path) -> Option<Self> {
        let read = || -> std::io::Result<Option<Self>> {
            let Some(snapshot) = fingerprint(path)? else {
                return Ok(None);
            };
            Ok(Some(Self {
                snapshot,
                journal: fingerprint(&crate::session::session_journal_path_from_snapshot(path))?,
            }))
        };
        match read() {
            Ok(fingerprint) => fingerprint,
            Err(error) => {
                crate::logging::debug(&format!(
                    "Cannot fingerprint resume snapshot {}: {error}",
                    path.display()
                ));
                None
            }
        }
    }
}

pub(crate) struct Entry {
    pub fingerprint: SessionFingerprint,
    pub short_name: Option<String>,
    pub title: Option<String>,
    pub updated_at: DateTime<Utc>,
}
