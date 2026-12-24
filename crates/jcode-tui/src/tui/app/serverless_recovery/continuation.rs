// Purpose: Check the restored session, model and prompt, then ask the local model to continue once.
// Invariants: Send the continuation at most once and never the draft. Any mismatch ends the resume without sending.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/serverless_recovery/continuation.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-provider-core/src/account_routing.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/send.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// └── crates/jcode-tui/src/tui/ui_prepare/header_cache.rs
use super::*;
use crate::tui::backend::RemoteConnection;

impl App {
    /// Called only on a real bootstrap History, never a catalog, cached header
    /// or SessionId. The preloaded transcript alone is not proof of a resume.
    pub(in crate::tui::app) fn confirm_local_history(
        &mut self,
        session: &str,
        provider: Option<&str>,
        model: Option<&str>,
        prompt: Option<u64>,
        busy: bool,
    ) {
        let (target, guard) = match self.local_resume.take() {
            Some(LocalResume::AwaitingHistory(target, guard)) => (target, guard),
            Some(LocalResume::Blocked(_, reason)) => {
                self.local_resume = Some(LocalResume::Settled(session.into()));
                if !self.display_messages().iter().any(|m| m.content == reason) {
                    self.local_resume_notice(reason, true);
                }
                return;
            }
            state => {
                self.local_resume = state;
                return;
            }
        };
        self.local_resume = Some(LocalResume::Settled(session.into()));
        let stop = |app: &mut App, reason: &str| {
            app.local_resume_notice(
                format!("Local continuation stopped: {reason}. Nothing was sent."),
                true,
            );
        };
        if target.session != session
            || self.session.id != session
            || self.remote_session_id.as_deref() != Some(session)
        {
            return stop(self, "a different session was restored");
        }
        let Some((provider, model)) = provider
            .map(str::trim)
            .zip(model.map(str::trim))
            .filter(|(provider, model)| target.matches_route(self, provider, model))
        else {
            return stop(
                self,
                "the saved local model or account was not confirmed. Check /model or /login",
            );
        };
        if prompt.is_none() || target.prompt != prompt {
            return stop(
                self,
                "the latest saved request is missing or changed. Check the transcript and your draft",
            );
        }
        if busy || self.local_resume_blocker().is_some() {
            return stop(
                self,
                "another turn or input is pending. Check the session before continuing",
            );
        }
        if let Some(method) = target
            .method
            .as_deref()
            .filter(|m| jcode_provider_core::oauth_account_label(m).is_some())
        {
            self.session.route_api_method = Some(method.into());
        }
        let request = crate::provider::MultiProvider::model_switch_request_for_session_route(
            model,
            self.session.provider_key.as_deref(),
            self.session.route_api_method.as_deref(),
        );
        self.session.provider_key =
            crate::provider::MultiProvider::session_provider_key_for_model_request(
                &request, provider,
            );
        self.session.model = Some(model.to_owned());
        self.session.runtime = None;
        self.remote_serverless_account_confirmed = false;
        self.serving_route = None;
        self.upstream_provider = None;
        crate::tui::ui::prepare::invalidate_header_prep_cache();
        crate::tui::session_picker::invalidate_session_list_cache();
        self.local_resume = Some(LocalResume::Ready(target, guard));
    }

    pub(in crate::tui::app) fn local_history_prompt(
        &self,
        messages: &[crate::protocol::HistoryMessage],
    ) -> Option<u64> {
        if !self.awaiting_local_history() {
            return None;
        }
        messages
            .iter()
            .rev()
            .find(|m| matches!(m.role.as_str(), "user" | "jarvis_user"))
            .map(|m| prompt_identity(&m.content))
    }

    pub(in crate::tui::app) fn handles_local_recovery(&self, session: &str) -> bool {
        match &self.local_resume {
            Some(LocalResume::AwaitingHistory(..)) => true,
            Some(LocalResume::Blocked(id, _)) => id == session,
            Some(LocalResume::Ready(target, _)) => target.session == session,
            Some(LocalResume::Settled(id) | LocalResume::Running { session: id, .. }) => {
                id == session
            }
            _ => false,
        }
    }

    pub(in crate::tui::app) fn local_resume_disconnected(&mut self) {
        // A readiness decision belongs to one connection. After writing we
        // instead wait for a terminal or an authoritative idle snapshot.
        if let Some(LocalResume::Ready(target, guard)) = self
            .local_resume
            .take_if(|state| matches!(state, LocalResume::Ready(..)))
        {
            self.local_resume = Some(LocalResume::AwaitingHistory(target, guard));
        }
    }

    pub(in crate::tui::app) fn local_resume_needs_snapshot(&self) -> bool {
        matches!(
            self.local_resume,
            Some(
                LocalResume::AwaitingHistory(..)
                    | LocalResume::Blocked(..)
                    | LocalResume::Ready(..)
                    | LocalResume::Running { .. }
            )
        )
    }

    pub(in crate::tui::app) fn stop_waiting_for_local_history(&mut self) {
        if let Some(LocalResume::AwaitingHistory(target, _)) = self
            .local_resume
            .take_if(|state| matches!(state, LocalResume::AwaitingHistory(..)))
        {
            self.local_resume = Some(LocalResume::Settled(target.session));
            self.local_resume_notice("Local continuation stopped: saved conversation did not load. Nothing was sent. Try /restart.", true);
        }
    }

    pub(in crate::tui::app) fn finish_local_resume_if_idle(&mut self) {
        if !self.is_processing
            && self.current_message_id.is_none()
            && let Some(LocalResume::Running { session, .. }) = &self.local_resume
        {
            self.local_resume = Some(LocalResume::Settled(session.clone()));
        }
    }

    pub(in crate::tui::app) async fn dispatch_local_resume(
        &mut self,
        remote: &mut RemoteConnection,
    ) -> bool {
        let Some(LocalResume::Ready(target, guard)) = self
            .local_resume
            .take_if(|state| matches!(state, LocalResume::Ready(..)))
        else {
            return false;
        };
        let id = &target.session;
        let matched = self.remote_session_id.as_ref() == Some(id)
            && remote.session_id() == Some(id)
            && self
                .remote_provider_name
                .as_deref()
                .zip(self.remote_provider_model.as_deref())
                .is_some_and(|(provider, model)| target.matches_route(self, provider, model));
        self.local_resume = Some(LocalResume::Settled(target.session.clone()));
        if !matched || self.local_resume_blocker().is_some() {
            self.local_resume_notice("Local continuation stopped: the active session or route changed. Nothing was sent.", true);
            return true;
        }
        // The write may have reached the daemon even on disconnect. Never
        // requeue this reminder, persist it on reload, or retry it as a prompt.
        let reminder = crate::agent::Agent::LOCAL_RESUME_REMINDER;
        if remote::begin_remote_send(
            self,
            remote,
            String::new(),
            vec![],
            true,
            Some(reminder.into()),
            false,
            0,
        )
        .await
        .is_err()
        {
            self.local_resume_notice("Local session restored, but the continuation could not be confirmed. Check the session before retrying. Your draft was not sent.", true);
            return true;
        }
        if target
            .restored_input
            .is_some_and(|original| original == self.composer_fingerprint())
        {
            self.input.clear();
            self.cursor_pos = 0;
            self.pending_images.clear();
            self.reset_tab_completion();
            self.sync_model_picker_preview_from_input();
        }
        self.local_resume = Some(LocalResume::Running {
            session: target.session,
            _reservation: guard,
        });
        self.clear_pending_remote_retry();
        let model = self
            .remote_provider_model
            .as_deref()
            .unwrap_or("local model");
        self.local_resume_notice(format!("Switched to local execution ({model}) and asked the model to continue. Your draft was not sent."), false);
        true
    }
}
