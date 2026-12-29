// Purpose: Choose journal appends or checkpoints and publish successful saves to session consumers.
// Invariants: Check migration ownership under lock, preserve explicit rewind intent and avoid journaling unchanged compaction payloads.
// Outbound module/file tree:
// crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/recent_session_index.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/journal.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/message_helpers.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/reload_handoff.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/selection.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests/access.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/swarm/inline.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile_tests.rs
// ├── crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/mobile_sync_backoff_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/notifications.rs
// ├── crates/jcode-base/src/mobile_sync_tests/structured.rs
// ├── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
// ├── crates/jcode-base/src/recent_session_index/resume_tests.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/session/clone_policy_tests.rs
// ├── crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/session/crash/batch_crash_tests/resume.rs
// ├── crates/jcode-base/src/session/crash/scan.rs
// ├── crates/jcode-base/src/session/metadata_tests.rs
// ├── crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session/prewarm.rs
// ├── crates/jcode-base/src/session/reload_handoff.rs
// ├── crates/jcode-base/src/session/rewind.rs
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
// ├── crates/jcode-tui/src/tui/app/input/session_save.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/search.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
use super::*;
use crate::session::MAX_SESSION_JOURNAL_BYTES;
use crate::session::journal::{PersistVectorMode, SessionJournalEntry, metadata_requires_snapshot};

/// Snapshot files at or above this size journal metadata-only changes
/// instead of rewriting the whole transcript.
const METADATA_SNAPSHOT_MAX_BYTES: u64 = 1024 * 1024;

impl Session {
    /// Fails with a [`SessionSaveError`]. Success does not mean that something
    /// was written: see [`SaveOutcome`].
    pub fn save(&mut self) -> Result<()> {
        self.save_inner(false).map(drop)
    }

    /// Save for a caller that gives up another copy of a message once this one
    /// is written, so also when the session shows no message yet.
    pub fn save_delivery(&mut self) -> Result<SaveOutcome> {
        self.save_inner(true)
    }

    /// Bring what the last save wrote to the disk itself. A save leaves that to
    /// the system, and a power loss before then takes it back.
    pub fn sync_saved(&self) -> Result<()> {
        if self.externally_stored {
            return Ok(());
        }
        let snapshot = session_path(&self.id)?;
        let journal = session_journal_path_from_snapshot(&snapshot);
        crate::util::run_blocking_io(|| storage::sync_written(&[&snapshot, &journal]))
    }

    /// Persist the session even when it has no visible conversation message
    /// yet. Use this for sessions prepared by one process and attached to by
    /// another (for example visible swarm spawns), where caller-configured
    /// state such as model, provider, or effort must survive until attach.
    pub fn save_prepared(&mut self) -> Result<()> {
        self.save_inner(true).map(drop)
    }

    /// Explicit rewind is allowed to remove the first prompt, including leaving
    /// an empty transcript. Ordinary saves retain their accidental-wipe guard.
    pub(crate) fn save_rewind(&mut self) -> Result<()> {
        self.write_rewind(false)
    }

    /// Keep a close fenced in the existing rewind transaction until all
    /// continuation stores have accepted their part. A reader cannot finish it.
    pub fn begin_retirement(&mut self) -> Result<()> {
        self.retain_as_context();
        self.write_rewind(true)
    }

    fn write_rewind(&mut self, closing: bool) -> Result<()> {
        let _ownership = Self::lock_persistence(&self.id)?;
        let _save_guard = SAVES_IN_FLIGHT
            .read()
            .unwrap_or_else(|error| error.into_inner());
        let path = session_path(&self.id)?;
        let rewind_lock = rewind_persist_lock(&path);
        let _rewind_guard = rewind_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        finish_pending_rewind_unlocked(&path)?;
        anyhow::ensure!(
            !self.relay_storage_changed(),
            "Session changed before rewind"
        );
        anyhow::ensure!(
            !self.persist_state.transcript_stripped,
            "Cannot rewind a transcript-less remote session stub"
        );
        anyhow::ensure!(
            self.migration_lease_block().is_none(),
            "Session is owned by another machine"
        );
        self.updated_at = Utc::now();
        let journal_path = session_journal_path_from_snapshot(&path);
        self.guard_snapshot_shrink(&path, &journal_path);
        if closing {
            let pending = rewind_pending_path(&path);
            storage::write_json_secret(&pending, &("retire", &*self))?;
            return storage::sync_written(&[&pending]);
        }
        storage::write_json_secret(&rewind_pending_path(&path), self)?;
        storage::sync_written(&[&rewind_pending_path(&path)])?;
        finish_pending_rewind_unlocked(&path)?;
        self.reset_persist_state(true);
        self.after_successful_save();
        Ok(())
    }

    pub(crate) fn has_pending_rewind(&self) -> bool {
        Self::pending_rewind_exists(&self.id)
    }

    pub(crate) fn pending_rewind_exists(session_id: &str) -> bool {
        session_path(session_id).is_ok_and(|path| rewind_pending_path(&path).exists())
    }

    /// Every save waits on its session's locks and then on the filesystem.
    /// Agent turns call this from Tokio workers, so keep the scheduler free.
    pub(in crate::session) fn save_inner(&mut self, force: bool) -> Result<SaveOutcome> {
        if self.externally_stored {
            // Its owner, the gateway, keeps the transcript.
            return Ok(SaveOutcome::Written { warning: None });
        }
        crate::util::run_blocking_io(|| self.save_blocking(force)).map_err(SessionSaveError::wrap)
    }

    fn save_blocking(&mut self, force: bool) -> Result<SaveOutcome> {
        let _ownership = Self::lock_persistence(&self.id)?;
        // Shutdown waits for this guard so it cannot exit mid-checkpoint.
        let pre_start = Instant::now();
        let _save_guard = SAVES_IN_FLIGHT
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let path = session_path(&self.id)?;
        let rewind_lock = rewind_persist_lock(&path);
        let _rewind_guard = rewind_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        finish_pending_rewind_unlocked(&path)?;
        anyhow::ensure!(!self.relay_storage_changed(), "Session changed before save");
        let guard_ms = pre_start.elapsed().as_millis();
        self.refresh_agent_model_overrides()?;
        let overrides_ms = pre_start.elapsed().as_millis() - guard_ms;
        // A session that migrated to another machine (or whose on-disk copy was
        // replaced by a newer returned transcript) must not be overwritten by
        // this stale in-memory copy.
        let lease = self.migration_lease_block();
        let pre_ms = pre_start.elapsed().as_millis();
        if pre_ms >= 50 {
            crate::logging::info(&format!(
                "[TIMING] session save preamble: session={}, guard={}ms, overrides={}ms, lease={}ms",
                self.id,
                guard_ms,
                overrides_ms,
                pre_ms - guard_ms - overrides_ms
            ));
        }
        if let Some(block) = lease {
            crate::logging::warn(&format!("Session {} not persisted: {}", self.id, block));
            return Ok(SaveOutcome::NotOwned(block));
        }
        self.updated_at = Utc::now();
        let journal_path = session_journal_path_from_snapshot(&path);

        // A newly opened panel contains only its hidden session-context message.
        // Do not turn that implementation detail into a transcript on disk. Once
        // the user (or a programmatic caller) adds a real conversation message,
        // the normal first snapshot includes all of the accumulated context.
        //
        // A caller-chosen `title` (review/judge sessions, menubar sessions) is
        // explicit state just like `custom_title`, so it must persist even
        // before the first visible message (#1144). Otherwise later lookups by
        // id find no file and silently treat the session as missing.
        // Parent linkage is also explicit state: an empty fork carries only a
        // hidden fork notice but must be loadable when its new client attaches.
        // An explicit system prompt, including an empty string, must likewise
        // survive attachment before the first visible message.
        // Canary (self-dev) and debug markers are likewise explicit: the
        // selfdev tool and debug-socket clients read them back from disk.
        if !force
            && !self.persist_state.snapshot_exists
            && !self
                .messages
                .iter()
                .any(crate::session::is_visible_conversation_message)
            && !self.saved
            && self.custom_title.is_none()
            && self.title.is_none()
            && self.parent_id.is_none()
            && self.system_prompt.is_none()
            && self.agent_profile.is_none()
            && self.tool_restriction.is_none()
            && self.tool_allowlist.is_none()
            && !self.is_canary
            && !self.is_debug
        {
            return Ok(SaveOutcome::NothingToKeep);
        }

        let start = std::time::Instant::now();
        let snapshot_bytes_before = file_len_or_zero(&path);
        let journal_bytes_before = file_len_or_zero(&journal_path);
        let current_meta = self.journal_meta();
        // Every journal entry carries the full metadata and replay (and the
        // startup stub) applies it, so a metadata change only needs a snapshot
        // to keep small files self-contained. For large transcripts the full
        // rewrite cost ~0.6s per resume of a 40MB session, so journal it.
        let metadata_needs_snapshot = snapshot_bytes_before < METADATA_SNAPSHOT_MAX_BYTES
            && self
                .persist_state
                .last_meta
                .as_ref()
                .is_some_and(|prev| metadata_requires_snapshot(prev, &current_meta));
        let vectors_need_snapshot = !self.persist_state.snapshot_exists
            || self.persist_state.messages_mode == PersistVectorMode::Full
            || self.persist_state.env_snapshots_mode == PersistVectorMode::Full
            || self.persist_state.memory_injections_mode == PersistVectorMode::Full
            || self.persist_state.replay_events_mode == PersistVectorMode::Full
            || self.messages.len() < self.persist_state.messages_len
            || self.env_snapshots.len() < self.persist_state.env_snapshots_len
            || self.memory_injections.len() < self.persist_state.memory_injections_len
            || self.replay_events.len() < self.persist_state.replay_events_len;

        let delta_messages = self
            .messages
            .len()
            .saturating_sub(self.persist_state.messages_len);
        let delta_env_snapshots = self
            .env_snapshots
            .len()
            .saturating_sub(self.persist_state.env_snapshots_len);
        let delta_memory_injections = self
            .memory_injections
            .len()
            .saturating_sub(self.persist_state.memory_injections_len);
        let delta_replay_events = self
            .replay_events
            .len()
            .saturating_sub(self.persist_state.replay_events_len);
        let (
            result,
            save_mode,
            entry_build_ms,
            append_ms,
            journal_stat_ms,
            checkpoint_ms,
            journal_bytes_after,
        ) = if metadata_needs_snapshot || vectors_need_snapshot {
            let checkpoint_start = Instant::now();
            let result = self.checkpoint_snapshot(&path, &journal_path);
            let checkpoint_ms = checkpoint_start.elapsed().as_millis();
            let journal_bytes_after = file_len_or_zero(&journal_path);
            (
                result.map(|()| None),
                "snapshot",
                0,
                0,
                0,
                checkpoint_ms,
                journal_bytes_after,
            )
        } else {
            let entry_build_start = Instant::now();
            let mut entry_meta = current_meta.clone();
            // A transcript-stripped stub never loaded the compaction state, so
            // its `None` means "unknown", not "cleared". Writing it would erase
            // the owner's summary on replay, and the next resume or split would
            // see the full uncompacted transcript and emergency-compact it.
            if self.persist_state.transcript_stripped
                || (entry_meta.compaction.is_some()
                    && self
                        .persist_state
                        .last_meta
                        .as_ref()
                        .is_some_and(|prev| prev.compaction == entry_meta.compaction))
            {
                entry_meta.compaction = None;
                entry_meta.compaction_unchanged = true;
            }
            let entry = SessionJournalEntry {
                meta: entry_meta,
                append_messages: self.messages[self.persist_state.messages_len..].to_vec(),
                append_env_snapshots: self.env_snapshots[self.persist_state.env_snapshots_len..]
                    .to_vec(),
                append_memory_injections: self.memory_injections
                    [self.persist_state.memory_injections_len..]
                    .to_vec(),
                append_replay_events: self.replay_events[self.persist_state.replay_events_len..]
                    .to_vec(),
            };
            let entry_build_ms = entry_build_start.elapsed().as_millis();
            let append_start = Instant::now();
            let append_result = storage::append_json_line_fast(&journal_path, &entry);
            let append_ms = append_start.elapsed().as_millis();
            match append_result {
                Ok(()) => {
                    self.reset_persist_state(true);
                    let journal_stat_start = Instant::now();
                    let journal_bytes_after = file_len_or_zero(&journal_path);
                    let journal_stat_ms = journal_stat_start.elapsed().as_millis();
                    if journal_bytes_after > MAX_SESSION_JOURNAL_BYTES {
                        let checkpoint_start = Instant::now();
                        // The journal holds everything: a snapshot that
                        // needs more room than is left can wait.
                        let folded = self.checkpoint_snapshot(&path, &journal_path);
                        let warning = folded.err().map(|error| {
                            // It may have trimmed what the journal still has.
                            self.reset_persist_state(true);
                            let warning = crate::util::format_error_chain(&error);
                            crate::logging::warn(&format!(
                                "Session {} is saved, but its journal stays unfolded: {warning}",
                                self.id
                            ));
                            warning
                        });
                        let checkpoint_ms = checkpoint_start.elapsed().as_millis();
                        let journal_bytes_after = file_len_or_zero(&journal_path);
                        (
                            Ok(warning),
                            "append+checkpoint",
                            entry_build_ms,
                            append_ms,
                            journal_stat_ms,
                            checkpoint_ms,
                            journal_bytes_after,
                        )
                    } else {
                        (
                            Ok(None),
                            "append",
                            entry_build_ms,
                            append_ms,
                            journal_stat_ms,
                            0,
                            journal_bytes_after,
                        )
                    }
                }
                Err(err) => {
                    crate::logging::warn(&format!(
                        "Session journal append failed for {} ({}); checkpointing full snapshot",
                        self.id, err
                    ));
                    let checkpoint_start = Instant::now();
                    let result = self.checkpoint_snapshot(&path, &journal_path);
                    let checkpoint_ms = checkpoint_start.elapsed().as_millis();
                    let journal_bytes_after = file_len_or_zero(&journal_path);
                    (
                        result.map(|()| None),
                        "append_failed_fallback_snapshot",
                        entry_build_ms,
                        append_ms,
                        0,
                        checkpoint_ms,
                        journal_bytes_after,
                    )
                }
            }
        };
        let elapsed = start.elapsed();
        let snapshot_bytes_after = file_len_or_zero(&path);
        let result_ok = result.is_ok();
        if elapsed.as_millis() > 50 {
            crate::logging::info(&format!(
                "Session save slow: total={:.0}ms mode={} metadata_snapshot={} vectors_snapshot={} entry_build={}ms append={}ms journal_stat={}ms checkpoint={}ms messages={} delta_messages={} delta_env_snapshots={} delta_memory_injections={} delta_replay_events={} snapshot_bytes_before={} journal_bytes_before={} journal_bytes_after={}",
                elapsed.as_secs_f64() * 1000.0,
                save_mode,
                metadata_needs_snapshot,
                vectors_need_snapshot,
                entry_build_ms,
                append_ms,
                journal_stat_ms,
                checkpoint_ms,
                self.messages.len(),
                delta_messages,
                delta_env_snapshots,
                delta_memory_injections,
                delta_replay_events,
                snapshot_bytes_before,
                journal_bytes_before,
                journal_bytes_after,
            ));
        }
        let mut fields = vec![
            ("phase", "save_done".to_string()),
            ("session_id", self.id.clone()),
            ("path", path.display().to_string()),
            ("status", format!("{:?}", self.status)),
            ("result", if result_ok { "ok" } else { "error" }.to_string()),
            ("save_mode", save_mode.to_string()),
            ("metadata_snapshot", metadata_needs_snapshot.to_string()),
            ("vectors_snapshot", vectors_need_snapshot.to_string()),
            ("messages", self.messages.len().to_string()),
            ("delta_messages", delta_messages.to_string()),
            ("delta_env_snapshots", delta_env_snapshots.to_string()),
            (
                "delta_memory_injections",
                delta_memory_injections.to_string(),
            ),
            ("delta_replay_events", delta_replay_events.to_string()),
            ("snapshot_bytes_before", snapshot_bytes_before.to_string()),
            ("snapshot_bytes_after", snapshot_bytes_after.to_string()),
            ("journal_bytes_before", journal_bytes_before.to_string()),
            ("journal_bytes_after", journal_bytes_after.to_string()),
            ("entry_build_ms", entry_build_ms.to_string()),
            ("append_ms", append_ms.to_string()),
            ("journal_stat_ms", journal_stat_ms.to_string()),
            ("checkpoint_ms", checkpoint_ms.to_string()),
            ("elapsed_ms", elapsed.as_millis().to_string()),
        ];
        if let Err(error) = &result {
            fields.push(("error", crate::util::format_error_chain(error)));
            crate::logging::event_warn("SESSION_PERSISTENCE", fields);
        } else {
            if self.persist_state.relay_version.is_some() {
                self.persist_state.relay_version = super::super::prewarm::fingerprint(&self.id);
            }
            self.after_successful_save();
            crate::logging::event_info("SESSION_PERSISTENCE", fields);
        }
        result.map(|warning| SaveOutcome::Written { warning })
    }

    fn after_successful_save(&self) {
        crate::session::reload_handoff::remove_reload_handoff(&self.id);
        crate::mobile_sync::notify_session_persisted(&self.id);
        if let Err(error) = crate::recent_session_index::upsert_session(self) {
            crate::logging::warn(&format!(
                "Failed to update recent-session metadata for {}: {error}",
                self.id
            ));
        }
    }
}
