// Purpose: Keep onboarding flow control helpers in bounded source units.
impl App {

    /// Drive auto-advancing phases. Call once per tick/redraw. Returns true if
    /// the flow state changed (so the caller can request a redraw).
    pub(super) fn onboarding_tick(&mut self) -> bool {
        // A rehearsal ticks exactly like a first run (countdowns, the import
        // watchdog, model validation), so there is no special case here.
        // Fresh-install bootstrap: if we were already logged in at the CLI before
        // the TUI launched, no in-TUI login event fired, so evaluate (once)
        // whether to begin the guided flow now that the TUI is up.
        let mut changed = false;
        if !self.onboarding_startup_checked {
            self.maybe_begin_onboarding_flow_on_startup();
            // If startup just kicked the flow on, request a redraw.
            changed = self.onboarding_flow_active();
        }
        // Drive the deferred new-session model validation independently of the
        // flow phase: it may be requested right as the flow finishes (the
        // no-transcripts path calls `onboarding_finish()` before validating), so
        // gating it on `onboarding_flow_active()` would strand it forever.
        if self.onboarding_tick_model_validation() {
            changed = true;
        }
        if self.onboarding_tick_serverless() {
            changed = true;
        }
        if !self.onboarding_flow_active() {
            return changed;
        }

        // Watchdog: the login-import runs asynchronously and advances the flow
        // only when its `LoginCompleted` event arrives. If that event never
        // lands (a wedged runtime, a dropped bus event, a sandbox with no
        // runtime), the user would otherwise be stranded forever on the
        // "Importing your logins..." screen. After a hard timeout we recover the
        // flow into the failure-aware recovery screen so the user always has a
        // way forward (Enter -> provider picker).
        if let Some(started_at) = self.onboarding_import_in_progress {
            if started_at.elapsed() >= Self::ONBOARDING_IMPORT_WATCHDOG
                && matches!(
                    self.onboarding_phase(),
                    Some(OnboardingPhase::Login { import: None })
                )
            {
                self.onboarding_handle_login_failed(Some(
                    "The import is taking longer than expected.".to_string(),
                ));
                return true;
            }
            // Keep redrawing so the progress screen animates while we wait.
            changed = true;
        }

        // Drive the longer (60s) yes/no decision phases: the login-import
        // walkthrough and the telemetry consent prompt. On timeout we pick the
        // highlighted default; otherwise we keep the countdown notice fresh.
        let decision_timed_out = self
            .onboarding_flow
            .as_ref()
            .map(OnboardingFlow::decision_timed_out)
            .unwrap_or(false);
        match self.onboarding_phase().cloned() {
            Some(OnboardingPhase::Login {
                import: Some(_), ..
            }) => {
                if decision_timed_out {
                    // Timeout default: import every currently-checked login.
                    self.onboarding_finish_import_review();
                    return true;
                }
                // Keep the countdown notice fresh.
                self.update_onboarding_import_review_status();
                return true;
            }
            Some(OnboardingPhase::ContinuePrompt {
                yes_highlighted,
                cli,
                ..
            }) => {
                if decision_timed_out {
                    // Timeout default is the highlighted option (Yes by default).
                    self.onboarding_answer_continue(yes_highlighted);
                    return true;
                }
                self.update_onboarding_continue_prompt_status(cli);
                return true;
            }
            _ => {}
        }

        // The action picker waits for an explicit choice. Return `changed` so the
        // import-progress watchdog keeps the screen repainting while it waits.
        changed
    }
}
