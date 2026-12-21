// Purpose: Expose the active onboarding phase and record transitions, completion and login failure recovery.
// Invariants: Log undeclared transitions without crashing and clear import progress when returning to the recovery screen.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/readiness.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/validation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph/transitions.rs
// └── crates/jcode-tui/src/tui/app/onboarding_validation.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless_part_01.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding_state.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_fidelity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/screen_quality.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/onboarding_liveness.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/startup_validation.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_recent_project_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_dev.rs
//! Control logic / phase transitions for the first-run onboarding flow.
//!
//! See [`super::onboarding_flow`] for the phase definitions. This module hangs
//! the driving methods off `App` so the rest of the TUI can advance the flow in
//! response to login, model selection, key presses, and the auto-advance timer.
mod imports;
mod navigation;
mod projects;
mod readiness;
mod startup;
#[path = "onboarding_flow_control_helpers_01.rs"]
mod tick;
mod validation;
#[path = "onboarding_validation.rs"]
mod validation_rules;
use super::App;
use super::onboarding_flow::{OnboardingFlow, OnboardingPhase};

impl App {
    /// Whether an onboarding rehearsal is currently running.
    pub(super) fn onboarding_sim_active(&self) -> bool {
        self.onboarding_sim
    }

    /// Whether the guided onboarding flow is currently driving the UI.
    pub(super) fn onboarding_flow_active(&self) -> bool {
        self.onboarding_flow
            .as_ref()
            .map(OnboardingFlow::is_active)
            .unwrap_or(false)
    }

    /// The current onboarding phase, if the flow is active.
    pub(super) fn onboarding_phase(&self) -> Option<&OnboardingPhase> {
        self.onboarding_flow
            .as_ref()
            .filter(|flow| flow.is_active())
            .map(|flow| &flow.phase)
    }

    /// The single place the onboarding phase changes.
    ///
    /// Routing every transition through here is what keeps the written-down
    /// graph (`onboarding_graph`) honest: the running flow reports each move in
    /// graph terms, and a move the graph does not declare is logged as model
    /// drift. We log rather than panic, because a bookkeeping disagreement must
    /// never be the reason a user's first run dies.
    ///
    /// It is also the natural seam for trace telemetry: the edge events a trace
    /// needs are exactly the transitions that pass through this function.
    pub(super) fn set_onboarding_phase(&mut self, next: OnboardingPhase) {
        use super::onboarding_graph::{node_for_phase, transition_is_declared};
        let Some(flow) = self.onboarding_flow.as_mut() else {
            return;
        };
        let from = node_for_phase(&flow.phase);
        let to = node_for_phase(&next);
        if !transition_is_declared(from, to) {
            crate::logging::warn(&format!(
                "onboarding transition {} -> {} is not declared in onboarding_graph; \
                 the graph and the live flow have drifted",
                from.label(),
                to.label()
            ));
        }
        if self.onboarding_sim {
            crate::logging::info(&format!(
                "onboarding rehearsal: {} -> {}",
                from.label(),
                to.label()
            ));
        }
        flow.phase = next;
    }

    /// Mark the flow complete; the normal UI takes over.
    pub(super) fn onboarding_finish(&mut self) {
        self.onboarding_auto_model_selection_active
            .store(false, std::sync::atomic::Ordering::Release);
        *self
            .onboarding_auto_model_selection_baseline
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        self.set_onboarding_phase(OnboardingPhase::Done);
    }

    /// A login/import attempt failed while onboarding was driving the Login
    /// phase. Without this, the welcome card stays up (still spinning the donut)
    /// while a red error message renders behind it, which looks broken. Reset
    /// the Login phase to the clean manual-login prompt so the user can pick a
    /// provider and try again; the pushed error message tells them what went
    /// wrong.
    pub(super) fn onboarding_handle_login_failed(&mut self, reason: Option<String>) {
        let in_login_phase = matches!(
            self.onboarding_flow.as_ref().map(|f| &f.phase),
            Some(OnboardingPhase::Login { .. })
        );
        if !in_login_phase {
            return;
        }
        if let Some(flow) = self.onboarding_flow.as_mut()
            && let OnboardingPhase::Login { ref mut import } = flow.phase
        {
            *import = None;
        }
        self.onboarding_import_in_progress = None;
        // Remember a short reason so the recovery screen can explain what went
        // wrong; fall back to a generic line when no detail is available.
        self.onboarding_import_error = Some(
            reason
                .map(|r| Self::summarize_import_error(&r))
                .unwrap_or_else(|| "We couldn't import those logins.".to_string()),
        );
        self.set_status_notice(
            "Import failed. Press Enter to choose a provider and log in manually.",
        );
    }

    /// Condense a (possibly multi-line markdown) import-failure message into a
    /// single short sentence suitable for the recovery screen. Keeps the first
    /// meaningful line and trims markdown/marker noise.
    fn summarize_import_error(raw: &str) -> String {
        let cleaned = raw
            .lines()
            .map(|l| l.trim())
            .find(|l| {
                !l.is_empty() && !l.starts_with("**") && !l.eq_ignore_ascii_case("Logins imported")
            })
            .unwrap_or("We couldn't import those logins.")
            .trim_start_matches(['✕', '✓', '-', ' '])
            .trim();
        let cleaned = if cleaned.is_empty() {
            "We couldn't import those logins."
        } else {
            cleaned
        };
        // Keep it to a single, screen-friendly line, and capitalize the first
        // letter so a lowercase validator message reads as a clean sentence.
        let truncated: String = cleaned.chars().take(120).collect();
        let mut s = String::with_capacity(truncated.len() + 1);
        let mut chars = truncated.chars();
        if let Some(first) = chars.next() {
            s.extend(first.to_uppercase());
            s.push_str(chars.as_str());
        }
        if cleaned.chars().count() > 120 {
            s.push('…');
        }
        s
    }
}
