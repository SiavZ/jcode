// Purpose: Evaluate startup and post-login eligibility and initialize the appropriate onboarding phase.
// Invariants: Respect established session history and avoid restarting an existing flow or forcing a model picker.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// └── crates/jcode-tui/src/tui/app/onboarding_serverless_part_01.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_fidelity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_coverage.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/onboarding_liveness.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_flow/startup_validation.rs
use super::super::onboarding_flow::ImportReview;
use super::{App, OnboardingFlow, OnboardingPhase};

impl App {
    /// Gate + start the flow after a successful login. Only fires for brand-new
    /// users (no prior onboarding flow this session) so returning users who
    /// re-auth aren't dragged through onboarding.
    pub(in crate::tui::app) fn maybe_begin_onboarding_flow_after_login(&mut self) {
        // If the flow is already running, a successful login means we should
        // leave the in-TUI `Login` phase and continue into model selection.
        if self.onboarding_flow.is_some() {
            self.onboarding_after_login();
            return;
        }
        if !self.onboarding_preview_mode
            && (self.is_selfdev_canary_session() || !self.is_new_user_for_onboarding())
        {
            return;
        }
        self.begin_onboarding_flow();
    }

    /// One-shot startup check: the fresh-install path logs the user in at the CLI
    /// *before* the TUI launches, so no in-TUI login event ever fires. If we boot
    /// already authenticated as a brand-new user, kick the guided flow here.
    ///
    /// Returns without committing the one-shot guard until auth is actually
    /// resolved (the server may still be bootstrapping on the first ticks), so a
    /// momentary "not yet authenticated" reading doesn't permanently skip the
    /// flow. Once we either start the flow or conclude it shouldn't run, the
    /// guard is set and this becomes a no-op for the rest of the session.
    pub(in crate::tui::app) fn maybe_begin_onboarding_flow_on_startup(&mut self) {
        if self.onboarding_startup_checked {
            return;
        }
        if self.onboarding_flow.is_some() {
            self.onboarding_startup_checked = true;
            return;
        }
        // Don't hijack a session that already has real activity (resume,
        // restored input, or a genuine conversation already on screen). These
        // are settled states, so we can commit the guard.
        //
        // A brand-new session still carries one synthetic `<system-reminder>`
        // "Session Context" message (role=user) plus assorted system scaffolding.
        // Those are not real activity, so we ignore them when deciding whether
        // the session is already in use.
        let has_real_conversation = self.display_messages.iter().any(|m| {
            let role = m.role.as_str();
            let is_system_reminder =
                role == "user" && m.content.trim_start().starts_with("<system-reminder>");
            let is_scaffolding = matches!(
                role,
                "system" | "usage" | "overnight" | "todos" | "background_task"
            );
            !is_system_reminder && !is_scaffolding
        });
        if has_real_conversation || self.is_processing || !self.input.is_empty() {
            self.onboarding_startup_checked = true;
            return;
        }
        // Self-dev / canary sessions are explicitly not first-run users: they are
        // spawned by developers (e.g. the niri `jcode self-dev` hotkey) and that
        // launch path never increments `launch_count`, so the new-user heuristic
        // would otherwise re-onboard on every spawn. Skip onboarding for them.
        if self.is_selfdev_canary_session() {
            self.onboarding_startup_checked = true;
            return;
        }
        if !self.is_new_user_for_onboarding() {
            self.onboarding_startup_checked = true;
            return;
        }
        // Fresh installs no longer log in at the CLI before the TUI launches.
        // If we boot without working credentials, start the flow at the in-TUI
        // `Login` phase. If credentials already exist, start the post-login
        // onboarding path directly; we no longer ask first-run users to choose a
        // model before they can get started.
        self.onboarding_startup_checked = true;
        if crate::auth::AuthStatus::check_fast().has_any_available() {
            self.begin_onboarding_flow();
        } else {
            self.begin_onboarding_flow_at_login();
        }
    }

    /// Whether this install looks like a brand-new user.
    ///
    /// Primary signal is `launch_count` in `setup_hints.json`, but that file
    /// only counts interactive `jcode` launches (TTY-gated) and can be reset
    /// or lag far behind reality. So before concluding "new user" we also look
    /// for independent evidence of an established install: a meaningful number
    /// of persisted native sessions. A user with a long session history must
    /// never be dragged through first-run onboarding just because their
    /// launch counter looks low.
    fn is_new_user_for_onboarding(&self) -> bool {
        Self::is_new_user_install()
    }

    /// Shared "does this install look brand-new?" check (see
    /// [`Self::is_new_user_for_onboarding`] for the rationale). Also used by
    /// the welcome-screen suggestion prompts.
    ///
    /// Loads via [`crate::setup_hints::SetupHintsState`] so the `.bak`
    /// fallback applies when `setup_hints.json` is missing or corrupt.
    pub(in crate::tui::app) fn is_new_user_install() -> bool {
        let Ok(dir) = crate::storage::jcode_dir() else {
            return true;
        };
        let hints = crate::setup_hints::SetupHintsState::load();
        if hints.onboarding_start_choice_shown || hints.launch_count > 5 {
            return false;
        }
        !Self::has_established_native_session_history(&dir)
    }

    /// Independent "experienced user" evidence: enough persisted native
    /// sessions on disk. Imported transcripts (`imported_*.json`) don't count;
    /// they exist on fresh installs that imported Codex/Claude history.
    fn has_established_native_session_history(jcode_dir: &std::path::Path) -> bool {
        const ESTABLISHED_SESSION_THRESHOLD: usize = 10;
        let Ok(entries) = std::fs::read_dir(jcode_dir.join("sessions")) else {
            return false;
        };
        let mut native_sessions = 0usize;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with("session_") && name.ends_with(".json") {
                native_sessions += 1;
                if native_sessions >= ESTABLISHED_SESSION_THRESHOLD {
                    return true;
                }
            }
        }
        false
    }

    /// Whether this is a self-dev / canary session.
    ///
    /// These are launched by developers working on jcode itself (for example the
    /// niri `jcode self-dev` hotkey). That launch path bypasses
    /// `maybe_show_setup_hints`, so `launch_count` never advances and the
    /// new-user heuristic above would otherwise treat every spawn as a first run.
    /// Such sessions should never auto-start the guided onboarding flow.
    pub(in crate::tui::app) fn is_selfdev_canary_session(&self) -> bool {
        if self.is_remote {
            self.remote_is_canary.unwrap_or(self.session.is_canary)
        } else {
            self.session.is_canary
        }
    }

    /// Begin the guided post-login flow. Called once auth becomes available on a
    /// fresh install (login/import completes). New users are not forced through a
    /// model picker; the default route is used and `/model` remains available.
    ///
    /// No-op if a flow is already running or the user is experienced.
    pub(in crate::tui::app) fn begin_onboarding_flow(&mut self) {
        if self.onboarding_flow.is_some() {
            return;
        }
        self.onboarding_flow = Some(OnboardingFlow::begin());
        self.onboarding_after_model_select();
    }

    /// Begin the guided flow at the in-TUI `Login` phase. Used on a fresh
    /// install that booted without working credentials (the CLI no longer logs
    /// in before the TUI launches).
    ///
    /// If we detect importable external logins (Codex/Claude/Cursor/etc.), we
    /// arm a per-candidate yes/no walkthrough so the user can step through each
    /// detected login and choose whether to import it. Otherwise we ask a simple
    /// "Log in to OpenAI?" Yes/No.
    ///
    /// No-op if a flow is already running.
    pub(in crate::tui::app) fn begin_onboarding_flow_at_login(&mut self) {
        if self.onboarding_flow.is_some() {
            return;
        }
        if let Some(host) = super::super::onboarding_flow::configured_enterprise_copilot_host() {
            self.onboarding_flow = Some(OnboardingFlow::begin_at_login(None));
            self.set_status_notice(format!(
                "Log in to GitHub Copilot on {host}? Yes/No - Enter to choose"
            ));
            return;
        }
        // Detect importable external logins and, if any, build a per-candidate
        // yes/no walkthrough rendered by the onboarding welcome screen. A
        // rehearsal lists every login on this machine, as a fresh install would,
        // including ones jcode already trusts (importing those is a no-op).
        let detected = if self.onboarding_sim_active() {
            crate::external_auth::detected_external_auth_review_candidates()
        } else {
            crate::external_auth::pending_external_auth_review_candidates()
        };
        let import = match detected {
            Ok(candidates) => ImportReview::new(candidates),
            Err(err) => {
                crate::logging::error(&format!(
                    "onboarding: failed to inspect external login sources: {err}"
                ));
                None
            }
        };
        let had_imports = import.is_some();
        self.onboarding_flow = Some(OnboardingFlow::begin_at_login(import));
        // The login prompt is rendered by the onboarding welcome screen
        // (`onboarding_welcome_kind`) so it survives in remote mode.
        if had_imports {
            self.set_status_notice(
                "Welcome to jcode: review detected logins (arrows/hl to move, Enter to choose)",
            );
        } else {
            self.set_status_notice(
                "How would you like to log in? [OpenAI] - arrows/Tab to move, Enter to choose",
            );
        }
    }

    /// Advance out of a login phase once credentials are available. Prompt and
    /// transcript content sharing stays off unless the user explicitly opted in
    /// on the "Telemetry settings" page, so we only write the default when no
    /// choice has been recorded. Advance straight to model selection.
    /// No-op unless the flow is in a login phase.
    pub(in crate::tui::app) fn onboarding_after_login(&mut self) {
        if !matches!(
            self.onboarding_phase(),
            Some(OnboardingPhase::Login { .. }) | Some(OnboardingPhase::LoginOpenAi { .. })
        ) {
            return;
        }
        // The import (if any) has resolved; leave the progress state.
        self.onboarding_import_in_progress = None;
        self.onboarding_import_error = None;
        // Content sharing is opt-in and off by default: a fresh install has no
        // marker, so there is nothing to write here. Never clear an existing
        // opt-in; re-running onboarding must not change settings the user
        // already chose.
        if self.onboarding_should_offer_serverless() {
            self.onboarding_open_serverless();
            return;
        }
        self.set_onboarding_phase(OnboardingPhase::ModelSelect);
        self.onboarding_after_model_select();
    }
}
