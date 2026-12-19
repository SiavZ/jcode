// Purpose: Handle terminal press, repeat and release events before core key dispatch.
// Invariants: Update visible modifier state without dispatching release events as text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_keybindings.rs
// ├── crates/jcode-tui/src/tui/test_harness.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/tests.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_control_sequence_tests.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_cache_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_order_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_saved_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/korean_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser/model_provider_scope.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_editing.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/local_submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/picker_effort_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/speed_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/chat_repaint.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/panel_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/typing_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/clear_view_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/draft_undo.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/drag_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/edge_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_text.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/edit_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_diff_focus.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/reasoning_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_momentum.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_notches.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/transcript_overlays.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/composer_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/diagram_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_navigation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/model_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_failures.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/model_routes_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
// ├── crates/jcode-tui/src/tui/app/turn/api_wait_input.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// └── crates/jcode-tui/src/tui/app/turn/stream_input.rs
use super::*;

impl App {
    #[cfg(test)]
    pub(crate) fn handle_paste_image_for_test(&mut self, media_type: &str, base64_data: &str) {
        attach_image(self, media_type.to_string(), base64_data.to_string());
    }

    pub(in crate::tui::app) fn handle_key_event(&mut self, event: crossterm::event::KeyEvent) {
        if self.remote_login.is_some() {
            if matches!(
                event.kind,
                crossterm::event::KeyEventKind::Press | crossterm::event::KeyEventKind::Repeat
            ) && let Err(error) = self.handle_key_press_event(event)
            {
                self.push_display_message(DisplayMessage::error(format!(
                    "Could not handle key input: {error}"
                )));
            }
            return;
        }
        // Record the event if recording is active
        use crate::tui::test_harness::{TestEvent, record_event};
        let modifiers: Vec<String> = {
            let mut mods = vec![];
            if event.modifiers.contains(KeyModifiers::CONTROL) {
                mods.push("ctrl".to_string());
            }
            if event.modifiers.contains(KeyModifiers::ALT) {
                mods.push("alt".to_string());
            }
            if event.modifiers.contains(KeyModifiers::SHIFT) {
                mods.push("shift".to_string());
            }
            mods
        };
        let code_str = format!("{:?}", event.code);
        record_event(TestEvent::Key {
            code: code_str,
            modifiers,
        });

        self.update_copy_badge_key_event(event);
        if matches!(
            event.kind,
            crossterm::event::KeyEventKind::Press | crossterm::event::KeyEventKind::Repeat
        ) && let Err(error) = self.handle_key_press_event(event)
        {
            self.push_display_message(DisplayMessage::error(format!(
                "Could not handle key input: {error}"
            )));
        }
    }

    pub(in crate::tui::app) fn handle_key_press_event(&mut self, event: KeyEvent) -> Result<()> {
        if event.code == KeyCode::Esc && event.kind != crossterm::event::KeyEventKind::Press {
            return Ok(());
        }
        self.wake_idle_hibernation();
        // Pick up config.toml keybinding edits before this key is matched.
        // The idle tick refreshes too, but it can run as slowly as the 5s
        // deep-idle cadence, which would leave the first keystroke after an
        // edit matched against the old chords.
        self.refresh_keybindings_if_config_reloaded();
        self.handle_key_core(
            event.code,
            event.modifiers,
            text_input_for_key_event(&event),
        )
    }

    #[cfg(test)]
    pub(in crate::tui::app) fn handle_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<()> {
        self.handle_key_core(code, modifiers, None)
    }
}
