// Purpose: Decide which onboarding phases control the welcome area.
// Invariants: Pending login and account input take precedence over guided welcome screens.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding_state.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// └── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding_state.rs
// └── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// Purpose: Decide whether the guided onboarding flow drives the welcome screen body.
use super::*;

impl App {
    /// Whether the guided onboarding flow is in a phase that should take over
    /// the welcome screen body (login, OpenAI-login prompt, or continue prompt).
    /// The transcript-pick phase uses the session-picker overlay instead, and
    /// the suggestions phase is the default welcome body.
    pub(super) fn onboarding_flow_drives_welcome(&self) -> bool {
        use crate::tui::app::onboarding_flow::OnboardingPhase;
        if self.pending_login.is_some() || self.pending_account_input.is_some() {
            return false;
        }
        matches!(
            self.onboarding_phase(),
            Some(OnboardingPhase::Login { .. })
                | Some(OnboardingPhase::LoginOpenAi { .. })
                | Some(OnboardingPhase::ContinuePrompt { .. })
                | Some(OnboardingPhase::Serverless { .. })
        )
    }
}
