// Purpose: Offer a fresh session or a review of a ranked recent project and submit the selected review.
// Invariants: Resolve the project before composing a prompt and queue remote turns through the attached runtime.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-import-core/src/repo_ranking.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/validation.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── external: chrono [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/model_choice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless_part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
use super::super::SessionPickerMode;
use super::{App, OnboardingPhase};
use crate::import::repo_ranking::{self, SessionLocation};
use crate::tui::session_picker::{SessionPicker, load_sessions};
use chrono::Utc;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

impl App {
    /// Advance out of model selection into the simple first-run choice: run the
    /// suggested Git-based bug review or start with a blank new session.
    pub(in crate::tui::app) fn onboarding_after_model_select(&mut self) {
        if !matches!(self.onboarding_phase(), Some(OnboardingPhase::ModelSelect)) {
            return;
        }
        self.onboarding_open_start_choice();
    }

    /// Open the action-only onboarding choice. Session history remains available
    /// later through `/resume`, but first run stays focused on two clear paths.
    pub(in crate::tui::app) fn onboarding_open_start_choice(&mut self) {
        let mut picker = SessionPicker::new(Vec::new());
        picker.set_current_dir(self.session.working_dir.clone());
        picker.activate_onboarding_banner(Self::onboarding_start_choice_banner_lines());
        self.session_picker_overlay = Some(RefCell::new(picker));
        self.session_picker_mode = SessionPickerMode::Onboarding;
        self.set_onboarding_phase(OnboardingPhase::StartChoice {
            shown_at: Instant::now(),
        });
        self.onboarding_prefetch_recent_project();
        self.onboarding_mark_start_choice_shown();
        self.set_status_notice("Press any key to switch, Enter or Space to choose");
    }

    /// Persist that the first-run start choice was shown so it never appears
    /// again. Rehearsals and previews don't count as a real first run.
    fn onboarding_mark_start_choice_shown(&self) {
        if self.onboarding_sim_active() || self.onboarding_preview_mode {
            return;
        }
        let mut hints = crate::setup_hints::SetupHintsState::load();
        if hints.onboarding_start_choice_shown {
            return;
        }
        hints.onboarding_start_choice_shown = true;
        if let Err(err) = hints.save() {
            crate::logging::error(&format!(
                "Failed to persist onboarding start choice marker: {err}"
            ));
        }
    }

    /// Formatted copy shown above the two first-run actions.
    fn onboarding_start_choice_banner_lines() -> Vec<ratatui::text::Line<'static>> {
        use ratatui::style::{Color, Modifier, Style};
        use ratatui::text::{Line, Span};
        let accent = crate::tui::color_support::rgb(186, 139, 255);
        vec![
            Line::from(vec![Span::styled(
                "Welcome to jcode 🎉",
                Style::default().fg(accent).add_modifier(Modifier::BOLD),
            )]),
            Line::from(vec![Span::styled(
                "How would you like to begin?",
                Style::default().fg(Color::White),
            )]),
        ]
    }

    /// Warm the most-active-project lookup while the user is still reading the start
    /// choice screen.
    ///
    /// Resolving the most active Git repository requires a full session-list
    /// scan, which is a cold multi-hundred-millisecond disk walk on machines
    /// with a large `~/.jcode/sessions` directory. Doing it inline on Enter made
    /// the suggested repository review action feel laggy, so run it
    /// off-thread as soon as the choice is displayed and have the key handler
    /// consume the cached answer.
    fn onboarding_prefetch_recent_project(&mut self) {
        if self.is_remote || self.onboarding_recent_project_prefetch.is_some() {
            return;
        }
        let slot: Arc<Mutex<Option<Option<PathBuf>>>> = Arc::new(Mutex::new(None));
        self.onboarding_recent_project_prefetch = Some(slot.clone());
        let session_id = self.session.id.clone();
        // A plain OS thread (not `tokio::spawn`) keeps this blocking filesystem
        // scan off the async runtime and works in tests without a reactor.
        std::thread::spawn(move || {
            let resolved = Self::recent_project_path_from_sessions(&session_id);
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(resolved);
            }
        });
    }

    /// Resolve the user's most active project before the agent turn starts.
    /// Native and external session metadata are ranked by frequency and recency,
    /// keeping repository discovery out of the model prompt.
    pub(in crate::tui::app) fn onboarding_recent_project_path(&self) -> Option<PathBuf> {
        let home = jcode_env::home_dir();
        let excluded: Vec<PathBuf> = home.iter().cloned().collect();

        if self.is_remote
            && let Some(working_dir) = self.session.working_dir.as_deref()
        {
            let working_dir = Path::new(working_dir);
            // Remote session history is not available on the client. Trust the
            // server-provided directory, but never review the bare home directory.
            if !working_dir.as_os_str().is_empty()
                && home.as_deref().is_none_or(|home| home != working_dir)
            {
                return Some(working_dir.to_path_buf());
            }
        }

        if self.is_remote {
            return None;
        }

        // Prefer the prefetched answer so the action responds immediately.
        if let Some(repository) = self
            .onboarding_recent_project_prefetch
            .as_ref()
            .and_then(|slot| slot.lock().ok().and_then(|slot| slot.clone()))
            .flatten()
        {
            return Some(repository);
        }

        if let Some(repository) = Self::recent_project_path_from_sessions(&self.session.id) {
            return Some(repository);
        }

        // A brand-new user has no history to rank yet. In that case only, use
        // the repository they launched jcode from rather than disabling review.
        self.session
            .working_dir
            .as_deref()
            .and_then(|working_dir| repo_ranking::resolve_git_root(Path::new(working_dir)))
            .filter(|root| !excluded.iter().any(|excluded| excluded == root))
    }

    /// Most active Git repository across recorded sessions, excluding the
    /// current session and the bare home directory. Blocking: this walks the
    /// session list on disk.
    fn recent_project_path_from_sessions(current_session_id: &str) -> Option<PathBuf> {
        let excluded: Vec<PathBuf> = jcode_env::home_dir().into_iter().collect();
        let sessions = load_sessions().unwrap_or_default();
        let locations: Vec<SessionLocation> = sessions
            .into_iter()
            .filter(|session| {
                session.id != current_session_id && !session.is_debug && !session.is_canary
            })
            .filter_map(|session| {
                let working_dir = session.working_dir?;
                Some(SessionLocation::new(
                    working_dir,
                    session.last_active_at.or(Some(session.last_message_time)),
                ))
            })
            .collect();
        let options = repo_ranking::RankOptions {
            excluded_paths: excluded,
            ..repo_ranking::RankOptions::default()
        };
        repo_ranking::rank_repositories(&locations, Utc::now(), &options)
            .into_iter()
            .next()
            .map(|repo| PathBuf::from(repo.path))
    }

    /// First-turn prompt launched by the onboarding recent-project review action.
    /// Repository discovery is deliberately absent: the path has already been
    /// selected programmatically before this prompt is built.
    pub(in crate::tui::app) fn onboarding_recent_project_review_prompt(
        repository: &Path,
    ) -> String {
        let repository = format!("{:?}", repository.to_string_lossy());
        format!(
            "Find the most critical architecture problems in the repository at {repository}. Do not fix them yet, and ask me whether I want them fixed once you find them."
        )
    }

    pub(in crate::tui::app) fn onboarding_prepare_recent_project_review(&mut self) -> bool {
        let Some(repository) = self.onboarding_recent_project_path() else {
            self.onboarding_show_suggestions();
            self.set_status_notice(
                "No active Git repository found. Start jcode inside a project to review it.",
            );
            return false;
        };
        self.onboarding_finish();
        self.input = Self::onboarding_recent_project_review_prompt(&repository);
        self.cursor_pos = self.input.len();
        true
    }

    /// Start the proactive recent-project review on the active runtime.
    ///
    /// Local TUIs consume `pending_turn` in their run loop, while remote-attached
    /// TUIs send queued messages from the remote tick loop. Calling
    /// [`App::submit_input`] in remote mode leaves the client permanently parked
    /// in `Sending` because no local run loop exists to consume that flag.
    pub(in crate::tui::app) fn onboarding_start_recent_project_review(&mut self) {
        if !self.onboarding_prepare_recent_project_review() {
            return;
        }
        self.follow_chat_bottom_for_typing();
        if self.is_remote {
            super::super::input::queue_message(self);
            self.set_status_notice("Architecture review queued");
        } else {
            crate::tui::app::input::ComposerHooks::submit_input(self);
        }
    }

    /// Finish onboarding and land on the regular new-session screen.
    ///
    /// There are no starter suggestion cards anymore: the user sees exactly
    /// what a normal fresh session looks like. The usual login/import system
    /// chatter is suppressed while onboarding drives the UI, and instead we
    /// kick off a single lightweight live validation of the auto-selected
    /// default model and report it as one tidy "ready"/"failed" line.
    pub(in crate::tui::app) fn onboarding_show_suggestions(&mut self) {
        self.onboarding_finish();
        self.set_status_notice("You're all set, type anything to start");
        self.onboarding_validate_default_model();
    }
}
