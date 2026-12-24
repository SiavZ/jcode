// Purpose: Bind authentic user input to checkpoints and commit requested file and conversation rewind modes.
// Invariants: Lock affected paths before persistence and restore the old session in memory only when the commit did not land.
// Outbound module/file tree:
// crates/jcode-base/src/file_history/rewind.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history_conversation.rs
// ├── crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/rewind.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/file_history/rewind.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history_assistant_tests.rs
// ├── crates/jcode-base/src/file_history_listing_tests.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/file_history_tests/recovery.rs
// └── crates/jcode-base/src/file_history_tests/transcript.rs
use super::*;

impl crate::session::Session {
    pub fn create_rewind_checkpoint(&mut self, prompt: &str) -> Result<RewindCheckpoint> {
        crate::util::run_blocking_io(|| {
            checkpoint_with_anchor(
                &self.id,
                self.messages.len(),
                prompt,
                self.messages.last().map(|message| message.id.clone()),
            )
        })
    }

    pub fn rewind_checkpoints(&self) -> std::result::Result<Vec<RewindCheckpoint>, String> {
        crate::util::run_blocking_io(|| conversation::checkpoints(self))
            .map_err(|error| format!("{error:#}"))
    }

    pub fn bind_rewind_checkpoint(&mut self, checkpoint_id: &str, message_id: &str) -> Result<()> {
        crate::util::run_blocking_io(|| self.bind_checkpoint_blocking(checkpoint_id, message_id))
    }

    fn bind_checkpoint_blocking(&self, checkpoint_id: &str, message_id: &str) -> Result<()> {
        let _guard = HISTORY_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = directory(&self.id)?;
        let mut history = load(&dir)?;
        let checkpoint = history
            .checkpoints
            .iter_mut()
            .find(|checkpoint| checkpoint.info.id == checkpoint_id)
            .context("Checkpoint not found")?;
        ensure!(
            self.messages
                .iter()
                .skip(checkpoint.info.message_index)
                .any(|message| message.id == message_id
                    && crate::session::is_authentic_user_prompt(message)),
            "Checkpoint input is not an authentic user message"
        );
        checkpoint.input_message_id = Some(message_id.to_owned());
        let boundary = ConversationBoundary {
            message_index: checkpoint.info.message_index,
            boundary_message_id: checkpoint.boundary_message_id.clone(),
        };
        history
            .conversation_boundaries
            .insert(message_id.to_owned(), boundary);
        save(&dir, &history)
    }

    pub async fn rewind_checkpoint(
        &mut self,
        checkpoint_id: &str,
        mode: jcode_session_types::RewindMode,
    ) -> std::result::Result<jcode_session_types::RewindResult, String> {
        self.rewind_checkpoint_inner(checkpoint_id, mode)
            .await
            .map_err(|error| format!("{error:#}"))
    }

    async fn rewind_checkpoint_inner(
        &mut self,
        checkpoint_id: &str,
        mode: jcode_session_types::RewindMode,
    ) -> Result<jcode_session_types::RewindResult> {
        let target = crate::util::run_blocking_io(|| {
            conversation::resolve_checkpoint(self, checkpoint_id, mode)
        })?;
        let boundary = target.info().message_index;
        let assistant_target = matches!(
            &target,
            conversation::ResolvedTarget::AssistantMessage { .. }
        );
        if mode.restores_conversation() {
            ensure!(
                boundary <= self.messages.len(),
                "Checkpoint belongs to a removed conversation branch"
            );
            let anchor = boundary
                .checked_sub(1)
                .and_then(|index| self.messages.get(index))
                .map(|message| message.id.clone());
            ensure!(
                anchor.as_deref() == target.boundary_message_id(),
                "Checkpoint belongs to a different conversation branch"
            );
            ensure!(
                crate::util::run_blocking_io(|| self.migration_lease_block()).is_none(),
                "Session is owned by another machine"
            );
        }
        if assistant_target && boundary == self.messages.len() {
            return Ok(target.into_result(mode, 0, 0));
        }
        let paths = if mode.restores_files() {
            crate::util::run_blocking_io(|| restore_paths(&self.id, &target.info().id))?
        } else {
            Vec::new()
        };
        let _locks = lock_all(paths).await;
        let previous = self.clone();
        let removed_messages = if mode.restores_conversation() {
            self.messages.len() - boundary
        } else {
            0
        };
        let session_id = self.id.clone();
        let conversation_commit = mode.restores_conversation().then(|| ConversationCommit {
            session_id: session_id.clone(),
            message_index: boundary,
            boundary_message_id: target.boundary_message_id().map(str::to_owned),
        });
        let mut persist = || -> Result<()> {
            if mode.restores_conversation() {
                self.truncate_messages(boundary);
                self.persist_conversation_rewind()?;
            }
            Ok(())
        };
        let result = crate::util::run_blocking_io(|| {
            if mode.restores_files() {
                restore_with_commit(&session_id, &target.info().id, conversation_commit, persist)
            } else {
                persist().and_then(|()| {
                    // Keep unreachable metadata for assistant transcript undo. IDs
                    // and reachability hide it on the discarded branch; bounded
                    // file snapshot eviction and conflict checks still apply.
                    if assistant_target {
                        return Ok(0);
                    }
                    let _guard = HISTORY_LOCK
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    let dir = directory(&session_id)?;
                    if let Some(mut history) = load_optional(&dir)? {
                        retain_before(&mut history, boundary);
                        save(&dir, &history)?;
                    }
                    Ok(0)
                })
            }
        });
        match result {
            Ok(restored_files) => Ok(target.into_result(mode, removed_messages, restored_files)),
            Err(error) => {
                // Once a durable transcript commit exists, reverting only the
                // live Session would split memory from disk. Leave the target
                // state installed and retain the recovery marker on failure.
                let saved = |at: &_| crate::util::run_blocking_io(|| conversation_saved(at));
                let committed = mode.restores_conversation()
                    && (self.has_pending_rewind()
                        || saved(&ConversationCommit {
                            session_id: self.id.clone(),
                            message_index: boundary,
                            boundary_message_id: target.boundary_message_id().map(str::to_owned),
                        }));
                if !committed {
                    *self = previous;
                }
                Err(error)
            }
        }
    }
}
