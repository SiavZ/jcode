// Purpose: Validate resume rows, backfill missing metadata and choose prewarmed, durable or handoff sessions.
// Invariants: Recheck fingerprints around reads and allow a handoff fallback only when the durable snapshot is missing.
// Outbound module/file tree:
// crates/jcode-base/src/session/resume_cache.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/recent_session_index.rs
// ├── crates/jcode-base/src/recent_session_index/fingerprint.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/prewarm.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/reload_handoff.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/resume_cache.rs
// ├── crates/jcode-base/src/recent_session_index/backfill.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/crash/batch_crash_tests/resume.rs
// ├── crates/jcode-base/src/session/lookup.rs
// ├── crates/jcode-base/src/session/prewarm.rs
// └── crates/jcode-base/src/session/reload_handoff.rs
//! Fingerprint-validated resume lookups backed by the shared SQLite index.
//! Session persistence populates the index before the first title lookup.
//! Older/unindexed snapshots are backfilled on demand or by the daemon worker.
use super::Session;
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::recent_session_index::fingerprint::{Entry, SessionFingerprint};

pub(super) struct Cache {
    entries: HashMap<String, Entry>,
    seen: HashSet<String>,
    writable: bool,
}

impl Cache {
    pub fn load() -> Self {
        let (entries, writable) = match crate::recent_session_index::resume_entries() {
            Ok(entries) => (entries, true),
            Err(error) => {
                crate::logging::debug(&format!(
                    "Resume index unavailable, falling back to snapshots: {error}"
                ));
                (HashMap::new(), false)
            }
        };
        Self {
            entries,
            seen: HashSet::new(),
            writable,
        }
    }

    pub fn get(&mut self, id: &str, path: &Path) -> Option<&Entry> {
        self.seen.insert(id.to_string());
        let before = SessionFingerprint::read(path)?;
        let valid = self
            .entries
            .get(id)
            .is_some_and(|entry| entry.fingerprint == before);
        if !valid {
            self.entries.remove(id);
            let session = match Session::load_startup_stub(id).or_else(|_| Session::load(id)) {
                Ok(session) => session,
                Err(error) => {
                    crate::logging::debug(&format!("Cannot read resume session {id}: {error}"));
                    return None;
                }
            };
            // Never associate older metadata with a concurrently written file.
            if SessionFingerprint::read(path).as_ref() != Some(&before) {
                return None;
            }
            // Index errors must not stop a valid session from being resumed.
            // Supply the fingerprint captured around the read, not a later stat.
            if self.writable
                && let Err(error) =
                    crate::recent_session_index::backfill_resume_session(&session, &before)
            {
                crate::logging::debug(&format!("Resume index backfill disabled: {error}"));
                self.writable = false;
            }
            self.entries.insert(
                id.to_string(),
                Entry {
                    fingerprint: before,
                    title: session.display_title().map(str::to_owned),
                    short_name: session.short_name,
                    updated_at: session.updated_at,
                },
            );
        }
        self.entries.get(id)
    }

    pub fn finish(self) {
        if !self.writable {
            return;
        }
        let missing: Vec<_> = self
            .entries
            .keys()
            .filter(|id| !self.seen.contains(*id))
            .map(String::as_str)
            .collect();
        if let Err(error) = crate::recent_session_index::invalidate_resume_entries(&missing) {
            crate::logging::debug(&format!(
                "Cannot invalidate missing resume entries: {error}"
            ));
        }
    }
}

/// Run off the startup critical path. A lookup that races the backfill still
/// scans unindexed files itself, so a partial index cannot hide older matches.
pub(crate) fn backfill() -> anyhow::Result<()> {
    let directory = crate::storage::jcode_dir()?.join("sessions");
    if !directory.is_dir() {
        return Ok(());
    }
    let mut cache = Cache::load();
    anyhow::ensure!(cache.writable, "session metadata index is unavailable");
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        if let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) {
            cache.get(id, &path);
        }
    }
    cache.finish();
    Ok(())
}

impl Session {
    /// Like [`Self::load`], but uses the copy parsed in the background at
    /// server startup when it still matches disk (see `session::prewarm`).
    /// Only for resume, which consumes the copy exactly once.
    pub fn load_for_resume(session_id: &str) -> Result<Self> {
        if let Some(mut session) = super::prewarm::take(session_id) {
            session.refresh_agent_model_overrides()?;
            crate::logging::info(&format!(
                "[TIMING] session_load: session={session_id}, source=prewarm, messages={}",
                session.messages.len()
            ));
            return Ok(session);
        }
        match Self::load_for_execution(session_id) {
            Ok(session) => Ok(session),
            Err(error) if !super::session_exists(session_id) => {
                if let Some(session) = super::reload_handoff::load_reload_handoff(session_id)? {
                    crate::logging::info(&format!(
                        "[TIMING] session_load: session={session_id}, source=reload_handoff, messages={}",
                        session.messages.len()
                    ));
                    return Ok(session);
                }
                Err(error)
            }
            Err(error) => Err(error),
        }
    }
}
