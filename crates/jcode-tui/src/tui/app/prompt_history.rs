// Purpose: Bind prompt journals to sessions, reconcile cached recall and backfill visible user rows.
// Invariants: Exclude credential entry and command text and keep pending writes associated with their original session.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/state.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_cache_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_order_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_saved_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_writer.rs
// └── external: crossterm [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/history.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_cache_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_failed_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_order_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_saved_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/history.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_cross_session.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_lifecycle.rs
// └── crates/jcode-tui/src/tui/app/tests/prompt_history_peer_owner.rs
//! Session-local prompt recall and the Ctrl+R reverse search overlay.
//!
//! Every submitted prompt is recorded to a session-specific JSONL journal
//! (JSONL, one JSON-encoded string per line, append-only with periodic
//! compaction). Recording dedupes: resubmitting an existing prompt moves it to
//! the most-recent slot instead of storing a second copy. Up/Down prompt
//! recall and Ctrl+R search the same journal, independent of the transcript.
//! Restoring a checkpoint never erases recall, and switching sessions never
//! exposes another session's prompts. The legacy global history is not loaded.

use super::App;
#[cfg(test)]
use crossterm::event::{KeyCode, KeyModifiers};
use std::path::PathBuf;

#[cfg(test)]
#[path = "prompt_history_cache_tests.rs"]
mod cache_tests;

use storage::MAX_PERSISTED_BYTES;
pub(crate) use storage::MAX_PERSISTED_PROMPTS;
mod search;
mod state;
pub(super) use state::PromptHistoryScope;
pub(crate) use state::PromptHistorySearchState;
const MAX_CACHED_SESSIONS: usize = 8;

#[path = "prompt_history_peer.rs"]
mod peer;

#[path = "prompt_history_switch.rs"]
mod switch;

#[path = "prompt_history_writer.rs"]
mod writer;
use writer::PromptHistoryWrite;

#[path = "prompt_history_storage.rs"]
mod storage;
use storage::{
    append_snapshot_locked, append_submission_locked, backfill_history, cap_history, read_history,
    single_line_preview,
};
#[cfg(test)]
pub(super) use storage::{append_snapshot_to_path, append_to_path};
pub(crate) use storage::{history_file_path, load_from_path};

impl App {
    pub(in crate::tui::app) fn cache_prompt_history(
        &mut self,
        session_id: String,
        history: Vec<String>,
        revision: u64,
    ) {
        let bytes = |history: &Vec<String>| {
            history.capacity() * std::mem::size_of::<String>()
                + history.iter().map(String::capacity).sum::<usize>()
        };
        let retained = bytes(&history);
        if self.prompt_history_scope.sessions.len() >= MAX_CACHED_SESSIONS
            || self
                .prompt_history_scope
                .sessions
                .values()
                .map(|(history, _)| bytes(history))
                .sum::<usize>()
                > MAX_PERSISTED_BYTES.saturating_sub(retained)
        {
            self.prompt_history_scope.sessions.clear();
        }
        if retained <= MAX_PERSISTED_BYTES {
            self.prompt_history_scope
                .sessions
                .insert(session_id, (history, revision));
        }
    }

    fn recordable_prompt<'a>(&self, text: &'a str) -> Option<&'a str> {
        if self.pending_login.is_some()
            || self.pending_account_input.is_some()
            || self.pending_ssh_remote_name.is_some()
        {
            return None;
        }
        let text = text.trim();
        (!text.is_empty()
            && !text.starts_with('/')
            && !text.starts_with('!')
            && !crate::provider_catalog::is_standalone_api_key(text))
        .then_some(text)
    }

    fn refresh_prompt_history(&mut self, session_id: &str) {
        if let Some(path) = self.prompt_history_path(session_id)
            && let Some((latest, covered)) = self.prompt_history_scope.writer.take_saved(&path)
            && let Some(retained) = self.persisted_prompt_history.take()
        {
            self.persisted_prompt_history = Some(backfill_history(&latest, retained));
            self.prompt_history_scope.loaded_revision = covered;
        }
    }

    fn prompt_history_path(&self, _session_id: &str) -> Option<PathBuf> {
        #[cfg(test)]
        if !self.prompt_history_scope.persistence_test_enabled {
            return self.prompt_history_scope.persistence_test_path.clone();
        }
        #[cfg(test)]
        return history_file_path(_session_id);
        #[cfg(not(test))]
        history_file_path(_session_id)
    }

    fn prompt_history_session_id(&self) -> String {
        if self.is_remote {
            self.remote_session_id
                .as_ref()
                .or(self.resume_session_id.as_ref())
                .unwrap_or(&self.session.id)
                .clone()
        } else {
            self.session.id.clone()
        }
    }

    /// Bind recall before changing the remote session id. The displayed
    /// transcript remains owned by the previous session until replaced.
    pub(super) fn activate_prompt_history(&mut self, session_id: &str) {
        let path = self.prompt_history_path(session_id);
        self.prompt_history_scope.writer.bind(path.clone());
        let revision = self.prompt_history_scope.writer.revision();
        if self.prompt_history_scope.session_id.as_deref() == Some(session_id) {
            self.refresh_prompt_history(session_id);
            return;
        }
        // Take the requested journal before evicting cold sessions.
        let cached = self.prompt_history_scope.sessions.remove(session_id);
        if let Some(previous) = self.prompt_history_scope.session_id.take() {
            if let Some(history) = self.persisted_prompt_history.take() {
                self.cache_prompt_history(
                    previous,
                    history,
                    self.prompt_history_scope.loaded_revision,
                );
            }
            // A search preview or saved history draft must never cross sessions.
            self.cancel_prompt_history_search();
            self.history_draft = None;
        } else {
            // The first binding owns the initial transcript and any test fixture.
            self.prompt_history_scope.display_session_id = Some(session_id.to_string());
        }
        let (history, loaded_revision) = cached
            .or_else(|| {
                self.persisted_prompt_history
                    .take()
                    .map(|history| (history, self.prompt_history_scope.loaded_revision))
            })
            .unwrap_or_else(|| (Vec::new(), revision));
        // Another process can save prompts without advancing this writer's revision.
        let (history, loaded_revision) = if let Some(path) = &path {
            let (latest, covered) = self.prompt_history_scope.writer.load(path);
            (backfill_history(&latest, history), covered)
        } else {
            (history, loaded_revision)
        };
        self.persisted_prompt_history = Some(history);
        self.prompt_history_scope.session_id = Some(session_id.to_string());
        self.prompt_history_scope.loaded_revision = loaded_revision;
        self.refresh_prompt_history(session_id);
    }

    fn ensure_persisted_prompt_history_loaded(&mut self) {
        let session_id = self.prompt_history_session_id();
        self.activate_prompt_history(&session_id);
    }

    /// Import restored/remote prompts once, without replaying older transcript
    /// entries over the journal's more recent (possibly rewound) submissions.
    pub(super) fn capture_visible_prompt_history(&mut self) {
        if self.prompt_history_scope.switch_pending {
            return;
        }
        self.ensure_persisted_prompt_history_loaded();
        if self.prompt_history_scope.display_session_id != self.prompt_history_scope.session_id {
            return;
        }
        if self.prompt_history_scope.display_is_backfill {
            self.backfill_visible_prompt_history(usize::MAX);
            return;
        }
        let prompts: Vec<String> = self
            .display_messages
            .iter()
            .filter(|message| message.role == "user")
            .map(|message| message.content.clone())
            .collect();
        let fresh_start = prompts
            .iter()
            .rposition(|prompt| {
                self.persisted_prompt_history
                    .as_ref()
                    .is_some_and(|history| history.iter().any(|entry| entry == prompt.trim()))
            })
            .map_or(0, |index| index + 1);
        if fresh_start > 0 {
            self.backfill_visible_prompt_history(fresh_start);
        }
        for prompt in prompts.into_iter().skip(fresh_start) {
            self.store_prompt_history(&prompt);
        }
    }

    /// Re-rendering retained messages (notably local checkpoint restore) is
    /// not a resubmission and must not move them ahead of removed prompts.
    pub(super) fn import_prompt_history(&mut self, text: &str) {
        if self.prompt_history_scope.switch_pending {
            return;
        }
        self.ensure_persisted_prompt_history_loaded();
        if !self
            .persisted_prompt_history
            .as_ref()
            .is_some_and(|history| history.iter().any(|entry| entry == text.trim()))
        {
            self.store_prompt_history(text);
        }
    }

    /// Called only after the old transcript has been cleared/replaced.
    pub(super) fn adopt_prompt_history_display(&mut self) {
        self.prompt_history_scope.pending_peer_messages.clear();
        self.ensure_persisted_prompt_history_loaded();
        self.prompt_history_scope.display_session_id = self.prompt_history_scope.session_id.clone();
        self.prompt_history_scope.display_is_backfill = true;
        self.backfill_visible_prompt_history(usize::MAX);
    }

    /// Replacement/restoration is historical seeding, unlike a live user row
    /// passed through push_display_message or an explicit submitted prompt.
    fn backfill_visible_prompt_history(&mut self, visible_user_rows: usize) {
        if self.prompt_history_scope.switch_pending
            || self.pending_login.is_some()
            || self.pending_account_input.is_some()
            || self.pending_ssh_remote_name.is_some()
            || self.prompt_history_scope.display_session_id != self.prompt_history_scope.session_id
        {
            return;
        }
        let transcript = self
            .display_messages
            .iter()
            .filter(|message| message.role == "user")
            .take(visible_user_rows)
            .map(|message| message.content.trim().to_string())
            .filter(|text| !text.is_empty() && !text.starts_with('/') && !text.starts_with('!'))
            .collect();
        let Some(history) = self.persisted_prompt_history.as_deref() else {
            return;
        };
        let merged = backfill_history(history, transcript);
        if merged == history {
            return;
        }
        if let Some(path) = self.prompt_history_path(&self.prompt_history_session_id()) {
            self.prompt_history_scope
                .writer
                .enqueue(PromptHistoryWrite::Backfill(path, merged.clone()));
        }
        self.persisted_prompt_history = Some(merged);
    }

    /// Recall is independent of transcript truncation and strictly session-local.
    pub(super) fn merged_prompt_history(&mut self) -> Vec<String> {
        if self.prompt_history_scope.switch_pending {
            return Vec::new();
        }
        self.capture_visible_prompt_history();
        // Upstream filters keys on read too, so older saved history never recalls one.
        let mut history = self.persisted_prompt_history.clone().unwrap_or_default();
        history.retain(|entry| !crate::provider_catalog::is_standalone_api_key(entry));
        history
    }

    /// Record a submitted prompt into the persistent history. Only new
    /// content is stored: resubmitting an existing prompt moves it to the
    /// most-recent slot instead of adding a duplicate. No-op for empty
    /// prompts and while a login/account/ssh input interception is pending
    /// (those inputs can contain secrets).
    pub(super) fn record_prompt_history(&mut self, text: &str) {
        // Skill/slash expansion can update an existing user display message
        // after it was inserted. Seed that older text before this submission,
        // not later during rewind when it would incorrectly become newest.
        self.capture_visible_prompt_history();
        if self.prompt_history_scope.switch_pending {
            if let Some(text) = self.recordable_prompt(text) {
                let pending = &mut self.prompt_history_scope.pending_submissions;
                pending.push(text.to_string());
                cap_history(pending);
            }
        } else {
            self.store_prompt_history(text);
        }
    }

    /// Low-level recording for imports. Must not scan the transcript again.
    fn store_prompt_history(&mut self, text: &str) {
        let Some(trimmed) = self.recordable_prompt(text) else {
            return;
        };
        self.ensure_persisted_prompt_history_loaded();
        let Some(history) = self.persisted_prompt_history.as_mut() else {
            return;
        };
        let already_most_recent = history.last().is_some_and(|last| last == trimmed);
        history.retain(|prompt| prompt != trimmed);
        history.push(trimmed.to_string());
        cap_history(history);
        // Disk writes are skipped in unit tests (shared JCODE_HOME) and when
        // the prompt is already the newest entry (no state change to persist).
        if !already_most_recent
            && let Some(path) = self.prompt_history_path(&self.prompt_history_session_id())
        {
            self.prompt_history_scope
                .writer
                .enqueue(PromptHistoryWrite::Submission(path, trimmed.to_string()));
        }
    }

    /// Close the search overlay and restore the input-line draft that was
    /// active when it opened.
    pub(super) fn cancel_prompt_history_search(&mut self) {
        if let Some(state) = self.prompt_history_search.take() {
            self.restore_input_draft(state.original_draft);
        }
    }
}

#[cfg(test)]
#[path = "prompt_history_order_tests.rs"]
mod order_tests;
#[cfg(test)]
#[path = "prompt_history_saved_tests.rs"]
mod saved_tests;
