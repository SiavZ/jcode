// Purpose: Route phase-specific keys, default login choices, continuation prompts and repair requests.
// Invariants: Yield input to pending credential prompts and avoid opening real login flows for already connected choices.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/readiness.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_repair.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless_part_01.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/flow_fidelity.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/recovery_timing.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_eval/signal_coverage.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_flow/onboarding_liveness.rs
use super::super::{DisplayMessage, onboarding_flow::ExternalCli};
use super::{App, OnboardingFlow, OnboardingPhase};
use crossterm::event::KeyCode;
use std::time::Instant;

impl App {
    /// Start the default first-run login when no external logins were detected.
    /// We point brand-new users straight at OpenAI (ChatGPT) rather than the full
    /// provider picker, since that is the most common first login. The provider
    /// picker is still reachable via `/login`.
    pub(in crate::tui::app) fn onboarding_start_default_login(&mut self) {
        crate::telemetry::record_setup_step_once("login_picker_opened");
        let provider = super::super::onboarding_flow::default_onboarding_login_provider();
        self.start_login_provider(provider);
        self.set_status_notice(format!(
            "Login: opening {} sign-in (or type /login for others)",
            provider.display_name
        ));
    }

    /// Enter the "Continue where you left off?" phase. Highlightable Yes/No
    /// with a [`DECISION_TIMEOUT`] countdown; the default (and timeout choice)
    /// is "Yes" so the resume menu opens unless the user declines.
    ///
    /// Retained for compatibility with replay/test fixtures and the
    /// `ContinuePrompt` rendering/key/tick paths. The live onboarding flow now
    /// opens the two-action start choice directly.
    #[allow(dead_code)]
    fn onboarding_enter_continue_prompt(&mut self, cli: ExternalCli) {
        self.set_onboarding_phase(OnboardingPhase::ContinuePrompt {
            cli,
            yes_highlighted: true,
            shown_at: Instant::now(),
        });
        // The continue prompt is rendered by the onboarding welcome screen
        // (`onboarding_welcome_kind`) so it survives in remote mode.
        self.update_onboarding_continue_prompt_status(cli);
    }

    /// Refresh the status notice with the continue-prompt countdown.
    pub(super) fn update_onboarding_continue_prompt_status(&mut self, cli: ExternalCli) {
        let remaining = self
            .onboarding_flow
            .as_ref()
            .and_then(OnboardingFlow::decision_seconds_remaining)
            .unwrap_or(0);
        self.set_status_notice(format!(
            "Continue a session where you left off in {}? Opens the resume menu in {remaining}s (Yes/No)",
            cli.label()
        ));
    }

    /// Answer the continue prompt. `true` -> open the transcript picker;
    /// `false` -> fall through to the suggestion cards.
    pub(in crate::tui::app) fn onboarding_answer_continue(&mut self, wants_continue: bool) {
        let cli = match self.onboarding_phase() {
            Some(OnboardingPhase::ContinuePrompt { cli, .. }) => *cli,
            _ => return,
        };
        if wants_continue {
            let _ = cli;
            self.onboarding_open_start_choice();
        } else {
            self.onboarding_show_suggestions();
        }
    }

    /// Intercept keys for the guided onboarding welcome phases:
    /// - `ModelSelect`: we tell the user to run /model; Enter is also a
    ///   shortcut that opens the model picker from the welcome screen.
    /// - `ContinuePrompt`: Y/Enter continues, N/Esc declines.
    /// - `LoginOpenAi`: arrows/hl/jk/Tab move between OpenAI, Claude, API key,
    ///   and Skip; 1/2/3/4 or o/c/a/s (plus y/n) commit directly; Enter/Space
    ///   commit the highlighted choice.
    ///
    /// Returns true if the key was consumed.
    pub(in crate::tui::app) fn handle_onboarding_continue_prompt_key(
        &mut self,
        code: KeyCode,
    ) -> bool {
        // While a provider login is awaiting typed input (an API key, env var
        // value, endpoint, etc.) the onboarding flow is still parked in a
        // `Login`/`LoginOpenAi` phase, but the user is now typing into the
        // pending-login prompt rather than driving the welcome-screen Yes/No.
        // If we kept intercepting keys here, Enter would re-open the provider
        // picker (the reported "pick provider -> enter key -> asks again" loop)
        // and characters like h/l/j/k/y/n would be eaten as navigation. Let the
        // normal input path handle everything until the pending entry resolves.
        if self.pending_login.is_some() || self.pending_account_input.is_some() {
            return false;
        }
        // Universal escape hatch. From any guided pre-ready phase, Esc always
        // leaves onboarding to the normal new-session screen. This is the last
        // line of the liveness guarantee: no matter what state the flow is in
        // (including async-wait states), one key the user always has gets them
        // out. We only handle it on the welcome card itself; when an inline
        // overlay (picker / sign-in) is open we let Esc close that first.
        if code == KeyCode::Esc
            && self.inline_interactive_state.is_none()
            // The telemetry settings sub-page owns Esc (it means "go back to the
            // import screen"), so the global bail-out does not apply there.
            && !self.onboarding_telemetry_page_open()
            && self.session_picker_overlay.is_none()
            && self.login_picker_overlay.is_none()
            && self.account_picker_overlay.is_none()
            && matches!(
                self.onboarding_phase(),
                Some(
                    OnboardingPhase::Login { .. }
                        | OnboardingPhase::LoginOpenAi { .. }
                        | OnboardingPhase::ModelSelect
                        | OnboardingPhase::ContinuePrompt { .. }
                )
            )
        {
            self.onboarding_import_in_progress = None;
            self.onboarding_import_error = None;
            self.onboarding_finish();
            let login = Self::onboarding_login_suggestion();
            self.set_status_notice(format!(
                "Onboarding skipped - run {login} when you're ready"
            ));
            return true;
        }
        match self.onboarding_phase() {
            Some(OnboardingPhase::Login { import }) => {
                // No detected imports remaining: this is the recovery fallback
                // (an import failed or the user declined every detected login).
                // Point them at the provider picker. Only intercept Enter from
                // the welcome screen; if an overlay is already open let it commit.
                if import.is_none() {
                    return match code {
                        KeyCode::Enter if self.inline_interactive_state.is_none() => {
                            // Clear the failure notice now that the user is acting
                            // on it, so a later retry starts from a clean screen.
                            self.onboarding_import_error = None;
                            self.show_interactive_login();
                            true
                        }
                        // On the failure screen, H hands the fix to a coding
                        // agent the user recently used (prepares a repair brief).
                        KeyCode::Char('h') | KeyCode::Char('H')
                            if self.onboarding_import_error.is_some() =>
                        {
                            self.onboarding_prepare_agent_repair_brief();
                            true
                        }
                        _ => false,
                    };
                }
                // A per-candidate import walkthrough is active. Drive it with the
                // arrow / vim keys; Enter or Space commits the highlighted Yes/No
                // and advances. Don't intercept once an inline overlay is open.
                if self.inline_interactive_state.is_some() {
                    return false;
                }
                self.handle_onboarding_import_review_key(code)
            }
            Some(OnboardingPhase::LoginOpenAi { .. }) => {
                // Don't intercept once an inline overlay (the OpenAI sign-in or
                // the provider picker) is already open.
                if self.inline_interactive_state.is_some() {
                    return false;
                }
                self.handle_onboarding_login_openai_key(code)
            }
            Some(OnboardingPhase::ModelSelect) => match code {
                // Enter opens the model picker, but only from the welcome
                // screen. If a picker (or any inline overlay) is already open,
                // let it handle Enter so the selection can commit.
                KeyCode::Enter if self.inline_interactive_state.is_none() => {
                    self.open_model_picker();
                    true
                }
                _ => false,
            },
            Some(OnboardingPhase::ContinuePrompt { .. }) => {
                self.handle_onboarding_continue_choice_key(code)
            }
            Some(OnboardingPhase::Serverless { .. }) => {
                if self.inline_interactive_state.is_some() {
                    return false;
                }
                self.handle_onboarding_serverless_key(code)
            }
            _ => false,
        }
    }

    /// Handle a key while the "continue where you left off?" prompt is up.
    /// Yes/No sit side by side (default highlight is "Yes"), matching the
    /// import and telemetry-consent prompts:
    ///   - Left / h  -> highlight "Yes"
    ///   - Right / l -> highlight "No"
    ///   - Up / Down / k / j / Tab -> toggle
    ///   - y / Y -> continue;  n / N / Esc -> decline (both commit)
    ///   - Enter / Space -> commit the highlighted choice
    fn handle_onboarding_continue_choice_key(&mut self, code: KeyCode) -> bool {
        let cli = match self.onboarding_phase() {
            Some(OnboardingPhase::ContinuePrompt { cli, .. }) => *cli,
            _ => return false,
        };
        let Some(flow) = self.onboarding_flow.as_mut() else {
            return false;
        };
        let OnboardingPhase::ContinuePrompt {
            yes_highlighted, ..
        } = &mut flow.phase
        else {
            return false;
        };
        match code {
            KeyCode::Left | KeyCode::Char('h') => {
                *yes_highlighted = true;
                self.update_onboarding_continue_prompt_status(cli);
                true
            }
            KeyCode::Right | KeyCode::Char('l') => {
                *yes_highlighted = false;
                self.update_onboarding_continue_prompt_status(cli);
                true
            }
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::Char('k')
            | KeyCode::Char('j')
            | KeyCode::Tab => {
                *yes_highlighted = !*yes_highlighted;
                self.update_onboarding_continue_prompt_status(cli);
                true
            }
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                self.onboarding_answer_continue(true);
                true
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                self.onboarding_answer_continue(false);
                true
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                let wants_continue = *yes_highlighted;
                self.onboarding_answer_continue(wants_continue);
                true
            }
            _ => false,
        }
    }

    /// Handle a key while the "Log in to OpenAI?" prompt is up. Yes/No sit side
    /// Handle keys while on the first-run login choice screen. Four options are
    /// offered (default highlight is "OpenAI"):
    ///   - Left / h / Up / k / BackTab -> previous option
    ///   - Right / l / Down / j / Tab  -> next option
    ///   - 1 / o / O / y / Y -> OpenAI
    ///   - 2 / c / C         -> Claude
    ///   - 3 / a / A         -> Paste any API key
    ///   - 4 / s / S / n / N -> Skip and finish onboarding
    ///   - Enter / Space     -> commit the highlighted choice
    fn handle_onboarding_login_openai_key(&mut self, code: KeyCode) -> bool {
        use crate::tui::OnboardingLoginChoice;
        let Some(flow) = self.onboarding_flow.as_mut() else {
            return false;
        };
        let OnboardingPhase::LoginOpenAi { choice } = &mut flow.phase else {
            return false;
        };
        match code {
            KeyCode::Left
            | KeyCode::Char('h')
            | KeyCode::Up
            | KeyCode::Char('k')
            | KeyCode::BackTab => {
                *choice = choice.prev();
                self.update_onboarding_login_openai_status();
                true
            }
            KeyCode::Right
            | KeyCode::Char('l')
            | KeyCode::Down
            | KeyCode::Char('j')
            | KeyCode::Tab => {
                *choice = choice.next();
                self.update_onboarding_login_openai_status();
                true
            }
            KeyCode::Char('1')
            | KeyCode::Char('o')
            | KeyCode::Char('O')
            | KeyCode::Char('y')
            | KeyCode::Char('Y') => {
                self.onboarding_choose_login(OnboardingLoginChoice::OpenAi);
                true
            }
            KeyCode::Char('2') | KeyCode::Char('c') | KeyCode::Char('C') => {
                self.onboarding_choose_login(OnboardingLoginChoice::Claude);
                true
            }
            KeyCode::Char('3') | KeyCode::Char('a') | KeyCode::Char('A') => {
                self.onboarding_choose_login(OnboardingLoginChoice::ApiKey);
                true
            }
            KeyCode::Char('4')
            | KeyCode::Char('s')
            | KeyCode::Char('S')
            | KeyCode::Char('n')
            | KeyCode::Char('N') => {
                self.onboarding_choose_login(OnboardingLoginChoice::Skip);
                true
            }
            KeyCode::Enter | KeyCode::Char(' ') => {
                let selected = *choice;
                self.onboarding_choose_login(selected);
                true
            }
            _ => false,
        }
    }

    /// Execute the user's choice on the first-run login screen.
    pub(in crate::tui::app) fn onboarding_choose_login(
        &mut self,
        choice: crate::tui::OnboardingLoginChoice,
    ) {
        use crate::tui::OnboardingLoginChoice;
        if !matches!(
            self.onboarding_phase(),
            Some(OnboardingPhase::LoginOpenAi { .. })
        ) {
            return;
        }
        match choice {
            OnboardingLoginChoice::OpenAi => {
                if Self::openai_already_connected() {
                    self.onboarding_after_login();
                    self.set_status_notice("OpenAI is already connected");
                } else {
                    self.onboarding_start_default_login();
                }
            }
            OnboardingLoginChoice::Claude => {
                if Self::claude_already_connected() {
                    self.onboarding_after_login();
                    self.set_status_notice("Claude is already connected");
                } else {
                    crate::telemetry::record_setup_step_once("login_picker_opened");
                    self.start_claude_login();
                    self.set_status_notice(
                        "Login: opening Claude sign-in (or type /login for others)",
                    );
                }
            }
            OnboardingLoginChoice::ApiKey => {
                crate::telemetry::record_setup_step_once("login_picker_opened");
                self.start_auto_api_key_login();
            }
            OnboardingLoginChoice::Skip => {
                self.onboarding_finish();
                let login = Self::onboarding_login_suggestion();
                let hint = if login == "/login" {
                    "No problem. When you're ready to log in, run /login to pick a provider \
                     (OpenAI, Anthropic, Gemini, OpenRouter, and more)."
                        .to_string()
                } else {
                    format!(
                        "No problem. When you're ready, run {login} to reuse the credentials \
                         already on this machine, or /login to pick another provider."
                    )
                };
                self.push_display_message(DisplayMessage::system(hint));
                self.set_status_notice(format!("Run {login} when you're ready"));
            }
        }
    }

    /// Whether jcode already has a working OpenAI login.
    fn openai_already_connected() -> bool {
        crate::external_auth::provider_connected_in_jcode(
            &crate::auth::AuthStatus::check_fast(),
            "openai",
        )
    }

    /// Whether jcode already has a working Claude/Anthropic login.
    fn claude_already_connected() -> bool {
        crate::external_auth::provider_connected_in_jcode(
            &crate::auth::AuthStatus::check_fast(),
            "anthropic",
        )
    }

    /// Refresh the status notice for the first-run login choice screen.
    fn update_onboarding_login_openai_status(&mut self) {
        let label = match self.onboarding_phase() {
            Some(OnboardingPhase::LoginOpenAi { choice }) => choice.label(),
            _ => crate::tui::OnboardingLoginChoice::OpenAi.label(),
        };
        self.set_status_notice(format!(
            "How would you like to log in? [{label}] - arrows/Tab to move, Enter to choose"
        ));
    }

    /// Prepare the agent-assisted repair brief for the import-failure recovery
    /// screen (triggered by `H`). We detect the coding agent the user used most
    /// recently, build a plain-text brief listing the exact non-interactive
    /// commands the agent can run (`jcode auth-test --json`, `jcode login
    /// --api-key-stdin`, `jcode provider add`), copy it to the clipboard, and
    /// surface it as a system message so the user can paste it into that agent.
    fn onboarding_prepare_agent_repair_brief(&mut self) {
        use crate::tui::app::onboarding_repair;
        let Some(failure) = self.onboarding_import_error.clone() else {
            return;
        };
        let agent = onboarding_repair::detect_preferred_repair_agent();
        let provider = self.onboarding_import_failed_provider.as_deref();
        let mut brief = onboarding_repair::build_repair_brief(agent, &failure, provider);
        // Persist the brief to a stable path so a helper agent launched in this
        // directory can read it directly (cat it) instead of relying on a paste.
        if let Some(path) = onboarding_repair::persist_repair_brief(&brief) {
            brief.push_str(&format!("\nThis brief is saved at: {}\n", path.display()));
        }
        let copied = super::super::helpers::copy_to_clipboard(&brief);
        // Show the brief in the transcript so it is visible even if the
        // clipboard is unavailable (SSH, no display server).
        self.push_display_message(DisplayMessage::system(format!(
            "Agent repair brief (paste into your coding agent):\n\n{brief}"
        )));
        self.set_status_notice(onboarding_repair::repair_brief_status(agent, copied));
    }
}
