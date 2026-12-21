// Purpose: Correlate resume and clear requests with session identity, visible history and pending submissions.
// Invariants: Reject stale replies and settle navigation before rebinding recall and task controls.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/controls.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote/workspace.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/history.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/swarm_panel_key_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/auto_poke_cycles.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_peer_owner.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_reload_followup_tests.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
//! serialize remote session switches and reject stale session identity frames.
use super::*;
impl App {
    /// The first server id names the provisional startup session. Subsequent
    /// ids are real switches, even when the old transcript is still on screen.
    pub(in crate::tui::app) fn set_remote_prompt_history_session(&mut self, session_id: &str) {
        if !self.prompt_history_switch_accepts(session_id, None)
            || !self.observe_swarm_navigation_session(session_id)
        {
            return;
        }
        if self
            .remote_session_id
            .as_deref()
            .is_some_and(|current| current != session_id)
        {
            self.reset_remote_effort_for_session();
        }
        self.prompt_history_scope.pending_peer_messages.clear();
        self.tasks_session_changed(session_id);
        self.capture_visible_prompt_history();
        let adopting_startup = self.remote_session_id.is_none() && self.resume_session_id.is_none();
        let startup_prompts = match (adopting_startup, &self.persisted_prompt_history) {
            (true, Some(history)) => history.clone(),
            _ => Vec::new(),
        };
        self.activate_prompt_history(session_id);
        self.remote_session_id = Some(session_id.to_string());
        self.prompt_history_scope.switch_pending = false;
        self.prompt_history_scope.switch_request = None;
        self.prompt_history_scope.switch_target = None;
        self.prompt_history_scope.switch_had_history = false;
        for prompt in std::mem::take(&mut self.prompt_history_scope.pending_submissions) {
            self.store_prompt_history(&prompt);
        }
        if adopting_startup {
            self.prompt_history_scope.display_session_id = Some(session_id.to_string());
            for prompt in startup_prompts {
                self.record_prompt_history(&prompt);
            }
        }
    }

    /// A requested switch has not received SessionId/History yet. Do not let
    /// Up or Ctrl+R reveal the source session during that gap.
    pub(in crate::tui::app) fn suspend_prompt_history_for_switch(&mut self) {
        self.capture_visible_prompt_history();
        self.cancel_prompt_history_search();
        self.history_draft = None;
        self.prompt_history_scope.switch_pending = true;
    }

    pub(in crate::tui::app) fn cancel_prompt_history_switch(&mut self) {
        self.cancel_pending_swarm_navigation();
        self.prompt_history_scope.switch_pending = false;
        self.prompt_history_scope.switch_request = None;
        self.prompt_history_scope.switch_target = None;
        self.prompt_history_scope.switch_had_history = false;
        for prompt in std::mem::take(&mut self.prompt_history_scope.pending_submissions) {
            self.store_prompt_history(&prompt);
        }
        for (owner, prompt) in std::mem::take(&mut self.prompt_history_scope.pending_peer_messages)
        {
            if self.peer_prompt_owner_is_visible(&owner) {
                self.push_display_message_with_prompt_import(
                    super::super::DisplayMessage::user(prompt),
                    false,
                );
            }
        }
    }

    pub(in crate::tui::app) fn fail_prompt_history_switch(&mut self, id: u64) -> bool {
        if self.prompt_history_scope.switch_request == Some(id) {
            let had_history = self.prompt_history_scope.switch_had_history;
            self.cancel_prompt_history_switch();
            return had_history;
        }
        false
    }

    pub(in crate::tui::app) fn suspend_prompt_history_for_request(
        &mut self,
        id: u64,
        target: Option<&str>,
        had_history: bool,
    ) {
        self.suspend_prompt_history_for_switch();
        self.prompt_history_scope.switch_request = Some(id);
        self.prompt_history_scope.switch_target = target.map(str::to_owned);
        self.prompt_history_scope.switch_had_history = had_history;
        self.prompt_history_scope.history_identity_after = Some(id);
    }

    pub(in crate::tui::app) fn prompt_history_switch_accepts(
        &self,
        session_id: &str,
        history_request: Option<u64>,
    ) -> bool {
        let scope = &self.prompt_history_scope;
        if history_request
            .is_some_and(|id| scope.history_identity_after.is_some_and(|after| id < after))
            && self
                .remote_session_id
                .as_deref()
                .is_some_and(|current| current != session_id)
        {
            return false;
        }
        if !scope.switch_pending
            || (scope.switch_request.is_none() && scope.switch_target.is_none())
        {
            return true;
        }
        if history_request.is_some()
            && self.remote_session_id.as_deref() == Some(session_id)
            && history_request != scope.switch_request
        {
            return false;
        }
        match scope.switch_target.as_deref() {
            // A different authoritative session still cancels obsolete navigation.
            Some(target) => {
                target == session_id || self.remote_session_id.as_deref() != Some(session_id)
            }
            None => self.remote_session_id.as_deref() != Some(session_id),
        }
    }

    pub(in crate::tui::app) fn reset_prompt_history_connection(&mut self) {
        self.prompt_history_scope.pending_peer_messages.clear();
        self.prompt_history_scope.switch_request = None;
        self.prompt_history_scope.switch_target = None;
        self.prompt_history_scope.switch_had_history = false;
        self.prompt_history_scope.history_identity_after = None;
    }

    pub(in crate::tui::app) fn queue_prompt_history_resume(&mut self, session_id: String) {
        self.prepare_swarm_navigation_resume(&session_id);
        self.suspend_prompt_history_for_switch();
        self.prompt_history_scope.switch_target = Some(session_id.clone());
        self.workspace_client.queue_resume_session(session_id);
    }

    pub(in crate::tui::app) async fn resume_session(
        &mut self,
        remote: &mut crate::tui::backend::RemoteConnection,
        session_id: &str,
    ) -> anyhow::Result<()> {
        self.check_prompt_history_switch()?;
        self.prepare_swarm_navigation_resume(session_id);
        let had_history = remote.has_loaded_history();
        match remote.resume_session(session_id).await {
            Ok(id) => {
                self.suspend_prompt_history_for_request(id, Some(session_id), had_history);
                Ok(())
            }
            Err(error) => {
                self.cancel_prompt_history_switch();
                Err(error)
            }
        }
    }

    pub(in crate::tui::app) fn wait_for_prompt_history_switch(&mut self) -> bool {
        if self.prompt_history_scope.switch_request.is_some()
            || self.ssh_sessions.is_switch_pending()
            || self.swarm_navigation_pending()
        {
            self.set_status_notice("Wait for the current session switch to finish");
            true
        } else {
            false
        }
    }

    pub(in crate::tui::app) fn check_prompt_history_switch(&self) -> anyhow::Result<()> {
        if self.prompt_history_scope.switch_request.is_some()
            || self.ssh_sessions.is_switch_pending()
        {
            anyhow::bail!("Wait for the current session switch to finish");
        }
        Ok(())
    }

    pub(in crate::tui::app) async fn clear_session(
        &mut self,
        remote: &mut crate::tui::backend::RemoteConnection,
    ) -> anyhow::Result<()> {
        if self.wait_for_prompt_history_switch() {
            return Ok(());
        }
        let had_history = remote.has_loaded_history();
        self.suspend_prompt_history_for_request(remote.clear().await?, None, had_history);
        self.clear_provider_messages();
        self.clear_display_messages();
        self.queued_messages.clear();
        self.queued_message_images.clear();
        self.queued_commands.clear();
        self.queued_command_attachments.clear();
        self.pasted_contents.clear();
        self.pending_images.clear();
        self.clear_inline_image_state();
        self.clear_streaming_render_state();
        self.reset_session_usage();
        // Full transcript discard: diagrams and side panel pages
        // are both orphaned (same rationale as
        // reset_current_session; side panel is #605).
        crate::tui::mermaid::clear_active_diagrams();
        self.swarm_plan_items.clear();
        self.swarm_plan_version = None;
        self.swarm_plan_swarm_id = None;
        crate::tui::app::commands_review::clear_side_panel_for_new_session(self);
        self.is_processing = false;
        self.status = crate::tui::app::ProcessingStatus::Idle;
        self.set_status_notice("Session cleared");
        Ok(())
    }
}
