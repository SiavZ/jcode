// Purpose: Restore full, metadata-only and remote sessions from snapshots and recoverable journal entries.
// Invariants: Deduplicate interrupted checkpoints, salvage valid entries after corruption and retain authoritative snapshot errors.
// Outbound module/file tree:
// crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/journal.rs
// ├── crates/jcode-base/src/session/load_telemetry.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session/persistence/load/replay.rs
// ├── crates/jcode-base/src/session/profile.rs
// ├── crates/jcode-base/src/session/provider_cache.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/reload_handoff.rs
// ├── crates/jcode-base/src/session/remote_startup_snapshot.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-app-core/src/server/comm_await/status.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_inherited_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/selection.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/visible.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests/access.rs
// ├── crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile_tests.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_tests/notifications.rs
// ├── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
// ├── crates/jcode-base/src/recent_session_index/resume_tests.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/clone_policy_tests.rs
// ├── crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/session/crash/batch_crash_tests/resume.rs
// ├── crates/jcode-base/src/session/crash/scan.rs
// ├── crates/jcode-base/src/session/lookup.rs
// ├── crates/jcode-base/src/session/metadata_tests.rs
// ├── crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session/prewarm.rs
// ├── crates/jcode-base/src/session/reload_handoff.rs
// ├── crates/jcode-base/src/session/resume_cache.rs
// ├── crates/jcode-base/src/session_tests/cases.rs
// ├── crates/jcode-base/src/session_tests/cases/images.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_compaction.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_recovery.rs
// ├── crates/jcode-base/src/session_tests/cases/metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/snapshots.rs
// ├── crates/jcode-base/src/session_tests/cases/startup.rs
// ├── crates/jcode-base/src/session_tests/compaction_elision.rs
// ├── crates/jcode-base/src/session_tests/shared_compaction.rs
// ├── crates/jcode-base/src/session_tests/tool_image_decay.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_panel.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview.rs
// └── crates/jcode-tui/src/tui/session_picker/preview_load.rs
mod replay;
use super::*;
use crate::session::{
    RemoteStartupSessionSnapshot, SessionStartupStub, journal::SessionJournalEntry,
};
use replay::replay_journal_lines;

/// Makes journal replay idempotent with respect to the snapshot it is applied on.
///
/// A checkpoint writes the full snapshot and then deletes the journal. If the
/// process dies between those two steps (SIGTERM during a container stop, for
/// example), the next load replays a journal whose entries are already in the
/// snapshot. Blindly extending would duplicate every journaled message, and a
/// duplicated `tool_use`/`tool_result` run makes Anthropic reject every later
/// request (#1632). Message ids are unique per session, so an entry whose
/// messages are all already present is stale and is skipped entirely
/// (including its metadata and side vectors, which the snapshot already holds).
struct JournalReplayDedupe {
    seen_message_ids: std::collections::HashSet<String>,
    snapshot_updated_at: chrono::DateTime<Utc>,
    /// Entries folded into the snapshot can only form a prefix of the
    /// journal: once one entry is genuinely new, every later one is too.
    in_stale_prefix: bool,
    stale_entries: usize,
    dropped_messages: usize,
}

impl JournalReplayDedupe {
    fn new(session: &Session) -> Self {
        Self {
            seen_message_ids: session.messages.iter().map(|m| m.id.clone()).collect(),
            snapshot_updated_at: session.updated_at,
            in_stale_prefix: true,
            stale_entries: 0,
            dropped_messages: 0,
        }
    }

    /// Returns `None` when the entry is already contained in the snapshot,
    /// otherwise the entry with any already-present messages removed.
    fn filter(&mut self, mut entry: SessionJournalEntry) -> Option<SessionJournalEntry> {
        let stale = self.in_stale_prefix
            && if entry.append_messages.is_empty() {
                // Without messages there is no id to compare. Snapshots stamp
                // `updated_at` at write time, so an entry written no later than the
                // snapshot was folded into it.
                entry.meta.updated_at <= self.snapshot_updated_at
            } else {
                entry
                    .append_messages
                    .iter()
                    .all(|m| self.seen_message_ids.contains(&m.id))
            };
        if stale {
            self.stale_entries += 1;
            self.dropped_messages += entry.append_messages.len();
            return None;
        }
        self.in_stale_prefix = false;
        let before = entry.append_messages.len();
        entry
            .append_messages
            .retain(|m| self.seen_message_ids.insert(m.id.clone()));
        self.dropped_messages += before - entry.append_messages.len();
        Some(entry)
    }

    fn found_duplicates(&self) -> bool {
        self.stale_entries > 0 || self.dropped_messages > 0
    }
}

/// Remove messages whose id already appeared earlier in the transcript,
/// keeping the first copy. Repairs snapshots that were already written with a
/// duplicated journal replay before replay became idempotent (#1632).
fn dedupe_messages_by_id(messages: &mut Vec<crate::session::StoredMessage>) -> usize {
    let mut seen = std::collections::HashSet::with_capacity(messages.len());
    let before = messages.len();
    messages.retain(|m| seen.insert(m.id.clone()));
    before - messages.len()
}

impl Session {
    fn apply_journal_entry(&mut self, entry: SessionJournalEntry) {
        self.apply_journal_meta(entry.meta);
        self.messages.extend(entry.append_messages);
        self.env_snapshots.extend(entry.append_env_snapshots);
        self.memory_injections
            .extend(entry.append_memory_injections);
        self.replay_events.extend(entry.append_replay_events);
        self.mark_memory_profile_dirty();
    }

    /// After replaying a journal that contained unparseable lines, force the
    /// next `save()` to checkpoint a full snapshot (which deletes the corrupt
    /// journal) so the salvaged in-memory state becomes durable and the bad
    /// lines can never be replayed again. A best-effort copy of the corrupt
    /// journal is kept next to it for forensics.
    fn schedule_checkpoint_after_corrupt_journal(&mut self, journal_path: &Path) {
        self.mark_messages_full_dirty();
        let backup_path = journal_path.with_extension("corrupt.jsonl");
        if let Err(err) = std::fs::copy(journal_path, &backup_path) {
            crate::logging::warn(&format!(
                "Failed to back up corrupt session journal {} to {}: {}",
                journal_path.display(),
                backup_path.display(),
                err
            ));
        }
        crate::logging::warn(&format!(
            "Session {} journal {} contained corrupt lines; next save will checkpoint a full snapshot (backup at {})",
            self.id,
            journal_path.display(),
            backup_path.display()
        ));
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        finish_pending_rewind(path)?;
        Self::read_snapshot(path, false)
    }

    /// Execution must never switch identities by healing a broken snapshot
    /// from a backup or ignoring a damaged suffix of route changes.
    pub fn load_for_execution(id: &str) -> Result<Self> {
        let path = session_path(id)?;
        // A read-only filesystem may still permit attachment and inspection
        // while a queued delivery waits for writes to work again. Take the
        // same lock, but never finish a mutation through a read descriptor.
        let _lock = match Self::open_persistence_lock(id) {
            Ok(lock) => {
                finish_pending_rewind_unlocked(&path)?;
                lock
            }
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) =>
            {
                let lock = std::fs::File::open(
                    storage::jcode_dir()?
                        .join("session_write_locks")
                        .join(format!("{id}.lock")),
                )?;
                lock.lock_shared()?;
                anyhow::ensure!(
                    !rewind_pending_path(&path).try_exists()?,
                    "Session rewind in progress"
                );
                lock
            }
            Err(error) => return Err(SessionSaveError::wrap(error)),
        };
        let session = Self::read_snapshot(&path, true)?;
        anyhow::ensure!(session.id == id, "saved session identity mismatch");
        Ok(session)
    }

    fn read_snapshot(path: &Path, strict: bool) -> Result<Self> {
        let load_start = Instant::now();
        let snapshot_bytes = file_len_or_zero(path);
        let snapshot_start = Instant::now();
        let mut session: Session = if strict {
            serde_json::from_slice(&std::fs::read(path)?)?
        } else {
            storage::read_json(path)?
        };
        let snapshot_ms = snapshot_start.elapsed().as_millis();
        let snapshot_duplicates = dedupe_messages_by_id(&mut session.messages);
        let journal_path = session_journal_path_from_snapshot(path);
        let journal_bytes = file_len_or_zero(&journal_path);
        let journal_start = Instant::now();
        let mut dedupe = JournalReplayDedupe::new(&session);
        let replay_stats = replay_journal_lines(&journal_path, |entry| {
            if let Some(entry) = dedupe.filter(entry) {
                session.apply_journal_entry(entry);
            }
        })?;
        anyhow::ensure!(
            !strict || (!replay_stats.is_corrupt() && snapshot_duplicates == 0),
            "Cannot verify saved session history"
        );
        let journal_entries = replay_stats.entries;
        let journal_ms = journal_start.elapsed().as_millis();
        let finalize_start = Instant::now();
        session.refresh_agent_model_overrides()?;
        session.backfill_prompt_title();
        session.reset_persist_state(path.exists());
        if strict {
            session.fence_execution_copy();
        }
        session.reset_provider_messages_cache();
        session.mark_memory_profile_dirty();
        // Sessions written before tool screenshots were bounded (#1680) can
        // hold hundreds of MB of old inline images. Decay them now so the next
        // save rewrites a compact snapshot.
        let decayed_tool_images = session.decay_old_tool_images();
        if decayed_tool_images > 0 {
            crate::logging::event_info(
                "SESSION_PERSISTENCE",
                vec![
                    ("phase", "tool_images_decayed_on_load".to_string()),
                    ("session_id", session.id.clone()),
                    ("images", decayed_tool_images.to_string()),
                ],
            );
        }
        if replay_stats.is_corrupt() {
            session.schedule_checkpoint_after_corrupt_journal(&journal_path);
        }
        if snapshot_duplicates > 0 || dedupe.found_duplicates() {
            // Rewrite a clean snapshot (and drop the stale journal) on the next
            // save so the repair is durable.
            session.mark_messages_full_dirty();
            crate::logging::event_warn(
                "SESSION_PERSISTENCE",
                vec![
                    ("phase", "duplicate_messages_repaired".to_string()),
                    ("session_id", session.id.clone()),
                    ("snapshot_duplicates", snapshot_duplicates.to_string()),
                    ("stale_journal_entries", dedupe.stale_entries.to_string()),
                    ("journal_duplicates", dedupe.dropped_messages.to_string()),
                ],
            );
        }
        let finalize_ms = finalize_start.elapsed().as_millis();
        // Bulk scans of a large sessions directory can drive tens of thousands
        // of loads through here. Logging each one floods the log and hides the
        // scan that caused it, so hand the sample to the burst detector and let
        // it decide between per-load detail and a single attributed summary.
        let load_elapsed = load_start.elapsed();
        if !crate::session::load_telemetry::note_load(load_elapsed, snapshot_bytes + journal_bytes)
            .should_log()
        {
            return Ok(session);
        }
        crate::logging::info(&format!(
            "[TIMING] session_load: session={}, snapshot={}ms, journal={}ms, finalize={}ms, snapshot_bytes={}, journal_bytes={}, journal_entries={}, messages={}, env_snapshots={}, replay_events={}, total={}ms",
            session.id,
            snapshot_ms,
            journal_ms,
            finalize_ms,
            snapshot_bytes,
            journal_bytes,
            journal_entries,
            session.messages.len(),
            session.env_snapshots.len(),
            session.replay_events.len(),
            load_elapsed.as_millis(),
        ));
        crate::logging::event_info(
            "SESSION_PERSISTENCE",
            vec![
                ("phase", "load_done".to_string()),
                ("session_id", session.id.clone()),
                ("path", path.display().to_string()),
                ("status", format!("{:?}", session.status)),
                ("messages", session.messages.len().to_string()),
                ("env_snapshots", session.env_snapshots.len().to_string()),
                ("replay_events", session.replay_events.len().to_string()),
                ("snapshot_bytes", snapshot_bytes.to_string()),
                ("journal_bytes", journal_bytes.to_string()),
                ("journal_entries", journal_entries.to_string()),
                ("snapshot_ms", snapshot_ms.to_string()),
                ("journal_ms", journal_ms.to_string()),
                ("finalize_ms", finalize_ms.to_string()),
                ("elapsed_ms", load_elapsed.as_millis().to_string()),
            ],
        );
        Ok(session)
    }

    /// Cloud departure already holds the short persistence lock.
    pub fn load_persistence_locked(id: &str, _lock: &std::fs::File) -> Result<Self> {
        let path = session_path(id)?;
        finish_pending_rewind_unlocked(&path)?;
        Self::read_snapshot(&path, false)
    }

    pub fn load(session_id: &str) -> Result<Self> {
        let path = session_path(session_id)?;
        let mut session = Self::load_from_path(&path)?;
        session.refresh_agent_model_overrides()?;
        Ok(session)
    }

    /// Load only the metadata needed for remote-client startup.
    ///
    /// This intentionally skips heavyweight transcript vectors so the remote
    /// client can paint quickly while the server performs the authoritative
    /// session restore + history bootstrap.
    pub fn load_startup_stub(session_id: &str) -> Result<Self> {
        let path = session_path(session_id)?;
        finish_pending_rewind(&path)?;
        let stub: SessionStartupStub = match storage::read_json(&path) {
            Ok(stub) => stub,
            Err(error) => {
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|err| err.kind() == std::io::ErrorKind::NotFound)
                    && let Some(session) =
                        crate::session::reload_handoff::load_reload_handoff_startup_stub(
                            session_id,
                        )?
                {
                    return Ok(session);
                }
                return Err(error);
            }
        };
        let mut session = Self::session_from_startup_stub(stub);
        // Metadata changes on large sessions are journaled instead of forcing
        // a full snapshot rewrite, so the journal holds the latest metadata.
        #[derive(serde::Deserialize)]
        struct MetaOnly {
            meta: crate::session::journal::SessionJournalMeta,
        }
        replay_journal_lines(
            &session_journal_path_from_snapshot(&path),
            |entry: MetaOnly| {
                session.apply_journal_meta(entry.meta);
            },
        )?;
        session.reset_persist_state(true);
        session.refresh_agent_model_overrides()?;
        Ok(session)
    }

    pub fn load_for_remote_startup(session_id: &str) -> Result<Self> {
        let path = session_path(session_id)?;
        finish_pending_rewind(&path)?;
        let load_start = Instant::now();
        let snapshot_bytes = file_len_or_zero(&path);
        let snapshot_start = Instant::now();
        let snapshot: RemoteStartupSessionSnapshot = storage::read_json(&path)?;
        let snapshot_ms = snapshot_start.elapsed().as_millis();
        let mut session = Self::session_from_remote_startup_snapshot(snapshot);
        dedupe_messages_by_id(&mut session.messages);
        session.refresh_agent_model_overrides()?;
        let journal_path = session_journal_path_from_snapshot(&path);
        let journal_bytes = file_len_or_zero(&journal_path);
        let journal_start = Instant::now();
        let mut journal_entries = 0usize;
        let mut dedupe = JournalReplayDedupe::new(&session);
        replay_journal_lines(&journal_path, |entry| {
            journal_entries += 1;
            let Some(entry) = dedupe.filter(entry) else {
                return;
            };
            session.apply_journal_meta(entry.meta);
            session.messages.extend(entry.append_messages);
            session.replay_events.extend(entry.append_replay_events);
        })?;
        let journal_ms = journal_start.elapsed().as_millis();
        let finalize_start = Instant::now();
        session.refresh_agent_model_overrides()?;
        session.backfill_prompt_title();
        session.reset_persist_state(path.exists());
        session.reset_provider_messages_cache();
        session.mark_memory_profile_dirty();
        let finalize_ms = finalize_start.elapsed().as_millis();
        crate::logging::info(&format!(
            "[TIMING] remote_startup_load: session={}, snapshot={}ms, journal={}ms, finalize={}ms, snapshot_bytes={}, journal_bytes={}, journal_entries={}, messages={}, total={}ms",
            session.id,
            snapshot_ms,
            journal_ms,
            finalize_ms,
            snapshot_bytes,
            journal_bytes,
            journal_entries,
            session.messages.len(),
            load_start.elapsed().as_millis(),
        ));
        crate::logging::event_info(
            "SESSION_PERSISTENCE",
            vec![
                ("phase", "remote_startup_load_done".to_string()),
                ("session_id", session.id.clone()),
                ("path", path.display().to_string()),
                ("status", format!("{:?}", session.status)),
                ("messages", session.messages.len().to_string()),
                ("snapshot_bytes", snapshot_bytes.to_string()),
                ("journal_bytes", journal_bytes.to_string()),
                ("journal_entries", journal_entries.to_string()),
                ("snapshot_ms", snapshot_ms.to_string()),
                ("journal_ms", journal_ms.to_string()),
                ("finalize_ms", finalize_ms.to_string()),
                ("elapsed_ms", load_start.elapsed().as_millis().to_string()),
            ],
        );
        Ok(session)
    }
}
