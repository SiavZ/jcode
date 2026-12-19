// Purpose: Accept an offered repository reconciliation and launch a separate session for it.
// Invariants: Require the pending offer and report terminal launch failure without forcing a merge.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_maintenance_merge.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_maintenance_merge.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// └── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
use super::*;

impl App {
    /// Whether the configured fallback/accept key should be treated as accepting
    /// the armed merge offer (true only while an offer is pending).
    pub(in crate::tui::app) fn merge_offer_key_matches(
        &self,
        code: crossterm::event::KeyCode,
        modifiers: crossterm::event::KeyModifiers,
    ) -> bool {
        self.pending_merge_offer.is_some() && self.fallback_switch_key_matches(code, modifiers)
    }

    /// Accept the armed merge offer: spawn a fresh jcode session pre-loaded with
    /// a prompt to reconcile the diverged branches. Returns true when an offer
    /// was present and consumed.
    pub(in crate::tui::app) fn accept_update_merge_offer(&mut self) -> bool {
        let Some(offer) = self.pending_merge_offer.take() else {
            return false;
        };

        let repo_label = offer
            .repo_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "the jcode repository".to_string());
        let prompt = format!(
            "A jcode self-update could not fast-forward because the local checkout and upstream have diverged.\n\n\
Repository: {repo}\n\
Update error: {detail}\n\n\
Please reconcile the local and upstream histories so the update can proceed:\n\
1. Inspect the divergence (`git status`, `git fetch`, `git log --oneline --graph HEAD @{{u}}`).\n\
2. Merge or rebase onto the upstream branch, resolving any conflicts.\n\
3. Verify the build still works.\n\
Do not force-push or discard local commits without confirming they are already upstream.",
            repo = repo_label,
            detail = if offer.detail.is_empty() {
                "(local and upstream have diverged)".to_string()
            } else {
                offer.detail.clone()
            },
        );

        match self.launch_update_merge_agent(prompt, offer.repo_dir.as_deref()) {
            Ok(true) => {
                self.push_display_message(DisplayMessage::system(
                    "↗ Spawned a jcode agent to merge the diverged update.",
                ));
                self.set_status_notice("Merge agent launched");
            }
            Ok(false) => {
                self.push_display_message(DisplayMessage::system(
                    "Could not open a new terminal for the merge agent. Run `git pull` / `git rebase` manually, or start `jcode` in the repo and ask it to merge.",
                ));
                self.set_status_notice("No terminal available for merge agent");
            }
            Err(error) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to spawn merge agent: {}",
                    error
                )));
                self.set_status_notice("Merge agent failed to start");
            }
        }
        true
    }

    /// Spawn a fresh jcode session, in the repo directory when known, with a
    /// startup prompt instructing it to merge the diverged update.
    fn launch_update_merge_agent(
        &self,
        prompt: String,
        repo_dir: Option<&std::path::Path>,
    ) -> anyhow::Result<bool> {
        let mut session = crate::session::Session::create(Some(self.session.id.clone()), None);
        if let Some(dir) = repo_dir {
            session.working_dir = Some(dir.display().to_string());
        } else {
            session.working_dir = self.session.working_dir.clone();
        }
        let session_id = session.id.clone();
        let _ = session.save();
        App::save_startup_submission_for_session(&session_id, prompt, Vec::new());
        self.spawn_merge_session_terminal(&session_id, repo_dir)
    }

    fn spawn_merge_session_terminal(
        &self,
        session_id: &str,
        repo_dir: Option<&std::path::Path>,
    ) -> anyhow::Result<bool> {
        let exe = super::super::launch_client_executable();
        let cwd = repo_dir
            .map(std::path::Path::to_path_buf)
            .filter(|path| path.is_dir())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let socket = jcode_env::var("JCODE_SOCKET").ok();
        super::super::spawn_in_new_terminal(&exe, session_id, &cwd, socket.as_deref())
    }
}
