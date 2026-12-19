// Purpose: coordinate command completion while preserving composer state and host boundaries.
// Invariants: SSH gates precede local data access; pending authentication permits cancel only; completion does not execute commands.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-protocol/src/command/native.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/command_registry_tests.rs
// ├── crates/jcode-tui/src/tui/app/completion_arguments_accounts.rs
// ├── crates/jcode-tui/src/tui/app/completion_arguments_agents.rs
// ├── crates/jcode-tui/src/tui/app/completion_arguments_connection.rs
// ├── crates/jcode-tui/src/tui/app/completion_arguments_presentation.rs
// ├── crates/jcode-tui/src/tui/app/completion_arguments_session.rs
// ├── crates/jcode-tui/src/tui/app/completion_arguments_settings.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/completion_candidates.rs
// ├── crates/jcode-tui/src/tui/app/completion_models.rs
// ├── crates/jcode-tui/src/tui/app/completion_navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/slash_command_parser.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding_state.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// ├── crates/jcode-tui/src/tui/fuzzy.rs
// └── crates/jcode-tui/src/tui/mod.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/destinations.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/completion_navigation.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback.rs
// ├── crates/jcode-tui/src/tui/app/input/drop_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_control_sequence_tests.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/ssh_slash_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/korean_input.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/tests/agent_profile_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/tests/command_suggestions_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_persistent_workflow.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/tests/completion_contract_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/identity.rs
// ├── crates/jcode-tui/src/tui/app/tests/image_placeholder_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_496_input_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_497_copy_ctrl_c.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_544_paste_enter.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_832_remote_ctrl_k.rs
// ├── crates/jcode-tui/src/tui/app/tests/merge_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_picker_startup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// ├── crates/jcode-tui/src/tui/app/tests/plugin_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/queued_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/spawn_restoration.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_editing.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/local_submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/speed_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/paste_ownership_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/startup_update_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_04.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/panel_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/draft_undo.rs
// ├── crates/jcode-tui/src/tui/app/tests/skill_startup.rs
// ├── crates/jcode-tui/src/tui/app/tests/slash_command_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/spinner_slash_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/composer_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_catalog.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_navigation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/model_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/terminal_setup_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// └── crates/jcode-tui/src/tui/app/usage_reset_tests.rs
#[path = "state_ui_input_helpers_onboarding_state.rs"]
mod onboarding_state;

use super::*;
#[path = "completion_arguments_accounts.rs"]
mod completion_arguments_accounts;
#[path = "completion_arguments_agents.rs"]
mod completion_arguments_agents;
#[path = "completion_arguments_connection.rs"]
mod completion_arguments_connection;
#[path = "completion_arguments_presentation.rs"]
mod completion_arguments_presentation;
#[path = "completion_arguments_session.rs"]
mod completion_arguments_session;
#[path = "completion_arguments_settings.rs"]
mod completion_arguments_settings;
#[path = "completion_autocomplete.rs"]
mod completion_autocomplete;
#[path = "completion_candidates.rs"]
mod completion_candidates;
#[path = "completion_models.rs"]
mod completion_models;
#[path = "completion_navigation.rs"]
mod completion_navigation;
#[path = "state_ui_input_helpers_onboarding.rs"]
mod onboarding;

include!("state_ui_input_undo.rs");

// Retain the private name for existing registry tests. This is an alias, not a second list.
#[cfg(test)]
use crate::protocol::command::native::NATIVE_COMMANDS as REGISTERED_COMMANDS;

/// Every non-hidden slash command with its one-line description, in
/// registration order. The `/help` overlay uses this to list commands its
/// hand-written sections have not covered, so a newly registered command can
/// never be invisible to users.
pub(crate) fn registered_command_entries() -> impl Iterator<Item = (&'static str, &'static str)> {
    crate::protocol::command::native::native_command_entries()
}

pub(crate) fn registered_command_names() -> impl Iterator<Item = &'static str> {
    crate::protocol::command::native::native_command_names()
}

impl App {
    pub fn input(&self) -> &str {
        &self.input
    }

    #[cfg(test)]
    pub(crate) fn set_input_for_test(&mut self, input: impl Into<String>) {
        self.wake_idle_hibernation();
        self.input = input.into();
        self.cursor_pos = self.input.len();
    }

    /// Get command suggestions based on current input (or base input for cycling)
    pub(super) fn get_suggestions_for(&self, input: &str) -> Vec<(String, &'static str)> {
        let cursor = if input == self.input {
            self.cursor_pos.min(input.len())
        } else {
            input.len()
        };
        let input = super::slash_command_parser::active_token_before_cursor(input, cursor)
            .map_or(input, |(start, end)| &input[start..end]);
        let input = input.trim_start();

        if crate::tui::is_ssh_remote() {
            // Do not enumerate local account labels, projects, or goals while
            // completing a command intended for a different host.
            if input.starts_with("/model ") || input.starts_with("/models ") {
                return self.rank_suggestions(input, self.model_suggestion_candidates());
            }
            return if input.starts_with('/') {
                self.rank_suggestions(input, self.command_candidates())
            } else {
                Vec::new()
            };
        }

        // Only show suggestions when input starts with /
        if !input.starts_with('/') {
            return vec![];
        }

        let prefix = input.to_lowercase();

        if let Some(suggestions) = self.connection_argument_suggestions(input, &prefix) {
            return suggestions;
        }

        if let Some(suggestions) = self.agent_argument_suggestions(input, &prefix) {
            return suggestions;
        }

        if let Some(suggestions) = self.presentation_argument_suggestions(input, &prefix) {
            return suggestions;
        }

        if let Some(suggestions) = self.account_argument_suggestions(input, &prefix) {
            return suggestions;
        }

        if let Some(suggestions) = self.workflow_setting_suggestions(input, &prefix) {
            return suggestions;
        }

        if let Some(suggestions) = self.session_argument_suggestions(input, &prefix) {
            return suggestions;
        }

        self.rank_suggestions(&prefix, self.command_candidates())
    }

    /// Get command suggestions based on current input
    pub fn command_suggestions(&self) -> Vec<(String, &'static str)> {
        // Read up to eight times per frame; recomputing each time re-ranks
        // every registered command and skill (and can touch disk for some
        // prefixes). Memoize on the exact input plus the guard state the
        // branches below consult, so any transition still recomputes.
        let signature = self.command_suggestions_signature();
        let epoch = self.command_suggestions_epoch.get();
        if let Some(cache) = self.command_suggestions_cache.borrow().as_ref()
            && cache.epoch == epoch
            && cache.signature == signature
            && cache.input == self.input
        {
            return cache.suggestions.clone();
        }

        let suggestions = self.command_suggestions_uncached(&signature);
        *self.command_suggestions_cache.borrow_mut() = Some(CommandSuggestionsCache {
            input: self.input.clone(),
            signature,
            epoch,
            suggestions: suggestions.clone(),
        });
        suggestions
    }

    /// Advance the suggestion memo epoch, invalidating it. Called once per
    /// rendered frame so the memo only ever collapses reads *within* a frame
    /// and never serves data that predates a state change.
    pub(crate) fn advance_command_suggestions_epoch(&self) {
        self.command_suggestions_epoch
            .set(self.command_suggestions_epoch.get().wrapping_add(1));
    }

    /// Snapshot the non-input state that `command_suggestions` branches on
    /// before consulting the input buffer.
    pub(super) fn command_suggestions_signature(&self) -> CommandSuggestionsSignature {
        CommandSuggestionsSignature {
            pending_login: self.pending_login.is_some(),
            pending_account_input: self.pending_account_input.is_some(),
            pending_ssh_remote_name: self.pending_ssh_remote_name.is_some(),
            inline_preview_kind: self
                .inline_interactive_state
                .as_ref()
                .filter(|picker| picker.preview)
                .map(|picker| picker.kind),
        }
    }

    /// Uncached body of [`Self::command_suggestions`].
    pub(super) fn command_suggestions_uncached(
        &self,
        signature: &CommandSuggestionsSignature,
    ) -> Vec<(String, &'static str)> {
        // While an interactive prompt is waiting for typed input (API key,
        // OAuth callback, account label, SSH target), the composer is an
        // answer box, not a command line. Rendering the full command palette
        // there is misleading (issue #496): the only command those prompts
        // advertise is /cancel, so suggest exactly that and nothing else.
        if signature.pending_login
            || signature.pending_account_input
            || signature.pending_ssh_remote_name
        {
            let input = self.input.trim_start();
            let typed = input.trim_end();
            if !typed.is_empty() && typed.starts_with('/') && "/cancel".starts_with(typed) {
                return vec![("/cancel".into(), "Cancel the pending prompt")];
            }
            return Vec::new();
        }

        // While an inline picker preview is open for the command being typed,
        // the picker itself is the suggestion surface. Rendering the textual
        // suggestion list underneath would duplicate it (and its rows are not
        // arrow-navigable anyway, since the preview claims Up/Down first).
        if let Some(kind) = signature.inline_preview_kind {
            let input = self.input.trim_start();
            let suppress = match kind {
                crate::tui::PickerKind::Model => {
                    input.starts_with("/model") || input.starts_with("/models")
                }
                crate::tui::PickerKind::Login => input.starts_with("/login"),
                _ => false,
            };
            if suppress {
                return Vec::new();
            }
        }
        self.get_suggestions_for(&self.input)
    }

    /// Whether to show the dedicated first-run onboarding welcome screen
    /// (gray telemetry header, prominent donut, welcome text, login prompt).
    ///
    /// This is true exactly when the empty screen is showing onboarding
    /// suggestion prompts (brand-new install / unauthenticated / new user) so
    /// the welcome layout and the suggestions stay in sync.
    pub fn onboarding_welcome_active(&self) -> bool {
        if crate::tui::is_ssh_remote() {
            return false;
        }
        // While the guided onboarding flow is driving the pre-suggestion phases
        // (model select / continue prompt), keep the welcome screen up even
        // though the server may have pushed scaffolding messages. The flow
        // renders its own body via `onboarding_welcome_kind()`.
        if self.onboarding_flow_drives_welcome() {
            return true;
        }
        // Once the guided phases are done, onboarding lands on the regular
        // new-session screen. The only remaining welcome body is the
        // unauthenticated "log in" hint. The preview mimics an empty session,
        // so it ignores the real transcript here.
        if (!self.display_messages.is_empty() || self.is_processing)
            && !self.onboarding_preview_mode
        {
            return false;
        }
        !self.suggestion_prompts().is_empty()
    }

    /// Get suggestion prompts for new users on the initial empty screen.
    /// Returns (label, prompt_text) pairs. Empty once user is experienced or not authenticated.
    pub fn suggestion_prompts(&self) -> Vec<(String, String)> {
        if crate::tui::is_ssh_remote() {
            return Vec::new();
        }
        let preview_mode = self.onboarding_preview_mode;
        let is_canary = if self.is_remote {
            self.remote_is_canary.unwrap_or(self.session.is_canary)
        } else {
            self.session.is_canary
        };
        if is_canary && !preview_mode {
            return Vec::new();
        }

        let auth = crate::auth::AuthStatus::check_fast();
        if !auth.has_any_available() {
            return vec![("Log in to get started".to_string(), "/login".to_string())];
        }

        Vec::new()
    }

    pub(super) fn command_accepts_args(cmd: &str) -> bool {
        matches!(
            cmd.trim(),
            "/help"
                | "/?"
                | "/btw"
                | "/fork"
                | "/git"
                | "/transcript"
                | "/observe"
                | "/todos"
                | "/splitview"
                | "/split-view"
                | "/model"
                | "/agents"
                | "/agent"
                | "/effort"
                | "/fast"
                | "/transport"
                | "/login"
                | "/auth"
                | "/accounts"
                | "/accounts claude"
                | "/accounts switch"
                | "/accounts openai"
                | "/accounts openai-compatible"
                | "/accounts default-provider"
                | "/accounts default-model"
                | "/accounts claude switch"
                | "/accounts claude remove"
                | "/accounts openai switch"
                | "/accounts openai remove"
                | "/usage"
                | "/reset"
                | "/subscription"
                | "/poke"
                | "/memory"
                | "/test"
                | "/initiatives"
                | "/initiatives show"
                | "/goals"
                | "/goals show"
                | "/swarm"
                | "/plan"
                | "/improve"
                | "/refactor"
                | "/rewind"
                | "/compact"
                | "/compact mode"
                | "/alignment"
                | "/latex"
                | "/compact-notifications"
                | "/show-agentgrep-output"
                | "/reasoning"
                | "/thinking"
                | "/thinking-display"
                | "/config"
                | "/save"
                | "/rename"
                | "/cache"
        )
    }
}

#[cfg(test)]
#[path = "command_registry_tests.rs"]
mod command_registry_tests;
